//! Pieces shared by the Linux and macOS filesystem code.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::IntoRawFd as _;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::{Duration, SystemTime};

use rustix::fs::SeekFrom;
use rustix::io::retry_on_intr;
use types::Attrs;

use super::{RawEntry, RawKind, SpecialKind};

/// A `timespec`-like pair as a `SystemTime`; `None` for times before 1970.
pub(super) fn timestamp(secs: i64, nanos: i64) -> Option<SystemTime> {
    let secs = u64::try_from(secs).ok()?;
    let nanos = u32::try_from(nanos).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
}

/// Attribute flags from a Unix mode and name. `extra` carries platform
/// flags already decided (macOS `UF_HIDDEN`, for instance).
pub(super) fn attrs(name: &OsStr, mode: u32, kind: RawKind, extra: Attrs) -> Attrs {
    let mut attrs = extra;
    if name.as_encoded_bytes().first() == Some(&b'.') {
        attrs |= Attrs::HIDDEN;
    }
    if mode & 0o222 == 0 {
        attrs |= Attrs::READONLY;
    }
    if kind == RawKind::File && mode & 0o111 != 0 {
        attrs |= Attrs::EXECUTABLE;
    }
    attrs
}

pub(super) fn stat(path: &Path) -> io::Result<RawEntry> {
    let meta = std::fs::symlink_metadata(path)?;
    let name: OsString = path.file_name().map_or_default(ToOwned::to_owned);
    let file_type = meta.file_type();
    let kind = if file_type.is_symlink() {
        RawKind::Symlink
    } else if file_type.is_dir() {
        RawKind::Dir
    } else if file_type.is_file() {
        RawKind::File
    } else {
        RawKind::Other
    };
    Ok(RawEntry {
        id: (u128::from(meta.dev()) << 64) | u128::from(meta.ino()),
        linked: kind != RawKind::Dir && meta.nlink() > 1,
        kind,
        size: matches!(kind, RawKind::File | RawKind::Symlink).then_some(meta.len()),
        created: meta.created().ok(),
        modified: meta.modified().ok(),
        accessed: meta.accessed().ok(),
        attrs: attrs(&name, meta.mode(), kind, platform_flags(&meta)),
        name,
    })
}

#[cfg(target_os = "macos")]
fn platform_flags(meta: &std::fs::Metadata) -> Attrs {
    use std::os::macos::fs::MetadataExt as _;
    const UF_HIDDEN: u32 = 0x8000;
    if meta.st_flags() & UF_HIDDEN != 0 {
        Attrs::HIDDEN
    } else {
        Attrs::empty()
    }
}

#[cfg(not(target_os = "macos"))]
fn platform_flags(_meta: &std::fs::Metadata) -> Attrs {
    Attrs::empty()
}

pub(super) fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

pub(super) fn unix_mode(path: &Path) -> io::Result<Option<u32>> {
    use std::os::unix::fs::PermissionsExt as _;
    Ok(Some(
        std::fs::symlink_metadata(path)?.permissions().mode() & 0o7777,
    ))
}

pub(super) fn special_kind(path: &Path) -> io::Result<Option<SpecialKind>> {
    use std::os::unix::fs::FileTypeExt as _;
    let kind = std::fs::metadata(path)?.file_type();
    Ok(if kind.is_socket() {
        Some(SpecialKind::Socket)
    } else if kind.is_fifo() {
        Some(SpecialKind::Pipe)
    } else if kind.is_char_device() {
        Some(SpecialKind::CharDevice)
    } else if kind.is_block_device() {
        Some(SpecialKind::BlockDevice)
    } else {
        None
    })
}

pub(super) fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o7777))
}

pub(super) fn allocated_size(path: &Path) -> io::Result<u64> {
    Ok(std::fs::symlink_metadata(path)?.blocks() * 512)
}

/// Creates the target of a copy, open to its owner alone; there must be
/// nothing at `to`.
pub(super) fn create_private(to: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
}

/// `st_ctime` of what `path` leads to, in nanoseconds.
pub(super) fn change_time(path: &Path) -> io::Result<i128> {
    let meta = std::fs::metadata(path)?;
    Ok(i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()))
}

/// Device and inode of what `path` leads to, following links.
pub(super) fn identity(path: &Path) -> io::Result<u128> {
    let meta = std::fs::metadata(path)?;
    Ok((u128::from(meta.dev()) << 64) | u128::from(meta.ino()))
}

/// `renameat2` or `renameatx_np` with the flag that never replaces, and
/// [`rename_unless_taken`] where the file system refuses the flag.
pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags};
    use rustix::io::Errno;
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::EXIST) if is_its_own_target(from, to) => std::fs::rename(from, to),
        Err(e) if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {
            rename_unless_taken(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

/// A rename that does not replace, without the flag: a file is linked to
/// its new name, which fails when the name is taken, and loses the old one.
/// A folder, and a file on a file system without hard links, is renamed
/// after a look at the name; all a folder could still replace in between is
/// an empty folder.
pub(super) fn rename_unless_taken(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return if is_its_own_target(from, to) {
            std::fs::rename(from, to)
        } else {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        };
    }
    if !std::fs::symlink_metadata(from)?.is_dir() {
        match std::fs::hard_link(from, to) {
            Ok(()) => {
                return std::fs::remove_file(from).inspect_err(|_| {
                    let _ = std::fs::remove_file(to);
                });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            Err(_) => {}
        }
    }
    std::fs::rename(from, to)
}

/// Whether `to`, which exists, is `from` under a spelling of its name the
/// file system does not tell apart (`a.txt` and `A.txt`, a composed and a
/// decomposed `é`): the same entry, in the same folder, that the folder
/// does not list as `to`.
fn is_its_own_target(from: &Path, to: &Path) -> bool {
    if from == to {
        return true;
    }
    let id = |path: &Path| std::fs::symlink_metadata(path).map(|m| (m.dev(), m.ino()));
    let (Ok(source), Ok(target)) = (id(from), id(to)) else {
        return false;
    };
    let (Some(from_dir), Some(to_dir)) = (from.parent(), to.parent()) else {
        return false;
    };
    source == target
        && super::same_file(from_dir, to_dir).unwrap_or(false)
        && std::fs::read_dir(to_dir).is_ok_and(|mut names| {
            !names.any(|e| e.is_ok_and(|e| Some(&*e.file_name()) == to.file_name()))
        })
}

/// Copies `[offset, length)` of the source into the target, calling
/// `report(done)` as bytes land; `report` returns whether to keep going.
pub(super) type RangeCopier<'a> =
    dyn FnMut(u64, u64, &mut dyn FnMut(u64) -> bool) -> io::Result<()> + 'a;

/// Copies the data segments of `src` into `dst`, leaving holes where `src`
/// has them, through `copy_range(offset, length, report)`. `report(done)`
/// returns whether to keep going. Filesystems without `SEEK_DATA` are copied
/// as one segment.
pub(super) fn copy_sparse(
    src: &File,
    dst: &File,
    total: u64,
    progress: &mut dyn FnMut(u64, u64) -> bool,
    copy_range: &mut RangeCopier<'_>,
) -> io::Result<()> {
    let mut offset = 0u64;
    let mut segments = 0usize;
    while offset < total {
        let data = match rustix::fs::seek(src, SeekFrom::Data(offset)) {
            Ok(pos) => pos.min(total),
            // No more data before the end of the file: the rest is one hole.
            Err(rustix::io::Errno::NXIO) => break,
            // The filesystem cannot tell holes from data: everything is data.
            Err(_) if segments == 0 => {
                copy_range(0, total, &mut |done| progress(done, total))?;
                break;
            }
            Err(e) => return Err(e.into()),
        };
        let hole = rustix::fs::seek(src, SeekFrom::Hole(data)).map_or(total, |pos| pos.min(total));
        if hole > data {
            copy_range(data, hole - data, &mut |done| progress(done, total))?;
        }
        segments += 1;
        offset = hole;
    }
    // Extend the target to the full length so a trailing hole is kept.
    if dst.metadata()?.len() < total {
        dst.set_len(total)?;
    }
    if !progress(total, total) {
        return Err(cancelled());
    }
    Ok(())
}

/// Copies `[offset, offset + len)` with positioned reads and writes.
pub(super) fn copy_range_buffered(
    src: &File,
    dst: &File,
    offset: u64,
    len: u64,
    report: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    let mut buffer = vec![0u8; 1 << 20];
    let mut done = offset;
    let end = offset + len;
    while done < end {
        let want = usize::try_from((end - done).min(buffer.len() as u64)).unwrap_or(buffer.len());
        let read = retry_on_intr(|| rustix::io::pread(src, &mut buffer[..want], done))?;
        if read == 0 {
            break; // the source shrank under us
        }
        dst.write_all_at(&buffer[..read], done)?;
        done += read as u64;
        if !report(done) {
            return Err(cancelled());
        }
    }
    Ok(())
}

pub(super) fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "copy cancelled")
}

/// What the file system says to `file` being closed. One that hands on what
/// it is given (`sshfs`, NFS) says only then what it could not store, and a
/// `File` that is dropped passes that over, so a second descriptor of it is
/// closed here.
pub(super) fn closed(file: &File) -> io::Result<()> {
    let second = file.try_clone()?.into_raw_fd();
    // SAFETY: the descriptor was given up right above, so it is open and
    // nobody else closes it.
    if unsafe { libc::close(second) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Ends the copy into `dst`, which [`create_private`] made at `to`: gives it
/// the source's metadata through `keep`, asks whether all of it was taken
/// and, for one that is to take another file's place, waits until it is on
/// the disk. A copy that failed is removed.
pub(super) fn finish(
    copied: io::Result<super::CopyMethod>,
    (src, dst): (&File, &File),
    to: &Path,
    sync: bool,
    keep: impl FnOnce(&File, &File),
) -> io::Result<super::CopyMethod> {
    copied
        .and_then(|method| {
            keep(src, dst);
            if sync {
                super::imp::to_disk(dst)?;
            }
            closed(dst)?;
            Ok(method)
        })
        .inspect_err(|_| {
            let _ = std::fs::remove_file(to);
        })
}
