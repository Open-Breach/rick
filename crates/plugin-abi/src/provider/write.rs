//! What changes something at a provider: the calls that end with an entry,
//! those that say how far they are, and an open file that is written.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use ext::{Buffer, CopyOptions, Provider, WriteHandle, WriteOptions};
use tokio::io::{AsyncWrite, AsyncWriteExt as _};
use tokio::sync::Mutex;
use types::{CancelToken, Entry, Error};

use super::{MOST, io_error, unless};
use crate::args::{Args, Fault, Pack};
use crate::contract::{
    Call, PROVIDER_COPY, PROVIDER_CREATE_DIR, PROVIDER_LINK, PROVIDER_OPEN_WRITE, PROVIDER_REMOVE,
    PROVIDER_RENAME, PROVIDER_TRANSFER, WRITER_FINISH, WRITER_FLUSH, WRITER_WRITE,
};
use crate::link::{Object, Remote, Started};

/// Starts one of these calls on a provider of this side.
pub(super) fn start(
    provider: Arc<dyn Provider>,
    call: &'static Call,
    mut args: Args<'_>,
    started: Started,
) -> Result<(), Fault> {
    let entry = |end: &mut Pack<'_>, entry: Entry| end.own_entries("entry", vec![entry]);
    if call.name == PROVIDER_OPEN_WRITE.name {
        let at = args.location("at")?.clone();
        let options = WriteOptions {
            overwrite: args.bool("overwrite"),
        };
        let work = async move { provider.open_write(&at, options).await };
        started.answer_with(work, |end, writer| {
            end.object("writer", Arc::new(ServedWriter::new(writer)));
        });
    } else if call.name == PROVIDER_CREATE_DIR.name {
        let at = args.location("at")?.clone();
        started.answer_with(async move { provider.create_dir(&at).await }, entry);
    } else if call.name == PROVIDER_RENAME.name {
        let (from, to) = (args.location("from")?.clone(), args.location("to")?.clone());
        started.answer_with(async move { provider.rename(&from, &to).await }, entry);
    } else if call.name == PROVIDER_REMOVE.name {
        let (at, mode) = (args.location("at")?.clone(), args.named("mode")?);
        let work = async move { provider.remove(&at, mode).await };
        started.answer_with(work, |_, ()| {});
    } else if call.name == PROVIDER_LINK.name {
        let target = args.location("target")?.clone();
        let (at, kind) = (args.location("at")?.clone(), args.named("kind")?);
        let work = async move { provider.link(&target, &at, kind).await };
        started.answer_with(work, entry);
    } else if call.name == PROVIDER_COPY.name {
        let (from, to) = (args.location("from")?.clone(), args.location("to")?.clone());
        let options = CopyOptions {
            overwrite: args.bool("overwrite"),
        };
        let cancel = started.cancel().clone();
        started.answer_reporting(|progress| async move {
            provider.copy(&from, &to, options, progress, cancel).await
        });
    } else if call.name == PROVIDER_TRANSFER.name {
        let (to, mode) = (args.location("to")?.clone(), args.named("mode")?);
        let items = args.locations("items");
        let cancel = started.cancel().clone();
        started.answer_reporting(|progress| async move {
            provider.transfer(&items, &to, mode, progress, cancel).await
        });
    } else {
        return Err(Fault::UnknownCall);
    }
    Ok(())
}

/// A file of this side that is being written. The writer is taken out for
/// each call and put back when that went well: one that failed, or was
/// dropped in the middle, is given up and can never be finished.
struct ServedWriter(Arc<Mutex<Option<WriteHandle>>>);

impl ServedWriter {
    fn new(writer: WriteHandle) -> Self {
        Self(Arc::new(Mutex::new(Some(writer))))
    }
}

impl Object for ServedWriter {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        let slot = Arc::clone(&self.0);
        if call.name == WRITER_WRITE.name {
            let bytes = args.buffer("bytes")?;
            let work = async move {
                let mut slot = slot.lock().await;
                let mut writer = slot.take().ok_or_else(given_up)?;
                writer.write_all(&bytes).await.map_err(Error::Io)?;
                *slot = Some(writer);
                Ok(())
            };
            started.answer_with(work, |_, ()| {});
        } else if call.name == WRITER_FLUSH.name {
            let work = async move {
                let mut slot = slot.lock().await;
                let mut writer = slot.take().ok_or_else(given_up)?;
                writer.flush().await.map_err(Error::Io)?;
                *slot = Some(writer);
                Ok(())
            };
            started.answer_with(work, |_, ()| {});
        } else if call.name == WRITER_FINISH.name {
            let work = async move {
                let mut writer = slot.lock().await.take().ok_or_else(given_up)?;
                writer.shutdown().await.map_err(Error::Io)
            };
            started.answer_with(work, |_, ()| {});
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}

/// Not a broken pipe: that is a source that cannot be reached.
fn broken() -> io::Error {
    io::Error::other("the file was finished or given up")
}

fn given_up() -> Error {
    Error::Io(broken())
}

type Working = Pin<Box<dyn Future<Output = Result<(), Fault>> + Send>>;

/// What a file of the other side is about.
enum Now {
    /// Nothing: more can be written.
    Open,
    /// Bytes are on their way.
    Writes(Working),
    /// They are brought to where they go.
    Flushes(Working),
    /// It is being finished.
    Finishes(Working),
    /// It is there.
    Finished,
    /// It failed, and is given up.
    Failed,
}

/// A file of the other side that is being written. One write is on its way
/// at a time, and what comes meanwhile is held until it has ended, up to
/// [`MOST`] bytes: whoever writes waits for the other side then. As with
/// any writer that holds bytes back, an error is told by the next call.
pub(super) struct Writer {
    remote: Remote,
    cancel: CancelToken,
    held: Vec<u8>,
    /// Whether something was written since the last flush.
    dirty: bool,
    now: Now,
}

impl Writer {
    pub(super) fn new(remote: Remote, cancel: CancelToken) -> Self {
        Self {
            remote,
            cancel,
            held: Vec::new(),
            dirty: false,
            now: Now::Open,
        }
    }

    /// Makes a call of the writer's own; `bytes` are those to write.
    fn ask(&self, call: &'static Call, bytes: Option<Vec<u8>>) -> Working {
        let (remote, cancel) = (self.remote.clone(), self.cancel.clone());
        Box::pin(async move {
            let fill = |args: &mut Pack<'_>| {
                if let Some(bytes) = bytes {
                    args.buffer("bytes", Buffer::from(bytes));
                }
            };
            unless(&cancel, remote.ask(call, fill, |_| Ok(()))).await
        })
    }

    /// Goes on until nothing is on its way and nothing is held, or until
    /// that has to be waited for.
    fn poll_idle(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        loop {
            let (Now::Writes(work) | Now::Flushes(work) | Now::Finishes(work)) = &mut self.now
            else {
                if matches!(self.now, Now::Failed) {
                    return Poll::Ready(Err(broken()));
                }
                if self.held.is_empty() {
                    return Poll::Ready(Ok(()));
                }
                let bytes = std::mem::take(&mut self.held);
                self.now = Now::Writes(self.ask(&WRITER_WRITE, Some(bytes)));
                continue;
            };
            let result = ready!(work.as_mut().poll(cx));
            if let Err(fault) = result {
                self.now = Now::Failed;
                self.held = Vec::new();
                return Poll::Ready(Err(io_error(fault)));
            }
            self.now = match self.now {
                Now::Finishes(_) => Now::Finished,
                _ => Now::Open,
            };
        }
    }
}

impl AsyncWrite for Writer {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let idle = self.poll_idle(cx)?;
        if matches!(self.now, Now::Finishes(_) | Now::Finished) {
            return Poll::Ready(Err(broken()));
        }
        let room = MOST - self.held.len();
        if room == 0 {
            return Poll::Pending;
        }
        let part = &bytes[..bytes.len().min(room)];
        self.held.extend_from_slice(part);
        self.dirty = true;
        if idle.is_ready() {
            // It goes out now; how it ends is seen the next time.
            let _ = self.poll_idle(cx)?;
        }
        Poll::Ready(Ok(part.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        loop {
            ready!(self.poll_idle(cx))?;
            if !self.dirty {
                return Poll::Ready(Ok(()));
            }
            self.dirty = false;
            self.now = Now::Flushes(self.ask(&WRITER_FLUSH, None));
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        loop {
            ready!(self.poll_idle(cx))?;
            if matches!(self.now, Now::Finished) {
                return Poll::Ready(Ok(()));
            }
            self.dirty = false;
            self.now = Now::Finishes(self.ask(&WRITER_FINISH, None));
        }
    }
}
