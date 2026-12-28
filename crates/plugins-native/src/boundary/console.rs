//! A plugin's terminals.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{Console, ConsoleWaker, Screen};
use platform::paths::to_path;
use plugin_abi::contract::{CONSOLE_FOREGROUND, CONSOLE_RESIZE, CONSOLE_SCREEN, CONSOLE_WRITE};
use plugin_abi::convert::ConsoleState;
use plugin_abi::link::Remote;

/// Counts the changes the plugin tells of.
#[derive(Default)]
struct Changes {
    count: AtomicU64,
    waker: Mutex<Option<ConsoleWaker>>,
}

/// The terminal as it was asked for last.
struct Shown {
    /// The count of changes before that.
    at: u64,
    back: usize,
    state: ConsoleState,
}

/// A terminal of a plugin.
pub(super) struct Terminal {
    remote: Remote,
    changes: Arc<Changes>,
    shown: Mutex<Option<Shown>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Terminal {
    pub(super) fn new(remote: Remote) -> Self {
        let changes = Arc::new(Changes::default());
        let told = Arc::clone(&changes);
        remote.on_change(Arc::new(move || {
            told.count.fetch_add(1, Ordering::AcqRel);
            let waker = lock(&told.waker).clone();
            if let Some(waker) = waker {
                waker();
            }
        }));
        Self {
            remote,
            changes,
            shown: Mutex::new(None),
        }
    }

    /// The terminal as it is now, `back` lines up; without a line, where it
    /// was looked at last. The plugin is asked only after a change.
    fn read<T>(&self, back: Option<usize>, of: impl FnOnce(&ConsoleState) -> T) -> Option<T> {
        let mut shown = lock(&self.shown);
        let at = self.changes.count.load(Ordering::Acquire);
        let back = back.or(shown.as_ref().map(|s| s.back)).unwrap_or_default();
        let same_place = shown.as_mut().filter(|s| s.back == back);
        if let Some(s) = &same_place
            && s.at == at
        {
            return Some(of(&s.state));
        }
        let last = same_place.as_ref().map(|s| s.state.number);
        let state = self.remote.call(
            &CONSOLE_SCREEN,
            |args| {
                args.uint("back", back as u64);
                if let Some(last) = last {
                    args.uint("last", last);
                }
            },
            |mut answer| {
                let given = answer.given("screen");
                given.then(|| answer.console("screen")).transpose()
            },
        );
        match (state, same_place) {
            (Ok(Some(state)), _) => *shown = Some(Shown { at, back, state }),
            (Ok(None), Some(same)) => same.at = at,
            (Ok(None), None) => return None,
            (Err(fault), _) => {
                tracing::warn!(%fault, "a terminal does not answer");
                return None;
            }
        }
        shown.as_ref().map(|s| of(&s.state))
    }
}

impl Console for Terminal {
    fn title(&self) -> String {
        self.read(None, |s| s.title.clone()).unwrap_or_default()
    }

    fn screen(&self, scrolled_back: usize) -> Screen {
        self.read(Some(scrolled_back), |s| s.screen.clone())
            .unwrap_or_else(|| Screen {
                cols: 0,
                rows: 0,
                cells: Vec::new(),
                cursor: None,
                scrollback: 0,
                application_cursor: false,
            })
    }

    fn write(&self, bytes: &[u8]) {
        let _ = self.remote.call(
            &CONSOLE_WRITE,
            |args| args.raw_bytes("bytes", bytes),
            |_| Ok(()),
        );
    }

    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.remote.call(
            &CONSOLE_RESIZE,
            |args| {
                args.uint("cols", cols.into());
                args.uint("rows", rows.into());
            },
            |_| Ok(()),
        );
    }

    fn exit_status(&self) -> Option<i32> {
        self.read(None, |s| s.exit_status).flatten()
    }

    fn set_waker(&self, waker: ConsoleWaker) {
        *lock(&self.changes.waker) = Some(waker);
    }

    fn generation(&self) -> u64 {
        self.changes.count.load(Ordering::Acquire)
    }

    fn cwd(&self) -> Option<PathBuf> {
        let cwd = self.read(None, |s| s.cwd.clone()).flatten()?;
        to_path(&cwd).ok()
    }

    fn foreground_job(&self) -> Option<bool> {
        // Asked each time: it changes without the screen.
        let busy = self.remote.call(
            &CONSOLE_FOREGROUND,
            |_| {},
            |answer| Ok(answer.given("busy").then(|| answer.bool("busy"))),
        );
        busy.unwrap_or(None)
    }
}
