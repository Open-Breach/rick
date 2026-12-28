//! Windows: `GetFileInformationByHandleEx` with `FileIdBothDirectoryInfo`
//! for listing, `CopyFileExW` for copies, `GetCompressedFileSizeW` for the
//! size on disk.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use types::Attrs;
use windows::Win32::Foundation::{
    ERROR_FILE_EXISTS, ERROR_NO_MORE_FILES, ERROR_REQUEST_ABORTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    COPY_FILE_FAIL_IF_EXISTS, COPYPROGRESSROUTINE_PROGRESS, CopyFileExW, CreateFileW,
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_ID_BOTH_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo,
    FileIdInfo, GetCompressedFileSizeW, GetFileInformationByHandleEx,
    GetVolumeInformationByHandleW, INVALID_FILE_SIZE, LPPROGRESS_ROUTINE_CALLBACK_REASON,
    MOVE_FILE_FLAGS, MoveFileExW, OPEN_EXISTING, PROGRESS_CANCEL, PROGRESS_CONTINUE,
    SetFileAttributesW,
};
use windows::core::PCWSTR;

use super::names::{Longest, NameRules};
use super::{CopyMethod, RawEntry, RawKind};

const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
/// Difference between the Windows epoch (1601) and the Unix epoch in 100 ns.
const EPOCH_DIFFERENCE: i64 = 116_444_736_000_000_000;
const BUFFER_SIZE: usize = 256 * 1024;

/// `path` as the NUL-terminated UTF-16 text a Win32 call takes.
#[must_use]
pub fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Turns a `windows` error into the `io::Error` with the same Win32 code.
#[must_use]
pub fn io_error(error: windows::core::Error) -> io::Error {
    let code = error.code().0;
    if code.cast_unsigned() & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error(code & 0xFFFF)
    } else {
        io::Error::other(error)
    }
}

/// The time a Win32 `FILETIME` names, counted in 100 ns since 1601;
/// `None` before 1970.
#[must_use]
pub fn filetime(value: i64) -> Option<SystemTime> {
    let unix = value.checked_sub(EPOCH_DIFFERENCE)?;
    let unix = u64::try_from(unix).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(unix.checked_mul(100)?))
}

pub(super) struct DirReader {
    handle: OwnedHandle,
    serial: u32,
    buffer: Vec<u8>,
    pending: std::collections::VecDeque<RawEntry>,
    started: bool,
    exhausted: bool,
}

impl DirReader {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let wide = verbatim(path)?;
        // SAFETY: `wide` is a NUL-terminated path that outlives the call; the
        // other arguments are plain flags.
        let raw = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .map_err(io_error)?;
        // SAFETY: `raw` is a valid handle we own and nobody else closes.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw.0) };
        let mut serial = 0u32;
        // SAFETY: `raw` stays open (owned above) and `serial` is a valid
        // out-pointer for the call.
        unsafe {
            GetVolumeInformationByHandleW(raw, None, Some(&raw mut serial), None, None, None)
        }
        .map_err(io_error)?;
        Ok(Self {
            handle,
            serial,
            buffer: vec![0; BUFFER_SIZE],
            pending: std::collections::VecDeque::new(),
            started: false,
            exhausted: false,
        })
    }

    pub(super) fn next_batch(&mut self, max: usize) -> io::Result<Vec<RawEntry>> {
        while self.pending.len() < max && !self.exhausted {
            self.fill()?;
        }
        let take = self.pending.len().min(max);
        Ok(self.pending.drain(..take).collect())
    }

    fn fill(&mut self) -> io::Result<()> {
        let class = if self.started {
            FileIdBothDirectoryInfo
        } else {
            FileIdBothDirectoryRestartInfo
        };
        self.started = true;
        let handle = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(
            &self.handle,
        ));
        // SAFETY: `handle` is our open directory handle and `buffer` is
        // writable for the length we pass.
        let result = unsafe {
            GetFileInformationByHandleEx(
                handle,
                class,
                self.buffer.as_mut_ptr().cast::<c_void>(),
                u32::try_from(self.buffer.len()).unwrap_or(u32::MAX),
            )
        };
        if let Err(error) = result {
            if error.code() == ERROR_NO_MORE_FILES.to_hresult() {
                self.exhausted = true;
                return Ok(());
            }
            return Err(io_error(error));
        }
        let mut offset = 0usize;
        while let Some(record) = self.buffer.get(offset..) {
            if record.len() < std::mem::size_of::<FILE_ID_BOTH_DIR_INFO>() {
                break;
            }
            // SAFETY: the kernel wrote a `FILE_ID_BOTH_DIR_INFO` at this
            // offset and we checked the buffer holds at least the fixed part.
            let info: FILE_ID_BOTH_DIR_INFO =
                unsafe { std::ptr::read_unaligned(record.as_ptr().cast()) };
            let name_offset = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let name_len = (info.FileNameLength as usize) / 2;
            let name: Vec<u16> = record.get(name_offset..).map_or_default(|bytes| {
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .take(name_len)
                    .map(|c| u16::from_le_bytes(*c))
                    .collect()
            });
            let name = OsString::from_wide(&name);
            if name != "." && name != ".." && !name.is_empty() {
                self.pending.push_back(entry_from(&info, name, self.serial));
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
        Ok(())
    }
}

/// Attribute flags from the Windows file attributes and the name: the
/// hidden attribute, and a leading dot too, which hides a file on every
/// platform (SPEC.md *Hidden files, symlinks and mounts*).
fn attrs(name: &OsStr, attributes: u32, kind: RawKind) -> Attrs {
    let mut attrs = Attrs::empty();
    if attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0 || name.as_encoded_bytes().first() == Some(&b'.') {
        attrs |= Attrs::HIDDEN;
    }
    if attributes & FILE_ATTRIBUTE_SYSTEM.0 != 0 {
        attrs |= Attrs::SYSTEM;
    }
    if attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
        attrs |= Attrs::READONLY;
    }
    if kind == RawKind::File && is_executable(name) {
        attrs |= Attrs::EXECUTABLE;
    }
    attrs
}

fn entry_from(info: &FILE_ID_BOTH_DIR_INFO, name: OsString, serial: u32) -> RawEntry {
    let attributes = info.FileAttributes;
    let kind = if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        match info.EaSize {
            IO_REPARSE_TAG_SYMLINK | IO_REPARSE_TAG_MOUNT_POINT => RawKind::Symlink,
            _ => RawKind::Other,
        }
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        RawKind::Dir
    } else {
        RawKind::File
    };
    let attrs = attrs(&name, attributes, kind);
    RawEntry {
        id: (u128::from(serial) << 64) | u128::from(info.FileId.cast_unsigned()),
        linked: false,
        kind,
        size: (kind == RawKind::File).then(|| u64::try_from(info.EndOfFile).unwrap_or(0)),
        created: filetime(info.CreationTime),
        modified: filetime(info.LastWriteTime),
        accessed: filetime(info.LastAccessTime),
        attrs,
        name,
    }
}

fn is_executable(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("exe")
                || ext.eq_ignore_ascii_case("com")
                || ext.eq_ignore_ascii_case("bat")
                || ext.eq_ignore_ascii_case("cmd")
        })
}

struct ProgressState<'a> {
    callback: &'a mut dyn FnMut(u64, u64) -> bool,
}

unsafe extern "system" fn progress_routine(
    total: i64,
    transferred: i64,
    _stream_size: i64,
    _stream_transferred: i64,
    _stream: u32,
    _reason: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _source: HANDLE,
    _destination: HANDLE,
    data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: `data` is the `ProgressState` pointer `copy_file` passed to
    // `CopyFileExW`, which only calls this routine while that state is alive
    // and not otherwise borrowed.
    let state = unsafe { &mut *(data.cast_mut().cast::<ProgressState<'_>>()) };
    let keep_going = (state.callback)(
        u64::try_from(transferred).unwrap_or(0),
        u64::try_from(total).unwrap_or(0),
    );
    if keep_going {
        PROGRESS_CONTINUE
    } else {
        PROGRESS_CANCEL
    }
}

/// Copies the regular file `from` to `to`, where nothing is.
pub(super) fn copy_new(
    from: &Path,
    to: &Path,
    sync: bool,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> io::Result<CopyMethod> {
    let meta = std::fs::metadata(from)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let total = meta.len();
    let (from_wide, to_wide) = (verbatim(from)?, verbatim(to)?);
    let mut state = ProgressState { callback: progress };
    // SAFETY: both paths are NUL-terminated and outlive the call; `state`
    // outlives the call and is only touched through the progress routine.
    let result = unsafe {
        CopyFileExW(
            PCWSTR(from_wide.as_ptr()),
            PCWSTR(to_wide.as_ptr()),
            Some(progress_routine),
            Some(std::ptr::from_mut(&mut state).cast::<c_void>()),
            None,
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    match result {
        Ok(()) => {
            if !(state.callback)(total, total) {
                let _ = std::fs::remove_file(to);
                return Err(io::Error::new(io::ErrorKind::Interrupted, "copy cancelled"));
            }
            if sync {
                sync_file(to).inspect_err(|_| {
                    let _ = std::fs::remove_file(to);
                })?;
            }
            Ok(CopyMethod::Kernel)
        }
        Err(error) if error.code() == ERROR_REQUEST_ABORTED.to_hresult() => {
            let _ = std::fs::remove_file(to);
            Err(io::Error::new(io::ErrorKind::Interrupted, "copy cancelled"))
        }
        Err(error) if error.code() == ERROR_FILE_EXISTS.to_hresult() => {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        }
        Err(error) => Err(io_error(error)),
    }
}

pub(super) fn to_disk(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// Waits until the file is on the disk. That takes a handle for writing,
/// which a read-only file does not give; it is left to the system then.
fn sync_file(path: &Path) -> io::Result<()> {
    match std::fs::OpenOptions::new().write(true).open(path) {
        Ok(file) => to_disk(&file),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn open_disk(_path: &Path) -> Option<(u64, File)> {
    None
}

pub(super) fn sync_trees(paths: &[PathBuf], _opened: &[Arc<File>]) -> Vec<io::Result<()>> {
    let sync = |path: &Path| {
        // Folders have nothing of their own to write out here.
        if path.is_dir() {
            Ok(())
        } else {
            sync_file(path)
        }
    };
    let trees = paths.iter().map(|path| super::sync_each(path, &sync));
    trees.collect()
}

/// The times, and the read-only, hidden, system and archive attributes; the
/// access rights are those of the folder it lands in, as for a file.
pub(super) fn copy_folder_metadata(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTimesExt as _, MetadataExt as _, OpenOptionsExt as _};
    let source = std::fs::metadata(from)?;
    let kept = FILE_ATTRIBUTE_READONLY
        | FILE_ATTRIBUTE_HIDDEN
        | FILE_ATTRIBUTE_SYSTEM
        | FILE_ATTRIBUTE_ARCHIVE;
    let attributes = FILE_FLAGS_AND_ATTRIBUTES(source.file_attributes()) & kept;
    if attributes.0 != 0 {
        let wide = verbatim(to)?;
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), attributes) }.map_err(io_error)?;
    }
    let mut times = std::fs::FileTimes::new();
    if let Ok(created) = source.created() {
        times = times.set_created(created);
    }
    if let Ok(modified) = source.modified() {
        times = times.set_modified(modified);
    }
    std::fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(to)?
        .set_times(times)
}

/// Volume serial and file id of what `path` leads to, following links.
pub(super) fn identity(path: &Path) -> io::Result<u128> {
    let (serial, file_id) = file_id(path, FILE_FLAG_BACKUP_SEMANTICS)?;
    Ok((u128::from(serial) << 64) | u128::from(file_id))
}

/// A handle for reading what the system knows of `path`, opened with
/// `flags`, which say whether a link is followed.
fn opened(path: &Path, flags: FILE_FLAGS_AND_ATTRIBUTES) -> io::Result<OwnedHandle> {
    let wide = verbatim(path)?;
    // SAFETY: `wide` is NUL-terminated and outlives the call; flags are plain.
    let raw = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    }
    .map_err(io_error)?;
    // SAFETY: `raw` is a valid handle we own and nobody else closes.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw.0) })
}

/// `ChangeTime` of what `path` leads to, in nanoseconds since 1970.
pub(super) fn change_time(path: &Path) -> io::Result<i128> {
    let handle = opened(path, FILE_FLAG_BACKUP_SEMANTICS)?;
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: `handle` stays open for the call, and `info` is exactly
    // `size_of::<FILE_BASIC_INFO>()` bytes.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(handle.as_raw_handle()),
            FileBasicInfo,
            (&raw mut info).cast::<c_void>(),
            u32::try_from(std::mem::size_of::<FILE_BASIC_INFO>()).unwrap_or(u32::MAX),
        )
        .map_err(io_error)?;
    }
    Ok((i128::from(info.ChangeTime) - i128::from(EPOCH_DIFFERENCE)) * 100)
}

/// Volume serial and the low 64 bits of the file id, as the directory
/// reader reports them, through a handle opened with `flags`, which say
/// whether a link is followed.
fn file_id(path: &Path, flags: FILE_FLAGS_AND_ATTRIBUTES) -> io::Result<(u32, u64)> {
    let handle = opened(path, flags)?;
    let raw = HANDLE(handle.as_raw_handle());
    let mut serial = 0u32;
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `raw` stays open for the scope of `handle`; both out-pointers
    // are valid and `info` is exactly `size_of::<FILE_ID_INFO>()` bytes.
    unsafe {
        GetVolumeInformationByHandleW(raw, None, Some(&raw mut serial), None, None, None)
            .map_err(io_error)?;
        GetFileInformationByHandleEx(
            raw,
            FileIdInfo,
            (&raw mut info).cast::<c_void>(),
            u32::try_from(std::mem::size_of::<FILE_ID_INFO>()).unwrap_or(u32::MAX),
        )
        .map_err(io_error)?;
    }
    let low = u64::from_le_bytes(info.FileId.Identifier[..8].try_into().unwrap_or([0; 8]));
    Ok((serial, low))
}

pub(super) fn stat(path: &Path) -> io::Result<RawEntry> {
    use std::os::windows::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(path)?;
    let name: OsString = path.file_name().map_or_default(ToOwned::to_owned);
    let attributes = meta.file_attributes();
    let kind = if meta.file_type().is_symlink() {
        RawKind::Symlink
    } else if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        RawKind::Other
    } else if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        RawKind::Dir
    } else {
        RawKind::File
    };
    let (serial, file_id) = file_id(
        path,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )?;
    let attrs = attrs(&name, attributes, kind);
    let time = |value: u64| filetime(i64::try_from(value).unwrap_or(0));
    Ok(RawEntry {
        id: (u128::from(serial) << 64) | u128::from(file_id),
        linked: false,
        kind,
        size: (kind == RawKind::File).then_some(meta.len()),
        created: time(meta.creation_time()),
        modified: time(meta.last_write_time()),
        accessed: time(meta.last_access_time()),
        attrs,
        name,
    })
}

/// `MoveFileExW` with no flags: it replaces nothing, stays on its volume,
/// and lets a name change its case.
pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (verbatim(from)?, verbatim(to)?);
    // SAFETY: both paths are NUL-terminated and outlive the call.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(io_error)
}

/// `path` for a Win32 call that is to take more than `MAX_PATH`
/// characters: a long one is made absolute and gets the `\\?\` prefix, as
/// the standard library does it.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    /// Below this a folder's path is taken as it is.
    const SHORT: usize = 248;
    const PREFIX: &str = r"\\?\";
    let plain = wide(path);
    if plain.len() < SHORT
        || path
            .as_os_str()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes())
    {
        return Ok(plain);
    }
    let absolute = wide(&std::path::absolute(path)?);
    let unc = absolute.starts_with(&[u16::from(b'\\'); 2]);
    let (prefix, rest) = if unc {
        (r"\\?\UNC\", &absolute[2..])
    } else {
        (PREFIX, &absolute[..])
    };
    Ok(prefix.encode_utf16().chain(rest.iter().copied()).collect())
}

/// Windows has one set of rules, whatever the volume.
pub(super) fn name_rules(_folder: &Path) -> NameRules {
    NameRules {
        windows: true,
        longest: Longest::Utf16,
    }
}

/// Removes the file if it is still empty while nobody can have it open for
/// writing: a handle that does not share writing is held meanwhile, which
/// cannot be had while a writer is there.
pub(super) fn remove_empty_file(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .open(path)?;
    if !super::is_empty_file(&held.metadata()?) {
        return Err(io::Error::from(io::ErrorKind::DirectoryNotEmpty));
    }
    std::fs::remove_file(path)
}

pub(super) fn is_downloaded(path: &Path) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt as _;
    let away = FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    Ok(std::fs::symlink_metadata(path)?.file_attributes() & away == 0)
}

pub(super) fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    let resolved = if target.is_absolute() {
        target.to_path_buf()
    } else {
        at.parent().unwrap_or(Path::new("")).join(target)
    };
    if resolved.is_dir() {
        std::os::windows::fs::symlink_dir(target, at)
    } else {
        std::os::windows::fs::symlink_file(target, at)
    }
}

// Windows has no Unix permission bits; the signatures match the Unix ones.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn unix_mode(_path: &Path) -> io::Result<Option<u32>> {
    Ok(None)
}

// Windows has no sockets, pipes or devices among its directory entries.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn special_kind(_path: &Path) -> io::Result<Option<super::SpecialKind>> {
    Ok(None)
}

#[allow(clippy::unnecessary_wraps)]
pub(super) fn set_unix_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// An NTFS directory junction, through the `junction` crate's reparse
/// point.
pub(super) fn junction(target: &Path, at: &Path) -> io::Result<()> {
    let target = std::path::absolute(target)?;
    if !target.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a junction points to a folder",
        ));
    }
    junction::create(&target, at)
}

pub(super) fn allocated_size(path: &Path) -> io::Result<u64> {
    let wide = verbatim(path)?;
    let mut high = 0u32;
    // SAFETY: `wide` is NUL-terminated and `high` is a valid out-pointer.
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), Some(&raw mut high)) };
    if low == INVALID_FILE_SIZE {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(0) {
            return Err(error);
        }
    }
    Ok((u64::from(high) << 32) | u64::from(low))
}

// Same signature as the Linux version, which can fail.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn shared_extents(_path: &Path) -> io::Result<Option<bool>> {
    Ok(None)
}
