//! What the plugin's own copies of `tracing`, `ext::i18n`, `ext::attention`
//! and `runtime` hand on to Rick.

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};

use ext::i18n::FluentValue;
use ext::runtime::{self, Guest, Pool};
use plugin_abi::args::Fault;
use plugin_abi::contract::{HOST_ATTENTION, HOST_LOG, HOST_TEXTS, HOST_TRANSLATE, pool};
use plugin_abi::link::{Link, noting};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use types::ExtId;

/// How many log records wait at most.
const WAITING: usize = 1024;

/// Hands on to the Rick behind `link`. Once in a process: when the library
/// is opened again, by the same Rick, the first link still leads there.
pub(crate) fn install(link: &Arc<Link>, level: Level) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let guest = runtime::be_a_guest(Guest {
            thread_name: "rick-plugin",
            blocking: on(link, pool::BLOCKING),
            compute: on(link, pool::COMPUTE),
        });
        // Not when Rick's own runtime is found here: then this library was
        // built with the shared crates and has no copies of its own, and
        // what would be handed on to Rick is what Rick does.
        if !guest {
            return;
        }
        let log = Forwarder(Arc::new(Log {
            link: Arc::clone(link),
            level,
            waiting: Mutex::default(),
            asked: AtomicBool::new(false),
        }));
        let _ = tracing::subscriber::set_global_default(log);
        let texts = Arc::clone(link);
        let files = Arc::clone(link);
        let _ = ext::i18n::forward(
            Box::new(move |key, args| translate(&texts, key, args)),
            Box::new(move |language, source| add_texts(&files, language, source)),
        );
        let reports = Arc::clone(link);
        let _ = ext::attention::forward(Box::new(move |id, reason| {
            let link = Arc::clone(&reports);
            let tell = move || attention(&link, id, reason);
            // Rick must not be called while it only notes something.
            if noting() {
                runtime::handle().spawn(async move { tell() });
            } else {
                tell();
            }
        }));
    });
}

/// Rick's threads for `pool`; a new one each time, should it have none.
fn on(link: &Arc<Link>, pool: u32) -> Pool {
    let link = Arc::clone(link);
    Box::new(move |task| {
        if let Err(task) = link.run(pool, task) {
            std::thread::spawn(task);
        }
    })
}

/// Tells Rick that the plugin needs the user, or does no more.
fn attention(link: &Arc<Link>, id: ExtId, reason: Option<String>) {
    let told = link.other_side().call(
        &HOST_ATTENTION,
        |args| {
            args.text("extension", id.0);
            if let Some(reason) = reason {
                args.text("reason", reason);
            }
        },
        |_| Ok(()),
    );
    if let Err(fault) = told {
        tracing::warn!(%fault, "Rick was not told that the plugin needs attention");
    }
}

/// Gives Rick a translation file.
fn add_texts(link: &Arc<Link>, language: &str, source: &str) {
    let added = link.other_side().call(
        &HOST_TEXTS,
        |args| {
            args.text("language", language.to_owned());
            args.text("source", source.to_owned());
        },
        |_| Ok(()),
    );
    match added {
        // An older Rick has them once the plugin has registered.
        Ok(()) | Err(Fault::UnknownCall) => {}
        Err(fault) => tracing::warn!(%fault, "a translation file was not taken"),
    }
}

/// The text of `key` in Rick's language; the key itself when Rick gives
/// none, as for a key nobody knows.
fn translate(link: &Arc<Link>, key: &str, args: &[(&str, FluentValue<'_>)]) -> String {
    if noting() {
        // Rick must not be called from here.
        return key.to_owned();
    }
    let text = link.other_side().call(
        &HOST_TRANSLATE,
        |ask| {
            ask.text("key", key.to_owned());
            if args.is_empty() {
                return;
            }
            ask.records("args", args, |arg, (name, value)| {
                arg.text("name", (*name).to_owned());
                match value {
                    FluentValue::String(text) => arg.text("text", text.clone().into_owned()),
                    FluentValue::Number(number) => arg.float("number", number.value),
                    // Fluent shows these as nothing, too.
                    _ => arg.text("text", ""),
                }
            });
        },
        |answer| Ok(answer.some_text("text")?.to_owned()),
    );
    text.unwrap_or_else(|_| key.to_owned())
}

/// A log record on its way.
struct Line {
    level: Level,
    target: &'static str,
    message: String,
}

struct Log {
    link: Arc<Link>,
    level: Level,
    /// Written where Rick must not be called.
    waiting: Mutex<VecDeque<Line>>,
    /// Whether somebody will send them.
    asked: AtomicBool,
}

impl Log {
    fn send(&self, line: Line) {
        thread_local! {
            /// What is logged on the way to the log stays here.
            static SENDING: Cell<bool> = const { Cell::new(false) };
        }
        if SENDING.replace(true) {
            return;
        }
        let _ = self.link.other_side().call(
            &HOST_LOG,
            |args| {
                args.named("level", line.level);
                args.text("target", line.target);
                args.text("message", line.message);
            },
            |_| Ok(()),
        );
        SENDING.set(false);
    }

    fn later(self: &Arc<Self>, line: Line) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        if waiting.len() < WAITING {
            waiting.push_back(line);
        }
        drop(waiting);
        if !self.asked.swap(true, Ordering::AcqRel) {
            let log = Arc::clone(self);
            runtime::handle().spawn(async move {
                log.asked.store(false, Ordering::Release);
                loop {
                    let next = log
                        .waiting
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pop_front();
                    let Some(line) = next else { break };
                    log.send(line);
                }
            });
        }
    }
}

/// The plugin's subscriber: its events go to Rick's log, its spans end
/// here.
struct Forwarder(Arc<Log>);

impl Subscriber for Forwarder {
    // Asked once for each place in the code and remembered: it must not
    // depend on anything else.
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && *metadata.level() <= self.0.level
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::from_level(self.0.level))
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut text = Text::default();
        event.record(&mut text);
        let line = Line {
            level: *event.metadata().level(),
            target: event.metadata().target(),
            message: text.message + &text.fields,
        };
        if noting() {
            self.0.later(line);
        } else {
            self.0.send(line);
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// A record as one text: the message, then the fields.
#[derive(Default)]
struct Text {
    message: String,
    fields: String,
}

impl Visit for Text {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_debug(field, &format_args!("{value}"));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // Writing into a String cannot fail.
        let _ = match field.name() {
            "message" => write!(self.message, "{value:?}"),
            name => write!(self.fields, " {name}={value:?}"),
        };
    }
}
