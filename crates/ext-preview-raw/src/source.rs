//! Reads the parts of a file that are asked for, wherever it lies.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;

use ext::{Capabilities, Provider, ReadHandle, t};
use tokio::io::AsyncReadExt as _;
use types::{CancelToken, Error, Location};

/// What is read at once for a few bytes of a header: what follows them is
/// mostly asked for next.
const CHUNK: usize = 32 * 1024;

/// How many chunks the headers of one file may take. Real files take fewer
/// than ten; the limit bounds the time a made-up one can cost.
const MAX_CHUNKS: usize = 128;

/// How far into a file without ranged reads a preview goes. All of it up to
/// there is held in memory.
const MAX_PREFIX: usize = 512 * 1024 * 1024;

/// How the file is reached.
enum Access {
    /// A file on this machine.
    File(PathBuf),
    /// A provider that opens a file at any place.
    Ranged,
    /// Any other provider: from the start up to the last byte needed, once.
    Prefix(Vec<u8>, Option<ReadHandle>),
}

/// A file and what was read of it. Every method blocks, so it belongs on a
/// worker thread.
pub(crate) struct Source {
    provider: Arc<dyn Provider>,
    loc: Location,
    cancel: CancelToken,
    /// The file's name, which is not always the last part of its path: the
    /// trash keeps a second file of the same name under another one.
    name: String,
    access: Access,
    /// The size, `u64::MAX` where the provider does not know it.
    size: u64,
    chunks: Vec<(u64, Vec<u8>)>,
}

impl Source {
    /// The file at `loc`, of which nothing is read yet.
    pub(crate) async fn new(
        provider: Arc<dyn Provider>,
        loc: Location,
        cancel: CancelToken,
    ) -> Result<Self, Error> {
        let entry = provider.stat(&loc).await?;
        let access = if let Some(path) = provider.local_path(&loc) {
            Access::File(path)
        } else if provider.capabilities(&loc).contains(Capabilities::SEEK) {
            Access::Ranged
        } else {
            Access::Prefix(Vec::new(), None)
        };
        Ok(Self {
            provider,
            loc,
            cancel,
            name: entry.name,
            access,
            size: entry.size.unwrap_or(u64::MAX),
            chunks: Vec::new(),
        })
    }

    /// The name of the file, as its folder shows it.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// What stops the reading of the file, and the work on it.
    pub(crate) fn cancel(&self) -> &CancelToken {
        &self.cancel
    }

    /// The size of the file, `u64::MAX` when unknown.
    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// A few bytes of a header, at most [`CHUNK`]; `None` where the file
    /// ends before them, or where its headers are spread over more places
    /// than those of a real file.
    pub(crate) fn header(&mut self, at: u64, len: usize) -> Result<Option<Vec<u8>>, Error> {
        let known = self.chunks.iter().rev().find_map(|(start, bytes)| {
            let from = usize::try_from(at.checked_sub(*start)?).ok()?;
            Some(bytes.get(from..from.checked_add(len)?)?.to_vec())
        });
        if known.is_some() || len > CHUNK || self.chunks.len() >= MAX_CHUNKS {
            return Ok(known);
        }
        let bytes = self.read(at, CHUNK)?;
        let wanted = bytes.get(..len).map(<[u8]>::to_vec);
        self.chunks.push((at, bytes));
        Ok(wanted)
    }

    /// The `len` bytes from `at` on, fewer where the file ends before.
    pub(crate) fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, Error> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let left = usize::try_from(self.size.saturating_sub(at)).unwrap_or(usize::MAX);
        let len = len.min(left);
        if len == 0 {
            return Ok(Vec::new());
        }
        let (provider, loc) = (Arc::clone(&self.provider), self.loc.clone());
        match &mut self.access {
            Access::File(path) => {
                let mut file = std::fs::File::open(path).map_err(Error::from_io)?;
                file.seek(SeekFrom::Start(at)).map_err(Error::from_io)?;
                let mut bytes = Vec::new();
                while bytes.len() < len {
                    if self.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let piece = (len - bytes.len()).min(1024 * 1024) as u64;
                    let read = (&mut file).take(piece).read_to_end(&mut bytes);
                    if read.map_err(Error::from_io)? == 0 {
                        break;
                    }
                }
                Ok(bytes)
            }
            Access::Ranged => wait(&self.cancel, async move {
                let mut reader = provider.open_read_at(&loc, at).await?;
                let mut bytes = Vec::new();
                fill(&mut reader, &mut bytes, len).await?;
                Ok(bytes)
            }),
            Access::Prefix(bytes, reader) => {
                let end = usize::try_from(at)
                    .ok()
                    .and_then(|at| at.checked_add(len))
                    .filter(|end| *end <= MAX_PREFIX)
                    .ok_or_else(|| {
                        Error::Unsupported(ext::i18n::label(t!("preview-raw-file-too-large")))
                    })?;
                if bytes.len() < end {
                    wait(&self.cancel, async {
                        let mut from = match reader.take() {
                            Some(reader) => reader,
                            None => provider.open_read_at(&loc, bytes.len() as u64).await?,
                        };
                        fill(&mut from, bytes, end).await?;
                        *reader = Some(from);
                        Ok(())
                    })?;
                }
                let start = bytes.len().min(end - len);
                Ok(bytes[start..bytes.len().min(end)].to_vec())
            }
        }
    }

    /// Closes the file and forgets the headers, until the next read.
    pub(crate) fn rest(&mut self) {
        self.chunks = Vec::new();
        if let Access::Prefix(_, reader) = &mut self.access {
            *reader = None;
        }
    }
}

/// Reads on until there are `len` bytes, or the file ends.
async fn fill(reader: &mut ReadHandle, bytes: &mut Vec<u8>, len: usize) -> Result<(), Error> {
    let mut buffer = vec![0; 64 * 1024];
    while bytes.len() < len {
        let piece = buffer.len().min(len - bytes.len());
        let read = reader.read(&mut buffer[..piece]).await;
        let read = read.map_err(Error::from_io)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    Ok(())
}

/// Waits for `work` on this worker thread, or for the cancel.
fn wait<T>(cancel: &CancelToken, work: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    ext::runtime::handle().block_on(async {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(Error::Cancelled),
            done = work => done,
        }
    })
}
