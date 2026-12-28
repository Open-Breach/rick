//! Linux: `getdents` + `statx` through a directory fd, `FICLONE`,
//! `copy_file_range`, `FIEMAP`.

use std::collections::HashMap;
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use rustix::fs::{AtFlags, Dir, FileType, Gid, Mode, OFlags, Statx, StatxFlags, Uid, XattrFlags};
use rustix::io::{Errno, retry_on_intr};
use types::Attrs;

use super::names::{Longest, NameRules};
use super::unix;
use super::{CopyMethod, RawEntry, RawKind};

/// Batches at least this large are stat'ed on the compute pool; smaller
/// ones are not worth the hand-off.
const PARALLEL_STAT_FROM: usize = 64;

pub(super) struct DirReader {
    fd: OwnedFd,
    dir: Dir,
    dev: u64,
}

impl DirReader {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let stat = rustix::fs::fstat(&fd)?;
        let dir = Dir::read_from(&fd)?;
        Ok(Self {
            fd,
            dir,
            dev: stat.st_dev,
        })
    }

    pub(super) fn next_batch(&mut self, max: usize) -> io::Result<Vec<RawEntry>> {
        let mut names: Vec<(Box<CStr>, RawKind, u64)> = Vec::with_capacity(max);
        while names.len() < max {
            match self.dir.next() {
                None => break,
                Some(Err(e)) => return Err(e.into()),
                Some(Ok(entry)) => {
                    let name = entry.file_name();
                    if name == c"." || name == c".." {
                        continue;
                    }
                    names.push((name.into(), kind_of(entry.file_type()), entry.ino()));
                }
            }
        }
        let (fd, dev) = (self.fd.as_fd(), self.dev);
        let stat =
            |(name, kind, ino): &(Box<CStr>, RawKind, u64)| stat_one(fd, dev, name, *kind, *ino);
        let entries = if names.len() >= PARALLEL_STAT_FROM {
            runtime::compute::pool().install(|| names.par_iter().map(stat).collect())
        } else {
            names.iter().map(stat).collect()
        };
        Ok(entries)
    }
}

fn kind_of(file_type: FileType) -> RawKind {
    match file_type {
        FileType::RegularFile => RawKind::File,
        FileType::Directory => RawKind::Dir,
        FileType::Symlink => RawKind::Symlink,
        _ => RawKind::Other,
    }
}

fn id(dev: u64, ino: u64) -> u128 {
    (u128::from(dev) << 64) | u128::from(ino)
}

fn stat_one(dirfd: BorrowedFd<'_>, dev: u64, name: &CStr, dkind: RawKind, ino: u64) -> RawEntry {
    let os_name: OsString = OsStr::from_bytes(name.to_bytes()).to_owned();
    match rustix::fs::statx(
        dirfd,
        name,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::STATX_DONT_SYNC,
        StatxFlags::BASIC_STATS | StatxFlags::BTIME,
    ) {
        Ok(stx) => from_statx(os_name, &stx),
        Err(_) => RawEntry {
            attrs: unix::attrs(&os_name, 0o777, dkind, Attrs::empty()),
            name: os_name,
            id: id(dev, ino),
            linked: false,
            kind: dkind,
            size: None,
            created: None,
            modified: None,
            accessed: None,
        },
    }
}

fn from_statx(name: OsString, stx: &Statx) -> RawEntry {
    let mode = u32::from(stx.stx_mode);
    let kind = kind_of(FileType::from_raw_mode(mode));
    let time = |t: rustix::fs::StatxTimestamp| unix::timestamp(t.tv_sec, i64::from(t.tv_nsec));
    let has = |flag: StatxFlags| StatxFlags::from_bits_retain(stx.stx_mask).contains(flag);
    RawEntry {
        attrs: unix::attrs(&name, mode, kind, Attrs::empty()),
        name,
        // Its own device: a mount in the folder is on another one.
        id: id(
            rustix::fs::makedev(stx.stx_dev_major, stx.stx_dev_minor),
            stx.stx_ino,
        ),
        linked: kind != RawKind::Dir && stx.stx_nlink > 1,
        kind,
        size: has(StatxFlags::SIZE).then_some(stx.stx_size),
        created: has(StatxFlags::BTIME)
            .then(|| time(stx.stx_btime))
            .flatten(),
        modified: has(StatxFlags::MTIME)
            .then(|| time(stx.stx_mtime))
            .flatten(),
        accessed: has(StatxFlags::ATIME)
            .then(|| time(stx.stx_atime))
            .flatten(),
    }
}

/// Copies the regular file `from` to `to`, where nothing is.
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
    let dst = unix::create_private(to)?;

    let result = (|| {
        match retry_on_intr(|| rustix::fs::ioctl_ficlone(&dst, &src)) {
            Ok(()) => {
                if !progress(total, total) {
                    return Err(unix::cancelled());
                }
                return Ok(CopyMethod::Reflink);
            }
            // Not the same filesystem, or one without reflinks: copy bytes.
            Err(
                rustix::io::Errno::XDEV
                | rustix::io::Errno::INVAL
                | rustix::io::Errno::OPNOTSUPP
                | rustix::io::Errno::NOTTY
                | rustix::io::Errno::NOSYS
                | rustix::io::Errno::PERM
                | rustix::io::Errno::TXTBSY
                | rustix::io::Errno::BADF,
            ) => {}
            Err(e) => return Err(e.into()),
        }
        let mut method = CopyMethod::Kernel;
        unix::copy_sparse(&src, &dst, total, progress, &mut |offset, len, report| {
            copy_range(&src, &dst, offset, len, report, &mut method)
        })?;
        Ok(method)
    })();
    unix::finish(result, (&src, &dst), to, sync, |src, dst| {
        keep_metadata(src, dst, to);
    })
}

/// Gives `dst`, the new file or folder at `at`, the metadata of `src`: owner
/// and group first, since a change of them clears bits, then the extended
/// attributes, the POSIX ACLs among them, while the entry is still open to
/// its owner for writing, then the mode, and the modification time last.
/// Each is kept where the system and the file system let it be.
fn keep_metadata(src: &File, dst: &File, at: &Path) {
    let (Ok(from), Ok(new)) = (src.metadata(), dst.metadata()) else {
        return;
    };
    keep_owner(&from, &new, dst, at);
    keep_xattrs(src, dst);
    let owned = dst.metadata().unwrap_or(new);
    let mode = if from.is_dir() {
        // A folder that hands its group down goes on doing so, for the
        // group it was given for.
        let hands_down = owned.mode()
            | if owned.gid() == from.gid() {
                from.mode()
            } else {
                0
            };
        (from.mode() & 0o1777) | (hands_down & 0o2000)
    } else {
        // Never setuid or setgid: whoever put them on the source did not
        // put them on this file, and a file system that is mounted without
        // them would be a way around that.
        from.mode() & 0o777
    };
    if let Err(error) = rustix::fs::fchmod(dst, Mode::from_raw_mode(mode)) {
        tracing::debug!(%error, at = %at.display(), "the copy keeps its own permissions");
    }
    if let Ok(modified) = from.modified() {
        let _ = dst.set_modified(modified);
    }
}

/// The owner and the group, or the group alone, where that is permitted. In
/// a folder that hands its group down the entry keeps the one it got there.
fn keep_owner(from: &Metadata, new: &Metadata, dst: &File, at: &Path) {
    let handed_down = std::fs::metadata(super::folder_of(at)).is_ok_and(|m| m.mode() & 0o2000 != 0);
    let owner = (new.uid() != from.uid()).then(|| Uid::from_raw(from.uid()));
    let group = (new.gid() != from.gid() && !handed_down).then(|| Gid::from_raw(from.gid()));
    if owner.is_none() && group.is_none() {
        return;
    }
    if rustix::fs::fchown(dst, owner, group).is_err() && group.is_some() {
        let _ = rustix::fs::fchown(dst, None, group);
    }
}

/// The extended attributes, but for the `security` ones: capabilities would
/// make a program of the copy that the system trusts, and a label belongs
/// to the place, which gives the copy its own.
fn keep_xattrs(src: &File, dst: &File) {
    let Ok(names) = grown(|buffer| rustix::fs::flistxattr(src, buffer)) else {
        return;
    };
    for name in names.split_inclusive(|byte| *byte == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else {
            continue;
        };
        if name.to_bytes().starts_with(b"security.") {
            continue;
        }
        let kept = grown(|buffer| rustix::fs::fgetxattr(src, name, buffer))
            .and_then(|value| rustix::fs::fsetxattr(dst, name, &value, XattrFlags::empty()));
        if let Err(error) = kept {
            tracing::debug!(%error, ?name, "an extended attribute was not kept");
        }
    }
}

/// What `read` puts into a buffer that is as large as it asks for.
fn grown(
    mut read: impl FnMut(&mut [u8]) -> rustix::io::Result<usize>,
) -> rustix::io::Result<Vec<u8>> {
    /// The kernel's limit for a list of names and for a value.
    const MOST: usize = 64 * 1024;
    let mut buffer = vec![0u8; 1024];
    loop {
        match read(&mut buffer) {
            Ok(length) => {
                buffer.truncate(length);
                return Ok(buffer);
            }
            Err(rustix::io::Errno::RANGE) if buffer.len() < MOST => buffer.resize(MOST, 0),
            Err(e) => return Err(e),
        }
    }
}

pub(super) fn copy_folder_metadata(from: &Path, to: &Path) -> io::Result<()> {
    keep_metadata(&File::open(from)?, &File::open(to)?, to);
    Ok(())
}

pub(super) fn to_disk(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// The whole file system at once: the kernel knows better than a walk what
/// of it is not written yet. It has to be shown something on it that may be
/// opened; where neither the folder, which one may write to but not list,
/// nor the entry itself is that, every disk is waited for, which anybody may
/// ask for.
pub(super) fn sync_trees(paths: &[PathBuf], opened: &[Arc<File>]) -> Vec<io::Result<()>> {
    let device = |file: &File| Ok::<_, io::Error>(file.metadata()?.dev());
    let opened: HashMap<u64, &File> = opened
        .iter()
        .filter_map(|file| Some((device(file).ok()?, &**file)))
        .collect();
    let mut disks = HashMap::new();
    let mut folders: HashMap<&Path, (rustix::io::Result<()>, bool)> = HashMap::new();
    let mut sync = |path| {
        let folder = super::folder_of(path);
        let (done, by_file) = if let Some(known) = folders.get(folder) {
            *known
        } else {
            let known = if let Some(file) = opened_on_its_disk(path)? {
                let disk = device(&file)?;
                *disks.entry(disk).or_insert_with(|| {
                    let synced = rustix::fs::syncfs(opened.get(&disk).copied().unwrap_or(&file));
                    (synced, is_fuse(&file))
                })
            } else {
                rustix::fs::sync();
                (Ok(()), false)
            };
            *folders.entry(folder).or_insert(known)
        };
        done?;
        if by_file {
            super::sync_each(path, &sync_file)?;
        }
        Ok(())
    };
    paths.iter().map(|path| sync(path)).collect()
}

/// Whether a program serves the file system the file is on. The kernel does
/// not pass a `syncfs` on to it, but the `fsync` of a file.
fn is_fuse(file: &File) -> bool {
    const FUSE: u32 = 0x6573_5546;
    // As wide as the machine's words, and no wider value is in use.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    rustix::fs::fstatfs(file).is_ok_and(|fs| fs.f_type as u32 == FUSE)
}

/// Waits until the file is on the disk. One that may not be read is left to
/// the system, and so is one whose file system has no call for this.
fn sync_file(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    match File::open(path) {
        Ok(file) => match retry_on_intr(|| rustix::fs::fsync(&file)) {
            Err(Errno::INVAL | Errno::NOTSUP) => Ok(()),
            done => Ok(done?),
        },
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(e) => Err(e),
    }
}

/// The file system `path` is on, by its device number, held open.
pub(super) fn open_disk(path: &Path) -> Option<(u64, File)> {
    let folder = File::open(super::folder_of(path)).ok()?;
    let device = folder.metadata().ok()?.dev();
    Some((device, folder))
}

/// The folder `path` is in, or else the entry itself; `None` when the user
/// may open neither.
fn opened_on_its_disk(path: &Path) -> io::Result<Option<File>> {
    match File::open(super::folder_of(path)) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // Not what a link points to, which may be on another disk.
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let entry = rustix::fs::open(path, flags, Mode::empty());
            Ok(entry.ok().map(File::from))
        }
        folder => folder.map(Some),
    }
}

/// Copies a range with `copy_file_range`, falling back to buffered I/O when
/// the kernel or filesystem refuses.
fn copy_range(
    src: &File,
    dst: &File,
    offset: u64,
    len: u64,
    report: &mut dyn FnMut(u64) -> bool,
    method: &mut CopyMethod,
) -> io::Result<()> {
    let end = offset + len;
    let mut done = offset;
    while done < end {
        let (mut off_in, mut off_out) = (done, done);
        let want = usize::try_from(end - done).unwrap_or(usize::MAX);
        let copied = retry_on_intr(|| {
            rustix::fs::copy_file_range(src, Some(&mut off_in), dst, Some(&mut off_out), want)
        });
        match copied {
            Ok(0) => break, // the source shrank under us
            Ok(n) => {
                done += n as u64;
                if !report(done) {
                    return Err(unix::cancelled());
                }
            }
            Err(
                rustix::io::Errno::XDEV
                | rustix::io::Errno::INVAL
                | rustix::io::Errno::NOSYS
                | rustix::io::Errno::OPNOTSUPP
                | rustix::io::Errno::TXTBSY,
            ) => {
                *method = CopyMethod::Buffered;
                return unix::copy_range_buffered(src, dst, done, end - done, report);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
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

/// The rules of Windows on a volume Windows reads, told by the type of the
/// mount in `/proc/self/mountinfo`; elsewhere the longest name `statvfs`
/// reports, in bytes.
pub(super) fn name_rules(folder: &Path) -> NameRules {
    use std::os::unix::fs::MetadataExt as _;
    let windows = std::fs::metadata(folder).is_ok_and(|meta| {
        let device = (rustix::fs::major(meta.dev()), rustix::fs::minor(meta.dev()));
        std::fs::read_to_string("/proc/self/mountinfo")
            .is_ok_and(|mounts| is_of_windows(fs_type(&mounts, device).unwrap_or_default()))
    });
    let longest = if windows {
        Longest::Utf16
    } else {
        rustix::fs::statvfs(folder).map_or(Longest::Unknown, |vfs| Longest::Bytes(vfs.f_namemax))
    };
    NameRules { windows, longest }
}

/// The file system type of the mounted device, from the text of
/// `mountinfo`: `36 35 8:1 / /mnt rw,noatime shared:1 - exfat /dev/sda1 rw`.
fn fs_type(mounts: &str, (major, minor): (u32, u32)) -> Option<&str> {
    let device = format!("{major}:{minor}");
    mounts.lines().find_map(|line| {
        let (mount, source) = line.split_once(" - ")?;
        (mount.split(' ').nth(2)? == device).then(|| source.split(' ').next())?
    })
}

/// Whether a type is FAT, exFAT or NTFS. `fuseblk` is a block device behind
/// a FUSE driver, which is what NTFS-3G and the exFAT driver are.
fn is_of_windows(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "vfat" | "msdos" | "exfat" | "ntfs" | "ntfs3" | "fuseblk"
    )
}

pub(super) fn remove_empty_file(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

pub(super) fn is_downloaded(path: &Path) -> io::Result<bool> {
    std::fs::symlink_metadata(path).map(|_| true)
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

// The FIEMAP ioctl, which the libc crate does not expose.

// Field names mirror `struct fiemap_extent` and `struct fiemap` in
// `linux/fiemap.h` so the layout can be checked against the header.
#[allow(clippy::struct_field_names)]
#[repr(C)]
#[derive(Clone, Copy)]
struct FiemapExtent {
    fe_logical: u64,
    fe_physical: u64,
    fe_length: u64,
    fe_reserved64: [u64; 2],
    fe_flags: u32,
    fe_reserved: [u32; 3],
}

#[allow(clippy::struct_field_names)]
#[repr(C)]
struct Fiemap {
    fm_start: u64,
    fm_length: u64,
    fm_flags: u32,
    fm_mapped_extents: u32,
    fm_extent_count: u32,
    fm_reserved: u32,
}

const EXTENTS_PER_CALL: usize = 256;

#[repr(C)]
struct FiemapBuffer {
    header: Fiemap,
    extents: [FiemapExtent; EXTENTS_PER_CALL],
}

const FS_IOC_FIEMAP: u64 = 0xC020_660B;
const FIEMAP_FLAG_SYNC: u32 = 0x1;
const FIEMAP_EXTENT_LAST: u32 = 0x1;
const FIEMAP_EXTENT_SHARED: u32 = 0x2000;

pub(super) fn shared_extents(path: &Path) -> io::Result<Option<bool>> {
    let file = File::open(path)?;
    let zero_extent = FiemapExtent {
        fe_logical: 0,
        fe_physical: 0,
        fe_length: 0,
        fe_reserved64: [0; 2],
        fe_flags: 0,
        fe_reserved: [0; 3],
    };
    let mut buffer = Box::new(FiemapBuffer {
        header: Fiemap {
            fm_start: 0,
            fm_length: 0,
            fm_flags: 0,
            fm_mapped_extents: 0,
            fm_extent_count: 0,
            fm_reserved: 0,
        },
        extents: [zero_extent; EXTENTS_PER_CALL],
    });
    let mut start = 0u64;
    loop {
        buffer.header = Fiemap {
            fm_start: start,
            fm_length: u64::MAX - start,
            fm_flags: FIEMAP_FLAG_SYNC,
            fm_mapped_extents: 0,
            fm_extent_count: u32::try_from(EXTENTS_PER_CALL).unwrap_or(u32::MAX),
            fm_reserved: 0,
        };
        // SAFETY: `FS_IOC_FIEMAP` takes a pointer to a `struct fiemap`
        // followed by `fm_extent_count` `struct fiemap_extent`s, which is
        // exactly the layout of `FiemapBuffer` (`repr(C)`, extents directly
        // after the header). The buffer outlives the call and the kernel
        // writes at most `fm_extent_count` extents.
        let rc = unsafe {
            libc::ioctl(
                file.as_raw_fd(),
                FS_IOC_FIEMAP as _,
                std::ptr::from_mut::<FiemapBuffer>(&mut buffer).cast::<libc::c_void>(),
            )
        };
        if rc != 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::ENOTTY | libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS) => Ok(None),
                _ => Err(error),
            };
        }
        let mapped = (buffer.header.fm_mapped_extents as usize).min(EXTENTS_PER_CALL);
        if mapped == 0 {
            return Ok(Some(false));
        }
        for extent in &buffer.extents[..mapped] {
            if extent.fe_flags & FIEMAP_EXTENT_SHARED != 0 {
                return Ok(Some(true));
            }
            if extent.fe_flags & FIEMAP_EXTENT_LAST != 0 {
                return Ok(Some(false));
            }
        }
        let last = buffer.extents[mapped - 1];
        start = last.fe_logical + last.fe_length;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The top folder of most file systems has the same inode, so it is the
    /// device that tells the mounts in a folder apart.
    #[test]
    fn a_mount_in_a_listed_folder_has_the_identity_of_its_own() {
        let mut reader = DirReader::open(Path::new("/")).unwrap_or_else(|e| panic!("{e}"));
        let entries = reader
            .next_batch(usize::from(u16::MAX))
            .unwrap_or_else(|e| panic!("{e}"));
        let of = |name: &str| {
            let entry = entries.iter().find(|entry| entry.name == name);
            entry.unwrap_or_else(|| panic!("/{name}")).id
        };
        assert_ne!(of("proc"), of("sys"));
        for name in ["proc", "sys"] {
            let alone = unix::stat(&Path::new("/").join(name)).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(of(name), alone.id, "/{name}");
        }
    }

    #[test]
    fn the_type_of_a_mount_is_found_by_its_device() {
        let mounts = "\
29 1 259:2 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p2 rw
61 29 8:1 / /run/media/me/MY\\040STICK rw,nosuid shared:33 master:2 - exfat /dev/sda1 rw
62 29 8:17 / /mnt/win rw - fuseblk /dev/sdb1 rw
70 29 0:52 / /mnt/host rw - fuse.sshfs me@host:/ rw
";
        for (device, found, windows) in [
            ((259, 2), Some("ext4"), false),
            ((8, 1), Some("exfat"), true),
            ((8, 17), Some("fuseblk"), true),
            ((0, 52), Some("fuse.sshfs"), false),
            ((8, 2), None, false),
        ] {
            assert_eq!(fs_type(mounts, device), found);
            assert_eq!(is_of_windows(found.unwrap_or_default()), windows);
        }
    }

    /// A disk's error is told once to whoever asks, so the one that had it
    /// open before is asked, and not a file opened after everybody else.
    #[test]
    fn a_disk_is_waited_for_where_it_was_opened_before() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap_or_else(|e| panic!("{e}"));
        let (_, disk) = open_disk(&file).unwrap_or_else(|| panic!("a folder opens"));
        let paths = [file];
        let done = sync_trees(&paths, &[Arc::new(disk)]);
        assert!(done.iter().all(Result::is_ok), "{done:?}");
        // Of the same disk, and nothing can be waited for through it.
        let flags = OFlags::PATH | OFlags::CLOEXEC;
        let deaf = rustix::fs::open(dir.path(), flags, Mode::empty());
        let deaf = deaf.unwrap_or_else(|e| panic!("{e}"));
        let done = sync_trees(&paths, &[Arc::new(File::from(deaf))]);
        assert!(done.iter().all(Result::is_err), "{done:?}");
    }

    /// From now on this thread is told that closing a file ended with an
    /// I/O error, as on a server that has run full.
    fn fail_to_close() {
        let step = |code: u32, jf, k| libc::sock_filter {
            code: u16::try_from(code).unwrap_or_else(|e| panic!("{e}")),
            jt: 0,
            jf,
            k,
        };
        let call = u32::try_from(libc::SYS_close).unwrap_or_else(|e| panic!("{e}"));
        let error = libc::EIO.unsigned_abs();
        let mut steps = [
            // The number of the call is what the kernel's data begins with.
            step(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
            step(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, call),
            step(
                libc::BPF_RET | libc::BPF_K,
                0,
                libc::SECCOMP_RET_ERRNO | error,
            ),
            step(libc::BPF_RET | libc::BPF_K, 0, libc::SECCOMP_RET_ALLOW),
        ];
        let filter = libc::sock_fprog {
            len: 4,
            filter: steps.as_mut_ptr(),
        };
        // SAFETY: both calls concern this thread alone, and `filter` with the
        // `steps` it points to outlives the second.
        let set = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const filter,
                ) == 0
        };
        assert!(set, "{}", io::Error::last_os_error());
    }

    /// Some file systems say only when a file is closed that they could not
    /// store what it was given: that is a failed copy, of which nothing
    /// stays.
    #[test]
    fn a_copy_is_only_whole_when_it_was_closed() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::write(&from, b"content").unwrap_or_else(|e| panic!("{e}"));
        let streamed = dir.path().join("streamed");
        let paths = (from.clone(), to.clone(), streamed.clone());
        let results = std::thread::spawn(move || {
            let (from, to, streamed) = paths;
            fail_to_close();
            let copied = super::super::copy_file(&from, &to, false, &mut |_, _| true).map(drop);
            let placed = super::super::NewFile::create(&streamed, false)
                .and_then(|(file, new)| new.place(file));
            [copied, placed]
        });
        let results = results.join().unwrap_or_else(|_| panic!("it panicked"));
        for result in results {
            let code = result.map_err(|e| e.raw_os_error());
            assert_eq!(code, Err(Some(libc::EIO)));
        }
        assert!(from.exists() && !to.exists() && !streamed.exists());
    }
}
