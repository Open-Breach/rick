//! The plugin's previewers and their documents.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ext::{
    Content, ControlId, ControlValue, Grid, InfoSection, PreviewControl, PreviewDoc, Previewer,
    RenderRequest, Transport,
};
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{
    Call, DOCUMENT_RENDER, DOCUMENT_SET_CONTROL, GRID_CELLS, PLAYBACK_SET, PLAYBACK_STATE,
    PLAYBACK_STEP, PREVIEWER_OPEN, PREVIEWER_SCORE,
};
use plugin_abi::link::{Object, Started};
use plugin_abi::provider::Proxy;

pub(crate) struct Preview(pub(crate) Arc<dyn Previewer>);

impl Object for Preview {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != PREVIEWER_SCORE.name {
            return Err(Fault::UnknownCall);
        }
        let score = self.0.score(&args.entry("entry")?, args.bytes("sniff"));
        answer.uint("score", score.into());
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != PREVIEWER_OPEN.name {
            return Err(Fault::UnknownCall);
        }
        let at = args.location("at")?.clone();
        let cancel = started.cancel().clone();
        let rick = args.object("provider")?;
        let provider = Arc::new(Proxy::until(at.provider, rick, cancel.clone()));
        let previewer = Arc::clone(&self.0);
        let open = async move { previewer.open(&at, provider, cancel).await };
        // A cancelled one is not dropped: what it still does on another
        // thread takes the memory Rick counts it for. Only what it waits
        // for from Rick, a file on a server that is gone, ends at once.
        started.answer_to_the_end(open, |end, doc| {
            let mut told = Told::default();
            end.record("facts", |facts| told.tell(&*doc, facts));
            end.object("document", Arc::new(Document(Mutex::new((doc, told)))));
        });
        Ok(())
    }
}

/// An open document. Rick draws one page at a time.
struct Document(Mutex<(Box<dyn PreviewDoc>, Told)>);

impl Object for Document {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == DOCUMENT_SET_CONTROL.name {
            return self.set_control(&args, answer);
        }
        if call.name != DOCUMENT_RENDER.name {
            return Err(Fault::UnknownCall);
        }
        let number = |name| args.uint(name).unwrap_or(0);
        let pixels = |name| u32::try_from(number(name)).map_err(|_| bad("too many pixels"));
        // Half of a double is what Rick had.
        #[allow(clippy::cast_possible_truncation)]
        let request = RenderRequest {
            width: pixels("width")?,
            height: pixels("height")?,
            scale: args.float("scale").unwrap_or(1.0) as f32,
            dark: args.bool("dark"),
        };
        let page = usize::try_from(number("page")).map_err(|_| bad("no such page"))?;
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (doc, told) = &mut *held;
        let frame = doc.render(page, request)?;
        answer.frame("frame", frame);
        answer.record("facts", |facts| told.tell(&**doc, facts));
        Ok(())
    }
}

impl Document {
    fn set_control(&self, args: &Args<'_>, answer: &mut Pack<'_>) -> Result<(), Fault> {
        let id = args.some_text("id")?;
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (doc, told) = &mut *held;
        // Also one the document no longer lists: it may have been clicked
        // while a frame was drawn. The document says whether it takes it.
        let control = told.controls.iter().find(|control| control.0 == id);
        let control = control.ok_or_else(|| bad("no such control"))?;
        // Half of a double is what Rick had.
        #[allow(clippy::cast_possible_truncation)]
        let points = |name| args.float(name).unwrap_or(0.0) as f32;
        let value = if args.given("on") {
            ControlValue::Bool(args.bool("on"))
        } else if args.given("x") || args.given("y") {
            ControlValue::Delta {
                x: points("x"),
                y: points("y"),
            }
        } else {
            ControlValue::Pressed
        };
        doc.set_control(*control, value)?;
        answer.record("facts", |facts| told.tell(&**doc, facts));
        Ok(())
    }
}

/// A table whose rows Rick asks for as they come into view.
struct Rows(Arc<dyn Grid>);

impl Object for Rows {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != GRID_CELLS.name {
            return Err(Fault::UnknownCall);
        }
        let rows = self.0.rows();
        let row = |name| {
            let row = args.uint(name).and_then(|n| usize::try_from(n).ok());
            row.map_or(rows, |row| row.min(rows))
        };
        let (start, end) = (row("start"), row("end"));
        answer.table_rows("rows", self.0.cells(start..end.max(start)));
        Ok(())
    }
}

/// The playback of a document, which Rick uses while a frame is drawn, too.
struct Playback(Arc<dyn Transport>);

impl Object for Playback {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        let playback = &*self.0;
        if call.name == PLAYBACK_STATE.name {
            let nanos = |time: Duration| u64::try_from(time.as_nanos()).unwrap_or(u64::MAX);
            answer.bool("playing", playback.playing());
            answer.uint("position", nanos(playback.position()));
            if let Some(duration) = playback.duration() {
                answer.uint("duration", nanos(duration));
            }
            answer.float("volume", playback.volume().into());
            answer.float("speed", playback.speed().into());
            answer.bool("looping", playback.looping());
        } else if call.name == PLAYBACK_SET.name {
            // Half of a double is what Rick had.
            #[allow(clippy::cast_possible_truncation)]
            let factor = |name| args.float(name).map(|number| number as f32);
            if let Some(volume) = factor("volume") {
                playback.set_volume(volume);
            }
            if let Some(speed) = factor("speed") {
                playback.set_speed(speed);
            }
            if args.given("looping") {
                playback.set_looping(args.bool("looping"));
            }
            if let Some(position) = args.uint("position") {
                playback.seek(Duration::from_nanos(position));
            }
            if args.given("playing") {
                if args.bool("playing") {
                    playback.play();
                } else {
                    playback.pause();
                }
            }
        } else if call.name == PLAYBACK_STEP.name {
            playback.step();
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}

/// What Rick knows of a document, so that only what changed is sent.
#[derive(Default)]
struct Told {
    facts: Option<Facts>,
    /// Every control it has been told of.
    controls: Vec<ControlId>,
}

struct Facts {
    pages: Option<usize>,
    /// How many pages of text, and bytes in them: what Rick, too, tells one
    /// text from another by.
    text: Option<(usize, usize)>,
    sections: Vec<InfoSection>,
    status: Vec<String>,
    controls: Vec<PreviewControl>,
    content: Option<Content>,
    playback: Option<Arc<dyn Transport>>,
}

impl Told {
    fn tell(&mut self, doc: &dyn PreviewDoc, facts: &mut Pack<'_>) {
        let layer = doc.text_layer();
        let now = Facts {
            pages: doc.pages(),
            text: layer.map(|l| (l.pages.len(), l.pages.iter().map(String::len).sum())),
            sections: doc.sections(),
            status: doc.status(),
            controls: doc.controls(),
            content: doc.content(),
            playback: doc.transport(),
        };
        let was = self.facts.as_ref();
        if was.is_none_or(|was| was.pages != now.pages) {
            match now.pages {
                Some(pages) => facts.uint("pages", pages as u64),
                None => facts.nothing("pages"),
            }
        }
        if was.is_none_or(|was| was.text != now.text) {
            match layer {
                Some(layer) => facts.texts("text", layer.pages.iter().cloned()),
                None => facts.nothing("text"),
            }
        }
        if was.is_none_or(|was| was.sections != now.sections) {
            facts.records("sections", &now.sections, |section, from| {
                section.text("id", from.id);
                section.text("title", from.title.0);
                section.named("icon", from.icon);
                section.records("rows", &from.rows, |row, (name, value)| {
                    row.text("name", name.clone());
                    row.text("value", value.clone());
                });
            });
        }
        if was.is_none_or(|was| was.status != now.status) {
            facts.texts("status", now.status.iter().cloned());
        }
        if was.is_none_or(|was| was.controls != now.controls) {
            let known = &mut self.controls;
            let carried = now.controls.iter().filter(|control| match control {
                PreviewControl::Toggle { id, .. } | PreviewControl::Pointer { id, .. } => {
                    if !known.contains(id) {
                        known.push(*id);
                    }
                    true
                }
                other => {
                    tracing::warn!(control = ?other, "not carried to Rick yet");
                    false
                }
            });
            facts.records("controls", carried, |record, control| match control {
                PreviewControl::Toggle {
                    id,
                    icon,
                    label,
                    on,
                } => {
                    record.text("id", id.0);
                    record.name("kind", "toggle");
                    record.text("label", *label);
                    record.named("icon", *icon);
                    record.bool("on", *on);
                }
                PreviewControl::Pointer { id, gesture, label } => {
                    record.text("id", id.0);
                    record.name("kind", "pointer");
                    record.text("label", *label);
                    record.named("gesture", *gesture);
                }
                _ => {}
            });
        }
        if was.is_none_or(|was| !same(was.content.as_ref(), now.content.as_ref())) {
            match now.content.clone() {
                Some(content) => facts.record("content", |record| describe(record, content)),
                None => facts.nothing("content"),
            }
        }
        let kept = |was: &Facts| match (&was.playback, &now.playback) {
            (None, None) => true,
            (Some(was), Some(now)) => Arc::ptr_eq(was, now),
            _ => false,
        };
        if was.is_none_or(|was| !kept(was)) {
            match &now.playback {
                Some(playback) => {
                    facts.object("playback", Arc::new(Playback(Arc::clone(playback))));
                }
                None => facts.nothing("playback"),
            }
        }
        self.facts = Some(now);
    }
}

/// Whether it is the very same content, which the document has not made
/// anew.
fn same(was: Option<&Content>, now: Option<&Content>) -> bool {
    match (was, now) {
        (None, None) => true,
        (Some(Content::Listing(was)), Some(Content::Listing(now))) => Arc::ptr_eq(was, now),
        (Some(Content::Grid(was)), Some(Content::Grid(now))) => Arc::ptr_eq(was, now),
        (Some(Content::Document(was)), Some(Content::Document(now))) => Arc::ptr_eq(was, now),
        (Some(Content::MissingLibrary(was)), Some(Content::MissingLibrary(now))) => was == now,
        _ => false,
    }
}

fn describe(record: &mut Pack<'_>, content: Content) {
    match content {
        Content::Listing(listing) => record.record("listing", |r| {
            r.text("stats", listing.stats.clone());
            r.bool("truncated", listing.truncated);
            r.listed_entries("entries", listing);
        }),
        Content::Grid(grid) => record.record("grid", |r| {
            r.texts("header", grid.header().iter().cloned());
            r.uint("rows", grid.rows() as u64);
            r.object("object", Arc::new(Rows(grid)));
        }),
        Content::Document(document) => record.record("document", |r| {
            r.document("blocks", "pictures", document);
        }),
        Content::MissingLibrary(missing) => record.record("missing_library", |r| {
            r.text("name", missing.name.clone());
            r.text("install", missing.install.clone());
            r.text("extension", missing.setting.0.0);
            r.text("setting", missing.setting.1);
            r.records("filters", &missing.filters, |filter, from| {
                filter.text("name", from.name);
                filter.texts("extensions", from.extensions.iter().copied());
            });
            r.text("detail", missing.detail.clone());
        }),
    }
}
