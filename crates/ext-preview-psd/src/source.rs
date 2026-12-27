//! Where the bytes come from: the file on the disk, of which only the parts
//! that are wanted are read, or the whole of a file that is elsewhere.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use types::CancelToken;

use crate::error::PsdError;

/// The file. It is opened anew for every picture, so a preview keeps no
/// file open.
#[derive(Debug, Clone)]
pub(crate) enum Source {
    /// A file on this machine, as it was when it was opened first.
    Disk {
        path: PathBuf,
        len: u64,
        modified: Option<SystemTime>,
    },
    /// The bytes of a file on another provider.
    Memory(Held),
}

/// Bytes that are shared and were not copied for it: an `Arc<[u8]>` would
/// have to, and the file can be large.
#[derive(Debug, Clone)]
pub(crate) struct Held(Arc<Vec<u8>>);

impl From<Vec<u8>> for Held {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }
}

impl AsRef<[u8]> for Held {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// What a file and bytes in memory have in common.
trait Bytes: Read + Seek + Send {}
impl<T: Read + Seek + Send> Bytes for T {}

impl Source {
    pub fn disk(path: PathBuf) -> Result<Self, PsdError> {
        let meta = std::fs::metadata(&path)?;
        Ok(Self::Disk {
            path,
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::Disk { len, .. } => *len,
            Self::Memory(bytes) => bytes.as_ref().len() as u64,
        }
    }

    /// Opens it at its start. A file that is not the same any more is an
    /// error: what was read of it before would not fit.
    pub fn open(&self, cancel: &CancelToken) -> Result<Input, PsdError> {
        let inner: Box<dyn Bytes> = match self {
            Self::Disk {
                path,
                len,
                modified,
            } => {
                let file = File::open(path)?;
                let meta = file.metadata()?;
                if meta.len() != *len || meta.modified().ok() != *modified {
                    return Err(PsdError::Changed);
                }
                Box::new(file)
            }
            Self::Memory(bytes) => Box::new(Cursor::new(bytes.clone())),
        };
        Ok(Input {
            inner: BufReader::new(inner),
            at: 0,
            len: self.len(),
            cancel: cancel.clone(),
        })
    }
}

/// The open file: big-endian numbers, and a place in it that never leaves
/// it.
pub(crate) struct Input {
    inner: BufReader<Box<dyn Bytes>>,
    at: u64,
    len: u64,
    cancel: CancelToken,
}

impl Input {
    pub fn at(&self) -> u64 {
        self.at
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// An error once the picture is not wanted any more.
    pub fn wanted(&self) -> Result<(), PsdError> {
        if self.cancel.is_cancelled() {
            Err(PsdError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Goes to `to`, at most the end of the file.
    pub fn seek(&mut self, to: u64) -> Result<(), PsdError> {
        if to > self.len {
            return Err(PsdError::Damaged);
        }
        // Within what is buffered this reads nothing.
        match i64::try_from(i128::from(to) - i128::from(self.at)) {
            Ok(by) => self.inner.seek_relative(by)?,
            Err(_) => {
                self.inner.seek(SeekFrom::Start(to))?;
            }
        }
        self.at = to;
        Ok(())
    }

    pub fn read(&mut self, into: &mut [u8]) -> Result<(), PsdError> {
        self.inner.read_exact(into)?;
        self.at += into.len() as u64;
        Ok(())
    }

    /// The next `len` bytes; the caller bounds `len`.
    pub fn bytes(&mut self, len: usize) -> Result<Vec<u8>, PsdError> {
        if len as u64 > self.len - self.at {
            return Err(PsdError::Damaged);
        }
        let mut bytes = vec![0; len];
        self.read(&mut bytes)?;
        Ok(bytes)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], PsdError> {
        let mut bytes = [0; N];
        self.read(&mut bytes)?;
        Ok(bytes)
    }

    pub fn u8(&mut self) -> Result<u8, PsdError> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16, PsdError> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, PsdError> {
        self.array().map(u32::from_be_bytes)
    }

    /// A length: 8 bytes where `long`, else 4.
    pub fn length(&mut self, long: bool) -> Result<u64, PsdError> {
        if long {
            self.array().map(u64::from_be_bytes)
        } else {
            self.u32().map(u64::from)
        }
    }

    /// Where a part ends that starts here and is `len` long; an error for
    /// one that goes on after `end`.
    pub fn end_of(&self, len: u64, end: u64) -> Result<u64, PsdError> {
        self.at
            .checked_add(len)
            .filter(|to| *to <= end)
            .ok_or(PsdError::Damaged)
    }
}
