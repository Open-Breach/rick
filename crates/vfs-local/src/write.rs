//! The writer `open_write` hands out: what it writes is under its name, in
//! place of another file or not, once the writer is shut down, and nowhere
//! when it is dropped before.

use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use platform::fs::NewFile;
use tokio::io::AsyncWrite;
use tokio::task::JoinHandle;

pub(crate) struct Writer {
    /// Before `new`, so the file is closed when the other goes: a dropped
    /// writer removes what it wrote.
    file: Option<tokio::fs::File>,
    new: Option<NewFile>,
    placing: Option<JoinHandle<io::Result<()>>>,
}

impl Writer {
    /// Blocks: creates the file.
    pub(crate) fn create(to: &Path, overwrite: bool) -> io::Result<Self> {
        let (file, new) = NewFile::create(to, overwrite)?;
        Ok(Self {
            file: Some(tokio::fs::File::from_std(file)),
            new: Some(new),
            placing: None,
        })
    }

    fn open(&mut self) -> io::Result<Pin<&mut tokio::fs::File>> {
        match self.file.as_mut() {
            Some(file) => Ok(Pin::new(file)),
            None => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        }
    }
}

impl AsyncWrite for Writer {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.open()?.poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.file.as_mut() {
            Some(file) => Pin::new(file).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.file.is_some() {
            ready!(self.open()?.poll_shutdown(cx))?;
            let file = self.file.take().map(tokio::fs::File::try_into_std);
            if let (Some(Ok(file)), Some(new)) = (file, self.new.take()) {
                self.placing = Some(runtime::handle().spawn_blocking(move || new.place(file)));
            } else {
                return Poll::Ready(Err(io::Error::other("the file is still being written")));
            }
        }
        let Some(placing) = self.placing.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let placed = ready!(Pin::new(placing).poll(cx));
        self.placing = None;
        Poll::Ready(placed.unwrap_or_else(|join| Err(io::Error::other(join))))
    }
}
