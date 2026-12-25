//! Bytes with an owner.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// Bytes that belong to whatever holds them: a vector, a mapped file, a
/// video frame of a decoder, memory of a plugin with an allocator of its
/// own. Pixels and pictures travel in it, so nobody copies them only to own
/// them. A clone shares the bytes.
///
/// ```
/// use ext::Buffer;
///
/// let pixels = Buffer::from(vec![0u8, 0, 0, 255]);
/// assert_eq!(pixels.len(), 4);
/// assert_eq!(pixels, pixels.clone());
///
/// // Anything that can show its bytes may own them.
/// struct Mapped(Box<[u8]>);
/// impl AsRef<[u8]> for Mapped {
///     fn as_ref(&self) -> &[u8] {
///         &self.0
///     }
/// }
/// assert_eq!(Buffer::new(Mapped(Box::new([7]))).first(), Some(&7));
/// ```
#[derive(Clone)]
pub struct Buffer(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl Buffer {
    /// The bytes `owner` shows, which stay where they are until the last
    /// clone is dropped. `owner` has to show the same bytes every time.
    pub fn new(owner: impl AsRef<[u8]> + Send + Sync + 'static) -> Self {
        Self(Arc::new(owner))
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new([])
    }
}

impl Deref for Buffer {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

impl AsRef<[u8]> for Buffer {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl From<Vec<u8>> for Buffer {
    fn from(bytes: Vec<u8>) -> Self {
        Self::new(bytes)
    }
}

impl From<Arc<[u8]>> for Buffer {
    fn from(bytes: Arc<[u8]>) -> Self {
        Self::new(bytes)
    }
}

impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Buffer {}

impl fmt::Debug for Buffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Buffer({} bytes)", self.len())
    }
}
