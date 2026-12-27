//! `rick.toml` and `places.toml` as files the user edits: one that does
//! not parse is never written over by Rick's own doing, and never lost
//! when the user changes a setting all the same.
//!
//! A file that exists but could not be read is *unread* until it reads
//! again or a change of the user's replaced it. While `rick.toml` is
//! unread nothing Rick records by itself is written to it, and the first
//! change the user makes puts a copy beside it first,
//! `rick.toml.broken-<date>`.
//!
//! Both are written off the loop's thread; what is still waiting when Rick
//! exits is written by the exit, [`App::save_session`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ext::{ActionCtx, Invocation, Level, t};
use model::Place;
use runtime::mpsc;
use tracing::warn;
use types::{Error, Location, ProviderId};

use crate::{App, Event};

/// Why a file does not parse: where, and the parser's words.
#[derive(Debug, thiserror::Error)]
#[error("line {line}: {message}")]
pub(crate) struct NotParsed {
    /// The line the parser stopped at, from 1.
    line: usize,
    message: String,
}

/// The error of `text` that TOML did not take.
pub(crate) fn not_parsed(text: &str, error: &toml::de::Error) -> Error {
    let at = error.span().map_or(0, |span| span.start);
    let before = text.as_bytes().get(..at).unwrap_or(text.as_bytes());
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        NotParsed {
            line: before.split(|b| *b == b'\n').count(),
            message: error.message().trim().replace('\n', ", "),
        },
    ))
}

/// What is wrong with the file at `path` that could not be read: which
/// file, which line, and the parser's words.
pub(crate) fn wrong_with(path: &Path, error: &Error) -> String {
    let parse = match error {
        Error::Io(error) => error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<NotParsed>()),
        _ => None,
    };
    let path = path.display().to_string();
    match parse {
        Some(parse) => t!(
            "config-unread-line",
            path = path,
            line = parse.line,
            error = parse.message.clone()
        ),
        None => t!("config-unread", path = path, error = error.to_string()),
    }
}

/// The notice for the file at `path` that could not be read: `wrong`, as
/// [`wrong_with`] has it, and what Rick does instead.
pub(crate) fn unread_notice(path: &Path, wrong: &str, at_start: bool) -> Event {
    let then = if at_start {
        t!("config-unread-defaults")
    } else {
        t!("config-unread-kept")
    };
    Event::NotifyFile {
        level: Level::Warning,
        text: format!("{wrong}\n{then}"),
        path: path.to_path_buf(),
    }
}

/// What a saver is sent: the value, and whether the file it replaces is
/// one Rick has not read.
pub(crate) struct Save<T> {
    pub(crate) value: T,
    pub(crate) unread: bool,
}

/// How a configuration file is written.
pub(crate) struct Kind<T> {
    pub(crate) path: PathBuf,
    /// The file's text for a value.
    pub(crate) text: fn(&T) -> Result<String, Error>,
    /// Whether a text is a file Rick reads.
    pub(crate) parses: fn(&str) -> bool,
}

/// What the writer task and the exit share.
struct Shared<T> {
    kind: Kind<T>,
    /// The latest snapshot that is not written yet.
    pending: Mutex<Option<Save<T>>>,
    /// The text written last: what the file holds then is no edit to keep.
    /// Locked from before a snapshot is taken until it is on the disk, so
    /// two writes land in the order they were sent.
    written: Mutex<Option<String>>,
    done: Box<dyn Fn(Result<Option<PathBuf>, Error>) + Send + Sync>,
}

impl<T> Shared<T> {
    /// Writes what is pending, if anything is, on the caller's thread.
    fn write_pending(&self) {
        let result = {
            let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
            let pending = self
                .pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let Some(save) = pending else {
                return;
            };
            write(&self.kind, &save, &mut written)
        };
        if let Err(error) = &result {
            warn!(%error, path = %self.kind.path.display(), "configuration file not saved");
        }
        (self.done)(result);
    }
}

/// Saves the snapshots sent to it, off the caller's thread; only the latest
/// of a burst is written. A file Rick has not read, or that does not parse
/// any more, is copied beside itself first.
pub(crate) struct Saver<T> {
    wake: mpsc::UnboundedSender<()>,
    shared: Arc<Shared<T>>,
}

impl<T: Send + 'static> Saver<T> {
    /// Starts the writer; `done` is told how each write ended, with the
    /// copy it made.
    pub(crate) fn new(
        kind: Kind<T>,
        done: impl Fn(Result<Option<PathBuf>, Error>) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            kind,
            pending: Mutex::new(None),
            written: Mutex::new(None),
            done: Box::new(done),
        });
        let (wake, mut woken) = mpsc::unbounded_channel::<()>();
        let task = Arc::clone(&shared);
        runtime::handle().spawn(async move {
            while woken.recv().await.is_some() {
                // One write covers every snapshot sent so far.
                while woken.try_recv().is_ok() {}
                let shared = Arc::clone(&task);
                if let Err(join) = runtime::handle()
                    .spawn_blocking(move || shared.write_pending())
                    .await
                {
                    warn!(error = %join, path = %task.kind.path.display(), "configuration file not saved");
                    (task.done)(Err(Error::Io(std::io::Error::other(join))));
                }
            }
        });
        Self { wake, shared }
    }

    /// Queues a snapshot in place of one that is not written yet.
    pub(crate) fn send(&self, save: Save<T>) {
        {
            let mut pending = self
                .shared
                .pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let unread = pending.as_ref().is_some_and(|older| older.unread);
            *pending = Some(Save {
                unread: save.unread || unread,
                ..save
            });
        }
        // The task lives as long as the runtime; a closed channel means the
        // process is going down.
        let _ = self.wake.send(());
    }

    /// Writes the snapshot that is still waiting, on the caller's thread,
    /// after a write that is under way; without one it writes nothing. A
    /// write that failed is not tried again: the user may have repaired the
    /// file since.
    pub(crate) fn flush(&self) {
        self.shared.write_pending();
    }
}

/// Writes one snapshot; the copy made of the file it replaced, if any. A
/// file that cannot be copied is not replaced.
fn write<T>(
    kind: &Kind<T>,
    save: &Save<T>,
    written: &mut Option<String>,
) -> Result<Option<PathBuf>, Error> {
    let text = (kind.text)(&save.value)?;
    let kept = match std::fs::read(&kind.path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(Error::from_io(error)),
        Ok(bytes) => {
            let ours = written
                .as_ref()
                .is_some_and(|written| written.as_bytes() == bytes);
            let read = !save.unread && std::str::from_utf8(&bytes).is_ok_and(|t| (kind.parses)(t));
            if ours || read {
                None
            } else {
                Some(keep(&kind.path, &bytes, SystemTime::now())?)
            }
        }
    };
    crate::session::write_atomically(&kind.path, &text)?;
    *written = Some(text);
    Ok(kept)
}

/// Copies the file at `path`, which holds `bytes`, beside itself as
/// `<name>.broken-<date>`, with a number behind it where that name is
/// taken by another content.
fn keep(path: &Path, bytes: &[u8], now: SystemTime) -> Result<PathBuf, Error> {
    let time = platform::iso8601(now);
    let day = time.get(..10).unwrap_or(&time);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".broken-{day}"));
    let mut copy = path.with_file_name(&name);
    let mut number = 2;
    while copy.symlink_metadata().is_ok() {
        if std::fs::read(&copy).is_ok_and(|held| held == bytes) {
            return Ok(copy);
        }
        let mut numbered = name.clone();
        numbered.push(format!("-{number}"));
        copy = path.with_file_name(numbered);
        number += 1;
    }
    std::fs::copy(path, &copy).map_err(Error::from_io)?;
    Ok(copy)
}

impl App {
    /// The file at `path` could not be read: nothing Rick records by
    /// itself is written to it from here on, and the user is told, once
    /// for each thing that is wrong with it.
    pub(crate) fn config_unread(&mut self, path: &Path, error: &Error, events: &mut Vec<Event>) {
        warn!(%error, path = %path.display(), "configuration file not read");
        let wrong = wrong_with(path, error);
        if self.unread.get(path) == Some(&wrong) {
            return;
        }
        events.push(unread_notice(path, &wrong, false));
        self.unread.insert(path.to_path_buf(), wrong);
    }

    /// The file at `path` is one Rick reads: saving goes on as usual.
    pub(crate) fn config_readable(&mut self, path: &Path, events: &mut Vec<Event>) {
        if self.unread.remove(path).is_some() {
            events.push(Event::FileReadable(path.to_path_buf()));
        }
    }

    /// A write of the file at `path` ended.
    pub(crate) fn config_saved(
        &mut self,
        path: &Path,
        result: Result<Option<PathBuf>, Error>,
        events: &mut Vec<Event>,
    ) {
        match result {
            Ok(kept) => {
                self.config_readable(path, events);
                if let Some(copy) = kept {
                    let name = |path: &Path| {
                        path.file_name()
                            .map_or_default(|name| name.to_string_lossy().into_owned())
                    };
                    events.push(Event::NotifyFile {
                        level: Level::Info,
                        text: t!("config-kept", name = name(path), copy = name(&copy)),
                        path: copy,
                    });
                }
            }
            // The user changed a setting and the file they are repairing
            // is still as it was.
            Err(error) if self.unread.contains_key(path) => events.push(Event::Notify {
                level: Level::Error,
                text: t!(
                    "config-not-saved",
                    path = path.display().to_string(),
                    error = error.to_string()
                ),
            }),
            Err(_) => {}
        }
    }

    /// `places.toml` changed on the disk. The list of the running Rick is
    /// what counts, except while the file could not be read: once it can
    /// be, it is the list.
    pub(crate) fn places_changed(
        &mut self,
        result: Result<Option<Vec<Place>>, Error>,
        events: &mut Vec<Event>,
    ) {
        let path = self.places_path.clone();
        if !self.unread.contains_key(&path) {
            return;
        }
        match result {
            // Emptied by an editor that is about to write it, as likely as
            // not: taken for the list, the next change would replace what
            // is written then.
            Ok(Some(places)) if places.is_empty() => {}
            Ok(places) => {
                if let Some(places) = places {
                    self.model.set_places(places);
                }
                self.config_readable(&path, events);
            }
            Err(error) => self.config_unread(&path, &error, events),
        }
    }

    /// Opens a file of the machine in the editor, as *Open in editor*
    /// does.
    pub(crate) fn edit_file(&mut self, path: &Path, events: &mut Vec<Event>) {
        let vpath = platform::paths::from_path(path);
        let entry = match vfs_local::entry_at(path, &vpath) {
            Ok(entry) => entry,
            Err(error) => {
                events.push(Event::Notify {
                    level: Level::Error,
                    text: format!("{}: {}", path.display(), Error::from_io(error)),
                });
                return;
            }
        };
        let folder = path.parent().unwrap_or(path);
        let ctx = ActionCtx {
            pane: self.model.focused,
            location: Location::new(ProviderId::LOCAL, platform::paths::from_path(folder)),
            selection: vec![entry],
            invoked_from: Invocation::Shortcut,
            other: None,
        };
        self.run(ext::ActionId("core.open_in_editor"), ctx, events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(path: &Path) -> Kind<String> {
        Kind {
            path: path.to_path_buf(),
            text: |value| Ok(value.clone()),
            parses: |text| text.parse::<toml::Table>().is_ok(),
        }
    }

    fn save(value: &str, unread: bool) -> Save<String> {
        Save {
            value: value.to_owned(),
            unread,
        }
    }

    #[test]
    fn the_line_of_an_error_is_the_line_of_the_file() {
        ext::i18n::add_bundled("en", crate::LOCALE_EN);
        let text = "a = 1\nb = 2\nc = \nd = 4\n";
        let Err(error) = text.parse::<toml::Table>() else {
            panic!("parsed")
        };
        let said = wrong_with(Path::new("/cfg/rick.toml"), &not_parsed(text, &error));
        assert!(said.contains("rick.toml"), "{said}");
        assert!(said.contains("line 3"), "{said}");
    }

    #[test]
    fn a_file_that_was_not_read_is_copied_before_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("rick.toml");
        let kind = kind(&path);
        let mut last = None;
        let put = |text: &str| std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let mut run = |value: &str, unread: bool| {
            write(&kind, &save(value, unread), &mut last).unwrap_or_else(|e| panic!("{e}"))
        };

        // Nothing there, and a file that reads: no copy.
        assert_eq!(run("a = 1", false), None);
        put("a = 2");
        assert_eq!(run("a = 3", false), None);

        // One that does not parse: a copy with the day in its name.
        put("a = ");
        let first = run("a = 4", false).unwrap_or_else(|| panic!("no copy"));
        let day = platform::iso8601(SystemTime::now());
        assert_eq!(
            first.file_name().and_then(|n| n.to_str()),
            Some(format!("rick.toml.broken-{}", &day[..10]).as_str())
        );
        assert_eq!(read(&first), "a = ");
        assert_eq!(read(&path), "a = 4");

        // What Rick wrote itself is not kept, whatever it is told.
        assert_eq!(run("a = 5", true), None);
        // One Rick has not read is, though it parses by now; and a second
        // copy of the day does not replace the first.
        put("a = 6");
        let second = run("a = 7", true).unwrap_or_else(|| panic!("no copy"));
        assert_ne!(second, first);
        assert_eq!(
            (read(&first), read(&second)),
            ("a = ".into(), "a = 6".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_copied_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // A folder where the file should be: neither read nor copied.
        let path = dir.path().join("rick.toml");
        std::fs::create_dir(&path).unwrap_or_else(|e| panic!("{e}"));
        assert!(write(&kind(&path), &save("a = 1", true), &mut None).is_err());
        assert!(path.is_dir());
    }
}
