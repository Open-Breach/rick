//! Two sides in one process: the rules of `specs/plugin-boundary.md` §5 for
//! growth, memory, events and credit, each on its own.

#![allow(clippy::items_after_statements, clippy::unwrap_used)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use ext::view::{Cell, CellStyle, Screen, TermColor};
use ext::{
    ActionCtx, Availability, Badge, Buffer, Capabilities, CellValue, Color, ColumnId, Decoration,
    Filter, Frame, Invocation, ListOptions, PaneId, PanelSection, Provider, Query, QueryKind,
    SearchHit, TextBlock, TextSpan, TimePoint, Timeline,
};
use futures::StreamExt as _;
use tokio::io::AsyncReadExt as _;
use types::{
    Attrs, CancelToken, Entry, EntryId, EntryKind, Error, ExtId, Location, Mime, Progress,
    ProviderId, VPath,
};

use crate::args::{Args, Fault, Pack};
use crate::contract::{self, Call, Key, PROTOCOL, Type, arg, event, marks, pool};
use crate::convert::{ConsoleState, Named};
use crate::link::{Link, Object, Said, Side, Started, Task, noting, run_here};
use crate::provider::{Proxy, Served};
use crate::raw::{
    RickArg, RickArray, RickBuffer, RickBytes, RickFrame, RickPeer, RickValue, Structure as _,
    size_field,
};

mod batches;
mod changes;

const WAIT: Duration = Duration::from_secs(10);

/// A side that keeps what it was told and runs what it is asked to.
#[derive(Default)]
struct Told(Arc<Mutex<Vec<String>>>);

impl Side for Told {
    fn panicked(&self, name: &str, message: &str) {
        self.0.lock().unwrap().push(format!("{name}: {message}"));
    }
    fn run(&self, pool: u32, task: Task) -> Result<(), Task> {
        run_here(pool, task)
    }
}

type OnCall = dyn Fn(&'static Call, Args<'_>, &mut Pack<'_>) -> Result<(), Fault> + Send + Sync;
type OnStart = dyn Fn(Args<'_>, &mut Pack<'_>, Started) -> Result<(), Fault> + Send + Sync;

/// An object of two closures that counts how often it was dropped.
struct Made {
    call: Box<OnCall>,
    start: Box<OnStart>,
    drops: Arc<AtomicUsize>,
}

impl Drop for Made {
    fn drop(&mut self) {
        self.drops.fetch_add(1, SeqCst);
    }
}

impl Object for Made {
    fn call(&self, call: &'static Call, args: Args<'_>, pack: &mut Pack<'_>) -> Result<(), Fault> {
        (self.call)(call, args, pack)
    }
    fn start(
        &self,
        _: &'static Call,
        args: Args<'_>,
        pack: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        (self.start)(args, pack, started)
    }
}

fn nothing() -> Arc<dyn Object> {
    object(&Arc::default())
}

/// An object that answers nothing, counted by `drops`.
fn object(drops: &Arc<AtomicUsize>) -> Arc<dyn Object> {
    Arc::new(Made {
        call: Box::new(|_, _, _| Err(Fault::UnknownCall)),
        start: Box::new(|_, _, _| Err(Fault::UnknownCall)),
        drops: Arc::clone(drops),
    })
}

fn calls(
    call: impl Fn(&'static Call, Args<'_>, &mut Pack<'_>) -> Result<(), Fault> + Send + Sync + 'static,
) -> Arc<dyn Object> {
    Arc::new(Made {
        call: Box::new(call),
        start: Box::new(|_, _, _| Err(Fault::UnknownCall)),
        drops: Arc::default(),
    })
}

fn starts(
    start: impl Fn(Args<'_>, &mut Pack<'_>, Started) -> Result<(), Fault> + Send + Sync + 'static,
) -> Arc<dyn Object> {
    Arc::new(Made {
        call: Box::new(|_, _, _| Err(Fault::UnknownCall)),
        start: Box::new(start),
        drops: Arc::default(),
    })
}

/// Two sides that have met; the second answers with `root`. What the first
/// is told of panics comes third.
fn sides(root: Arc<dyn Object>) -> (Arc<Link>, Arc<Link>, Arc<Mutex<Vec<String>>>) {
    let told = Arc::default();
    let host = Link::new(Box::new(Told(Arc::clone(&told))), |_| nothing());
    let plugin = Link::new(Box::new(Told::default()), |_| root);
    // SAFETY: the tables of two links live for good.
    unsafe {
        plugin.meet(host.table()).unwrap();
        host.meet(plugin.table()).unwrap();
    }
    (host, plugin, told)
}

// Calls only the tests know.

static LATER: &Key = &Key {
    name: "later",
    ty: Type::Uint,
    needed: false,
    marks: 0,
    since: PROTOCOL + 1,
};

fn at(path: &str) -> Location {
    Location::new(ProviderId::LOCAL, path)
}

/// What a newer side might send: arguments put together by hand.
fn raw(key: &'static str, kind: u32, value: RickValue) -> RickArg {
    RickArg {
        key: RickBytes::of(key.as_bytes()),
        kind,
        marks: 0,
        value,
    }
}

fn number(number: u64) -> RickValue {
    let mut value = crate::args::zeroed();
    value.uint = number;
    value
}

/// A buffer that counts how often it is given back.
fn counted_buffer(count: &Arc<AtomicUsize>) -> Buffer {
    struct Bytes(Arc<AtomicUsize>);
    impl AsRef<[u8]> for Bytes {
        fn as_ref(&self) -> &[u8] {
            b"bytes"
        }
    }
    impl Drop for Bytes {
        fn drop(&mut self) {
            self.0.fetch_add(1, SeqCst);
        }
    }
    Buffer::new(Bytes(Arc::clone(count)))
}

/// The same as it crosses.
fn raw_buffer(link: &Arc<Link>, count: &Arc<AtomicUsize>) -> RickBuffer {
    let mut pack = Pack::new(link, contract::READER_READ.ends);
    pack.buffer("bytes", counted_buffer(count));
    let packed = pack.finish().unwrap();
    // SAFETY: read as what was just written, and taken once.
    packed.leave(|args| unsafe { args.element::<RickArg>(0).value.buffer })
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ---------------------------------------------------------------------------
// Growth

#[test]
fn an_argument_nobody_knows_is_passed_over() {
    let (host, plugin, _) = sides(nothing());
    let drops = Arc::new(AtomicUsize::new(0));
    let handle = plugin.enter(|_| object(&drops));
    let mut buffer = number(0);
    buffer.buffer = raw_buffer(&plugin, &drops);
    let mut inner = number(0);
    let list = [raw(
        "",
        arg::HANDLE,
        number(plugin.enter(|_| object(&drops))),
    )];
    inner.array = RickArray::of(&list);
    let args = [
        raw("yes", arg::BOOL, number(1)),
        raw("new_number", arg::UINT, number(7)),
        raw("new_object", arg::HANDLE, number(handle)),
        raw("new_buffer", arg::BUFFER, buffer),
        raw("new_list", arg::LIST, inner),
        raw("new_type", 4711, number(7)),
    ];
    let keys = contract::DECORATOR_APPLIES_TO.gives;
    // SAFETY: arguments that live to the end of this test.
    let read = unsafe { Args::take(&host, RickArray::of(&args), keys) }.unwrap();
    assert!(read.bool("yes"));
    // What it hands over is not lost: it goes back.
    assert_eq!(drops.load(SeqCst), 3);
}

#[test]
fn an_argument_that_must_be_understood_is_refused() {
    let (host, ..) = sides(nothing());
    let mut new = raw("only_new_files", arg::BOOL, number(1));
    new.marks = marks::MUST_BE_UNDERSTOOD;
    let args = [raw("yes", arg::BOOL, number(1)), new];
    let keys = contract::DECORATOR_APPLIES_TO.gives;
    // SAFETY: as above.
    let read = unsafe { Args::take(&host, RickArray::of(&args), keys) };
    assert!(matches!(
        read.err(),
        Some(Fault::Failed(Error::Unsupported(_)))
    ));
}

#[test]
fn what_does_not_fit_the_contract_is_refused_and_given_back() {
    let (host, plugin, _) = sides(nothing());
    let take = |args: &[RickArg], call: &'static Call| {
        // SAFETY: the arguments live as long as this.
        let read = unsafe { Args::take(&host, RickArray::of(args), call.ends) };
        match read.err() {
            Some(Fault::Bad(what)) => what,
            other => panic!("{other:?}"),
        }
    };
    let drops = Arc::new(AtomicUsize::new(0));
    let handle = || number(plugin.enter(|_| object(&drops)));
    // The other needed one is missing.
    let missing = take(
        &[raw("document", arg::HANDLE, handle())],
        &contract::PREVIEWER_OPEN,
    );
    assert_eq!(missing, "`facts` is missing");
    // A handle where a buffer belongs, and none at all.
    let other = take(
        &[raw("bytes", arg::HANDLE, handle())],
        &contract::READER_READ,
    );
    assert_eq!(other, "`bytes`: a handle where another type belongs");
    let zero = take(
        &[raw("reader", arg::HANDLE, number(0))],
        &contract::PROVIDER_OPEN_READ,
    );
    assert_eq!(zero, "`reader`: no handle");
    let nothing = take(
        &[raw("reader", arg::NOTHING, number(0))],
        &contract::PROVIDER_OPEN_READ,
    );
    assert_eq!(nothing, "nothing in `reader`");
    assert_eq!(drops.load(SeqCst), 2);
}

#[test]
fn an_older_side_is_not_sent_what_it_does_not_know() {
    static LATE: Call = Call {
        name: "test.late",
        since: PROTOCOL + 1,
        ..contract::DECORATOR_INVALIDATE
    };
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let (host, ..) = sides(calls(move |_, _, _| {
        count.fetch_add(1, SeqCst);
        Ok(())
    }));
    // A call: refused here, without asking.
    let answer = host.other_side().call(&LATE, |_| {}, |_| Ok(()));
    assert!(matches!(answer, Err(Fault::UnknownCall)));
    assert_eq!(asked.load(SeqCst), 0);

    // An argument: left out, or the call refused when it would matter.
    static KEYS: [Key; 1] = [*LATER];
    static MUST: [Key; 1] = [LATER.must()];
    let mut pack = Pack::new(&host, &KEYS);
    pack.uint("later", 1);
    pack.finish().unwrap().leave(|args| assert_eq!(args.len, 0));
    let mut pack = Pack::new(&host, &MUST);
    pack.uint("later", 1);
    assert!(matches!(pack.finish().err(), Some(Fault::UnknownCall)));
}

#[test]
fn a_variant_of_a_newer_side_reads_as_the_contract_says() {
    use contract::{Enumeration, Unknown, Variant};
    const fn variant(name: &'static str, number: u32, since: u32) -> Variant {
        Variant {
            name,
            number,
            since,
        }
    }
    static READS: Enumeration = Enumeration {
        name: "test",
        variants: &[variant("info", 1, 1), variant("hint", 2, PROTOCOL + 1)],
        unknown: Unknown::Reads("info"),
    };
    // What is newer than the other side is said the way it would read it.
    assert_eq!(READS.for_protocol("hint", PROTOCOL).unwrap().name, "info");
    assert_eq!(
        READS.for_protocol("hint", PROTOCOL + 1).unwrap().name,
        "hint"
    );
    static REFUSES: Enumeration = Enumeration {
        unknown: Unknown::Refused,
        ..READS
    };
    assert!(REFUSES.for_protocol("hint", PROTOCOL).is_none());
    // One that is passed over is left out, and what goes with it goes on.
    static PASSES: Enumeration = Enumeration {
        unknown: Unknown::PassedOver,
        ..READS
    };
    static KEYS: [Key; 2] = [
        Key {
            name: "one",
            ty: Type::Name(&PASSES),
            needed: false,
            marks: 0,
            since: 1,
        },
        Key {
            name: "some",
            ty: Type::List(&Type::Name(&PASSES)),
            needed: true,
            marks: 0,
            since: 1,
        },
    ];
    let (host, ..) = sides(nothing());
    let mut pack = Pack::new(&host, &KEYS);
    pack.name("one", "hint");
    pack.names("some", ["info", "hint"]);
    pack.finish().unwrap().leave(|args| {
        // SAFETY: lent by the pack that was just made.
        let args = unsafe { Args::take(&host, args, &KEYS) }.unwrap();
        assert!(!args.mentions("one"));
        assert_eq!(args.texts("some"), ["info"]);
    });

    // And what is newer than this side is read so.
    assert_eq!(ext::Level::named("catastrophe"), Some(ext::Level::Info));
    assert_eq!(ext::Depth::named("three"), None);
    assert_eq!(contract::ERROR.numbered(99), Some(contract::error::IO));
    assert_eq!(contract::FRAME.numbered(99), None);
    assert_eq!(contract::LEVEL.numbered(0), None, "0 is never one");
}

#[test]
fn a_table_that_cannot_be_right_is_refused() {
    let link = || Link::new(Box::new(Told::default()), |_| nothing());
    let host = link();
    let answer = host
        .other_side()
        .call(&contract::HOST_LOG, |_| {}, |_| Ok(()));
    assert!(matches!(answer, Err(Fault::Bad(_))), "before they have met");
    // SAFETY: null, and copies of a table that live long enough.
    unsafe {
        assert!(host.meet(std::ptr::null()).is_err());
        let good = *link().table();
        let mut short = good;
        short.size = 40;
        assert!(host.meet(&raw const short).is_err());
        let mut gap = good;
        gap.event = None;
        assert!(host.meet(&raw const gap).is_err());
        // One from a newer side is longer, and fine.
        let long: &'static mut (RickPeer, [u64; 8]) = Box::leak(Box::new((good, [7; 8])));
        long.0.size += 64;
        long.0.protocol = PROTOCOL + 3;
        assert!(host.meet((&raw const *long).cast()).is_ok());
        assert_eq!(host.protocol(), PROTOCOL);
        assert!(host.meet(&raw const good).is_err(), "only once");
    }
}

// ---------------------------------------------------------------------------
// Calls and memory

#[test]
fn arguments_arrive_as_they_were_sent() {
    let (host, ..) = sides(calls(|call, mut args, answer| {
        assert_eq!(call.name, "document.render");
        assert_eq!(args.uint("width"), Some(u64::MAX));
        assert_eq!(args.float("scale"), Some(1.5));
        assert!(args.bool("dark"));
        assert_eq!(args.texts("nowhere"), Vec::<&str>::new());
        assert!(args.object("nowhere").is_err());
        answer.frame(
            "frame",
            Frame::Rgba {
                width: 1,
                height: 2,
                data: vec![7; 8].into(),
            },
        );
        answer.record("facts", |facts| {
            facts.nothing("pages");
            facts.texts("text", ["one", "two"]);
            facts.records(
                "sections",
                [("exif", 2), ("file", 0)],
                |section, (id, rows)| {
                    section.text("id", id);
                    section.text("title", format!("title-{id}"));
                    section.named("icon", ext::Icon::Camera);
                    section.records("rows", 0..rows, |row, at| {
                        row.text("name", format!("{at}"));
                        row.text("value", "v");
                    });
                },
            );
        });
        Ok(())
    }));
    let answer = host.other_side().call(
        &contract::DOCUMENT_RENDER,
        |args| {
            args.uint("page", 0);
            args.uint("width", u64::MAX);
            args.uint("height", 1);
            args.float("scale", 1.5);
            args.bool("dark", true);
        },
        |mut answer| {
            let mut facts = answer.record("facts")?;
            assert!(facts.mentions("pages") && facts.uint("pages").is_none());
            assert!(!facts.mentions("status"), "not mentioned is not none");
            assert_eq!(facts.texts("text"), ["one", "two"]);
            let mut sections = facts.records("sections");
            assert_eq!(sections.len(), 2);
            assert_eq!(sections[0].some_text("title")?, "title-exif");
            assert_eq!(sections[0].named::<ext::Icon>("icon")?, ext::Icon::Camera);
            let rows = sections[0].records("rows");
            assert_eq!(rows[1].text("name"), Some("1"));
            assert!(sections[1].records("rows").is_empty());
            answer.frame("frame")
        },
    );
    // The pixels outlive the answer.
    let Frame::Rgba { data, .. } = answer.unwrap() else {
        panic!("pixels")
    };
    assert_eq!(&*data, [7; 8]);
}

#[test]
fn an_error_in_a_call_and_a_panic_in_it_come_back() {
    let (host, _, told) = sides(calls(|_, args, _| match args.uint("back") {
        Some(1) => Err(Error::NotFound.into()),
        Some(2) => std::panic::panic_any(PanicsAgain),
        Some(3) => panic!("deliberate"),
        _ => Err(Fault::UnknownCall),
    }));
    let ask = |back| {
        let fill = |args: &mut Pack<'_>| args.uint("back", back);
        host.other_side()
            .call(&contract::CONSOLE_SCREEN, fill, |_| Ok(()))
    };
    assert!(matches!(ask(1), Err(Fault::Failed(Error::NotFound))));
    assert!(matches!(ask(2), Err(Fault::Panicked(m)) if m == "no message"));
    assert!(matches!(ask(3), Err(Fault::Panicked(m)) if m == "deliberate"));
    assert!(matches!(ask(4), Err(Fault::UnknownCall)));
    let told = told.lock().unwrap();
    assert_eq!(
        *told,
        ["console.screen: no message", "console.screen: deliberate"]
    );
}

/// What a panic may be made of: something that panics when it is dropped.
struct PanicsAgain;
impl Drop for PanicsAgain {
    fn drop(&mut self) {
        panic!("again");
    }
}

#[test]
fn an_object_is_dropped_once_with_its_last_handle() {
    let kept: Arc<Mutex<Vec<crate::link::Remote>>> = Arc::default();
    let keeps = Arc::clone(&kept);
    let (host, ..) = sides(calls(move |_, mut args, answer| {
        let ui = args.object("ui")?;
        let jobs = args.object("jobs")?;
        // It says what it is told, and this side keeps a clone.
        ui.call(
            &contract::UI_NOTIFY,
            |a| a.named("level", ext::Level::Info),
            |_| Ok(()),
        )
        .unwrap_err();
        keeps.lock().unwrap().push(jobs.clone());
        answer.name("outcome", "done");
        Ok(())
    }));
    let drops = Arc::new(AtomicUsize::new(0));
    let ctx = ctx();
    let answer = host.other_side().call(
        &contract::ACTIONS_RUN,
        |args| {
            args.action_ctx("context", &ctx);
            args.text("action", "a");
            args.object("jobs", object(&drops));
            args.object("ui", object(&drops));
        },
        |_| Ok(()),
    );
    answer.unwrap();
    assert_eq!(drops.load(SeqCst), 1, "the one that was not kept");
    let clone = kept.lock().unwrap()[0].clone();
    kept.lock().unwrap().clear();
    assert_eq!(drops.load(SeqCst), 1);
    drop(clone);
    assert_eq!(drops.load(SeqCst), 2);
}

#[test]
fn what_never_left_is_given_back() {
    let (host, ..) = sides(nothing());
    let drops = Arc::new(AtomicUsize::new(0));
    let mut pack = Pack::new(&host, contract::PREVIEWER_OPEN.ends);
    pack.object("document", object(&drops));
    pack.buffer("not there", counted_buffer(&drops));
    assert!(pack.finish().is_err());
    assert_eq!(drops.load(SeqCst), 2);

    // A frame nobody asked for hands its pixels back too.
    let mut frame = RickFrame::zero();
    frame.size = size_field::<RickFrame>();
    frame.pixels = raw_buffer(&host, &drops);
    let mut value = number(0);
    value.structure = (&raw const frame).cast();
    let args = [raw("frame", arg::STRUCTURE, value)];
    // SAFETY: arguments that live to the end of this test.
    let read = unsafe { Args::take(&host, RickArray::of(&args), contract::DOCUMENT_RENDER.gives) };
    assert!(read.is_err(), "no facts");
    assert_eq!(drops.load(SeqCst), 3);
}

#[test]
fn a_lent_object_answers_on_its_thread_and_in_its_time() {
    struct Yes;
    impl Object for Yes {
        fn call(&self, _: &'static Call, _: Args<'_>, a: &mut Pack<'_>) -> Result<(), Fault> {
            a.bool("yes", true);
            Ok(())
        }
    }
    fn ask(ui: &crate::link::Remote) -> Result<bool, Fault> {
        let fill = |args: &mut Pack<'_>| {
            args.text("title", "t");
            args.text("text", "t");
        };
        ui.call(&contract::UI_CONFIRM, fill, |a| Ok(a.bool("yes")))
    }
    let kept = Arc::new(Mutex::new(None));
    let keeps = Arc::clone(&kept);
    let (host, ..) = sides(calls(move |_, mut args, answer| {
        let ui = args.object("ui")?;
        assert!(ask(&ui)?);
        let elsewhere = ui.clone();
        let there = std::thread::spawn(move || ask(&elsewhere).is_err());
        assert!(there.join().unwrap(), "another thread");
        *keeps.lock().unwrap() = Some(ui);
        answer.name("outcome", "done");
        Ok(())
    }));
    let ctx = ctx();
    let answer = host.lend(&Yes, |ui| {
        host.other_side().call(
            &contract::ACTIONS_RUN,
            |args| {
                args.action_ctx("context", &ctx);
                args.text("action", "a");
                args.object("jobs", nothing());
                args.lent("ui", ui);
            },
            |_| Ok(()),
        )
    });
    answer.unwrap();
    let ui = kept.lock().unwrap().take().unwrap();
    assert!(matches!(ask(&ui), Err(Fault::Bad(_))), "afterwards");
}

#[test]
fn a_side_makes_this_one_remember_only_so_much() {
    let (host, ..) = sides(nothing());
    let long = "x".repeat(300);
    assert!(host.name(&long).is_none());
    let name = host.name("git.status").unwrap();
    assert!(std::ptr::eq(name, host.name("git.status").unwrap()));
    let taken = (0..6000).filter(|n| host.name(&format!("cap {n}")).is_some());
    assert!(taken.count() < 4096);
    assert_eq!(host.name("git.status"), Some("git.status"));
    let (other, ..) = sides(nothing());
    assert!(other.name("another side has its own share").is_some());
}

#[test]
fn work_runs_on_the_other_sides_pools() {
    let (host, plugin, _) = sides(nothing());
    let (tell, told) = mpsc::channel();
    for on in [pool::BLOCKING, pool::COMPUTE] {
        let tell = tell.clone();
        let taken = plugin.run(on, Box::new(move || tell.send(on).unwrap()));
        assert!(taken.is_ok());
        assert_eq!(told.recv_timeout(WAIT), Ok(on));
    }
    // Refused: the task comes back, and still runs.
    let task = plugin.run(99, Box::new(move || tell.send(1).unwrap()));
    task.err().unwrap()();
    assert_eq!(told.recv_timeout(WAIT), Ok(1));
    // A panic in it stays where it is.
    let _ = plugin.run(pool::BLOCKING, Box::new(|| panic!("deliberate")));
    drop(host);
}

#[test]
fn a_pool_that_panics_with_the_task_in_its_queue_does_not_run_it_twice() {
    #[derive(Default)]
    struct Full(Arc<Mutex<Option<Task>>>);
    impl Side for Full {
        fn run(&self, _: u32, task: Task) -> Result<(), Task> {
            *self.0.lock().unwrap() = Some(task);
            panic!("no more threads");
        }
    }
    let queue = Arc::default();
    let host = Link::new(Box::new(Full(Arc::clone(&queue))), |_| nothing());
    let plugin = Link::new(Box::new(Told::default()), |_| nothing());
    // SAFETY: the tables of two links live for good.
    unsafe { plugin.meet(host.table()).unwrap() };

    let ran = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&ran);
    let task = Box::new(move || {
        count.fetch_add(1, SeqCst);
    });
    let back = plugin.run(pool::BLOCKING, task).err().unwrap();
    let queued = queue.lock().unwrap().take().unwrap();
    queued();
    assert_eq!(ran.load(SeqCst), 0, "it was given back");
    back();
    assert_eq!(ran.load(SeqCst), 1);
}

#[test]
fn a_buffer_is_asked_for_its_bytes_once() {
    /// One byte more each time.
    struct Restless(AtomicUsize);
    impl AsRef<[u8]> for Restless {
        fn as_ref(&self) -> &[u8] {
            &[7; 8][..=self.0.fetch_add(1, SeqCst)]
        }
    }
    let (host, ..) = sides(nothing());
    let mut pack = Pack::new(&host, contract::READER_READ.ends);
    pack.buffer("bytes", Buffer::new(Restless(AtomicUsize::new(0))));
    let packed = pack.finish().unwrap();
    // SAFETY: read as what was just written.
    let len = packed.leave(|args| unsafe { args.element::<RickArg>(0).value.buffer.len });
    assert_eq!(len, 1, "a pointer and a length of the same answer");
}

// ---------------------------------------------------------------------------
// Started calls

/// What a started call said, in words.
fn heard(said: Said<'_>) -> String {
    match said {
        Said::Item(_) => "item".into(),
        Said::Progress(p) => format!("{p:?}"),
        Said::Done(_) => "done".into(),
        Said::Failed(fault) => fault.to_string(),
    }
}

/// Starts `job.run` on `root` and gives what it says until it has ended and
/// a while on.
fn said_by(root: Arc<dyn Object>) -> (Result<(), Fault>, Vec<String>) {
    let (host, ..) = sides(root);
    let said = Arc::new(Mutex::new(Vec::new()));
    let hears = Arc::clone(&said);
    let started = host.other_side().start(
        &contract::JOB_RUN,
        |_| {},
        |_| Ok(()),
        move |s| hears.lock().unwrap().push(heard(s)),
    );
    let result = match started {
        Ok(((), asking)) => {
            eventually("the call ends", || !asking.runs());
            Ok(())
        }
        Err(fault) => Err(fault),
    };
    std::thread::sleep(Duration::from_millis(20));
    let said = said.lock().unwrap().clone();
    (result, said)
}

#[test]
fn a_started_call_ends_once() {
    // Here and now, before `start` has answered.
    let (result, said) = said_by(starts(|_, _, started| {
        started.progress(&Progress::Message("half".into()));
        started.done(|_| {});
        Ok(())
    }));
    assert!(result.is_ok());
    assert_eq!(said, ["Message(\"half\")", "done"]);

    // Ended, and then an error: the end was told, so the error is not.
    let (result, said) = said_by(starts(|_, _, started| {
        started.failed(Error::NotFound);
        Err(Error::PermissionDenied.into())
    }));
    assert!(result.is_ok());
    assert_eq!(said, ["not found"]);

    // Not started: nothing follows, whatever happens to the rest.
    let (result, said) = said_by(starts(|_, _, started| {
        started.answer_with(async { Ok(()) }, |_, ()| {});
        Err(Error::PermissionDenied.into())
    }));
    assert!(said.len() + usize::from(result.is_err()) == 1, "{said:?}");
    let (result, said) = said_by(starts(|_, _, started| {
        drop(started);
        Err(Error::PermissionDenied.into())
    }));
    assert!(matches!(
        result,
        Err(Fault::Failed(Error::PermissionDenied))
    ));
    assert_eq!(said, Vec::<String>::new());
    let (result, said) = said_by(starts(|_, _, _| panic!("deliberate")));
    assert!(matches!(result, Err(Fault::Panicked(m)) if m == "deliberate"));
    assert_eq!(said, Vec::<String>::new());

    // Dropped: that is an end too.
    let (result, said) = said_by(starts(|_, _, started| {
        drop(started);
        Ok(())
    }));
    assert!(result.is_ok());
    assert_eq!(said, ["broken contract: `job.run` was dropped unanswered"]);
    let (_, said) = said_by(starts(|_, _, started| {
        std::thread::spawn(move || {
            let _started = started;
            std::thread::sleep(Duration::from_millis(20));
        });
        Ok(())
    }));
    assert_eq!(said, ["broken contract: `job.run` was dropped unanswered"]);

    // A panic later on.
    let (_, said) = said_by(starts(|_, _, started| {
        started.answer_with(async { panic!("deliberate") }, |_, ()| {});
        Ok(())
    }));
    assert_eq!(said, ["panicked: deliberate"]);
}

#[test]
fn a_dropped_call_is_cancelled_and_its_work_is_gone() {
    struct Work(Arc<AtomicUsize>);
    impl Drop for Work {
        fn drop(&mut self) {
            self.0.fetch_add(1, SeqCst);
        }
    }
    let gone = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&gone);
    let (host, ..) = sides(starts(move |_, _, started| {
        let work = Work(Arc::clone(&count));
        let forever = async move {
            let _work = work;
            std::future::pending::<Result<(), Error>>().await
        };
        started.answer_with(forever, |_, ()| {});
        Ok(())
    }));
    let start = || {
        let (tell, told) = mpsc::channel();
        let hear = move |s: Said<'_>| tell.send(heard(s)).unwrap();
        let root = host.other_side();
        let started = root.start(&contract::JOB_RUN, |_| {}, |_| Ok(()), hear);
        (started.unwrap().1, told)
    };
    let (asking, told) = start();
    drop(asking);
    eventually("the work is dropped", || gone.load(SeqCst) == 1);
    assert!(told.recv_timeout(WAIT).is_err(), "nobody listens any more");
    // Cancelled without dropping: the end is heard.
    let (asking, told) = start();
    asking.cancel();
    assert_eq!(told.recv_timeout(WAIT).unwrap(), "cancelled");
    assert_eq!(gone.load(SeqCst), 2);
    assert!(!asking.runs());
}

#[test]
fn what_comes_after_nobody_listens_is_given_back() {
    let drops = Arc::new(AtomicUsize::new(0));
    let go = Arc::new(AtomicBool::new(false));
    let (count, wait) = (Arc::clone(&drops), Arc::clone(&go));
    let (host, ..) = sides(starts(move |_, _, started| {
        let (count, wait) = (Arc::clone(&count), Arc::clone(&wait));
        std::thread::spawn(move || {
            eventually("go", || wait.load(SeqCst));
            started.done(|end| end.object("reader", object(&count)));
        });
        Ok(())
    }));
    let here = at("/");
    let started = host.other_side().start(
        &contract::PROVIDER_OPEN_READ,
        |args| {
            args.location("at", &here);
            args.uint("offset", 0);
        },
        |_| Ok(()),
        |_| panic!("nobody listens"),
    );
    drop(started.unwrap());
    go.store(true, SeqCst);
    eventually("the reader goes back", || drops.load(SeqCst) == 1);
}

#[test]
fn an_event_only_notes() {
    // The object the event hands over is dropped right in it. Giving it back
    // is a call, so it happens later and elsewhere.
    let dropped: Arc<Mutex<Option<(bool, std::thread::ThreadId)>>> = Arc::default();
    struct Notes(Arc<Mutex<Option<(bool, std::thread::ThreadId)>>>);
    impl Object for Notes {
        fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
            Ok(())
        }
    }
    impl Drop for Notes {
        fn drop(&mut self) {
            *self.0.lock().unwrap() = Some((noting(), std::thread::current().id()));
        }
    }
    let notes = Arc::clone(&dropped);
    let (host, ..) = sides(starts(move |_, _, started| {
        started.done(|end| end.object("reader", Arc::new(Notes(Arc::clone(&notes)))));
        Ok(())
    }));
    let here = at("/");
    let inside = Arc::new(AtomicBool::new(false));
    let saw = Arc::clone(&inside);
    let started = host.other_side().start(
        &contract::PROVIDER_OPEN_READ,
        |args| {
            args.location("at", &here);
            args.uint("offset", 0);
        },
        |_| Ok(()),
        move |_| saw.store(noting(), SeqCst),
    );
    drop(started.unwrap());
    assert!(inside.load(SeqCst));
    assert!(!noting());
    eventually("it is dropped", || dropped.lock().unwrap().is_some());
    let (noting, thread) = dropped.lock().unwrap().unwrap();
    assert!(!noting && thread != std::thread::current().id());
}

#[test]
fn a_listing_with_an_item_that_cannot_be_read_ends() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let saw = Arc::clone(&cancelled);
    let more = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&more);
    let (host, ..) = sides(starts(move |_, _, started| {
        let (saw, asked) = (Arc::clone(&saw), Arc::clone(&asked));
        started.on_cancel(move || saw.store(true, SeqCst));
        // One without its entries, and then it waits to be asked for more.
        started.item(|_| {}).unwrap();
        ext::runtime::handle().spawn(async move {
            started.credit().await;
            started.credit().await;
            asked.store(!started.cancel().is_cancelled(), SeqCst);
            started.done(|_| {});
        });
        Ok(())
    }));
    let here = at("/");
    let list = host.other_side().stream(
        &contract::PROVIDER_LIST,
        |args| {
            args.location("at", &here);
            args.bool("hidden", true);
            args.bool("system", true);
            args.named("depth", ext::Depth::One);
        },
        |item| item.entries("entries"),
    );
    let all = ext::runtime::block_on(async {
        tokio::time::timeout(WAIT, list.unwrap().collect::<Vec<_>>()).await
    });
    let all = all.unwrap();
    assert!(matches!(&all[..], [Err(Fault::Bad(_))]), "{}", all.len());
    eventually("the other side hears of it", || cancelled.load(SeqCst));
    assert!(!more.load(SeqCst), "nothing is asked for after an error");
}

#[test]
fn a_provider_that_says_nothing_is_not_waited_for_after_a_cancel() {
    // It gives a reader and then says no more, or says nothing at all.
    let kept: Arc<Mutex<Vec<Started>>> = Arc::default();
    fn silent(kept: Arc<Mutex<Vec<Started>>>) -> Arc<dyn Object> {
        starts(move |args, _, started| {
            let gives = args
                .location("at")
                .is_ok_and(|at| at.path.to_string() == "/file");
            if gives {
                let reader = silent(Arc::clone(&kept));
                started.done(|end| end.object("reader", reader));
            } else {
                kept.lock().unwrap().push(started);
            }
            Ok(())
        })
    }
    let (host, ..) = sides(silent(kept));
    let cancel = CancelToken::new();
    let id = ProviderId("shelf");
    let proxy = Proxy::until(id, host.other_side(), cancel.clone());
    let (file, gone) = (at("/file"), at("/gone"));
    ext::runtime::block_on(async {
        let all = async {
            let mut reader = proxy.open_read(&file).await.unwrap();
            let mut bytes = Vec::new();
            let read = reader.read_to_end(&mut bytes);
            let list = proxy.list(&gone, ListOptions::default(), CancelToken::new());
            let stop = async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                cancel.cancel();
            };
            futures::join!(read, proxy.stat(&gone), list.collect::<Vec<_>>(), stop)
        };
        let (read, stat, list, ()) = tokio::time::timeout(WAIT, all).await.unwrap();
        assert!(read.is_err());
        assert!(matches!(stat, Err(Error::Cancelled)));
        assert!(list.is_empty());
    });
}

/// The numbers other libraries were built with. Both sides of every other
/// test here come from the same code, and would change together.
#[test]
fn values_are_written_as_they_always_were() {
    use crate::convert::{color_number, raw_color};

    let words = |fill: &dyn Fn(&mut RickValue)| {
        let mut value: RickValue = crate::args::zeroed();
        fill(&mut value);
        // SAFETY: 32 bytes of plain data, zero where nothing was written.
        unsafe { std::mem::transmute::<RickValue, [u64; 4]>(value) }
    };
    assert_eq!(words(&|v| v.uint = 7), [7, 0, 0, 0]);
    assert_eq!(words(&|v| v.int = -1), [u64::MAX, 0, 0, 0]);
    let one_and_a_half = 0x3FF8_0000_0000_0000;
    assert_eq!(words(&|v| v.float = 1.5), [one_and_a_half, 0, 0, 0]);
    let bytes = b"bytes";
    let at = bytes.as_ptr() as u64;
    assert_eq!(words(&|v| v.bytes = RickBytes::of(bytes)), [at, 5, 0, 0]);

    assert_eq!(raw_color(TermColor::Default), 0x0100_0000);
    assert_eq!(raw_color(TermColor::Indexed(255)), 0x0200_00FF);
    assert_eq!(raw_color(TermColor::Rgb(1, 2, 3)), 0x0303_0201);
    let color = Color {
        r: 1,
        g: 2,
        b: 3,
        a: 4,
    };
    assert_eq!(color_number(color), 0x0403_0201);
}

#[test]
fn an_unknown_event_and_one_for_nobody_change_nothing() {
    let (host, plugin, _) = sides(starts(|_, _, started| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            started.done(|_| {});
        });
        Ok(())
    }));
    let (tell, told) = mpsc::channel();
    let hear = move |s: Said<'_>| tell.send(heard(s)).unwrap();
    let root = host.other_side();
    let ((), asking) = root
        .start(&contract::JOB_RUN, |_| {}, |_| Ok(()), hear)
        .unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    // SAFETY: the host's own table, called as the plugin would.
    unsafe {
        let table = host.table();
        let event = (*table).event.unwrap();
        for (kind, call) in [(99, 1), (event::ITEM, 77_777), (event::CHANGED, 77_777)] {
            let handle = plugin.enter(|_| object(&drops));
            let args = [raw("x", arg::HANDLE, number(handle))];
            let args = if kind == event::CHANGED {
                plugin.forget(handle);
                RickArray::zero()
            } else {
                RickArray::of(&args)
            };
            event(table, kind, call, args, std::ptr::null());
        }
    }
    assert!(asking.runs());
    assert_eq!(told.recv_timeout(WAIT).unwrap(), "done");
    eventually("they go back", || drops.load(SeqCst) == 3);
}

#[test]
fn a_change_is_told_until_the_handle_is_given_back() {
    let numbers = Arc::new(Mutex::new(VecDeque::new()));
    let noted = Arc::clone(&numbers);
    let (host, plugin, _) = sides(calls(move |_, _, answer| {
        answer.name("outcome", "console");
        answer.object_with("console", |number| {
            noted.lock().unwrap().push_back(number);
            nothing()
        });
        Ok(())
    }));
    let ctx = ctx();
    let console = host.other_side().call(
        &contract::ACTIONS_RUN,
        |args| {
            args.action_ctx("context", &ctx);
            args.text("action", "a");
            args.object("jobs", nothing());
            args.object("ui", nothing());
        },
        |mut answer| answer.object("console"),
    );
    let console = console.unwrap();
    let number = numbers.lock().unwrap().pop_front().unwrap();
    let rings = Arc::new(AtomicUsize::new(0));
    let ring = Arc::clone(&rings);
    console.on_change(Arc::new(move || {
        assert!(noting());
        ring.fetch_add(1, SeqCst);
    }));
    plugin.changed(number);
    plugin.changed(number);
    assert_eq!(rings.load(SeqCst), 2);
    drop(console);
    plugin.changed(number);
    assert_eq!(rings.load(SeqCst), 2);
}

// ---------------------------------------------------------------------------
// A provider, and credit

struct Shelf {
    entries: Vec<Entry>,
    batch: usize,
    made: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
}

struct Ends(Arc<AtomicBool>);
impl Drop for Ends {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

#[ext::async_trait]
impl Provider for Shelf {
    fn id(&self) -> ProviderId {
        ProviderId("shelf")
    }
    fn capabilities(&self, _: &Location) -> Capabilities {
        Capabilities::SEEK | Capabilities::WRITE | Capabilities::REMOTE
    }
    fn unavailable_reason(&self, _: &Location, what: Capabilities) -> Option<String> {
        (what == Capabilities::WRITE).then(|| "it is a shelf".to_owned())
    }
    fn local_path(&self, at: &Location) -> Option<std::path::PathBuf> {
        (at.path.as_bytes() == b"/a").then(|| "/real/a".into())
    }
    fn source_properties(&self, _: &Location) -> ext::SourceProperties {
        ext::SourceProperties {
            preview_cap: Some(0),
            preview_always: true,
        }
    }
    fn list(&self, at: &Location, opts: ListOptions, _: types::CancelToken) -> ext::EntryStream {
        if at.path.as_bytes() == b"/nowhere" {
            return futures::stream::iter([Err(Error::NotFound)]).boxed();
        }
        assert!(opts.hidden && !opts.system);
        let batches: Vec<Vec<Entry>> = self
            .entries
            .chunks(self.batch)
            .map(<[Entry]>::to_vec)
            .collect();
        let (made, ends) = (Arc::clone(&self.made), Ends(Arc::clone(&self.dropped)));
        futures::stream::iter(batches)
            .map(move |batch| {
                let _ends = &ends;
                made.fetch_add(1, SeqCst);
                Ok(batch)
            })
            .boxed()
    }
    async fn stat(&self, at: &Location) -> Result<Entry, Error> {
        let found = self.entries.iter().find(|e| e.path == at.path);
        found.cloned().ok_or(Error::NotFound)
    }
    async fn open_read(&self, at: &Location) -> Result<ext::ReadHandle, Error> {
        match at.path.as_bytes() {
            b"/big" => {
                let bytes: Vec<u8> = (0..3_000_000u32).map(|n| n.to_le_bytes()[0]).collect();
                Ok(Box::new(std::io::Cursor::new(bytes)))
            }
            b"/broken" => Ok(Box::new(Broken)),
            _ => Err(Error::PermissionDenied),
        }
    }
    async fn open_write(
        &self,
        _: &Location,
        _: ext::WriteOptions,
    ) -> Result<ext::WriteHandle, Error> {
        unreachable!("this shelf is only read")
    }
    async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
        unreachable!()
    }
    async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
        unreachable!()
    }
    async fn remove(&self, _: &Location, _: ext::RemoveMode) -> Result<(), Error> {
        unreachable!()
    }
    async fn link(&self, _: &Location, _: &Location, _: ext::LinkKind) -> Result<Entry, Error> {
        unreachable!()
    }
    async fn copy(
        &self,
        _: &Location,
        _: &Location,
        _: ext::CopyOptions,
        _: ext::ProgressSink,
        _: types::CancelToken,
    ) -> Result<(), Error> {
        unreachable!()
    }
    fn watch(&self, _: &Location) -> Result<ext::ChangeStream, Error> {
        unreachable!()
    }
}

struct Broken;
impl tokio::io::AsyncRead for Broken {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Err(std::io::ErrorKind::TimedOut.into()))
    }
}

fn entry(name: &str) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("shelf"), 7),
        name: name.to_owned(),
        path: VPath::from(format!("/{name}").as_str()),
        kind: EntryKind::File,
        size: None,
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

/// Entries with everything there is to an entry.
fn entries() -> Vec<Entry> {
    let before = SystemTime::UNIX_EPOCH - Duration::new(3, 250_000_000);
    let after = SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_700);
    let link = |target: &str, broken| EntryKind::Symlink {
        target: target.into(),
        broken,
    };
    vec![
        // An empty file has size 0, and one nobody measured has none.
        Entry {
            size: Some(0),
            ..entry("empty")
        },
        entry("unknown"),
        Entry {
            id: EntryId::new(ProviderId("shelf"), u128::MAX - 1),
            path: VPath::from_bytes(b"/\xff\xfe not text".as_slice()),
            size: Some(u64::MAX),
            created: Some(before),
            modified: Some(SystemTime::UNIX_EPOCH),
            accessed: Some(after),
            attrs: Attrs::HIDDEN | Attrs::EXECUTABLE,
            mime: Some(Mime::new("text/plain")),
            ..entry("näme")
        },
        Entry {
            id: EntryId::new(ProviderId("other"), 0),
            kind: EntryKind::Dir,
            ..entry("")
        },
        Entry {
            kind: link("../there", false),
            ..entry("link")
        },
        Entry {
            kind: link("", true),
            ..entry("dead")
        },
        Entry {
            kind: EntryKind::Other,
            ..entry("socket")
        },
    ]
}

struct Shelved {
    proxy: Proxy,
    made: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
    _host: Arc<Link>,
}

fn shelved(entries: Vec<Entry>, batch: usize) -> Shelved {
    let (made, dropped) = (Arc::default(), Arc::default());
    let shelf = Shelf {
        entries,
        batch,
        made: Arc::clone(&made),
        dropped: Arc::clone(&dropped),
    };
    let (host, ..) = sides(Arc::new(Served(Arc::new(shelf))));
    Shelved {
        proxy: Proxy::new(ProviderId("shelf"), host.other_side()),
        made,
        dropped,
        _host: host,
    }
}

fn shelf_at(path: &str) -> Location {
    Location::new(ProviderId("shelf"), path)
}

const HIDDEN: ListOptions = ListOptions {
    hidden: true,
    system: false,
    depth: ext::Depth::One,
};

#[test]
fn a_provider_answers_across_as_it_does_at_home() {
    let all = entries();
    let shelved = shelved(all.clone(), 3);
    let proxy = &shelved.proxy;
    let root = shelf_at("/");
    assert_eq!(
        proxy.capabilities(&root),
        Capabilities::SEEK | Capabilities::WRITE | Capabilities::REMOTE
    );
    let why = |what| proxy.unavailable_reason(&root, what);
    assert_eq!(why(Capabilities::WRITE).as_deref(), Some("it is a shelf"));
    assert_eq!(why(Capabilities::TRASH), None);
    assert_eq!(proxy.local_path(&root), None);
    assert_eq!(proxy.local_path(&shelf_at("/a")), Some("/real/a".into()));
    let source = proxy.source_properties(&root);
    assert_eq!((source.preview_cap, source.preview_always), (Some(0), true));

    ext::runtime::block_on(async {
        let cancel = types::CancelToken::new();
        let listed: Vec<_> = proxy.list(&root, HIDDEN, cancel.clone()).collect().await;
        let listed: Vec<Vec<Entry>> = listed.into_iter().map(Result::unwrap).collect();
        assert_eq!(listed.iter().map(Vec::len).collect::<Vec<_>>(), [3, 3, 1]);
        assert_eq!(listed.concat(), all);

        let nowhere = shelf_at("/nowhere");
        let mut listed = proxy.list(&nowhere, HIDDEN, cancel);
        assert!(matches!(listed.next().await, Some(Err(Error::NotFound))));
        assert!(listed.next().await.is_none());

        let empty = proxy.stat(&shelf_at("/empty")).await.unwrap();
        assert_eq!(empty.size, Some(0));
        assert!(matches!(proxy.stat(&nowhere).await, Err(Error::NotFound)));

        let refused = proxy.open_read(&nowhere).await;
        assert!(matches!(refused.err(), Some(Error::PermissionDenied)));
        let mut bytes = Vec::new();
        let mut big = proxy.open_read_at(&shelf_at("/big"), 1000).await.unwrap();
        big.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes.len(), 2_999_000);
        assert!(
            bytes
                .iter()
                .zip(1000u32..)
                .all(|(b, n)| *b == n.to_le_bytes()[0])
        );
        assert_eq!(big.read(&mut [0; 4]).await.unwrap(), 0, "the end stays");

        let mut broken = proxy.open_read(&shelf_at("/broken")).await.unwrap();
        let error = broken.read(&mut [0; 4]).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    });
}

#[test]
fn a_listing_waits_until_it_is_asked_for_more() {
    let many: Vec<Entry> = (0..50).map(|n| entry(&n.to_string())).collect();
    let shelved = shelved(many, 1);
    let mut listing = shelved
        .proxy
        .list(&shelf_at("/"), HIDDEN, types::CancelToken::new());
    // One is sent, and the next is ready.
    eventually("two are made", || shelved.made.load(SeqCst) == 2);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(shelved.made.load(SeqCst), 2);
    ext::runtime::block_on(async {
        // The first was sent without asking, the second is asked for now.
        listing.next().await.unwrap().unwrap();
        listing.next().await.unwrap().unwrap();
    });
    eventually("one more is made", || shelved.made.load(SeqCst) == 3);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(shelved.made.load(SeqCst), 3);
    // Nobody wants the rest: it waits for credit, and goes all the same.
    drop(listing);
    eventually("it is dropped", || shelved.dropped.load(SeqCst));
}

#[test]
fn a_large_batch_is_split_and_a_cancelled_listing_ends() {
    let many: Vec<Entry> = (0..2500).map(|n| entry(&n.to_string())).collect();
    let shelved = shelved(many.clone(), 5000);
    ext::runtime::block_on(async {
        let cancel = types::CancelToken::new();
        let root = shelf_at("/");
        let listed: Vec<_> = shelved.proxy.list(&root, HIDDEN, cancel).collect().await;
        let listed: Vec<Vec<Entry>> = listed.into_iter().map(Result::unwrap).collect();
        let lengths: Vec<_> = listed.iter().map(Vec::len).collect();
        assert_eq!(lengths, [1024, 1024, 452]);
        assert_eq!(listed.concat(), many);

        let cancel = types::CancelToken::new();
        let mut listing = shelved.proxy.list(&root, HIDDEN, cancel.clone());
        listing.next().await.unwrap().unwrap();
        cancel.cancel();
        assert!(listing.next().await.is_none());
    });
}

// ---------------------------------------------------------------------------
// Rick's own types

fn ctx() -> ActionCtx {
    ActionCtx {
        pane: PaneId(9),
        location: at("/home"),
        selection: entries(),
        invoked_from: Invocation::Script,
        other: None,
    }
}

/// Packs with `fill` for one key of `keys` and reads it back with `read`.
fn across<'a, T>(
    keys: &'static [Key],
    fill: impl FnOnce(&mut Pack<'a>),
    read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
) -> Result<T, Fault> {
    let (host, plugin, _) = sides(nothing());
    let mut pack = Pack::new(&plugin, keys);
    fill(&mut pack);
    pack.finish()?.leave(|args| {
        // SAFETY: arguments of the other side, lent for this.
        read(unsafe { Args::take(&host, args, keys) }?)
    })
}

/// The arguments of a program stay what they are, and none is left out.
#[test]
fn a_list_of_paths_crosses_whole_or_not_at_all() {
    let keys = contract::DESKTOP_RUN_DETACHED.takes;
    let given = ["--flag", "", "a file", "größe"];
    let sent = given.map(VPath::from_bytes);
    let read = across(
        keys,
        |args| {
            args.path("program", VPath::from_bytes("probe"));
            args.paths("args", sent);
            args.path("dir", VPath::from_bytes("/tmp"));
        },
        |args| args.system_paths("args"),
    );
    assert_eq!(read.unwrap(), given.map(std::path::PathBuf::from));
    let none = across(
        keys,
        |args| {
            args.path("program", VPath::from_bytes("probe"));
            args.paths("args", []);
            args.path("dir", VPath::from_bytes("/tmp"));
        },
        |args| args.system_paths("args"),
    );
    assert_eq!(none.unwrap(), Vec::<std::path::PathBuf>::new());
}

/// What a program wrote crosses as the bytes it wrote, whatever they are,
/// and one that was killed has no code.
#[test]
fn the_output_of_a_program_crosses_as_it_is() {
    let keys = contract::DESKTOP_RUN_ELEVATED.gives;
    for code in [Some(0), Some(-1), Some(64), None] {
        let read = across(
            keys,
            |answer| {
                if let Some(code) = code {
                    answer.int("code", code);
                }
                answer.raw_bytes("stdout", &b""[..]);
                answer.raw_bytes("stderr", &b"\xff\0\n"[..]);
            },
            |args| {
                let bytes = |name| args.bytes(name).to_vec();
                Ok((args.int("code"), bytes("stdout"), bytes("stderr")))
            },
        );
        assert_eq!(read.unwrap(), (code, Vec::new(), b"\xff\0\n".to_vec()));
    }
}

/// A command answers a text or an outcome; one that says neither is told
/// apart from both.
#[test]
fn a_command_may_answer_without_an_outcome() {
    let keys = contract::COMMAND_RUN.gives;
    let text = across(
        keys,
        |answer| answer.text("says", ""),
        |answer| {
            Ok((
                answer.text("says").map(str::to_owned),
                answer.some_text("outcome").is_err(),
            ))
        },
    );
    assert_eq!(text.unwrap(), (Some(String::new()), true));
    let led_to = across(
        keys,
        |answer| answer.name("outcome", "navigate"),
        |answer| {
            Ok((
                answer.text("says").is_none(),
                answer.location("navigate").is_err(),
            ))
        },
    );
    assert_eq!(led_to.unwrap(), (true, true), "the location is asked for");
}

#[test]
fn an_action_context_crosses_whole() {
    static KEYS: [Key; 1] = [contract::ACTIONS_RUN.takes[0]];
    for ctx in [
        ctx(),
        ActionCtx {
            other: Some(Location::new(ProviderId("ssh"), VPath::new())),
            selection: Vec::new(),
            invoked_from: Invocation::ContextMenu,
            ..ctx()
        },
    ] {
        let read = across(
            &KEYS,
            |args| args.action_ctx("context", &ctx),
            |mut args| args.action_ctx("context"),
        );
        let read = read.unwrap();
        assert_eq!(read.pane, ctx.pane);
        assert_eq!(read.location, ctx.location);
        assert_eq!(read.other, ctx.other);
        assert_eq!(read.selection, ctx.selection);
        assert_eq!(read.invoked_from, ctx.invoked_from);
    }
    let answers = vec![
        Availability::Enabled,
        Availability::Disabled("nothing to do".into()),
        Availability::Hidden,
    ];
    let keys = contract::ACTIONS_AVAILABILITY.gives;
    let sent = answers.clone();
    let read = across(
        keys,
        |args| args.availabilities("answers", sent),
        |args| args.availabilities("answers"),
    );
    assert_eq!(read.unwrap(), answers);
}

#[test]
fn a_query_crosses_whole() {
    let ask = |query: &Query| {
        let takes = contract::SEARCH_QUERY.takes;
        across(takes, |pack| pack.query(query), |args| args.query())
    };
    let (early, late) = (
        SystemTime::UNIX_EPOCH - Duration::from_millis(1500),
        SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 100),
    );
    let plain = Query {
        text: "näme".into(),
        root: None,
        kind: QueryKind::Name,
        filters: Vec::new(),
    };
    let narrow = Query {
        text: String::new(),
        root: Some(at("")),
        kind: QueryKind::Both,
        filters: vec![
            Filter::Extension("gz".into()),
            Filter::Extension("tar".into()),
            Filter::MinSize(0),
            Filter::MaxSize(u64::MAX),
            Filter::ModifiedAfter(early),
            Filter::ModifiedBefore(late),
            Filter::NoHidden,
            Filter::SkipNames(vec!["target".into(), String::new()]),
        ],
    };
    assert_eq!(ask(&plain).unwrap(), plain);
    assert_eq!(ask(&narrow).unwrap(), narrow);

    // Of two that both must hold, the one that says more.
    let twice = |filters| Query {
        filters,
        ..plain.clone()
    };
    let said = twice(vec![
        Filter::MinSize(9),
        Filter::MinSize(3),
        Filter::MaxSize(20),
        Filter::MaxSize(30),
        Filter::ModifiedAfter(late),
        Filter::ModifiedAfter(early),
        Filter::ModifiedBefore(early),
        Filter::ModifiedBefore(late),
        Filter::SkipNames(vec!["a".into()]),
        Filter::SkipNames(vec!["b".into()]),
    ]);
    let meant = twice(vec![
        Filter::MinSize(9),
        Filter::MaxSize(20),
        Filter::ModifiedAfter(late),
        Filter::ModifiedBefore(early),
        Filter::SkipNames(vec!["a".into(), "b".into()]),
    ]);
    assert_eq!(ask(&said).unwrap(), meant);

    // Nothing that narrows a search is passed over by one who does not know
    // it.
    for key in contract::SEARCH_QUERY.takes {
        let must = key.marks & marks::MUST_BE_UNDERSTOOD != 0;
        assert_eq!(must, key.name != "text", "{}", key.name);
    }
}

#[test]
fn hits_cross_whole() {
    let hits = |snippets: [Option<&str>; 3]| -> Vec<SearchHit> {
        let entries = entries().into_iter();
        let hit = |(entry, snippet): (Entry, Option<&str>)| SearchHit {
            entry,
            snippet: snippet.map(str::to_owned),
        };
        entries.zip(snippets).map(hit).collect()
    };
    let items = contract::SEARCH_QUERY.items;
    for hits in [
        Vec::new(),
        hits([None, None, None]),
        hits([None, Some("around the text"), None]),
    ] {
        let sent = hits.clone();
        let read = across(items, |pack| pack.hits(sent), |args| args.hits());
        assert_eq!(read.unwrap(), hits);
    }
    // Fewer texts than entries belong to nobody.
    let short = across(
        items,
        |pack| {
            pack.own_entries("entries", entries());
            pack.texts("snippets", ["whose"]);
        },
        |args| args.hits(),
    );
    assert!(short.unwrap().iter().all(|hit| hit.snippet.is_none()));
}

#[test]
fn decorations_cross_whole() {
    let full = Decoration {
        badge: Some(Badge {
            glyph: "M",
            color: Color::rgb(1, 2, 3),
        }),
        // Black that nobody sees is not the same as none.
        tint: Some(Color {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        }),
        cells: [
            (ColumnId("git.status"), CellValue::Text("changed".into())),
            (ColumnId("git.ahead"), CellValue::Number(-4)),
            (ColumnId("git.date"), CellValue::Pending),
        ]
        .into_iter()
        .collect(),
    };
    let all = vec![
        (entry("a").id, full),
        (EntryId::new(ProviderId("other"), 1), Decoration::default()),
    ];
    let sent = all.clone();
    let read = across(
        contract::DECORATOR_DECORATE.items,
        |args| args.decorations("decorations", sent),
        |args| args.decorations("decorations"),
    );
    assert_eq!(read.unwrap(), all);
}

#[test]
fn a_panel_and_a_timeline_cross_whole() {
    let row = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let gives = contract::DECORATOR_PANEL.gives;
    for rows in [
        Vec::new(),
        vec![row("Branch", "main"), row("", ""), row("Größe", "3 KB")],
    ] {
        let panel = PanelSection {
            title: "Git".into(),
            rows,
        };
        let sent = panel.clone();
        let read = across(
            gives,
            |pack| pack.panel("panel", sent),
            |mut args| args.panel("panel"),
        );
        assert_eq!(read.unwrap(), panel);
    }
    let without = across(gives, |_| {}, |mut args| args.panel("panel"));
    assert!(without.is_err());

    let gives = contract::DECORATOR_TIMELINE.gives;
    let point = |time| TimePoint {
        time,
        label: "daily".into(),
        source: "ZFS".into(),
        location: at("/tank/.zfs/snapshot/daily"),
    };
    let timeline = Timeline {
        live: at("/tank"),
        points: vec![
            point(SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 100)),
            point(SystemTime::UNIX_EPOCH - Duration::from_millis(1500)),
        ],
    };
    let sent = timeline.clone();
    let read = across(
        gives,
        |pack| pack.timeline(sent),
        |mut args| args.timeline(),
    );
    assert_eq!(read.unwrap(), Some(timeline));
    let none = across(gives, |_| {}, |mut args| args.timeline());
    assert_eq!(none.unwrap(), None);

    // A state that does not say when it was is no answer.
    let wrong = across(
        gives,
        |pack| {
            pack.own_location("live", at("/tank"));
            pack.records("points", [()], |record, ()| {
                record.text("label", "daily");
                record.text("source", "ZFS");
                record.own_location("at", at("/tank"));
            });
        },
        |mut args| args.timeline(),
    );
    assert!(wrong.is_err());
}

#[test]
fn pages_cross_and_wrong_ones_do_not() {
    static KEYS: [Key; 1] = [contract::DOCUMENT_RENDER.gives[0]];
    let there = |frame: Frame| {
        across(
            &KEYS,
            |args| args.frame("frame", frame),
            |mut args| args.frame("frame"),
        )
    };
    let span = |start, end| TextSpan {
        start,
        end,
        color: [1, 2, 3, 4],
        bold: true,
        italic: false,
    };
    let text = |spans| {
        Frame::Text(TextBlock {
            text: "grüße".into(),
            language: Some("de".into()),
            spans,
        })
    };
    let good = text(vec![span(0, 2), span(2, 4)]);
    assert_eq!(there(good.clone()).unwrap(), good);
    // Runs that end inside a character, overlap or lie outside.
    let wrong = text(vec![span(0, 3), span(0, 2), span(1, 4), span(4, 99)]);
    assert_eq!(there(wrong).unwrap(), text(vec![span(0, 2)]));
    let short = Frame::Rgba {
        width: 2,
        height: 2,
        data: vec![0; 15].into(),
    };
    assert!(matches!(there(short), Err(Fault::Bad(_))));
    let texture = Frame::External(ext::preview::TextureId(1));
    assert!(matches!(
        there(texture),
        Err(Fault::Failed(Error::Unsupported(_)))
    ));
}

#[test]
fn a_console_crosses_whole() {
    let cell = |ch, fg, bg| Cell {
        ch,
        fg,
        bg,
        style: CellStyle::BOLD | CellStyle::STRIKE,
    };
    let state = ConsoleState {
        number: 3,
        screen: Screen {
            cols: 2,
            rows: 1,
            cells: vec![
                cell('ß', TermColor::Default, TermColor::Indexed(255)),
                cell('\0', TermColor::Rgb(1, 2, 3), TermColor::Indexed(0)),
            ],
            cursor: Some((1, 0)),
            scrollback: 10_000,
            application_cursor: true,
        },
        title: "~/src".into(),
        cwd: Some("/home/me/src".into()),
        exit_status: Some(-1),
    };
    let there = |state: ConsoleState| {
        across(
            contract::CONSOLE_SCREEN.gives,
            |args| args.console("screen", state),
            |mut args| args.console("screen"),
        )
    };
    assert_eq!(there(state.clone()).unwrap(), state);
    let plain = ConsoleState {
        cwd: None,
        exit_status: None,
        screen: Screen {
            cursor: None,
            application_cursor: false,
            ..state.screen.clone()
        },
        ..state.clone()
    };
    assert_eq!(there(plain.clone()).unwrap(), plain);
    let mut short = state;
    short.screen.cells.pop();
    assert!(matches!(there(short), Err(Fault::Bad(_))));
}

#[test]
fn progress_crosses_whole() {
    for progress in [
        Progress::Items {
            done: 1,
            total: Some(0),
        },
        Progress::Bytes {
            done: u64::MAX,
            total: None,
        },
        Progress::Message("reading".into()),
    ] {
        let read = across(
            contract::PROGRESS_EVENT,
            |args| crate::convert::pack_progress(args, &progress),
            |mut args| crate::convert::read_progress(&mut args),
        );
        assert_eq!(read.unwrap(), progress);
    }
}

#[test]
fn errors_keep_their_kind_and_their_words() {
    let (host, ..) = sides(nothing());
    let there = |error: Error| {
        let raw = crate::args::RawError::of(&Fault::Failed(error));
        // SAFETY: an error that lives to the end of this.
        Error::from(unsafe { crate::convert::fault(&host, &raw const raw.raw) })
    };
    assert!(matches!(there(Error::NotFound), Error::NotFound));
    assert!(matches!(
        there(Error::PermissionDenied),
        Error::PermissionDenied
    ));
    assert!(matches!(there(Error::Cancelled), Error::Cancelled));
    assert!(matches!(
        there(Error::Unsupported("reflink")),
        Error::Unsupported("reflink")
    ));
    let git = Error::Extension {
        ext: ExtId("git"),
        source: "index locked".into(),
    };
    assert_eq!(there(git).to_string(), "extension git: index locked");
    let lost = there(Error::unreachable("nas:22 did not answer"));
    assert!(lost.is_unreachable());
    assert_eq!(lost.to_string(), "I/O error: nas:22 did not answer");
    for of in contract::IO.variants {
        let (kind, _) = crate::convert::IO_KINDS
            .iter()
            .find(|(_, number)| *number == of.number)
            .unwrap();
        let read = there(Error::Io((*kind).into()));
        assert!(matches!(read, Error::Io(e) if e.kind() == *kind), "{kind}");
    }
}

#[test]
fn ricks_own_names_and_bits_are_those_of_the_contract() {
    fn each<T: Named + std::fmt::Debug>() {
        for (value, _) in T::EACH {
            assert_ne!(value.name(), "", "{value:?}");
            assert_eq!(T::named(value.name()), Some(*value));
        }
        assert_eq!(T::EACH.len(), T::OF.variants.len(), "{}", T::OF.name);
    }
    each::<ext::Level>();
    each::<ext::JobKind>();
    each::<ext::Depth>();
    each::<ext::Reads>();
    each::<ext::QueryKind>();
    each::<ext::Icon>();
    each::<ext::ConnectionSection>();
    each::<ext::CheckOutcome>();
    each::<tracing::Level>();

    // These have a spelling of their own, which `plugin.toml` uses too.
    for (place, _) in <ext::MenuPlace as Named>::EACH {
        assert_eq!(place.name(), Named::name(*place));
    }
    each::<ext::MenuPlace>();
    for (role, _) in <ext::ActionRole as Named>::EACH {
        assert_eq!(role.name(), Named::name(*role));
    }
    each::<ext::ActionRole>();
    let names =
        |of: &contract::Enumeration| -> Vec<_> { of.variants.iter().map(|v| v.name).collect() };
    each::<ext::Points>();
    assert_eq!(ext::Points::all().names(), names(&contract::POINT));
    each::<ext::Platforms>();
    assert_eq!(ext::Platforms::all().names(), names(&contract::PLATFORM));

    let bits = |of: &contract::Flags| of.bits.iter().map(|b| b.number).fold(0, |a, b| a | b);
    let constant = |name: &str| name.replace('-', "_").to_uppercase();
    assert_eq!(bits(&contract::ATTRS), Attrs::all().bits());
    assert_eq!(bits(&contract::CAPABILITIES), Capabilities::all().bits());
    assert_eq!(
        bits(&contract::CELL_STYLE),
        u32::from(CellStyle::all().bits())
    );
    for bit in contract::ATTRS.bits {
        let known = Attrs::from_name(&constant(bit.name)).unwrap();
        assert_eq!(known.bits(), bit.number, "{}", bit.name);
    }
    for bit in contract::CAPABILITIES.bits {
        let known = Capabilities::from_name(&constant(bit.name)).unwrap();
        assert_eq!(known.bits(), bit.number, "{}", bit.name);
    }
    for bit in contract::CELL_STYLE.bits {
        let known = CellStyle::from_name(&constant(bit.name)).unwrap();
        assert_eq!(u32::from(known.bits()), bit.number, "{}", bit.name);
    }
    for call in contract::CALLS {
        let found = contract::call(call.name.as_bytes()).unwrap();
        assert_eq!(found.name, call.name);
    }
}

#[test]
fn tables_and_archives_cross_whole() {
    let rows = vec![
        vec!["a".to_owned(), "grüße".into()],
        vec![],
        vec![String::new()],
    ];
    let sent = rows.clone();
    let read = across(
        contract::GRID_CELLS.gives,
        |args| args.table_rows("rows", sent),
        |args| args.table_rows("rows"),
    );
    assert_eq!(read.unwrap(), rows);

    static KEYS: [Key; 1] = [contract::LISTING.keys[0]];
    let entry = |kind| ext::ListingEntry {
        name: "one".into(),
        path: "a/one".into(),
        depth: 1,
        kind,
        size: Some(0),
        compressed: None,
        modified: SystemTime::UNIX_EPOCH.checked_sub(Duration::from_millis(1500)),
        encrypted: false,
    };
    let link = |broken| EntryKind::Symlink {
        target: b"\xff/there".as_slice().into(),
        broken,
    };
    let entries = vec![
        entry(EntryKind::File),
        entry(EntryKind::Dir),
        entry(link(true)),
        entry(link(false)),
        ext::ListingEntry {
            size: None,
            compressed: Some(7),
            modified: None,
            encrypted: true,
            ..entry(EntryKind::Other)
        },
    ];
    let listing = Arc::new(ext::Listing {
        entries: entries.clone(),
        ..ext::Listing::default()
    });
    let read = across(
        &KEYS,
        |args| args.listed_entries("entries", listing),
        |args| args.listed_entries("entries"),
    );
    assert_eq!(read.unwrap(), entries);
}

static BLOCKS: [Key; 2] = [contract::DOCUMENT.keys[0], contract::DOCUMENT.keys[1]];

#[test]
fn a_document_crosses_whole() {
    use ext::{Block, Document, Image, Inline, Style};
    let text = |text: &str, style| Inline::Text {
        text: text.into(),
        style,
    };
    let plain = |of: &str| vec![text(of, Style::default())];
    let count = Arc::new(AtomicUsize::new(0));
    let image = |source: &str, data| Image {
        alt: "Alt".into(),
        source: source.into(),
        data,
    };
    let (one, two) = (counted_buffer(&count), Buffer::from(vec![9; 3]));
    let list = |ordered| Block::List {
        ordered,
        start: 3,
        items: vec![
            vec![Block::Paragraph(plain("a")), Block::Rule],
            vec![],
            vec![Block::Quote(vec![Block::Image(image(
                "two",
                Some(two.clone()),
            ))])],
        ],
    };
    let document = Document {
        blocks: vec![
            Block::Heading {
                level: 6,
                text: plain("Title"),
            },
            Block::Paragraph(vec![
                text("all", Style::all()),
                Inline::Image(image("one", Some(one))),
                Inline::Image(image("none", None)),
                Inline::Break,
                Inline::Link {
                    text: "a link".into(),
                    href: "#here".into(),
                },
            ]),
            list(false),
            list(true),
            Block::Code {
                language: Some("rust".into()),
                text: "fn main() {}\n".into(),
            },
            Block::Code {
                language: None,
                text: String::new(),
            },
            Block::Table {
                header: vec![plain("A"), vec![]],
                rows: vec![vec![plain("1"), plain("2")], vec![]],
            },
        ],
    };
    let sent = Arc::new(document.clone());
    let read = across(
        &BLOCKS,
        |args| args.document("blocks", "pictures", sent),
        |mut args| args.document("blocks", "pictures"),
    );
    let read = read.unwrap();
    assert_eq!(read, document);
    drop((read, document));
    assert_eq!(count.load(SeqCst), 1, "the picture was given back once");
}

#[test]
fn what_is_new_or_wrong_in_a_document_is_read_as_the_contract_says() {
    use crate::raw::{RickBlock, RickInline};
    use ext::{Block, Image, Inline, Style};
    let words = RickInline {
        kind: 99,
        style: !0,
        text: RickBytes::of(b"words"),
        ..RickInline::zero()
    };
    let nowhere = RickInline {
        kind: contract::inline::IMAGE,
        picture: 7,
        ..RickInline::zero()
    };
    let kinds = [
        (99, words),
        (contract::block::IMAGE, nowhere),
        // A picture that is none.
        (contract::block::IMAGE, words),
        (contract::block::HEADING, words),
    ];
    let read = across(
        &BLOCKS,
        |args| {
            args.structures("blocks", &kinds, |pack, (kind, inline)| RickBlock {
                kind: *kind,
                level: 77,
                inlines: pack.array::<RickInline>(vec![*inline]),
                ..RickBlock::zero()
            });
            args.buffers("pictures", Vec::new());
        },
        |mut args| args.document("blocks", "pictures"),
    );
    let text = vec![Inline::Text {
        text: "words".into(),
        style: Style::all(),
    }];
    let image = Image {
        alt: String::new(),
        source: String::new(),
        data: None,
    };
    assert_eq!(
        read.unwrap().blocks,
        [
            Block::Paragraph(text.clone()),
            Block::Image(image),
            Block::Paragraph(text.clone()),
            Block::Heading { level: 6, text },
        ]
    );
}

/// A form with a field of every kind.
fn every_field() -> ext::Form {
    use ext::{Field, Form, Text};
    let two = || vec!["one".to_owned(), "two".to_owned()];
    Form::new("Titel", "OK")
        .field(Field::section(Some("Section".into()), true))
        .field(Field::text("name", Text("probe-name"), "grüße", "hint").warning("Type it."))
        .field(Field::integer("number", "Number", -5, i64::MIN, 7).mono())
        .field(Field::check("check", "Check", true))
        .field(Field::choice("choice", "Choice", two(), 1))
        .field(Field::segmented("segmented", "Segmented", two(), 0).required())
        .field(Field::secret("secret", "Secret"))
        .field(Field::section(None, false))
        .field(Field::folder("folder", "Folder", "/home").from_clipboard("^(/.*)$"))
        .field(Field::file(
            "file",
            "File",
            "",
            vec![("Pictures", &["png", "jpg"])],
        ))
        .field(Field::disclosure("more", "More", "what it holds", true).counted())
        .field(Field::preview_here())
}

#[test]
fn a_form_crosses_whole_and_its_preview_answers() {
    use ext::{Header, HeaderIcon, PreviewRow, Value, Values};
    let icons = [
        HeaderIcon::Glyph("PENCIL_SIMPLE"),
        HeaderIcon::Monogram {
            letter: 'Ä',
            seed: "org.rick".into(),
        },
        HeaderIcon::Image {
            bytes: Arc::new(vec![1, 2, 3]),
            svg: true,
        },
    ];
    let rows = |values: &Values| {
        vec![
            PreviewRow {
                from: values.text("name").to_owned(),
                to: format!("{values:?}"),
                ..PreviewRow::default()
            },
            PreviewRow {
                problem: Some(String::new()),
                overridable: true,
                ..PreviewRow::default()
            },
        ]
    };
    for icon in icons {
        let header = Header::new(icon).title("Title").subtitle("1 → 2");
        let form = every_field()
            .header(header)
            .note("a note")
            .preview_title("WHAT HAPPENS")
            .preview(Arc::new(rows));
        // The plugin asks, and the preview is computed there for as long as
        // the host has the form.
        let shown = Arc::new(Mutex::new(None));
        let keep = Arc::clone(&shown);
        let (host, plugin, _) = sides(nothing());
        let ui = calls(move |call, mut args, answer| {
            assert_eq!(call.name, contract::UI_FORM.name);
            let form = args.form("form")?;
            answer.values("values", &form.defaults());
            *keep.lock().unwrap() = Some(form);
            Ok(())
        });
        let ui = crate::link::Remote::new(&plugin, host.enter(|_| ui)).unwrap();
        let sent = form.clone();
        let values = ui.call(
            &contract::UI_FORM,
            |args| args.form("form", sent),
            |mut answer| answer.values("values"),
        );
        assert_eq!(values.unwrap(), Some(form.defaults()));
        let shown = shown.lock().unwrap().take().unwrap();
        assert_eq!(format!("{shown:?}"), format!("{form:?}"));
        let mut values = form.defaults();
        values.set("name", Value::Text("typed".into()));
        values.set(ext::ANYWAY, Value::Check(true));
        assert_eq!(shown.preview_rows(&values), rows(&values));
    }
}

#[test]
fn a_form_whose_preview_fails_is_held_back() {
    let (host, plugin, _) = sides(nothing());
    let ui = calls(|_, mut args, answer| {
        let form = args.form("form")?;
        let rows = form.preview_rows(&form.defaults());
        assert!(rows.len() == 1 && rows[0].problem.is_some() && !rows[0].overridable);
        answer.nothing("values");
        Ok(())
    });
    let ui = crate::link::Remote::new(&plugin, host.enter(|_| ui)).unwrap();
    let form = ext::Form::new("t", "o").preview(Arc::new(|_| panic!("the preview panics")));
    let values = ui.call(
        &contract::UI_FORM,
        |args| args.form("form", form),
        |mut answer| answer.values("values"),
    );
    assert_eq!(values.unwrap(), None, "closed");
}

/// Where the side of a hunk without lines is, the sender may take
/// differently.
#[test]
fn a_comparison_is_read_wherever_its_empty_sides_are() {
    use ext::{Diff, Hunk, HunkKind, TextDiff};
    let hunk = |kind, left, right| Hunk { kind, left, right };
    let lines = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect();
    let compared = |hunks| {
        let diff = Diff::Text(TextDiff {
            left: lines(&["b", "a"]),
            right: lines(&["a", "a"]),
            hunks,
        });
        across(
            contract::COMPARE_RESULT.ends,
            |args| args.compared(Ok(Arc::new(diff))),
            |mut args| args.compared(),
        )
    };
    let as_sent = |delete, insert| {
        vec![
            hunk(HunkKind::Delete, 0..1, delete),
            hunk(HunkKind::Equal, 1..2, 0..1),
            hunk(HunkKind::Insert, insert, 1..2),
        ]
    };
    let read = compared(as_sent(1..1, 1..1)).unwrap();
    assert_eq!(read, compared(as_sent(0..0, 2..2)).unwrap());
    let Ok(Diff::Text(read)) = read else {
        panic!("{read:?}");
    };
    assert_eq!(read.hunks, as_sent(0..0, 2..2));
}

#[test]
fn comparisons_cross_whole() {
    use ext::{Diff, FolderDiff, FolderRow, Hunk, HunkKind, RowStatus, Side, TextDiff};
    let hunk = |kind, left, right| Hunk { kind, left, right };
    let lines = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect();
    let side = |path: &str, size: Option<u64>| Side {
        location: at(path),
        is_dir: size.is_none(),
        size,
        modified: size.and_then(|_| SystemTime::UNIX_EPOCH.checked_sub(Duration::from_nanos(1))),
    };
    let row = |name: &str, status, left, right| FolderRow {
        name: name.into(),
        status,
        left,
        right,
    };
    let results = [
        Ok(Diff::Text(TextDiff {
            left: lines(&["a", "", "grüße", "d"]),
            right: lines(&["a", "x", "y", "d", "e"]),
            hunks: vec![
                hunk(HunkKind::Equal, 0..1, 0..1),
                hunk(HunkKind::Replace, 1..3, 1..3),
                hunk(HunkKind::Equal, 3..4, 3..4),
                hunk(HunkKind::Insert, 4..4, 4..5),
            ],
        })),
        Ok(Diff::Text(TextDiff::default())),
        Ok(Diff::Folders(FolderDiff {
            left: at("/a"),
            right: Location::new(ProviderId("ssh"), "/b"),
            rows: vec![
                row("dir", RowStatus::Same, Some(side("/a/dir", None)), None),
                row("new", RowStatus::Added, None, Some(side("/b/new", Some(0)))),
                row(
                    "ü",
                    RowStatus::Changed,
                    Some(side("/a/ü", Some(1))),
                    Some(side("/b/ü", Some(2))),
                ),
                row("old", RowStatus::Removed, Some(side("/a/old", None)), None),
            ],
        })),
        Ok(Diff::Binary { identical: true }),
        Ok(Diff::Binary { identical: false }),
        Err("too large".to_owned()),
    ];
    for result in results {
        let sent = result.clone().map(Arc::new);
        let read = across(
            contract::COMPARE_RESULT.ends,
            |args| args.compared(sent),
            |mut args| args.compared(),
        );
        assert_eq!(read.unwrap(), result);
    }
    // Lines that are not there, twice or left out: whoever draws the
    // comparison goes by them.
    for hunks in [
        vec![],
        vec![hunk(HunkKind::Equal, 0..2, 0..2)],
        vec![hunk(HunkKind::Equal, 0..1, 0..0)],
        vec![
            hunk(HunkKind::Equal, 0..1, 0..1),
            hunk(HunkKind::Equal, 0..1, 0..1),
        ],
    ] {
        let diff = Diff::Text(TextDiff {
            left: lines(&["a"]),
            right: lines(&["a"]),
            hunks,
        });
        let read = across(
            contract::COMPARE_RESULT.ends,
            |args| args.compared(Ok(Arc::new(diff))),
            |mut args| args.compared(),
        );
        assert!(matches!(read, Err(Fault::Bad(_))), "{read:?}");
    }
}

// Connections

fn pairs(of: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    let owned = |(key, text): &(&str, &str)| ((*key).to_owned(), (*text).to_owned());
    of.iter().map(owned).collect()
}

#[test]
fn a_connection_its_dialogue_and_its_test_cross_whole() {
    use ext::{
        CheckOutcome, Connection, ConnectionCheck, ConnectionForm, ConnectionReaction,
        ConnectionSchema, ConnectionSection, ConnectionSpec, ConnectionTest,
    };
    static KINDS: [ConnectionSpec; 2] = [
        ConnectionSpec {
            provider: ProviderId("probe"),
            section: ConnectionSection::Cloud,
            title: "Probe",
        },
        ConnectionSpec {
            provider: ProviderId("other"),
            section: ConnectionSection::Network,
            title: "Töne",
        },
    ];
    let read = across(
        contract::MANIFEST.keys,
        |pack| {
            for key in ["id", "name", "description", "icon", "version"] {
                pack.text(key, "probe");
            }
            pack.uint("requires", 0);
            for key in ["points", "platforms", "previews", "markers"] {
                pack.texts(key, [""; 0]);
            }
            pack.connection_kinds("connections", &KINDS);
        },
        |mut args| args.connection_kinds("connections"),
    );
    assert_eq!(read.unwrap(), KINDS);

    let schema = ConnectionSchema {
        title: ext::Text("probe-name"),
        fields: every_field().fields,
    };
    let read = across(
        contract::CONNECTOR_SCHEMA.gives,
        |pack| pack.connection_schema(&schema),
        |mut args| args.connection_schema(),
    );
    assert_eq!(format!("{:?}", read.unwrap()), format!("{schema:?}"));

    let connections = [
        Connection {
            name: "hetzner".into(),
            settings: pairs(&[("host", "example.org"), ("port", ""), ("ünï", "ü")]),
        },
        Connection::default(),
    ];
    let read = across(
        contract::CONNECTOR_UPDATE.takes,
        |pack| pack.connections("connections", &connections),
        |mut args| args.connections("connections"),
    );
    assert_eq!(read.unwrap(), connections);

    let (values, edited) = (pairs(&[("host", "a"), ("port", "22")]), ["host".to_owned()]);
    for changed in [None, Some("host")] {
        let form = ConnectionForm {
            values: &values,
            edited: &edited.clone().into(),
            changed,
            settled: changed.is_none(),
        };
        let read = across(
            contract::CONNECTOR_REACT.takes,
            |pack| pack.connection_form(&form),
            |mut args| args.connection_form(|form| format!("{form:?} {:?}", form.values)),
        );
        assert_eq!(read.unwrap(), format!("{form:?} {:?}", form.values));
    }
    let reaction = ConnectionReaction {
        fill: vec![("port", "22".into()), ("host", String::new())],
        rewrite: vec![("host", "b".into())],
        notes: vec![("port", "usual".into())],
    };
    let sent = reaction.clone();
    let read = across(
        contract::CONNECTOR_REACT.gives,
        |pack| pack.connection_reaction(sent),
        |mut args| args.connection_reaction(),
    );
    assert_eq!(read.unwrap(), reaction);

    let outcomes = <CheckOutcome as Named>::EACH.iter();
    let checks = outcomes.map(|(outcome, name)| ConnectionCheck {
        label: format!("is {name:?}"),
        outcome: *outcome,
        detail: "because".into(),
    });
    let test = ConnectionTest {
        checks: checks.collect(),
        good: true,
    };
    let sent = test.clone();
    let read = across(
        contract::CONNECTOR_TEST.ends,
        |pack| pack.connection_test(sent),
        |mut args| args.connection_test(),
    );
    assert_eq!(read.unwrap(), test);
}

#[test]
fn a_question_and_its_answer_cross_whole() {
    use types::{Answer, QuestionKind};

    use crate::connection::Asked;
    let options = || vec!["Trust".to_owned(), String::new()];
    let kinds = [
        (options(), 0),
        (options(), 1),
        // More than there are: the last, so that no key picks nothing.
        (options(), 7),
    ]
    .map(|(options, default)| QuestionKind::Choice { options, default });
    let secrets = [None, Some(false), Some(true)].map(|remember| QuestionKind::Secret { remember });
    for kind in kinds.into_iter().chain(secrets) {
        let mut asked = Asked {
            title: "Unknown host".into(),
            text: String::new(),
            warning: kind == QuestionKind::Secret { remember: None },
            kind,
        };
        let sent = asked.clone();
        let read = across(
            contract::PROMPTS_ASK.takes,
            |pack| pack.question(sent),
            |args| args.question(),
        );
        if let QuestionKind::Choice { default, .. } = &mut asked.kind {
            *default = (*default).min(1);
        }
        assert_eq!(read.unwrap(), asked);
    }
    let refused = |kind: &'static str| {
        across(
            contract::PROMPTS_ASK.takes,
            |pack| {
                pack.text("title", "t");
                pack.text("text", "t");
                pack.text("kind", kind);
            },
            |args| args.question(),
        )
    };
    assert!(refused("riddle").is_err());
    assert!(refused("choice").is_err(), "one without options");

    let answers = [
        Answer::Choice(0),
        Answer::Choice(3),
        Answer::Cancelled,
        Answer::Secret {
            secret: String::new(),
            remember: true,
        },
        Answer::Secret {
            secret: "pä55".into(),
            remember: false,
        },
    ];
    for answer in answers {
        let sent = answer.clone();
        let read = across(
            contract::PROMPTS_ASK.ends,
            |pack| pack.answer(sent),
            |args| Ok(args.answer()),
        );
        assert_eq!(read.unwrap(), answer);
    }
}

/// Every key a typed secret or one of the keychain may be under has the
/// mark, and what goes wrong with one names the key and not the secret.
#[test]
fn a_secret_has_its_mark_and_is_in_no_error() {
    const SECRET: &str = "hunter2-e1f0";
    let marked = |keys: &[Key], name: &str| {
        let key = keys.iter().find(|key| key.name == name).unwrap();
        key.marks & marks::SECRET != 0
    };
    assert!(marked(contract::VALUE.keys, "text"));
    assert!(marked(contract::PROMPTS_ASK.ends, "secret"));
    assert!(marked(contract::DESKTOP_GET_SECRET.gives, "secret"));
    assert!(marked(contract::DESKTOP_STORE_SECRET.takes, "secret"));

    // The secret is there, and what else is needed is not.
    let test = across(
        contract::CONNECTOR_TEST.takes,
        |pack| {
            pack.records("values", [()], |value, ()| value.text("text", SECRET));
        },
        |mut args| args.field_texts("values"),
    );
    let stored = across(
        contract::DESKTOP_STORE_SECRET.takes,
        |pack| pack.text("secret", SECRET),
        |args| args.some_text("key").map(str::to_owned),
    );
    // Under a key of another type.
    let answer = across(
        contract::PROMPTS_ASK.ends,
        |pack| pack.text("choice", SECRET),
        |args| Ok(format!("{:?}", args.answer())),
    );
    let test = test.unwrap_err();
    let stored = stored.unwrap_err();
    for text in [
        format!("{test} {test:?}"),
        format!("{stored} {stored:?}"),
        format!("{answer:?}"),
    ] {
        assert!(!text.contains(SECRET), "{text}");
    }
}
