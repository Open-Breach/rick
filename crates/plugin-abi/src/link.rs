//! The two sides of a plugin, each with what it needs to call the other.
//!
//! A [`Link`] is one side: the table of functions the other side calls, the
//! objects it has handed out, the calls it has started over there and those
//! that were started here. An [`Object`] answers calls; a [`Remote`] is one
//! of the other side, given back when it is dropped.
//!
//! What the rules of `specs/plugin-boundary.md` §5 ask of both sides is done
//! here once: no lock is held while the other side runs, nothing unwinds
//! across, a started call ends with exactly one last event, dropping a call
//! cancels it, and what a side is told by an event is only noted.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use ext::ProgressSink;
use futures::stream::BoxStream;
use futures::{FutureExt as _, StreamExt as _};
use tokio::sync::{Semaphore, mpsc, oneshot};
use types::{CancelToken, Error, Progress};

use crate::args::{Args, Fault, Pack, Packed, RawError, bad};
use crate::contract::{self, BATCH, Call, Key, Kind, PROTOCOL, PROTOCOL_MIN, event, pool};
use crate::raw::{
    CallFn, CreditFn, EventFn, NumberFn, RickAnswer, RickArray, RickBytes, RickError, RickPeer,
    RunFn, StartFn, Structure, TaskFn, alone, size_field,
};

/// The most names one side may make the other remember, and how long one may
/// be. Names are remembered for good ([`Link::name`]).
const NAMES: usize = 4096;
const NAME: usize = 256;

/// Something the other side can call through its handle.
///
/// The arguments are checked against the contract before they arrive here,
/// and the answer is what [`Pack`] is filled with. A panic is caught.
pub trait Object: Send + Sync {
    /// Answers a call that is answered at once.
    ///
    /// # Errors
    ///
    /// Why there is no answer; [`Fault::UnknownCall`] for one that is not
    /// for this object.
    fn call(&self, call: &'static Call, args: Args<'_>, answer: &mut Pack<'_>)
    -> Result<(), Fault>;

    /// Takes a call that is answered later through `started`. What is known
    /// at once goes into `answer`.
    ///
    /// # Errors
    ///
    /// Why it was not started; `started` then says nothing any more.
    fn start(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        let _ = (call, args, answer, started);
        Err(Fault::UnknownCall)
    }
}

/// What a side does besides answering for its objects.
pub trait Side: Send + Sync {
    /// The oldest protocol of the other side this one works with.
    fn protocol_min(&self) -> u32 {
        PROTOCOL_MIN
    }

    /// The other side panicked in the call `name`, with this message.
    fn panicked(&self, name: &str, message: &str) {
        let _ = (name, message);
    }

    /// Runs `task` on the [`pool`]; `false` when it does not know it, and
    /// then `task` is dropped unrun by whoever asked.
    ///
    /// # Errors
    ///
    /// The task, when nothing here will run it.
    fn run(&self, pool: u32, task: Task) -> Result<(), Task> {
        let _ = pool;
        Err(task)
    }
}

/// Something to run on a pool.
pub type Task = Box<dyn FnOnce() + Send>;

/// What the other side offers.
struct Theirs {
    ptr: *const RickPeer,
    protocol: u32,
    protocol_min: u32,
    call: CallFn,
    start: StartFn,
    event: EventFn,
    cancel: NumberFn,
    credit: CreditFn,
    release: NumberFn,
    run: Option<RunFn>,
}

// SAFETY: the table does not change and lives as long as the process; its
// functions may be called from any thread.
unsafe impl Send for Theirs {}
// SAFETY: as above.
unsafe impl Sync for Theirs {}

/// The table as the other side reads it.
struct Mine(RickPeer);

// SAFETY: written before it is shown to anyone, and never after.
unsafe impl Send for Mine {}
// SAFETY: as above.
unsafe impl Sync for Mine {}

/// A call this side started.
struct Asked {
    call: &'static Call,
    /// What to do with what it says; `None` once nobody wants to know. The
    /// call stays here until its last event all the same, since without it
    /// nobody could tell what an event hands over.
    hear: Option<Arc<Mutex<Box<Hear>>>>,
}

type Hear = dyn FnMut(Said<'_>) + Send;

/// What a started call says.
pub enum Said<'a> {
    /// An item, or something said later.
    Item(Args<'a>),
    /// How far it is.
    Progress(Progress),
    /// It ended, with this result.
    Done(Args<'a>),
    /// It ended without one.
    Failed(Fault),
}

/// One side of a plugin; see the [module](self).
pub struct Link {
    mine: OnceLock<Mine>,
    theirs: OnceLock<Theirs>,
    side: Box<dyn Side>,
    root: OnceLock<Arc<dyn Object>>,
    /// Handles, calls and nothing else are numbered from one counter; no
    /// number is used twice.
    next: AtomicU64,
    objects: Mutex<HashMap<u64, Arc<dyn Object>>>,
    asked: Mutex<HashMap<u64, Asked>>,
    serving: Mutex<HashMap<u64, Arc<Serving>>>,
    /// Whom to tell that an object of the other side changed, by its handle.
    watched: Mutex<HashMap<u64, Arc<dyn Fn() + Send + Sync>>>,
    names: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Maps of plain values; a panic elsewhere leaves them usable.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// Whether this thread is noting what an event, a credit or a cancel
    /// said.
    static NOTING: Cell<bool> = const { Cell::new(false) };
    /// The objects lent to the other side for a call that runs on this
    /// thread, by link and handle.
    static LENT: RefCell<Vec<(*const Link, u64, *const dyn Object)>> =
        const { RefCell::new(Vec::new()) };
}

/// Whether this thread is inside an `event`, a `credit` or a `cancel` of the
/// other side, from where no call may be made.
#[must_use]
pub fn noting() -> bool {
    NOTING.get()
}

/// Runs `work` as something the other side only wanted noted.
fn note(work: impl FnOnce()) {
    struct Was(bool);
    impl Drop for Was {
        fn drop(&mut self) {
            NOTING.set(self.0);
        }
    }
    let _was = Was(NOTING.replace(true));
    work();
}

/// Runs the whole of a function the other side calls, so that nothing
/// unwinds across.
pub(crate) fn guard<R>(otherwise: R, work: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(result) => result,
        Err(payload) => {
            // Its `Drop` may be anything, another panic included.
            std::mem::forget(payload);
            otherwise
        }
    }
}

/// What a panic said.
fn message_of(payload: Box<dyn Any + Send>) -> String {
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned());
    guard((), || drop(payload));
    message
}

impl Link {
    /// A side that answers for itself with `root`, its object 0. It is never
    /// freed: the other side has a pointer to it for good.
    pub fn new(side: Box<dyn Side>, root: impl FnOnce(&Arc<Self>) -> Arc<dyn Object>) -> Arc<Self> {
        let protocol_min = side.protocol_min();
        let link = Arc::new(Self {
            mine: OnceLock::new(),
            theirs: OnceLock::new(),
            side,
            root: OnceLock::new(),
            next: AtomicU64::new(1),
            objects: Mutex::default(),
            asked: Mutex::default(),
            serving: Mutex::default(),
            watched: Mutex::default(),
            names: AtomicU64::new(0),
        });
        let state = Arc::into_raw(Arc::clone(&link)).cast();
        let _ = link.mine.set(Mine(RickPeer {
            size: size_field::<RickPeer>(),
            protocol: PROTOCOL,
            protocol_min,
            reserved: 0,
            state,
            call: Some(on_call),
            start: Some(on_start),
            event: Some(on_event),
            cancel: Some(on_cancel),
            credit: Some(on_credit),
            release: Some(on_release),
            run: Some(on_run),
        }));
        let _ = link.root.set(root(&link));
        link
    }

    /// The table for the other side.
    #[must_use]
    pub fn table(&self) -> *const RickPeer {
        self.mine
            .get()
            .map_or(std::ptr::null(), |mine| &raw const mine.0)
    }

    /// Reads the table of the other side. Before that nothing can be called.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is none, or was read before.
    ///
    /// # Safety
    ///
    /// `ptr` is null or the table the other side gave, which lives as long
    /// as the process.
    pub unsafe fn meet(&self, ptr: *const RickPeer) -> Result<(), Fault> {
        // SAFETY: the caller's word.
        let peer = unsafe { alone::<RickPeer>(ptr.cast()) }.ok_or_else(|| bad("no table"))?;
        let gap = || bad("a gap in the table");
        let theirs = Theirs {
            ptr,
            protocol: peer.protocol,
            protocol_min: peer.protocol_min,
            call: peer.call.ok_or_else(gap)?,
            start: peer.start.ok_or_else(gap)?,
            event: peer.event.ok_or_else(gap)?,
            cancel: peer.cancel.ok_or_else(gap)?,
            credit: peer.credit.ok_or_else(gap)?,
            release: peer.release.ok_or_else(gap)?,
            run: peer.run,
        };
        self.theirs
            .set(theirs)
            .map_err(|_| bad("the two sides have met before"))
    }

    fn theirs(&self) -> Result<&Theirs, Fault> {
        self.theirs
            .get()
            .ok_or_else(|| bad("the other side is not there yet"))
    }

    /// The protocol both sides speak: the lower of the two; 0 before they
    /// have met.
    #[must_use]
    pub fn protocol(&self) -> u32 {
        self.theirs.get().map_or(0, |t| t.protocol.min(PROTOCOL))
    }

    /// What the other side says it speaks, and the oldest it works with.
    #[must_use]
    pub fn their_protocol(&self) -> Option<(u32, u32)> {
        self.theirs.get().map(|t| (t.protocol, t.protocol_min))
    }

    /// The other side itself: its object 0.
    #[must_use]
    pub fn other_side(self: &Arc<Self>) -> Remote {
        Remote(Arc::new(Held {
            link: Arc::clone(self),
            number: 0,
        }))
    }

    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Hands out an object, which is told its number.
    pub(crate) fn enter(&self, object: impl FnOnce(u64) -> Arc<dyn Object>) -> u64 {
        let number = self.number();
        let object = object(number);
        lock(&self.objects).insert(number, object);
        number
    }

    /// Drops an object of this side the other gave back.
    pub(crate) fn forget(&self, number: u64) {
        // Out of the map first: its `Drop` may give objects back too.
        let object = lock(&self.objects).remove(&number);
        drop(object);
    }

    /// Lends `object` to the other side for the time of `during`, which is
    /// given its handle. It answers on this thread only, so no call to it
    /// can still be running when the time is over.
    pub fn lend<R>(&self, object: &dyn Object, during: impl FnOnce(u64) -> R) -> R {
        struct Until(*const Link, u64);
        impl Drop for Until {
            fn drop(&mut self) {
                LENT.with_borrow_mut(|lent| lent.retain(|l| (l.0, l.1) != (self.0, self.1)));
            }
        }
        let number = self.number();
        let link: *const Self = self;
        // SAFETY: only the lifetime is changed. The pointer is used while
        // it is in the list of this thread, and `Until` takes it out before
        // the borrow ends, on every way out of here.
        #[allow(clippy::transmute_ptr_to_ptr)] // A cast may not do this.
        let object: *const (dyn Object + 'static) =
            unsafe { std::mem::transmute(std::ptr::from_ref::<dyn Object>(object)) };
        LENT.with_borrow_mut(|lent| lent.push((link, number, object)));
        let _until = Until(link, number);
        during(number)
    }

    /// `text` for as long as the process lives, one copy of it for all
    /// links: for the ids and keys that are `&'static str` in the traits.
    /// `None` when it is too long for a name, or when the other side has
    /// used up what it may make this one remember.
    #[must_use]
    pub fn name(&self, text: &str) -> Option<&'static str> {
        static ALL: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
        let mut all = lock(&ALL);
        let all = all.get_or_insert_default();
        if let Some(known) = all.get(text) {
            return Some(known);
        }
        if text.len() > NAME || self.names.fetch_add(1, Ordering::Relaxed) >= NAMES as u64 {
            return None;
        }
        let name: &'static str = Box::leak(text.to_owned().into_boxed_str());
        all.insert(name);
        Some(name)
    }

    /// A list of names, each as [`name`](Self::name) keeps it; one copy of
    /// the same list.
    #[must_use]
    pub fn names(&self, texts: &[&str]) -> Option<&'static [&'static str]> {
        static ALL: Mutex<Vec<&'static [&'static str]>> = Mutex::new(Vec::new());
        let mut all = lock(&ALL);
        // A handful in all: the files a dialogue offers.
        if let Some(known) = all.iter().find(|known| **known == texts) {
            return Some(known);
        }
        // It counts as one name more.
        if self.names.fetch_add(1, Ordering::Relaxed) >= NAMES as u64 {
            return None;
        }
        let names: Option<Vec<_>> = texts.iter().map(|text| self.name(text)).collect();
        let names: &'static [&'static str] = Box::leak(names?.into_boxed_slice());
        all.push(names);
        Some(names)
    }

    /// Says that the object with the handle `number` changed.
    pub fn changed(&self, number: u64) {
        if let Ok(theirs) = self.theirs() {
            // SAFETY: the function the other side gave for this, with an
            // array of nothing and no error.
            unsafe {
                (theirs.event)(
                    theirs.ptr,
                    event::CHANGED,
                    number,
                    RickArray::zero(),
                    std::ptr::null(),
                );
            }
        }
    }

    /// Runs `task` on a [`pool`] of the host.
    ///
    /// # Errors
    ///
    /// The task, when the other side has no such pool.
    pub fn run(&self, pool: u32, task: Task) -> Result<(), Task> {
        unsafe extern "C" fn work(data: *mut c_void) {
            guard((), || {
                // SAFETY: made below, and called once.
                let task = unsafe { Box::from_raw(data.cast::<Task>()) };
                task();
            });
        }
        let Some((theirs, run)) = self.theirs.get().and_then(|t| Some((t, t.run?))) else {
            return Err(task);
        };
        let data = Box::into_raw(Box::new(task));
        // SAFETY: `work` takes what `data` is, once and on any thread.
        let taken = unsafe { run(theirs.ptr, pool, work, data.cast()) };
        if taken == 0 {
            // SAFETY: not taken, so it was not and will not be called.
            return Err(*unsafe { Box::from_raw(data) });
        }
        Ok(())
    }

    /// The object behind a handle, for one call.
    fn with_object<R>(&self, number: u64, with: impl FnOnce(&dyn Object) -> R) -> Result<R, Fault> {
        if number == 0 {
            let root = self.root.get().ok_or_else(|| bad("not ready yet"))?;
            return Ok(with(&**root));
        }
        let link: *const Self = self;
        let lent = LENT.with_borrow(|lent| {
            let found = lent.iter().find(|l| (l.0, l.1) == (link, number));
            found.map(|l| l.2)
        });
        if let Some(object) = lent {
            // SAFETY: in the list, so the borrow it was made from lasts, on
            // this thread and below this call.
            return Ok(with(unsafe { &*object }));
        }
        let object = lock(&self.objects).get(&number).cloned();
        match object {
            Some(object) => Ok(with(&*object)),
            None => Err(bad("an object that is not there any more")),
        }
    }

    /// Looks a call up and takes its arguments apart.
    ///
    /// # Safety
    ///
    /// As for [`Args::take`].
    unsafe fn incoming<'a>(
        self: &Arc<Self>,
        name: RickBytes,
        args: RickArray,
        started: bool,
    ) -> Result<(&'static Call, Args<'a>), Fault> {
        // SAFETY: lent for the time of the call.
        let call = unsafe { name.get() }.and_then(contract::call);
        let keys = call.map_or(&[][..], |c| c.takes);
        // Unknown or not, what came with it is taken hold of.
        // SAFETY: the caller's word.
        let args = unsafe { Args::take(self, args, keys) };
        let call = call.ok_or(Fault::UnknownCall)?;
        if started != (call.kind == Kind::Started) {
            return Err(bad(format!("`{}` is made in the other way", call.name)));
        }
        Ok((call, args?))
    }

    /// Answers a call that is answered at once.
    ///
    /// # Safety
    ///
    /// As for [`Args::take`].
    unsafe fn answer(
        self: &Arc<Self>,
        object: u64,
        name: RickBytes,
        args: RickArray,
    ) -> *const RickAnswer {
        // SAFETY: the caller's word.
        let incoming = unsafe { self.incoming(name, args, false) };
        let answer = incoming.and_then(|(call, args)| {
            let mut pack = Pack::new(self, call.gives);
            let work = || self.with_object(object, |o| o.call(call, args, &mut pack));
            match catch_unwind(AssertUnwindSafe(work)) {
                Ok(done) => done.and_then(|r| r)?,
                Err(payload) => return Err(Fault::Panicked(message_of(payload))),
            }
            pack.finish()
        });
        Answer::leave(answer)
    }

    /// Starts a call that is answered later.
    ///
    /// # Safety
    ///
    /// As for [`Args::take`].
    unsafe fn begin(
        self: &Arc<Self>,
        object: u64,
        number: u64,
        name: RickBytes,
        args: RickArray,
    ) -> *const RickAnswer {
        // SAFETY: the caller's word.
        let incoming = unsafe { self.incoming(name, args, true) };
        let answer = incoming.and_then(|(call, args)| {
            let serving = Arc::new(Serving {
                link: Arc::clone(self),
                number,
                call,
                cancel: CancelToken::new(),
                also: OnceLock::new(),
                credit: Semaphore::new(usize::from(call.stream)),
                state: Mutex::new(State::Starting { lost: None }),
            });
            lock(&self.serving).insert(number, Arc::clone(&serving));
            let started = Started(Arc::clone(&serving));
            let mut pack = Pack::new(self, call.gives);
            let work = || self.with_object(object, |o| o.start(call, args, &mut pack, started));
            let done = match catch_unwind(AssertUnwindSafe(work)) {
                Ok(done) => done.and_then(|r| r),
                Err(payload) => Err(Fault::Panicked(message_of(payload))),
            };
            let packed = done.and_then(|()| pack.finish());
            serving.settle(packed)
        });
        Answer::leave(answer)
    }

    /// Takes in what the other side says of a call, or of an object.
    ///
    /// # Safety
    ///
    /// `args` is as for [`Args::take`], `error` null or a structure.
    unsafe fn hear(
        self: &Arc<Self>,
        kind: u32,
        number: u64,
        args: RickArray,
        error: *const RickError,
    ) {
        if kind == event::CHANGED {
            let watcher = lock(&self.watched).get(&number).cloned();
            if let Some(watcher) = watcher {
                watcher();
            }
            return;
        }
        let last = matches!(kind, event::DONE | event::FAILED);
        let (call, hear) = {
            let mut asked = lock(&self.asked);
            let Some(entry) = asked.get(&number) else {
                drop(asked);
                // Nobody's: what it hands over is given back.
                // SAFETY: the caller's word.
                drop(unsafe { Args::take(self, args, &[]) });
                return;
            };
            let known = (entry.call, entry.hear.clone());
            if last {
                asked.remove(&number);
            }
            known
        };
        let keys: &'static [Key] = match kind {
            event::ITEM => call.items,
            event::PROGRESS => contract::PROGRESS_EVENT,
            event::DONE => call.ends,
            _ => &[],
        };
        // SAFETY: the caller's word.
        let args = unsafe { Args::take(self, args, keys) };
        let Some(hear) = hear else { return };
        let said = match (kind, args) {
            (event::FAILED, _) => {
                // SAFETY: the caller's word.
                let fault = unsafe { crate::convert::fault(self, error) };
                if let Fault::Panicked(message) = &fault {
                    self.side.panicked(call.name, message);
                }
                Said::Failed(fault)
            }
            (event::DONE, Ok(args)) => Said::Done(args),
            (event::ITEM, Ok(args)) => Said::Item(args),
            // After an item that cannot be read no more is asked for, so
            // the call would never end. It stays noted: whoever hears this
            // drops it, and it is cancelled.
            (event::DONE | event::ITEM, Err(fault)) => Said::Failed(fault),
            (event::PROGRESS, Ok(mut args)) => match crate::convert::read_progress(&mut args) {
                Ok(progress) => Said::Progress(progress),
                Err(_) => return,
            },
            // An event newer than this side.
            _ => return,
        };
        lock(&hear)(said);
    }
}

/// The side a function was called on.
///
/// # Safety
///
/// `to` is the table [`Link::table`] gave.
unsafe fn mine(to: *const RickPeer) -> Arc<Link> {
    // SAFETY: the caller's word; the state is a link that is never freed,
    // from `Arc::into_raw`.
    unsafe {
        let link = (*to).state.cast::<Link>();
        Arc::increment_strong_count(link);
        Arc::from_raw(link)
    }
}

unsafe extern "C" fn on_call(
    to: *const RickPeer,
    object: u64,
    name: RickBytes,
    args: RickArray,
) -> *const RickAnswer {
    guard(std::ptr::null(), || {
        // SAFETY: the other side calls with the table it was given and
        // arguments it lends.
        unsafe { mine(to).answer(object, name, args) }
    })
}

unsafe extern "C" fn on_start(
    to: *const RickPeer,
    object: u64,
    number: u64,
    name: RickBytes,
    args: RickArray,
) -> *const RickAnswer {
    guard(std::ptr::null(), || {
        // SAFETY: as for `on_call`.
        unsafe { mine(to).begin(object, number, name, args) }
    })
}

unsafe extern "C" fn on_event(
    to: *const RickPeer,
    kind: u32,
    number: u64,
    args: RickArray,
    error: *const RickError,
) {
    guard((), || {
        // SAFETY: as for `on_call`.
        note(|| unsafe { mine(to).hear(kind, number, args, error) });
    });
}

unsafe extern "C" fn on_cancel(to: *const RickPeer, number: u64) {
    guard((), || {
        // SAFETY: as for `on_call`.
        let link = unsafe { mine(to) };
        let serving = lock(&link.serving).get(&number).cloned();
        if let Some(serving) = serving {
            note(|| serving.cancelled());
        }
    });
}

unsafe extern "C" fn on_credit(to: *const RickPeer, number: u64, more: u64) {
    guard((), || {
        // SAFETY: as for `on_call`.
        let link = unsafe { mine(to) };
        let serving = lock(&link.serving).get(&number).cloned();
        if let Some(serving) = serving {
            let room = Semaphore::MAX_PERMITS - serving.credit.available_permits();
            let more = usize::try_from(more).unwrap_or(usize::MAX).min(room);
            note(|| serving.credit.add_permits(more));
        }
    });
}

unsafe extern "C" fn on_release(to: *const RickPeer, number: u64) {
    guard((), || {
        // SAFETY: as for `on_call`.
        unsafe { mine(to) }.forget(number);
    });
}

unsafe extern "C" fn on_run(
    to: *const RickPeer,
    pool: u32,
    task: TaskFn,
    data: *mut c_void,
) -> u32 {
    struct Data(*mut c_void);
    // SAFETY: the other side says that the task may run on any thread.
    unsafe impl Send for Data {}
    impl Data {
        /// # Safety
        ///
        /// `task` is the one that came with it, and this the only call.
        unsafe fn run(self, task: TaskFn) {
            // SAFETY: the caller's word.
            unsafe { task(self.0) }
        }
    }
    // A pool may panic with the task in its queue already. So the task
    // belongs to whoever claims it first: the pool that runs it, or the
    // other side, which is told that it was not taken.
    let claimed = Arc::new(AtomicBool::new(false));
    let claim = Arc::clone(&claimed);
    let taken = guard(false, || {
        let data = Data(data);
        let task = Box::new(move || {
            if !claim.swap(true, Ordering::AcqRel) {
                // SAFETY: the claim says that nobody else runs it or has it
                // back.
                unsafe { data.run(task) }
            }
        });
        // SAFETY: as for `on_call`.
        let link = unsafe { mine(to) };
        link.side.run(pool, task).is_ok()
    });
    u32::from(taken || claimed.swap(true, Ordering::AcqRel))
}

/// An answer on its way: the structure and everything it points to.
#[repr(C)]
struct Answer {
    raw: RickAnswer,
    _args: Option<Packed<'static>>,
    _error: Option<Box<RawError>>,
}

impl Answer {
    fn leave(answer: Result<Packed<'_>, Fault>) -> *const RickAnswer {
        unsafe extern "C" fn free(answer: *const RickAnswer) {
            guard((), || {
                // SAFETY: made by `Box::into_raw` below, freed once.
                drop(unsafe { Box::from_raw(answer.cast::<Answer>().cast_mut()) });
            });
        }
        let (args, packed, error) = match answer {
            Ok(packed) => {
                let (args, packed) = packed.left();
                if args.len == 0 {
                    return std::ptr::null();
                }
                (args, Some(packed), None)
            }
            Err(fault) => (
                RickArray::zero(),
                None,
                Some(Box::new(RawError::of(&fault))),
            ),
        };
        // SAFETY: only the lifetime is changed. What an object puts into its
        // answer is owned by it: `Object::call` is handed a pack of any
        // lifetime, so it can put no borrow of its own there.
        let packed: Option<Packed<'static>> = unsafe { std::mem::transmute(packed) };
        let answer = Box::new(Self {
            raw: RickAnswer {
                size: size_field::<RickAnswer>(),
                reserved: 0,
                args,
                error: error
                    .as_ref()
                    .map_or(std::ptr::null(), |e| &raw const e.raw),
                free: Some(free),
            },
            _args: packed,
            _error: error,
        });
        Box::into_raw(answer).cast()
    }
}

/// The state of a call that was started here, in the order it goes through
/// them.
#[derive(Debug, PartialEq, Eq)]
enum State {
    /// `start` has not answered. `lost` is how the call would end if it
    /// turns out to be started.
    Starting { lost: Option<Lost> },
    /// It has.
    Running,
    /// The last event was sent, or there will be none.
    Ended,
}

/// How a call ended that was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    Dropped,
    Panicked,
}

/// A call the other side started here.
struct Serving {
    link: Arc<Link>,
    number: u64,
    call: &'static Call,
    cancel: CancelToken,
    /// What to do besides.
    also: OnceLock<Box<dyn Fn() + Send + Sync>>,
    credit: Semaphore,
    state: Mutex<State>,
}

impl Serving {
    /// The other side does not want the answer any more.
    fn cancelled(&self) {
        self.cancel.cancel();
        if let Some(also) = self.also.get() {
            also();
        }
    }

    /// `start` is about to answer. An error is the end, unless the last
    /// event is out; a call that was dropped on the way ends now.
    fn settle(&self, answer: Result<Packed<'static>, Fault>) -> Result<Packed<'static>, Fault> {
        let mut state = lock(&self.state);
        match (&*state, answer) {
            (State::Ended, answer) => {
                drop(state);
                // The end was told; nothing may contradict it.
                answer.or_else(|_| Pack::new(&self.link, &[]).finish())
            }
            (_, Err(fault)) => {
                *state = State::Ended;
                drop(state);
                self.leave();
                Err(fault)
            }
            (State::Starting { lost: Some(lost) }, Ok(answer)) => {
                let lost = *lost;
                *state = State::Running;
                drop(state);
                self.lose(lost);
                Ok(answer)
            }
            (_, Ok(answer)) => {
                *state = State::Running;
                Ok(answer)
            }
        }
    }

    fn leave(&self) {
        lock(&self.link.serving).remove(&self.number);
    }

    /// Whether the last event may go out; it may once.
    fn end(&self) -> bool {
        let ended = std::mem::replace(&mut *lock(&self.state), State::Ended) != State::Ended;
        if ended {
            self.leave();
        }
        ended
    }

    /// Whether the other side takes an item now; this one counts then.
    fn may_send(&self) -> bool {
        let permit = self.credit.try_acquire();
        permit.is_ok_and(|permit| {
            permit.forget();
            true
        })
    }

    fn lose(&self, lost: Lost) {
        let fault = match lost {
            Lost::Dropped => bad(format!("`{}` was dropped unanswered", self.call.name)),
            Lost::Panicked => Fault::Panicked("while it was answered".to_owned()),
        };
        self.fail(&fault);
    }

    fn fail(&self, fault: &Fault) {
        if self.end() {
            let error = RawError::of(fault);
            self.send(event::FAILED, RickArray::zero(), &raw const error.raw);
        }
    }

    fn send(&self, kind: u32, args: RickArray, error: *const RickError) {
        if let Ok(theirs) = self.link.theirs() {
            // SAFETY: the function the other side gave for this; what it is
            // handed lives until it returns.
            unsafe { (theirs.event)(theirs.ptr, kind, self.number, args, error) }
        }
    }
}

/// A call the other side started here, to be answered through this. It ends
/// once: with [`done`](Self::done), with [`failed`](Self::failed), or, when
/// it is dropped, as failed.
pub struct Started(Arc<Serving>);

impl Started {
    /// Cancelled when the other side does not want the answer any more.
    #[must_use]
    pub fn cancel(&self) -> &CancelToken {
        &self.0.cancel
    }

    /// Has `also` run when the other side cancels, at once and wherever it
    /// does so, or now when it has. It may set a flag and wake a task, and
    /// no more. The first one stays.
    pub fn on_cancel(&self, also: impl Fn() + Send + Sync + 'static) {
        let first = self.0.also.set(Box::new(also)).is_ok();
        // Looked at after it was set: a cancel in between runs it twice
        // rather than never.
        if first && self.0.cancel.is_cancelled() {
            self.0.cancelled();
        }
    }

    /// Waits until the other side takes one more item, or cancels.
    pub async fn credit(&self) {
        tokio::select! {
            () = self.0.cancel.cancelled() => {}
            permit = self.0.credit.acquire() => {
                if let Ok(permit) = permit {
                    permit.forget();
                }
            }
        }
    }

    /// Sends an item. Of a stream, [`credit`](Self::credit) comes first.
    ///
    /// # Errors
    ///
    /// Why it was not sent: `fill` did not keep to the contract.
    pub fn item<'a>(&self, fill: impl FnOnce(&mut Pack<'a>)) -> Result<(), Fault> {
        let mut pack = Pack::new(&self.0.link, self.0.call.items);
        fill(&mut pack);
        let packed = pack.finish()?;
        packed.leave(|args| self.0.send(event::ITEM, args, std::ptr::null()));
        Ok(())
    }

    /// Says how far it is.
    pub fn progress(&self, progress: &Progress) {
        let mut pack = Pack::new(&self.0.link, contract::PROGRESS_EVENT);
        crate::convert::pack_progress(&mut pack, progress);
        if let Ok(packed) = pack.finish() {
            packed.leave(|args| self.0.send(event::PROGRESS, args, std::ptr::null()));
        }
    }

    /// Ends the call with its result.
    pub fn done<'a>(self, fill: impl FnOnce(&mut Pack<'a>)) {
        let mut pack = Pack::new(&self.0.link, self.0.call.ends);
        fill(&mut pack);
        match pack.finish() {
            Ok(packed) => {
                if self.0.end() {
                    packed.leave(|args| self.0.send(event::DONE, args, std::ptr::null()));
                }
            }
            Err(fault) => self.0.fail(&fault),
        }
    }

    /// Ends the call without one.
    pub fn failed(self, fault: impl Into<Fault>) {
        self.0.fail(&fault.into());
    }

    /// Runs `work` on this side's runtime and ends the call with what it
    /// gives, put together by `fill`. When the other side cancels, `work` is
    /// dropped and the call ends as cancelled; a panic in it ends it too.
    pub fn answer_with<T, W, F>(self, work: W, fill: F)
    where
        T: Send + 'static,
        W: Future<Output = Result<T, Error>> + Send + 'static,
        F: FnOnce(&mut Pack<'_>, T) + Send + 'static,
    {
        ext::runtime::handle().spawn(async move {
            let result = self.guarded(work).await;
            self.end_with(result, fill);
        });
    }

    /// The same for `work` that holds what must be free when the call ends,
    /// and looks at [`cancel`](Self::cancel) itself: it is not dropped, and
    /// the call ends with it.
    pub fn answer_to_the_end<T, W, F>(self, work: W, fill: F)
    where
        T: Send + 'static,
        W: Future<Output = Result<T, Error>> + Send + 'static,
        F: FnOnce(&mut Pack<'_>, T) + Send + 'static,
    {
        ext::runtime::handle().spawn(async move {
            let result = caught(work).await;
            self.end_with(result, fill);
        });
    }

    /// The same for `work` that says how far it is through the sink it is
    /// made with. What it said last goes out before the call ends.
    pub fn answer_reporting<W>(self, work: impl FnOnce(ProgressSink) -> W)
    where
        W: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let (sink, mut told) = ProgressSink::channel();
        let work = work(sink.clone());
        ext::runtime::handle().spawn(async move {
            // With one here the channel does not close before the end.
            let _open = sink;
            let mut work = std::pin::pin!(caught(work));
            let result = loop {
                tokio::select! {
                    biased;
                    result = &mut work => break result,
                    Ok(()) = told.changed() => {}
                }
                let now = told.borrow_and_update().clone();
                self.progress(&now);
            };
            if told.has_changed().unwrap_or(false) {
                let last = told.borrow_and_update().clone();
                self.progress(&last);
            }
            self.end_with(result, |_, ()| {});
        });
    }

    fn end_with<T>(self, result: Result<T, Fault>, fill: impl FnOnce(&mut Pack<'_>, T)) {
        match result {
            Ok(value) => self.done(|pack| fill(pack, value)),
            Err(fault) => self.failed(fault),
        }
    }

    /// Sends the items `stream` gives, each when the other side takes it,
    /// and ends the call with the stream. The next item is made while the
    /// last one is on its way, and no more than that. `stream` is made on
    /// this side's runtime. An error in it ends the call.
    pub fn stream_with<T, S, F>(self, stream: S, mut fill: F)
    where
        T: Send + 'static,
        S: FnOnce() -> BoxStream<'static, Result<T, Error>> + Send + 'static,
        F: FnMut(&mut Pack<'_>, T) + Send + 'static,
    {
        ext::runtime::handle().spawn(async move {
            let fill = &mut fill;
            let work = async {
                let mut stream = stream();
                while let Some(item) = stream.next().await {
                    let item = item?;
                    self.credit().await;
                    self.item(|pack| fill(pack, item))?;
                }
                Ok(())
            };
            match self.guarded(work).await {
                Ok(()) => self.done(|_| {}),
                Err(fault) => self.failed(fault),
            }
        });
    }

    /// Sends the items of `stream` as they come. Those that come while the
    /// other side takes none are dropped, and one that `lost` makes stands
    /// for all of them once it does again. The call ends with the stream.
    pub fn stream_or_lose<T, F>(
        self,
        mut stream: BoxStream<'static, T>,
        lost: impl Fn() -> T + Send + Sync + 'static,
        mut fill: F,
    ) where
        T: Send + 'static,
        F: FnMut(&mut Pack<'_>, T) + Send + 'static,
    {
        ext::runtime::handle().spawn(async move {
            let fill = &mut fill;
            let work = async {
                let mut behind = false;
                loop {
                    let item = tokio::select! {
                        biased;
                        () = self.credit(), if behind => {
                            behind = false;
                            lost()
                        }
                        item = stream.next() => {
                            let Some(item) = item else { break };
                            if behind || !self.0.may_send() {
                                behind = true;
                                continue;
                            }
                            item
                        }
                    };
                    self.item(|pack| fill(pack, item))?;
                }
                if behind {
                    self.credit().await;
                    self.item(|pack| fill(pack, lost()))?;
                }
                Ok(())
            };
            match self.guarded(work).await {
                Ok(()) => self.done(|_| {}),
                Err(fault) => self.failed(fault),
            }
        });
    }

    /// `work`, until it is cancelled or panics. It is dropped before the
    /// call ends, so what it holds is free by then.
    async fn guarded<T>(&self, work: impl Future<Output = Result<T, Error>>) -> Result<T, Fault> {
        tokio::select! {
            biased;
            () = self.0.cancel.cancelled() => Err(Fault::Failed(Error::Cancelled)),
            result = caught(work) => result,
        }
    }
}

/// `stream` in batches of no more than [`BATCH`], for
/// [`stream_with`](Started::stream_with).
pub fn in_batches<T: Send + 'static>(
    stream: BoxStream<'static, Result<Vec<T>, Error>>,
) -> BoxStream<'static, Result<Vec<T>, Error>> {
    let split = |batch: Result<Vec<T>, Error>| {
        let pieces = match batch {
            Ok(batch) if batch.len() <= BATCH => vec![Ok(batch)],
            // Each piece has memory of its own size: one split off what is
            // left would keep room for all of that.
            Ok(batch) => {
                let mut pieces = Vec::with_capacity(batch.len().div_ceil(BATCH));
                let mut rest = batch.into_iter();
                while rest.len() > 0 {
                    pieces.push(Ok(rest.by_ref().take(BATCH).collect()));
                }
                pieces
            }
            Err(error) => vec![Err(error)],
        };
        futures::stream::iter(pieces)
    };
    stream.flat_map(split).boxed()
}

/// `work`, whose panic is an error.
async fn caught<T>(work: impl Future<Output = Result<T, Error>>) -> Result<T, Fault> {
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(result) => result.map_err(Fault::Failed),
        Err(payload) => Err(Fault::Panicked(message_of(payload))),
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let lost = if std::thread::panicking() {
            Lost::Panicked
        } else {
            Lost::Dropped
        };
        {
            let mut state = lock(&self.0.state);
            match &mut *state {
                State::Starting { lost: how } => {
                    *how = Some(lost);
                    return;
                }
                State::Running => {}
                State::Ended => return,
            }
        }
        self.0.lose(lost);
    }
}

/// A handle of the other side, given back once.
struct Held {
    link: Arc<Link>,
    number: u64,
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.number == 0 {
            return;
        }
        let watcher = lock(&self.link.watched).remove(&self.number);
        drop(watcher);
        let (link, number) = (Arc::clone(&self.link), self.number);
        let give_back = move || {
            if let Ok(theirs) = link.theirs() {
                // SAFETY: the function the other side gave for this, once
                // for the handle.
                unsafe { (theirs.release)(theirs.ptr, number) }
            }
        };
        // The other side drops its object now, and that may make calls,
        // which must not happen while this one is only noting something.
        if noting() {
            ext::runtime::handle().spawn(async move { give_back() });
        } else {
            give_back();
        }
    }
}

/// An object of the other side. Clones share the handle, which is given
/// back with the last of them.
#[derive(Clone)]
pub struct Remote(Arc<Held>);

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Remote({})", self.0.number)
    }
}

impl Remote {
    /// The object behind a handle that arrived; `None` for 0, which is none.
    pub(crate) fn new(link: &Arc<Link>, number: u64) -> Option<Self> {
        (number != 0).then(|| {
            Self(Arc::new(Held {
                link: Arc::clone(link),
                number,
            }))
        })
    }

    /// The link it lies behind.
    #[must_use]
    pub fn link(&self) -> &Arc<Link> {
        &self.0.link
    }

    /// Calls `tell` whenever the object says that it changed, until the
    /// handle is given back. `tell` only notes it.
    pub fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        let before = lock(&self.0.link.watched).insert(self.0.number, tell);
        drop(before);
    }

    /// Makes a call and reads its answer.
    ///
    /// # Errors
    ///
    /// The other side's, what `fill` or `read` found wrong, and
    /// [`Fault::UnknownCall`] when the other side is too old for the call.
    pub fn call<'a, T>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let link = &self.0.link;
        let theirs = link.theirs()?;
        let packed = self.pack(call, fill)?;
        let name = RickBytes::of(call.name.as_bytes());
        let answer = packed.leave(|args| {
            // SAFETY: the function the other side gave for this; what it is
            // handed lives until it returns.
            unsafe { (theirs.call)(theirs.ptr, self.0.number, name, args) }
        });
        self.read(call, answer, read)
    }

    /// Starts a call. `hear` is told what comes, on a thread of the other
    /// side, and only notes it: nothing is called from there.
    ///
    /// # Errors
    ///
    /// As for [`call`](Self::call); nothing is heard then.
    pub fn start<'a, T>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
        hear: impl FnMut(Said<'_>) + Send + 'static,
    ) -> Result<(T, Asking), Fault> {
        let link = &self.0.link;
        let theirs = link.theirs()?;
        let packed = self.pack(call, fill)?;
        let number = link.number();
        // Noted first: an event may come before the function has returned.
        lock(&link.asked).insert(
            number,
            Asked {
                call,
                hear: Some(Arc::new(Mutex::new(Box::new(hear)))),
            },
        );
        let name = RickBytes::of(call.name.as_bytes());
        let answer = packed.leave(|args| {
            // SAFETY: as in `call`.
            unsafe { (theirs.start)(theirs.ptr, self.0.number, number, name, args) }
        });
        let asking = Asking {
            link: Arc::clone(link),
            number,
        };
        match self.read_error(call, answer) {
            // Not started: no event comes, and there is nothing to cancel.
            Err(fault) => {
                let asked = lock(&link.asked).remove(&number);
                drop(asked);
                Err(fault)
            }
            Ok(answer) => {
                // An answer that cannot be read ends the call, by dropping
                // `asking`.
                let value = answer.read(link, call.gives, read)?;
                Ok((value, asking))
            }
        }
    }

    fn pack<'a>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
    ) -> Result<Packed<'a>, Fault> {
        debug_assert!(!noting(), "a call from inside an event");
        if call.since > self.0.link.protocol() {
            return Err(Fault::UnknownCall);
        }
        let mut pack = Pack::new(&self.0.link, call.takes);
        fill(&mut pack);
        pack.finish()
    }

    fn read<T>(
        &self,
        call: &'static Call,
        answer: *const RickAnswer,
        read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        self.read_error(call, answer)?
            .read(&self.0.link, call.gives, read)
    }

    /// The answer, unless it is an error.
    fn read_error(&self, call: &Call, answer: *const RickAnswer) -> Result<Received, Fault> {
        // SAFETY: null, or an answer this side frees once.
        let answer = Received {
            ptr: answer,
            raw: unsafe { alone::<RickAnswer>(answer.cast()) },
        };
        let error = answer.raw.map_or(std::ptr::null(), |raw| raw.error);
        if error.is_null() {
            return Ok(answer);
        }
        // SAFETY: it lies with the answer, which is not freed yet.
        let fault = unsafe { crate::convert::fault(&self.0.link, error) };
        if let Fault::Panicked(message) = &fault {
            self.0.link.side.panicked(call.name, message);
        }
        Err(fault)
    }

    /// Starts a call and waits for its end, whose result `read` reads.
    /// Dropping the future cancels the call.
    ///
    /// # Errors
    ///
    /// As for [`call`](Self::call), and what the call ended with.
    pub async fn ask<'a, T: Send + 'static>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, Fault> {
        let (told, asking) = self.asked(call, fill, read, None)?;
        let result = told.await;
        drop(asking);
        result.unwrap_or_else(|_| Err(silent()))
    }

    /// The same, and `cancel` is passed on. Then too this waits for the end,
    /// for a call that holds something until it has come to one.
    ///
    /// # Errors
    ///
    /// As for [`ask`](Self::ask).
    pub async fn ask_to_the_end<'a, T: Send + 'static>(
        &self,
        call: &'static Call,
        cancel: &CancelToken,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault> + Send + 'static,
    ) -> Result<T, Fault> {
        let asked = self.asked(call, fill, read, None)?;
        to_the_end(asked, cancel).await
    }

    /// The same for a call that says how far it is, which goes to
    /// `progress`. What was cancelled before it began is not asked for: the
    /// other side might be done before it hears of the cancel.
    ///
    /// # Errors
    ///
    /// As for [`ask`](Self::ask).
    pub async fn ask_reporting<'a>(
        &self,
        call: &'static Call,
        cancel: &CancelToken,
        progress: ProgressSink,
        fill: impl FnOnce(&mut Pack<'a>),
    ) -> Result<(), Fault> {
        if cancel.is_cancelled() {
            return Err(Fault::Failed(Error::Cancelled));
        }
        let asked = self.asked(call, fill, |_| Ok(()), Some(progress))?;
        to_the_end(asked, cancel).await
    }

    /// Starts a call whose end is told.
    fn asked<'a, T: Send + 'static>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault> + Send + 'static,
        progress: Option<ProgressSink>,
    ) -> Result<Waiting<T>, Fault> {
        let (tell, told) = oneshot::channel();
        let mut last = Some((tell, read));
        let hear = move |said: Said<'_>| {
            let result = match said {
                Said::Done(args) => last.take().map(|(tell, read)| (tell, read(args))),
                Said::Failed(fault) => last.take().map(|(tell, _)| (tell, Err(fault))),
                Said::Progress(now) => {
                    if let Some(progress) = &progress {
                        progress.report(now);
                    }
                    None
                }
                Said::Item(_) => None,
            };
            if let Some((tell, result)) = result {
                // Nobody waits any more: what is in the result is given
                // back here.
                let _ = tell.send(result);
            }
        };
        let ((), asking) = self.start(call, fill, |_| Ok(()), hear)?;
        Ok((told, asking))
    }

    /// Starts a call that sends items, and gives them as a stream. The other
    /// side makes the next one when the last has been taken and another is
    /// asked for. Dropping the stream cancels the call.
    ///
    /// # Errors
    ///
    /// As for [`call`](Self::call). What the call ends with is the stream's
    /// last item, when that is an error.
    pub fn stream<'a, T: Send + 'static>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl Fn(Args<'_>) -> Result<T, Fault> + Send + 'static,
    ) -> Result<BoxStream<'static, Result<T, Fault>>, Fault> {
        self.stream_ahead(call, 0, fill, read)
    }

    /// The same, and the other side may be `ahead` items further than what
    /// was taken here.
    ///
    /// # Errors
    ///
    /// As for [`stream`](Self::stream).
    pub fn stream_ahead<'a, T: Send + 'static>(
        &self,
        call: &'static Call,
        ahead: u64,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl Fn(Args<'_>) -> Result<T, Fault> + Send + 'static,
    ) -> Result<BoxStream<'static, Result<T, Fault>>, Fault> {
        let (tell, told) = mpsc::unbounded_channel();
        let hear = move |said: Said<'_>| {
            // The channel closes with the call.
            let _ = match said {
                Said::Item(args) => tell.send(Some(read(args))),
                Said::Failed(fault) => tell.send(Some(Err(fault))).and(tell.send(None)),
                Said::Done(_) => tell.send(None),
                Said::Progress(_) => Ok(()),
            };
        };
        let ((), asking) = self.start(call, fill, |_| Ok(()), hear)?;
        if ahead > 0 {
            asking.more(ahead);
        }
        let state = (Some((told, asking)), false);
        Ok(futures::stream::unfold(state, |(open, more)| async move {
            let (mut told, asking) = open?;
            if more {
                asking.more(1);
            }
            let item = told.recv().await.flatten()?;
            // An error is the last item. A call that has not ended with it
            // is cancelled here and not asked for more.
            let open = item.is_ok().then_some((told, asking));
            Some((item, (open, true)))
        })
        .boxed())
    }
}

/// The end of a call that is waited for, and the call.
type Waiting<T> = (oneshot::Receiver<Result<T, Fault>>, Asking);

/// Waits for the end of a call, after `cancel` too, which is passed on.
async fn to_the_end<T>((mut told, asking): Waiting<T>, cancel: &CancelToken) -> Result<T, Fault> {
    let result = tokio::select! {
        result = &mut told => result,
        () = cancel.cancelled() => {
            asking.cancel();
            told.await
        }
    };
    drop(asking);
    result.unwrap_or_else(|_| Err(silent()))
}

fn silent() -> Fault {
    bad("the call ended without a word")
}

/// An answer of the other side, freed when it is dropped.
struct Received {
    ptr: *const RickAnswer,
    raw: Option<RickAnswer>,
}

impl Received {
    fn read<T>(
        &self,
        link: &Arc<Link>,
        keys: &'static [Key],
        read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let array = self.raw.map_or(RickArray::zero(), |raw| raw.args);
        // SAFETY: the arguments of the answer, which is freed after this.
        let args = unsafe { Args::take(link, array, keys) }?;
        read(args)
    }
}

impl Drop for Received {
    fn drop(&mut self) {
        if let Some(free) = self.raw.and_then(|raw| raw.free) {
            // SAFETY: the function that came with the answer, called once.
            unsafe { free(self.ptr) };
        }
    }
}

/// A call this side started and still wants to hear of. Dropping it cancels
/// the call; the events that still come are thrown away.
#[must_use = "dropping it cancels the call"]
pub struct Asking {
    link: Arc<Link>,
    number: u64,
}

impl Asking {
    /// Lets the call send `items` more.
    pub fn more(&self, items: u64) {
        if let Ok(theirs) = self.link.theirs() {
            // SAFETY: the function the other side gave for this.
            unsafe { (theirs.credit)(theirs.ptr, self.number, items) }
        }
    }

    /// Asks the call to end; its last event still comes and is heard.
    pub fn cancel(&self) {
        if let Ok(theirs) = self.link.theirs() {
            // SAFETY: the function the other side gave for this.
            unsafe { (theirs.cancel)(theirs.ptr, self.number) }
        }
    }

    /// Goes on listening to the call until it ends by itself.
    pub fn detach(self) {
        std::mem::forget(self);
    }

    /// Whether the call has not ended.
    #[must_use]
    pub fn runs(&self) -> bool {
        lock(&self.link.asked).contains_key(&self.number)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let hear = match lock(&self.link.asked).get_mut(&self.number) {
            Some(asked) => asked.hear.take(),
            None => return,
        };
        drop(hear);
        self.cancel();
    }
}

/// Runs `task` on this side's own pools; what a host answers `run` with.
///
/// # Errors
///
/// The task, for a pool this side does not know.
pub fn run_here(on: u32, task: Task) -> Result<(), Task> {
    match on {
        pool::BLOCKING => {
            ext::runtime::handle().spawn_blocking(task);
        }
        pool::COMPUTE => ext::runtime::compute::pool().spawn(task),
        _ => return Err(task),
    }
    Ok(())
}
