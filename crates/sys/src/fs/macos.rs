//! macOS: `getattrlistbulk` for listing, `clonefile` for copies, with the
//! shared Unix sparse copy as fallback.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{Mode, OFlags, fcntl_fullfsync, fsync};
use rustix::io::{Errno, retry_on_intr};
use types::Attrs;

use super::names::{Longest, NameRules};
use super::unix;
use super::{CopyMethod, RawEntry, RawKind};

// From <sys/attr.h>.
const ATTR_BIT_MAP_COUNT: u16 = 5;
const ATTR_CMN_NAME: u32 = 0x0000_0001;
const ATTR_CMN_DEVID: u32 = 0x0000_0002;
const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
const ATTR_CMN_CRTIME: u32 = 0x0000_0200;
const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
const ATTR_CMN_ACCTIME: u32 = 0x0000_1000;
const ATTR_CMN_ACCESSMASK: u32 = 0x0002_0000;
const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
const ATTR_CMN_FILEID: u32 = 0x0200_0000;
const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;
// From <sys/vnode.h> and <sys/stat.h>.
const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;
const UF_HIDDEN: u32 = 0x8000;
const SF_DATALESS: u32 = 0x4000_0000;
// From <sys/clonefile.h>.
const CLONE_ACL: u32 = 0x0004;
/// What Finder calls locked, and its sibling for logs: such a file is
/// neither renamed nor removed.
const LOCKED: u32 = libc::UF_IMMUTABLE | libc::UF_APPEND;

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AttributeSet {
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AttrReference {
    attr_dataoffset: i32,
    attr_length: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

unsafe extern "C" {
    fn getattrlistbulk(
        dirfd: libc::c_int,
        attr_list: *mut AttrList,
        attr_buf: *mut libc::c_void,
        attr_buf_size: libc::size_t,
        options: u64,
    ) -> libc::c_int;
    fn clonefile(src: *const libc::c_char, dst: *const libc::c_char, flags: u32) -> libc::c_int;
}

const BUFFER_SIZE: usize = 256 * 1024;

pub(super) struct DirReader {
    fd: OwnedFd,
    buffer: Vec<u8>,
    pending: VecDeque<RawEntry>,
    exhausted: bool,
}

impl DirReader {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self {
            fd,
            buffer: vec![0; BUFFER_SIZE],
            pending: VecDeque::new(),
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
        let mut list = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_CRTIME
                | ATTR_CMN_MODTIME
                | ATTR_CMN_ACCTIME
                | ATTR_CMN_ACCESSMASK
                | ATTR_CMN_FLAGS
                | ATTR_CMN_FILEID,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        // SAFETY: `fd` is an open directory, `list` is a valid `attrlist`
        // with the bitmap count the kernel expects, and `buffer` is writable
        // for `BUFFER_SIZE` bytes, which is what we pass as its size.
        let count = unsafe {
            getattrlistbulk(
                self.fd.as_raw_fd(),
                &raw mut list,
                self.buffer.as_mut_ptr().cast::<libc::c_void>(),
                self.buffer.len(),
                0,
            )
        };
        if count < 0 {
            return Err(io::Error::last_os_error());
        }
        if count == 0 {
            self.exhausted = true;
            return Ok(());
        }
        let mut offset = 0usize;
        for _ in 0..count {
            let Some(entry) = self.buffer.get(offset..) else {
                break;
            };
            let length = read::<u32>(entry, 0) as usize;
            if length < 4 || offset + length > self.buffer.len() {
                break;
            }
            if let Some(raw) = parse_entry(&entry[..length]) {
                self.pending.push_back(raw);
            }
            offset += length;
        }
        Ok(())
    }
}

/// Reads a `T` at `offset`, unaligned, as the packed attribute buffer needs.
fn read<T: Copy>(buffer: &[u8], offset: usize) -> T {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let size = std::mem::size_of::<T>();
    // SAFETY: callers only pass offsets that the entry length and the
    // returned-attribute bitmap guarantee are inside `buffer`; the copy is
    // of `size_of::<T>()` bytes into a buffer of that size, and every `T`
    // used here is a plain `repr(C)` integer struct for which any bit
    // pattern is valid.
    unsafe {
        std::ptr::copy_nonoverlapping(
            buffer
                .as_ptr()
                .add(offset.min(buffer.len().saturating_sub(size))),
            value.as_mut_ptr().cast::<u8>(),
            size,
        );
        value.assume_init()
    }
}

fn parse_entry(entry: &[u8]) -> Option<RawEntry> {
    let returned = read::<AttributeSet>(entry, 4);
    let mut offset = 4 + std::mem::size_of::<AttributeSet>();
    let common = returned.commonattr;

    let name: OsString = if common & ATTR_CMN_NAME != 0 {
        let reference = read::<AttrReference>(entry, offset);
        let start =
            usize::try_from(i64::try_from(offset).ok()? + i64::from(reference.attr_dataoffset))
                .ok()?;
        let end = start + reference.attr_length as usize;
        let bytes = entry.get(start..end)?;
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        offset += std::mem::size_of::<AttrReference>();
        OsStr::from_bytes(bytes).to_owned()
    } else {
        OsString::new()
    };
    let mut dev = 0u32;
    if common & ATTR_CMN_DEVID != 0 {
        dev = read::<u32>(entry, offset);
        offset += 4;
    }
    let mut kind = RawKind::Other;
    if common & ATTR_CMN_OBJTYPE != 0 {
        kind = match read::<u32>(entry, offset) {
            VREG => RawKind::File,
            VDIR => RawKind::Dir,
            VLNK => RawKind::Symlink,
            _ => RawKind::Other,
        };
        offset += 4;
    }
    let time = |flag: u32, offset: &mut usize| {
        if common & flag != 0 {
            let ts = read::<Timespec>(entry, *offset);
            *offset += std::mem::size_of::<Timespec>();
            unix::timestamp(ts.tv_sec, ts.tv_nsec)
        } else {
            None
        }
    };
    let created = time(ATTR_CMN_CRTIME, &mut offset);
    let modified = time(ATTR_CMN_MODTIME, &mut offset);
    let accessed = time(ATTR_CMN_ACCTIME, &mut offset);
    let mut mode = 0o777u32;
    if common & ATTR_CMN_ACCESSMASK != 0 {
        mode = read::<u32>(entry, offset);
        offset += 4;
    }
    let mut extra = Attrs::empty();
    if common & ATTR_CMN_FLAGS != 0 {
        if read::<u32>(entry, offset) & UF_HIDDEN != 0 {
            extra |= Attrs::HIDDEN;
        }
        offset += 4;
    }
    let mut file_id = 0u64;
    if common & ATTR_CMN_FILEID != 0 {
        file_id = read::<u64>(entry, offset);
        offset += 8;
    }
    let mut linked = false;
    if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
        linked = read::<u32>(entry, offset) > 1;
        offset += 4;
    }
    let mut size = None;
    if returned.fileattr & ATTR_FILE_DATALENGTH != 0 {
        size = u64::try_from(read::<i64>(entry, offset)).ok();
    }
    if name == "." || name == ".." || name.is_empty() {
        return None;
    }
    Some(RawEntry {
        attrs: unix::attrs(&name, mode, kind, extra),
        name,
        id: (u128::from(dev) << 64) | u128::from(file_id),
        linked,
        kind,
        size,
        created,
        modified,
        accessed,
    })
}

/// Copies the regular file `from` to `to`, where nothing is. One that is
/// to replace another, which `sync` says, lacks what [`protect_like`] gives
/// it once it has its name.
pub(super) fn copy_new(
    from: &Path,
    to: &Path,
    sync: bool,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> io::Result<CopyMethod> {
    let src = File::open(from)?;
    let meta = src.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let total = meta.len();
    let Err(error) = clone(from, to, !sync) else {
        let result = if progress(total, total) {
            Ok(CopyMethod::Reflink)
        } else {
            Err(unix::cancelled())
        };
        return result
            .and_then(|method| {
                if sync {
                    unlock(to)?;
                }
                strip_set_id(&meta, to)?;
                if sync {
                    to_disk(&File::open(to)?)?;
                }
                Ok(method)
            })
            .inspect_err(|_| {
                let _ = unlock(to);
                let _ = std::fs::remove_file(to);
            });
    };
    match error.raw_os_error() {
        // Another volume, a filesystem without clones, or a file that
        // cannot be cloned: copy the bytes.
        Some(libc::ENOTSUP | libc::EXDEV | libc::EINVAL | libc::EPERM | libc::EACCES) => {}
        _ => return Err(error),
    }
    let dst = unix::create_private(to)?;
    let result = unix::copy_sparse(&src, &dst, total, progress, &mut |offset, len, report| {
        unix::copy_range_buffered(&src, &dst, offset, len, report)
    })
    .map(|()| CopyMethod::Buffered);
    unix::finish(result, (&src, &dst), to, sync, |src, dst| {
        // SAFETY: both descriptors are open for the length of the call, and
        // the call allows for no state.
        let kept = unsafe {
            libc::fcopyfile(
                src.as_raw_fd(),
                dst.as_raw_fd(),
                std::ptr::null_mut(),
                if sync {
                    libc::COPYFILE_STAT | libc::COPYFILE_XATTR
                } else {
                    libc::COPYFILE_METADATA
                },
            )
        };
        if kept != 0 {
            // A file system without some of it: the permissions and the
            // time are what every one has.
            let _ = dst.set_permissions(meta.permissions());
            if let Ok(modified) = meta.modified() {
                let _ = dst.set_modified(modified);
            }
        }
        if sync {
            let _ = unlock(to);
        }
        let _ = strip_set_id(&meta, to);
    })
}

/// Clones the file `from` as `to`, with the attributes of its source and,
/// with `acl`, its access control list. A system before `CLONE_ACL` refuses
/// to clone with that; there it is copied after.
fn clone(from: &Path, to: &Path, acl: bool) -> io::Result<()> {
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    let clone = |flags| {
        // SAFETY: both are valid NUL-terminated paths that outlive the call.
        if unsafe { clonefile(c_from.as_ptr(), c_to.as_ptr(), flags) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    if !acl {
        return clone(0);
    }
    match clone(CLONE_ACL) {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => {
            clone(0)?;
            // What the file system cannot store is left out.
            let _ = copy_acl(from, to);
            Ok(())
        }
        result => result,
    }
}

fn copy_acl(from: &Path, to: &Path) -> io::Result<()> {
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are valid NUL-terminated paths that outlive the call,
    // and the call allows for no state.
    let kept = unsafe {
        libc::copyfile(
            c_from.as_ptr(),
            c_to.as_ptr(),
            std::ptr::null_mut(),
            libc::COPYFILE_ACL,
        )
    };
    if kept == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

/// Takes the setuid and setgid bits `source` has off the copy at `to`:
/// whoever put them on the source did not put them on the copy.
fn strip_set_id(source: &std::fs::Metadata, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    if source.mode() & 0o6000 == 0 {
        return Ok(());
    }
    unix::set_unix_mode(to, source.mode() & 0o777)
}

/// Takes the lock a copy has from its source off again, for as long as the
/// copy waits for its name: a locked file is given none.
fn unlock(file: &Path) -> io::Result<()> {
    let flags = std::fs::symlink_metadata(file)?.st_flags();
    if flags & LOCKED == 0 {
        return Ok(());
    }
    set_flags(file, flags & !LOCKED)
}

/// Gives the copy `to`, which has its name now, what could have kept it
/// from being renamed: the access control list of `from`, which may deny
/// that, and its lock.
pub(super) fn protect_like(from: &Path, to: &Path) -> io::Result<()> {
    let listed = copy_acl(from, to);
    let lock = std::fs::metadata(from)?.st_flags() & LOCKED;
    if lock == 0 {
        return listed;
    }
    set_flags(to, std::fs::symlink_metadata(to)?.st_flags() | lock).and(listed)
}

fn set_flags(path: &Path, flags: u32) -> io::Result<()> {
    let path = c_path(path)?;
    // SAFETY: `path` is NUL-terminated and outlives the call.
    if unsafe { libc::lchflags(path.as_ptr(), flags) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn copy_folder_metadata(from: &Path, to: &Path) -> io::Result<()> {
    let source = std::fs::metadata(from)?;
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are valid NUL-terminated paths that outlive the call,
    // and the call allows for no state.
    let kept = unsafe {
        libc::copyfile(
            c_from.as_ptr(),
            c_to.as_ptr(),
            std::ptr::null_mut(),
            libc::COPYFILE_METADATA,
        )
    };
    if kept == 0 {
        // With the time, which a folder that is locked now does not take.
        return Ok(());
    }
    let dir = File::open(to)?;
    dir.set_permissions(source.permissions())?;
    if let Ok(modified) = source.modified() {
        dir.set_modified(modified)?;
    }
    Ok(())
}

pub(super) fn open_disk(_path: &Path) -> Option<(u64, File)> {
    None
}

pub(super) fn sync_trees(paths: &[PathBuf], _opened: &[Arc<File>]) -> Vec<io::Result<()>> {
    // The drive each is on, unless it is a link or has gone.
    let handed_over = |path: &PathBuf| {
        super::sync_each(path, &|path| hand_over(&File::open(path)?))?;
        match std::fs::symlink_metadata(path) {
            Ok(meta) => Ok((meta.is_dir() || meta.is_file()).then(|| meta.st_dev())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let drives: Vec<io::Result<Option<u64>>> = paths.iter().map(handed_over).collect();
    // Once for all that is on it: this empties the drive's cache.
    let mut emptied: HashMap<u64, Result<(), (Option<i32>, io::ErrorKind)>> = HashMap::new();
    let flushed = |(drive, path): (io::Result<Option<u64>>, &PathBuf)| {
        let Some(drive) = drive? else {
            return Ok(());
        };
        let done = emptied.entry(drive).or_insert_with(|| {
            let flushed = File::open(path).and_then(|file| to_disk(&file));
            flushed.map_err(|e| (e.raw_os_error(), e.kind()))
        });
        done.map_err(|(code, kind)| code.map_or_else(|| kind.into(), io::Error::from_raw_os_error))
    };
    drives.into_iter().zip(paths).map(flushed).collect()
}

/// Waits until the file is on the disk. `File::sync_all` is `F_FULLFSYNC`
/// alone here, which only the file systems of local disks know: a network
/// share refuses it, and there `fsync` hands the bytes to the server.
pub(super) fn to_disk(file: &File) -> io::Result<()> {
    match retry_on_intr(|| fcntl_fullfsync(file)) {
        Err(e) if is_unsupported(e) => hand_over(file),
        result => Ok(result?),
    }
}

/// Hands what is written to the drive or the server, as far as the file
/// system has a call for that.
fn hand_over(file: &File) -> io::Result<()> {
    match retry_on_intr(|| fsync(file)) {
        Err(e) if is_unsupported(e) => Ok(()),
        result => Ok(result?),
    }
}

fn is_unsupported(error: Errno) -> bool {
    [
        Errno::NOTSUP,
        Errno::OPNOTSUPP,
        Errno::INVAL,
        Errno::NOTTY,
        Errno::NODEV,
    ]
    .contains(&error)
}

pub(super) fn stat(path: &Path) -> io::Result<RawEntry> {
    unix::stat(path)
}

pub(super) fn change_time(path: &Path) -> io::Result<i128> {
    unix::change_time(path)
}

pub(super) fn identity(path: &Path) -> io::Result<u128> {
    unix::identity(path)
}

pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    unix::rename_no_replace(from, to)
}

/// The rules of Windows on a volume Windows reads. Every file system of
/// macOS takes 255 UTF-16 units; what APFS makes of longer names in bytes
/// is left to it.
pub(super) fn name_rules(folder: &Path) -> NameRules {
    NameRules {
        windows: matches!(fs_type_of(folder).as_str(), "msdos" | "exfat" | "ntfs"),
        longest: Longest::Utf16,
    }
}

pub(super) fn remove_empty_file(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

pub(super) fn is_downloaded(path: &Path) -> io::Result<bool> {
    Ok(std::fs::symlink_metadata(path)?.st_flags() & SF_DATALESS == 0)
}

pub(super) fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    unix::symlink(target, at)
}

pub(super) fn unix_mode(path: &Path) -> io::Result<Option<u32>> {
    unix::unix_mode(path)
}

pub(super) fn special_kind(path: &Path) -> io::Result<Option<super::SpecialKind>> {
    unix::special_kind(path)
}

pub(super) fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    unix::set_unix_mode(path, mode)
}

pub(super) fn junction(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "directory junctions exist on Windows only",
    ))
}

pub(super) fn allocated_size(path: &Path) -> io::Result<u64> {
    unix::allocated_size(path)
}

// Same signature as the Linux version, which can fail.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn shared_extents(_path: &Path) -> io::Result<Option<bool>> {
    Ok(None)
}

/// The file system type name `statfs` reports for a mount point, or for
/// anything on it.
#[must_use]
pub fn fs_type_of(mount_point: &Path) -> String {
    rustix::fs::statfs(mount_point).ok().map_or_default(|stat| {
        let bytes: Vec<u8> = stat
            .f_fstypename
            .iter()
            .take_while(|&&c| c != 0)
            .map(|c| c.to_ne_bytes()[0])
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    })
}
