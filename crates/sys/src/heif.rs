//! `libheif` (LGPL), found on the user's machine and loaded with
//! `libloading`, for the HEIC photos the preview plugin shows. Every
//! `unsafe` of the binding lives here, behind a safe API: [`Heif::load`]
//! binds a library file, [`Heif::open`] reads a photo from memory, and a
//! [`Photo`] gives its size, its EXIF block, its small pictures and its
//! pixels. Nothing here knows Rick's types; the plugin maps the errors.
//!
//! The library turns, mirrors and crops a photo as its container says, so
//! every size and every pixel here is of the upright picture.
//!
//! Photos are coded in HEVC, whose decoder is a part of its own: some
//! distributions package it apart from the library, and without it the
//! library loads and opens a photo, but cannot decode it
//! ([`Heif::decodes_hevc`]).

use std::ffi::{CStr, OsStr, c_char, c_int, c_void};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};

use libloading::Library;

/// The names the library's file has on this platform.
pub const LIBRARY_FILES: &[&str] = if cfg!(windows) {
    &["heif.dll", "libheif.dll", "libheif-1.dll"]
} else if cfg!(target_os = "macos") {
    &["libheif.1.dylib", "libheif.dylib"]
} else {
    &["libheif.so.1", "libheif.so"]
};

/// Where the platform's usual installations put the library, in the order
/// they are tried.
#[must_use]
pub fn usual_locations() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    let dirs: Vec<PathBuf> = [
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/usr/local/lib64",
        "/usr/local/lib",
    ]
    .map(PathBuf::from)
    .into();
    #[cfg(target_os = "macos")]
    let dirs: Vec<PathBuf> = ["/opt/homebrew/lib", "/usr/local/lib", "/opt/local/lib"]
        .map(PathBuf::from)
        .into();
    #[cfg(windows)]
    let dirs: Vec<PathBuf> = [r"C:\msys64\ucrt64\bin", r"C:\msys64\mingw64\bin"]
        .map(PathBuf::from)
        .into();
    dirs.iter()
        .flat_map(|dir| LIBRARY_FILES.iter().map(|file| dir.join(file)))
        .collect()
}

/// Why the library or a photo could not be used.
#[derive(Debug, thiserror::Error)]
pub enum HeifError {
    /// The file could not be loaded as a library.
    #[error("{path}: {source}")]
    Load {
        /// The library file.
        path: PathBuf,
        /// What the loader said.
        #[source]
        source: libloading::Error,
    },
    /// The library lacks a function every version Rick can use has.
    #[error("{path} is not libheif, or too old: no `{symbol}`")]
    NotHeif {
        /// The library file.
        path: PathBuf,
        /// The missing function.
        symbol: &'static str,
    },
    /// Another libheif is in memory, and no second one is loaded beside it.
    #[error("{path}: another libheif is loaded")]
    Second {
        /// The library file.
        path: PathBuf,
    },
    /// The library cannot decode how the photo is coded.
    #[error("libheif: {0}")]
    NoDecoder(String),
    /// The file ends too early, or the coded picture is damaged.
    #[error("libheif: {0}")]
    Damaged(String),
    /// This version of the library does not read the photo, which need not
    /// be the photo's fault: 1.15 refuses what an iPhone writes from
    /// iOS 18 on.
    #[error("libheif {version}: {reason}")]
    Unread {
        /// The library's version.
        version: String,
        /// What the library said.
        reason: String,
    },
    /// Decoding the picture, of this width and height, would take too much
    /// memory.
    #[error("the picture is too large: {} × {}", .0.0, .0.1)]
    TooLarge((u32, u32)),
}

/// `heif_error`, which every fallible call returns by value.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

const INVALID_INPUT: c_int = 2;
const END_OF_DATA: c_int = 100;
const NO_META_BOX: c_int = 104;
const UNSUPPORTED_FILE_TYPE: c_int = 3;
const UNSUPPORTED_FEATURE: c_int = 4;
const DECODER_PLUGIN_ERROR: c_int = 7;
const PLUGIN_LOADING_ERROR: c_int = 11;
const UNSUPPORTED_CODEC: c_int = 3000;

const COMPRESSION_HEVC: c_int = 1;
const COLORSPACE_RGB: c_int = 1;
const CHROMA_INTERLEAVED_RGBA: c_int = 11;
const CHANNEL_INTERLEAVED: c_int = 10;

/// The start of `heif_decoding_options`, which the library allocates and
/// lets grow at its end; `version` says how far it goes.
#[repr(C)]
struct DecodingOptions {
    version: u8,
    ignore_transformations: u8,
    progress: [*const c_void; 4],
    /// From version 2 on.
    convert_hdr_to_8bit: u8,
}

/// The library's own types, only ever behind a pointer.
#[repr(C)]
struct RawContext {
    _opaque: [u8; 0],
}
#[repr(C)]
struct RawHandle {
    _opaque: [u8; 0],
}
#[repr(C)]
struct RawImage {
    _opaque: [u8; 0],
}

/// Declares the functions of the library that are used, and how they are
/// looked up.
macro_rules! functions {
    ($($name:ident: $symbol:literal = fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Functions {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Functions {
            /// Looks all of them up.
            ///
            /// # Safety
            ///
            /// The library is libheif where it has a function of that name.
            unsafe fn of(library: &Library) -> Result<Self, &'static str> {
                Ok(Self {
                    $($name: {
                        // SAFETY: the type is the one `heif.h` declares for
                        // the function, unchanged from 1.12 on.
                        let found = unsafe {
                            library.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                                concat!($symbol, "\0").as_bytes(),
                            )
                        };
                        *found.map_err(|_| $symbol)?
                    },)*
                })
            }
        }
    };
}

functions! {
    version: "heif_get_version_number" = fn() -> u32;
    have_decoder: "heif_have_decoder_for_format" = fn(c_int) -> c_int;
    context_alloc: "heif_context_alloc" = fn() -> *mut RawContext;
    context_free: "heif_context_free" = fn(*mut RawContext);
    context_read: "heif_context_read_from_memory_without_copy"
        = fn(*mut RawContext, *const c_void, usize, *const c_void) -> RawError;
    primary: "heif_context_get_primary_image_handle"
        = fn(*mut RawContext, *mut *mut RawHandle) -> RawError;
    handle_release: "heif_image_handle_release" = fn(*const RawHandle);
    handle_width: "heif_image_handle_get_width" = fn(*const RawHandle) -> c_int;
    handle_height: "heif_image_handle_get_height" = fn(*const RawHandle) -> c_int;
    coded_width: "heif_image_handle_get_ispe_width" = fn(*const RawHandle) -> c_int;
    coded_height: "heif_image_handle_get_ispe_height" = fn(*const RawHandle) -> c_int;
    handle_premultiplied: "heif_image_handle_is_premultiplied_alpha"
        = fn(*const RawHandle) -> c_int;
    thumbnail_ids: "heif_image_handle_get_list_of_thumbnail_IDs"
        = fn(*const RawHandle, *mut u32, c_int) -> c_int;
    thumbnail: "heif_image_handle_get_thumbnail"
        = fn(*const RawHandle, u32, *mut *mut RawHandle) -> RawError;
    metadata_ids: "heif_image_handle_get_list_of_metadata_block_IDs"
        = fn(*const RawHandle, *const c_char, *mut u32, c_int) -> c_int;
    metadata_size: "heif_image_handle_get_metadata_size" = fn(*const RawHandle, u32) -> usize;
    metadata: "heif_image_handle_get_metadata"
        = fn(*const RawHandle, u32, *mut c_void) -> RawError;
    options_alloc: "heif_decoding_options_alloc" = fn() -> *mut DecodingOptions;
    options_free: "heif_decoding_options_free" = fn(*mut DecodingOptions);
    decode: "heif_decode_image"
        = fn(*const RawHandle, *mut *mut RawImage, c_int, c_int, *const DecodingOptions) -> RawError;
    image_release: "heif_image_release" = fn(*const RawImage);
    image_width: "heif_image_get_width" = fn(*const RawImage, c_int) -> c_int;
    image_height: "heif_image_get_height" = fn(*const RawImage, c_int) -> c_int;
    image_bits: "heif_image_get_bits_per_pixel" = fn(*const RawImage, c_int) -> c_int;
    image_plane: "heif_image_get_plane_readonly"
        = fn(*const RawImage, c_int, *mut c_int) -> *const u8;
}

/// The functions only later versions have.
struct Later {
    /// From 1.13 on: looks for the decoders that are packaged apart.
    init: Option<unsafe extern "C" fn(*const c_void) -> RawError>,
    /// Undoes it, and lets go of the decoders.
    deinit: Option<unsafe extern "C" fn()>,
    /// Before 1.19 for the length of a side, then for the side of a square of
    /// as many pixels.
    limit_size: Option<unsafe extern "C" fn(*mut RawContext, c_int)>,
}

impl Later {
    /// Looks them up.
    ///
    /// # Safety
    ///
    /// As for [`Functions::of`].
    unsafe fn of(library: &Library) -> Self {
        // SAFETY: the types are those `heif.h` declares for the functions.
        unsafe {
            Self {
                init: library.get(b"heif_init\0").ok().map(|found| *found),
                deinit: library.get(b"heif_deinit\0").ok().map(|found| *found),
                limit_size: library
                    .get(b"heif_context_set_maximum_image_size_limit\0")
                    .ok()
                    .map(|found| *found),
            }
        }
    }
}

/// The library that was loaded last, which need not be in memory any more.
/// macOS finds one in memory by its whole path alone, not by its name.
static LAST: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether the library of this path or name is loaded already.
fn in_memory(library: &Path) -> bool {
    #[cfg(unix)]
    {
        use libloading::os::unix as os;
        // SAFETY: loads nothing and so runs nothing; what it finds is let go
        // of at once and stays with whoever loaded it.
        unsafe { os::Library::open(Some(library), os::RTLD_LAZY | libc::RTLD_NOLOAD) }.is_ok()
    }
    #[cfg(windows)]
    {
        libloading::os::windows::Library::open_already_loaded(library).is_ok()
    }
}

/// The loaded library.
pub struct Heif {
    path: PathBuf,
    functions: Functions,
    later: Later,
    /// Only ever unloaded by [`Heif::unload`]: its decoders are libraries
    /// of their own, which it would take with it.
    library: ManuallyDrop<Library>,
}

impl std::fmt::Debug for Heif {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Heif")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Heif {
    /// Loads the library file at `path`.
    ///
    /// # Errors
    ///
    /// The loader's error, that the file is another library or one from
    /// before 1.12, or that another libheif is in memory.
    pub fn load(path: &Path) -> Result<Arc<Self>, HeifError> {
        // The decoders of a second one would find the first under the name
        // both have, and end the program at the first photo.
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let first = path
            .file_name()
            .into_iter()
            .chain(LIBRARY_FILES.iter().map(OsStr::new))
            .map(Path::new)
            .chain(last.as_deref())
            .any(in_memory);
        if first && path.is_file() && !in_memory(path) {
            return Err(HeifError::Second {
                path: path.to_owned(),
            });
        }
        let source = |source| HeifError::Load {
            path: path.to_owned(),
            source,
        };
        // SAFETY: loading a library runs its initialisers; the user or the
        // system's package put this one there as libheif, whose own do
        // nothing but set up its list of decoders.
        #[cfg(not(windows))]
        let library = unsafe { Library::new(path) }.map_err(source)?;
        // SAFETY: as above. The library's decoder lies beside it, where the
        // loader looks only when it is told to: Rick has narrowed its
        // search down (`platform::loader`).
        #[cfg(windows)]
        let library: Library = unsafe {
            use libloading::os::windows as os;
            let usual = os::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
            // A bare name has no folder, and with the flag for one Windows
            // refuses it, as it does a path that is not whole.
            match std::path::absolute(path) {
                Ok(whole) if path.components().count() > 1 => os::Library::load_with_flags(
                    whole,
                    usual | os::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                ),
                _ => os::Library::load_with_flags(path, usual),
            }
        }
        .map_err(source)?
        .into();
        // SAFETY: the names are libheif's own, and no other library's.
        let functions =
            unsafe { Functions::of(&library) }.map_err(|symbol| HeifError::NotHeif {
                path: path.to_owned(),
                symbol,
            })?;
        *last = Some(path.to_owned());
        drop(last);
        // SAFETY: it is libheif, as it has all of its functions.
        let later = unsafe { Later::of(&library) };
        let heif = Self {
            path: path.to_owned(),
            functions,
            later,
            library: ManuallyDrop::new(library),
        };
        if let Some(init) = heif.later.init {
            // SAFETY: null stands for the usual ones, and it may be called
            // more than once.
            let answer = unsafe { init(ptr::null()) };
            // One bad file among the decoders makes it fail; what counts is
            // whether the right one is there, which is asked for.
            let _ = heif.check(answer);
        }
        Ok(Arc::new(heif))
    }

    /// Unloads a library that is not to be used, unless something still
    /// holds it, so that another one can be loaded. Not every build lets
    /// itself be unloaded; [`Heif::load`] sees whether this one is gone.
    pub fn unload(self: Arc<Self>) {
        let Some(mut heif) = Arc::into_inner(self) else {
            return;
        };
        // SAFETY: nothing of the library is alive, as each photo holds it.
        // The first call undoes that of `load`, and with the decoders goes
        // what would keep the library in memory; nothing is called after
        // the second, and it is made once, as `heif` ends here.
        unsafe {
            if let Some(deinit) = heif.later.deinit {
                deinit();
            }
            ManuallyDrop::drop(&mut heif.library);
        }
    }

    /// The file it was loaded from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The version as the library gives it, a byte for each part.
    fn number(&self) -> u32 {
        // SAFETY: takes nothing and returns a number.
        unsafe { (self.functions.version)() }
    }

    /// The library's version: `1.17.6`.
    #[must_use]
    pub fn version(&self) -> String {
        let [major, minor, patch, _] = self.number().to_be_bytes();
        format!("{major}.{minor}.{patch}")
    }

    /// Whether the library has a decoder for HEVC, which HEIC photos are
    /// coded in. It has looked for its decoders when it was loaded.
    #[must_use]
    pub fn decodes_hevc(&self) -> bool {
        // SAFETY: takes and returns a number.
        unsafe { (self.functions.have_decoder)(COMPRESSION_HEVC) != 0 }
    }

    /// Whether the library counts the pixels of a picture before it decodes
    /// it; older ones only look at the length of each side.
    fn counts_pixels(&self) -> bool {
        self.number() >= 0x0113_0000
    }

    /// An error of this module's own about a photo.
    fn unread(&self, reason: &str) -> HeifError {
        HeifError::Unread {
            version: self.version(),
            reason: reason.to_owned(),
        }
    }

    /// Opens the photo in `bytes`: reads its headers, decodes nothing.
    ///
    /// # Errors
    ///
    /// [`HeifError::Unread`] or [`HeifError::Damaged`] for bytes that are no
    /// photo it can read, [`HeifError::TooLarge`] for one of more than
    /// `MAX_PIXELS`.
    pub fn open(self: &Arc<Self>, bytes: Arc<[u8]>) -> Result<Photo, HeifError> {
        // SAFETY: takes nothing; null is checked below.
        let context = unsafe { (self.functions.context_alloc)() };
        if context.is_null() {
            return Err(self.unread("out of memory"));
        }
        // From here on dropping it frees the context.
        let mut photo = Photo {
            heif: Arc::clone(self),
            context,
            handle: ptr::null_mut(),
            bytes,
        };
        // SAFETY: the context is alive, and so are the bytes it goes on
        // reading from: `Photo` holds them until it has freed the context.
        self.check(unsafe {
            (self.functions.context_read)(
                photo.context,
                photo.bytes.as_ptr().cast(),
                photo.bytes.len(),
                ptr::null(),
            )
        })?;
        // SAFETY: the context is alive and the place for the handle valid.
        self.check(unsafe { (self.functions.primary)(photo.context, &raw mut photo.handle) })?;
        if photo.handle.is_null() {
            return Err(self.unread("no picture"));
        }
        let longest = photo.fits(photo.handle)?;
        // A grid of tiles may say another size than the photo it makes up,
        // and that one counts when it is decoded.
        if let Some(limit) = self.later.limit_size {
            let side = if self.counts_pixels() {
                as_c_int(MAX_SQUARE)
            } else {
                // A side as long as one of the photo is right.
                as_c_int(MAX_SQUARE.max(longest as usize) + 1)
            };
            // SAFETY: the context is alive.
            unsafe { limit(photo.context, side) };
        }
        Ok(photo)
    }

    /// What a call answered.
    fn check(&self, error: RawError) -> Result<(), HeifError> {
        if error.code == 0 {
            return Ok(());
        }
        let message = if error.message.is_null() {
            format!("error {}.{}", error.code, error.subcode)
        } else {
            // SAFETY: a message is a text that ends in a zero and lives as
            // long as the library or the context it came from, both of
            // which the caller still holds.
            unsafe { CStr::from_ptr(error.message) }
                .to_string_lossy()
                .trim_end()
                .to_owned()
        };
        tracing::debug!(
            code = error.code,
            subcode = error.subcode,
            message,
            library = %self.path.display(),
            "libheif refused"
        );
        Err(match (error.code, error.subcode) {
            (UNSUPPORTED_FILE_TYPE | UNSUPPORTED_FEATURE, UNSUPPORTED_CODEC)
            | (PLUGIN_LOADING_ERROR, _) => HeifError::NoDecoder(message),
            (INVALID_INPUT, END_OF_DATA | NO_META_BOX) | (DECODER_PLUGIN_ERROR, _) => {
                HeifError::Damaged(message)
            }
            _ => self.unread(&message),
        })
    }
}

/// A small picture the file has of its photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Small {
    id: u32,
    /// Its width and height, upright.
    pub size: (u32, u32),
}

/// A decoded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    /// Width and height.
    pub size: (u32, u32),
    /// Red, green, blue and opacity, a byte each, row after row without a
    /// gap; the colours are not multiplied by the opacity.
    pub rgba: Vec<u8>,
}

/// An opened photo.
pub struct Photo {
    heif: Arc<Heif>,
    context: *mut RawContext,
    handle: *mut RawHandle,
    /// What the context reads from.
    bytes: Arc<[u8]>,
}

// SAFETY: a context and its handles may be used from any thread as long as
// one does at a time, which `&mut self` on what decodes and the lack of
// `Sync` see to.
unsafe impl Send for Photo {}

impl std::fmt::Debug for Photo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Photo")
            .field("size", &self.size())
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Photo {
    fn drop(&mut self) {
        let functions = &self.heif.functions;
        // SAFETY: both came from the library, are freed once, and null is
        // left alone. The handle goes before the context, and the bytes,
        // a field, after both.
        unsafe {
            if !self.handle.is_null() {
                (functions.handle_release)(self.handle);
            }
            (functions.context_free)(self.context);
        }
    }
}

/// A handle of its own, released when it goes.
struct Handle<'a> {
    functions: &'a Functions,
    raw: *mut RawHandle,
}

impl Drop for Handle<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: the library gave it out, and it is released once.
            unsafe { (self.functions.handle_release)(self.raw) }
        }
    }
}

/// The most pixels a photo may have, 512 MiB of them.
const MAX_PIXELS: u64 = (MAX_SQUARE * MAX_SQUARE) as u64;
const MAX_SQUARE: usize = 11_585;
/// The longest side of a photo for a library that does not count the
/// pixels: a panorama's. A file that lies about its other side then comes to
/// twice `MAX_PIXELS` at most.
const MAX_SIDE: u32 = 16_384;
/// The most small pictures of a photo that are looked at.
const MAX_SMALL: usize = 16;
/// The largest EXIF block that is read.
const MAX_EXIF: usize = 16 * 1024 * 1024;

impl Photo {
    /// Width and height, upright.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        self.size_of(self.handle)
    }

    fn size_of(&self, handle: *const RawHandle) -> (u32, u32) {
        let functions = &self.heif.functions;
        // SAFETY: the handle is alive, this photo's or one of its small
        // pictures'.
        let (width, height) = unsafe {
            (
                (functions.handle_width)(handle),
                (functions.handle_height)(handle),
            )
        };
        (
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
        )
    }

    /// Whether a picture may be decoded, by its size and by that before it is
    /// cropped, which is the one that is decoded. Returns its longest side.
    fn fits(&self, handle: *const RawHandle) -> Result<u32, HeifError> {
        let functions = &self.heif.functions;
        // SAFETY: the handle is alive, this photo's or one of its small
        // pictures'.
        let coded = unsafe {
            (
                (functions.coded_width)(handle),
                (functions.coded_height)(handle),
            )
        };
        let coded = (
            u32::try_from(coded.0).unwrap_or(0),
            u32::try_from(coded.1).unwrap_or(0),
        );
        let mut longest = 0;
        for size in [self.size_of(handle), coded] {
            let side = size.0.max(size.1);
            if u64::from(size.0) * u64::from(size.1) > MAX_PIXELS
                || !self.heif.counts_pixels() && side > MAX_SIDE
            {
                return Err(HeifError::TooLarge(size));
            }
            longest = longest.max(side);
        }
        Ok(longest)
    }

    /// The small pictures the file has of this photo.
    #[must_use]
    pub fn small(&self) -> Vec<Small> {
        let functions = &self.heif.functions;
        let mut ids = [0_u32; MAX_SMALL];
        // SAFETY: the handle is alive and the list has room for as many as
        // it is said to.
        let count = unsafe {
            (functions.thumbnail_ids)(self.handle, ids.as_mut_ptr(), as_c_int(ids.len()))
        };
        let count = usize::try_from(count).unwrap_or(0).min(ids.len());
        ids[..count]
            .iter()
            .filter_map(|&id| {
                let handle = self.small_handle(id).ok()?;
                let size = self.size_of(handle.raw);
                Some(Small { id, size })
            })
            .collect()
    }

    fn small_handle(&self, id: u32) -> Result<Handle<'_>, HeifError> {
        let functions = &self.heif.functions;
        let mut handle = Handle {
            functions,
            raw: ptr::null_mut(),
        };
        // SAFETY: the handle is alive and the place for the new one valid.
        self.heif
            .check(unsafe { (functions.thumbnail)(self.handle, id, &raw mut handle.raw) })?;
        if handle.raw.is_null() {
            return Err(self.heif.unread("no such picture"));
        }
        Ok(handle)
    }

    /// The EXIF block, from the header of its TIFF on.
    #[must_use]
    pub fn exif(&self) -> Option<Vec<u8>> {
        let functions = &self.heif.functions;
        let mut id = 0_u32;
        // SAFETY: the handle is alive, the filter ends in a zero and the
        // list has room for one.
        let count =
            unsafe { (functions.metadata_ids)(self.handle, c"Exif".as_ptr(), &raw mut id, 1) };
        if count < 1 {
            return None;
        }
        // SAFETY: the handle is alive; an unknown id has the size 0.
        let size = unsafe { (functions.metadata_size)(self.handle, id) };
        if !(4..=MAX_EXIF).contains(&size) {
            return None;
        }
        let mut block = vec![0_u8; size];
        // SAFETY: the library writes as many bytes as it has just said,
        // and the block has that many.
        let read = unsafe { (functions.metadata)(self.handle, id, block.as_mut_ptr().cast()) };
        self.heif.check(read).ok()?;
        // Four bytes say how far after them the TIFF begins.
        let offset = u32::from_be_bytes([block[0], block[1], block[2], block[3]]);
        let start = usize::try_from(offset).ok()?.checked_add(4)?;
        (start < block.len()).then(|| block.split_off(start))
    }

    /// Decodes the photo, or one of its small pictures.
    ///
    /// # Errors
    ///
    /// [`HeifError::NoDecoder`] when the library cannot decode how it is
    /// coded, [`HeifError::Damaged`] when it is damaged,
    /// [`HeifError::TooLarge`] for more than `MAX_PIXELS` and
    /// [`HeifError::Unread`] for the rest.
    pub fn decode(&mut self, small: Option<Small>) -> Result<Pixels, HeifError> {
        let own = small.map(|small| self.small_handle(small.id)).transpose()?;
        let handle = own.as_ref().map_or(self.handle, |handle| handle.raw);
        self.fits(handle)?;
        let functions = &self.heif.functions;
        // SAFETY: the handle is alive.
        let premultiplied = unsafe { (functions.handle_premultiplied)(handle) != 0 };
        let options = Options::new(functions);
        let mut image = Image {
            functions,
            raw: ptr::null_mut(),
        };
        // SAFETY: the handle and the options are alive (null stands for the
        // usual ones), and the place for the picture is valid.
        self.heif.check(unsafe {
            (functions.decode)(
                handle,
                &raw mut image.raw,
                COLORSPACE_RGB,
                CHROMA_INTERLEAVED_RGBA,
                options.raw,
            )
        })?;
        let mut pixels = image
            .pixels()?
            .ok_or_else(|| self.heif.unread("the picture has no pixels"))?;
        if premultiplied {
            divide_by_opacity(&mut pixels.rgba);
        }
        Ok(pixels)
    }
}

/// Undoes that the colours were multiplied by the opacity.
fn divide_by_opacity(rgba: &mut [u8]) {
    for [colours @ .., alpha] in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(*alpha);
        for colour in colours {
            let whole = (u32::from(*colour) * 255 + alpha / 2).checked_div(alpha);
            // Nothing to see where the opacity is 0.
            let whole = whole.map(|whole| u8::try_from(whole).unwrap_or(u8::MAX));
            *colour = whole.unwrap_or(*colour);
        }
    }
}

/// How to decode: colours of more than eight bits come down to eight.
struct Options<'a> {
    functions: &'a Functions,
    raw: *mut DecodingOptions,
}

impl<'a> Options<'a> {
    fn new(functions: &'a Functions) -> Self {
        // SAFETY: takes nothing; the library fills in the usual answers and
        // the version, and null means it could not.
        let raw = unsafe { (functions.options_alloc)() };
        if !raw.is_null() {
            // SAFETY: not null, and the field is there from version 2 on.
            unsafe {
                if (*raw).version >= 2 {
                    (*raw).convert_hdr_to_8bit = 1;
                }
            }
        }
        Self { functions, raw }
    }
}

impl Drop for Options<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: the library allocated it, and it is freed once.
            unsafe { (self.functions.options_free)(self.raw) }
        }
    }
}

/// A decoded picture as the library holds it.
struct Image<'a> {
    functions: &'a Functions,
    raw: *mut RawImage,
}

impl Image<'_> {
    /// Its pixels, without the padding at the end of its rows; `None` when
    /// it has none in the form that was asked for.
    ///
    /// # Errors
    ///
    /// [`HeifError::TooLarge`] when it came out larger than the file said,
    /// or there is no memory left for it.
    fn pixels(&self) -> Result<Option<Pixels>, HeifError> {
        if self.raw.is_null() {
            return Ok(None);
        }
        let functions = self.functions;
        let mut stride: c_int = 0;
        // SAFETY: the picture is alive and the place for the stride valid.
        let (width, height, bits, plane) = unsafe {
            (
                (functions.image_width)(self.raw, CHANNEL_INTERLEAVED),
                (functions.image_height)(self.raw, CHANNEL_INTERLEAVED),
                (functions.image_bits)(self.raw, CHANNEL_INTERLEAVED),
                (functions.image_plane)(self.raw, CHANNEL_INTERLEAVED, &raw mut stride),
            )
        };
        let size = (
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
        );
        if u64::from(size.0) * u64::from(size.1) > MAX_PIXELS {
            return Err(HeifError::TooLarge(size));
        }
        let (row, height) = (size.0 as usize * 4, size.1 as usize);
        let stride = usize::try_from(stride).unwrap_or(0);
        if plane.is_null() || bits != 32 || row == 0 || height == 0 || stride < row {
            return Ok(None);
        }
        let Some(whole) = stride
            .checked_mul(height - 1)
            .and_then(|above| above.checked_add(row))
        else {
            return Ok(None);
        };
        // SAFETY: the plane has `height` rows that begin `stride` bytes
        // apart and hold four bytes for each pixel, so it is valid up to
        // the last pixel of the last row; it lives as long as the picture,
        // which outlives this borrow, and nobody writes to it.
        let plane = unsafe { std::slice::from_raw_parts(plane, whole) };
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(row * height)
            .map_err(|_| HeifError::TooLarge(size))?;
        for line in plane.chunks(stride) {
            rgba.extend_from_slice(&line[..row]);
        }
        Ok(Some(Pixels { size, rgba }))
    }
}

impl Drop for Image<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: the library gave it out, and it is released once.
            unsafe { (self.functions.image_release)(self.raw) }
        }
    }
}

fn as_c_int(count: usize) -> c_int {
    c_int::try_from(count).unwrap_or(c_int::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURNED: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/turned.heic");
    const MIRRORED: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/mirrored.heic");
    const ALPHA: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/alpha.heic");
    const THUMBNAIL: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/thumbnail.heic");
    /// Grids of 64 tiles that share their data, 12288 on a side: one whose
    /// header says 64, and one that is cropped to 64.
    const LYING: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/lying.heic");
    const CROPPED: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/cropped.heic");
    const DEEP: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/deep.heic");

    /// The library of this machine with its decoder; `None`, said on the
    /// standard error, without. CI sets `RICK_REQUIRE_LIBHEIF` where it has
    /// installed both.
    fn library() -> Option<Arc<Heif>> {
        let mut said = Vec::new();
        for path in usual_locations().into_iter().filter(|path| path.is_file()) {
            match Heif::load(&path) {
                Ok(heif) if heif.decodes_hevc() => return Some(heif),
                Ok(heif) => said.push(format!("{} has no HEVC decoder", heif.path().display())),
                Err(error) => said.push(error.to_string()),
            }
        }
        assert!(
            std::env::var_os("RICK_REQUIRE_LIBHEIF").is_none(),
            "no libheif: {said:?}"
        );
        eprintln!("libheif not installed; skipping: {said:?}");
        None
    }

    fn open(heif: &Arc<Heif>, bytes: &[u8]) -> Photo {
        heif.open(bytes.into()).unwrap_or_else(|e| panic!("{e}"))
    }

    fn decode(photo: &mut Photo, small: Option<Small>) -> Pixels {
        let pixels = photo.decode(small).unwrap_or_else(|e| panic!("{e}"));
        let (width, height) = pixels.size;
        assert_eq!(pixels.rgba.len(), (width * height * 4) as usize);
        pixels
    }

    /// The pixel in a place given in parts of a hundred, as a colour name.
    fn at(pixels: &Pixels, across: u32, down: u32) -> &'static str {
        let (width, height) = pixels.size;
        let place = ((height * down / 100) * width + width * across / 100) as usize * 4;
        match pixels.rgba[place..place + 3] {
            [r, g, b] if r > 200 && g > 200 && b > 200 => "white",
            [r, g, b] if r > 150 && g < 90 && b < 90 => "red",
            [r, g, b] if r < 90 && g > 150 && b < 90 => "green",
            [r, g, b] if r < 90 && g < 90 && b > 150 => "blue",
            _ => "other",
        }
    }

    #[test]
    fn a_missing_file_and_another_library_say_what_is_wrong() {
        let missing = Heif::load(Path::new("/nowhere/libheif.so.1"));
        assert!(matches!(missing, Err(HeifError::Load { .. })));
        #[cfg(target_os = "linux")]
        {
            let other = ["/usr/lib/x86_64-linux-gnu/libc.so.6", "/usr/lib/libc.so.6"]
                .into_iter()
                .find(|path| Path::new(path).is_file());
            if let Some(other) = other {
                let error = Heif::load(Path::new(other)).err();
                assert!(
                    matches!(error, Some(HeifError::NotHeif { .. })),
                    "{error:?}"
                );
            }
        }
    }

    #[test]
    fn a_photo_is_upright_with_its_exif_block() {
        let Some(heif) = library() else { return };
        assert!(heif.version().starts_with("1."), "{}", heif.version());
        let mut photo = open(&heif, TURNED);
        assert_eq!(photo.size(), (128, 192));
        assert_eq!(photo.small(), []);
        let exif = photo.exif().unwrap_or_default();
        assert!(exif.starts_with(b"MM\0*"), "{:?}", exif.get(..8));
        let pixels = decode(&mut photo, None);
        assert_eq!(pixels.size, (128, 192));
        // Stored red, green, blue from the left, white in the top left
        // corner; turned clockwise that is the top right one.
        assert_eq!(at(&pixels, 95, 5), "white");
        assert_eq!(
            [
                at(&pixels, 20, 15),
                at(&pixels, 50, 50),
                at(&pixels, 50, 90)
            ],
            ["red", "green", "blue"]
        );
    }

    #[test]
    fn a_mirrored_photo_is_the_right_way_round() {
        let Some(heif) = library() else { return };
        let pixels = decode(&mut open(&heif, MIRRORED), None);
        assert_eq!(pixels.size, (192, 128));
        assert_eq!(at(&pixels, 95, 5), "white");
        assert_eq!([at(&pixels, 10, 80), at(&pixels, 90, 80)], ["blue", "red"]);
    }

    #[test]
    fn opacity_more_bits_and_small_pictures_are_read() {
        let Some(heif) = library() else { return };
        let pixels = decode(&mut open(&heif, ALPHA), None);
        let opacity = |y: usize| pixels.rgba[(64 * y + 32) * 4 + 3];
        assert_eq!((opacity(8), opacity(56)), (255, 0));

        let pixels = decode(&mut open(&heif, DEEP), None);
        assert_eq!(pixels.size, (64, 48));
        assert_eq!([at(&pixels, 20, 50), at(&pixels, 80, 50)], ["red", "blue"]);

        let mut photo = open(&heif, THUMBNAIL);
        assert_eq!(photo.size(), (1024, 768));
        assert_eq!(photo.exif(), None);
        let small = photo.small();
        assert_eq!(small.len(), 1);
        assert_eq!(small[0].size, (256, 192));
        let pixels = decode(&mut photo, Some(small[0]));
        assert_eq!(pixels.size, (256, 192));
        assert_eq!(at(&pixels, 50, 50), "green");
    }

    #[test]
    fn a_damaged_photo_is_an_error() {
        let Some(heif) = library() else { return };
        for bytes in [&b""[..], b"not a photo at all", &TURNED[..200]] {
            assert!(heif.open(bytes.into()).is_err());
        }
        for part in [2, 4] {
            let cut = &TURNED[..TURNED.len() / part];
            let error = heif.open(cut.into()).and_then(|mut p| p.decode(None)).err();
            assert!(matches!(error, Some(HeifError::Damaged(_))), "{error:?}");
        }
        // Every byte once changed: an answer, whatever it is.
        for place in 0..TURNED.len() {
            let mut bytes = TURNED.to_vec();
            bytes[place] ^= 0x55;
            if let Ok(mut photo) = heif.open(bytes.into()) {
                let _ = (photo.exif(), photo.small());
                let (width, height) = photo.size();
                if u64::from(width) * u64::from(height) < 1 << 24 {
                    let _ = photo.decode(None);
                }
            }
        }
    }

    /// A few kilobytes that would come to 600 MB and more: before 1.19 the
    /// library itself lets them through.
    #[test]
    fn a_photo_larger_than_it_says_is_not_decoded() {
        let Some(heif) = library() else { return };
        let decoded = |bytes: &[u8]| heif.open(bytes.into())?.decode(None).map(|p| p.size);
        let error = decoded(LYING).err();
        assert!(matches!(error, Some(HeifError::Unread { .. })), "{error:?}");
        let error = decoded(CROPPED).err();
        if heif.counts_pixels() {
            assert!(error.is_some());
        } else {
            let whole = (12_288, 12_288);
            assert!(
                matches!(error, Some(HeifError::TooLarge(size)) if size == whole),
                "{error:?}"
            );
        }
    }

    /// The decoder of the second would use the functions of the first.
    #[test]
    fn a_second_library_is_not_loaded_beside_the_first() {
        let Some(heif) = library() else { return };
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let copy = dir.path().join(LIBRARY_FILES[0]);
        std::fs::copy(heif.path(), &copy).unwrap_or_else(|e| panic!("{e}"));
        let second = Heif::load(&copy);
        assert!(
            matches!(second, Err(HeifError::Second { .. })),
            "{second:?}"
        );
        assert!(Heif::load(heif.path()).is_ok());
    }

    #[test]
    fn a_library_can_be_let_go_and_loaded_again() {
        let Some(heif) = library() else { return };
        let path = heif.path().to_owned();
        heif.unload();
        let again = Heif::load(&path).unwrap_or_else(|e| panic!("{e}"));
        assert!(again.decodes_hevc());
        let pixels = decode(&mut open(&again, TURNED), None);
        assert_eq!(pixels.size, (128, 192));
    }

    #[test]
    fn colours_are_divided_by_their_opacity() {
        let mut rgba = vec![50, 100, 128, 128, 9, 9, 9, 0, 1, 2, 3, 255];
        divide_by_opacity(&mut rgba);
        assert_eq!(rgba, [100, 199, 255, 128, 9, 9, 9, 0, 1, 2, 3, 255]);
    }
}
