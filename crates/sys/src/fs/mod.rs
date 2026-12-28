//! Filesystem fast paths the local provider needs and no portable API offers.
//!
//! - [`DirReader`] lists a directory in batches with every attribute the
//!   `Entry` type carries, from one bulk syscall per batch where the OS has
//!   one (`getattrlistbulk`, `GetFileInformationByHandleEx`) and from
//!   `getdents` plus `statx` on Linux.
//! - [`copy_file`] copies one regular file the fastest way the volume allows:
//!   a reflink (`FICLONE`, `clonefile`), an in-kernel copy
//!   (`copy_file_range`, `CopyFileExW`), or a buffered copy, skipping holes
//!   so sparse files stay sparse. The copy keeps the file's metadata, as
//!   [`copy_folder_metadata`] does for a folder.
//! - What replaces a file is written beside it under a hidden name and takes
//!   its place when it is complete: [`copy_file`] and [`NewFile`].
//! - [`resolve_below`] tells where a path of an archive's entry leads once
//!   the links on the way are followed, before anything is written there.
//! - [`NameRules`] knows which names the file system of a folder refuses.
//! - [`allocated_size`] and [`shared_extents`] answer what a copy did.

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use types::Attrs;

mod below;
pub use below::{Below, resolve_below};

mod names;
pub use names::{NameProblem, NameRules};

#[cfg(unix)]
mod unix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
use windows as imp;

#[cfg(target_os = "macos")]
pub use macos::fs_type_of;

/// What kind of thing a directory entry is, before any link is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawKind {
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A symbolic link (or, on Windows, a junction).
    Symlink,
    /// Anything else.
    Other,
}

/// One directory entry as the OS reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    /// The name within the directory.
    pub name: OsString,
    /// Provider-scoped identity: device and inode on Unix, volume serial
    /// and file id on Windows.
    pub id: u128,
    /// Whether the file has other names, in this folder or another one (hard
    /// links), which all report its `id`. Windows does not say so of a
    /// listed file: there it is never set.
    pub linked: bool,
    /// File, directory, link or other.
    pub kind: RawKind,
    /// Size in bytes, when known.
    pub size: Option<u64>,
    /// Creation time, when the filesystem records it.
    pub created: Option<SystemTime>,
    /// Modification time.
    pub modified: Option<SystemTime>,
    /// Access time.
    pub accessed: Option<SystemTime>,
    /// Attribute flags.
    pub attrs: Attrs,
}

impl RawEntry {
    /// The id of the entry at `path` in a list: that of its file, or for one
    /// of several names of a file an id of its own, on the same device,
    /// which is the upper half.
    #[must_use]
    pub fn id_at(&self, path: &[u8]) -> u128 {
        if !self.linked {
            return self.id;
        }
        let mut hasher = DefaultHasher::new();
        (self.id, path).hash(&mut hasher);
        (self.id >> 64 << 64) | u128::from(hasher.finish())
    }
}

/// Reads a directory in batches.
pub struct DirReader(imp::DirReader);

impl DirReader {
    /// Opens `dir` for listing.
    ///
    /// # Errors
    ///
    /// The I/O error from opening the directory.
    pub fn open(dir: &Path) -> io::Result<Self> {
        imp::DirReader::open(dir).map(Self)
    }

    /// The next batch of up to `max` entries, without `.` and `..`. An
    /// empty batch means the directory is exhausted. Entries that vanish
    /// between being listed and being examined are skipped.
    ///
    /// # Errors
    ///
    /// The I/O error from reading the directory.
    pub fn next_batch(&mut self, max: usize) -> io::Result<Vec<RawEntry>> {
        self.0.next_batch(max)
    }
}

impl fmt::Debug for DirReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DirReader")
    }
}

/// The entry at `path` itself, without following a final link, with the
/// same identity and attributes [`DirReader`] would report for it.
///
/// # Errors
///
/// The I/O error from examining the entry.
pub fn stat(path: &Path) -> io::Result<RawEntry> {
    imp::stat(path)
}

/// When the system last changed anything about the file `path` leads to,
/// its content, its name or its attributes, in nanoseconds since 1970.
/// Unlike the time of the last write a program cannot set it back, so a
/// file whose time is the same was not written to, but for two changes too
/// close together for the clock of the file system: a few milliseconds, two
/// seconds on FAT. Where the file system keeps no such time it is not
/// positive.
///
/// # Errors
///
/// The I/O error from examining the file.
pub fn change_time(path: &Path) -> io::Result<i128> {
    imp::change_time(path)
}

/// Whether two paths lead to one and the same file or folder, links
/// followed: the same device and inode on Unix, the same volume and file
/// id on Windows. Two names of one file (hard links) are the same file. A
/// path that leads nowhere is the same as nothing.
///
/// # Errors
///
/// The I/O error from examining either path, except that it is missing.
pub fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    let id = |path: &Path| match imp::identity(path) {
        Ok(id) => Ok(Some(id)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    Ok(match id(a)? {
        Some(a) => id(b)? == Some(a),
        None => false,
    })
}

/// Whether `path` is the folder `dir` or lies anywhere below it, told by
/// what the folders are and not by how the paths are written. `path` need
/// not exist: the nearest folder above it that does decides.
///
/// # Errors
///
/// The I/O error from examining `dir`, or from following `path`.
pub fn is_within(path: &Path, dir: &Path) -> io::Result<bool> {
    let dir = imp::identity(dir)?;
    Ok(folders_above(path)?.contains(&dir))
}

/// What `path` is, followed by every folder above it up to the root, each
/// by the id [`stat`] reports for it, links followed: for asking
/// [`is_within`] about many folders at once. Where `path` does not exist
/// the list begins with the nearest folder above it that does.
///
/// # Errors
///
/// The I/O error from following `path`.
pub fn folders_above(path: &Path) -> io::Result<Vec<u128>> {
    let mut nearest = path;
    let real = loop {
        match std::fs::canonicalize(nearest) {
            Ok(real) => break real,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                nearest = nearest.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    };
    Ok(real
        .ancestors()
        .filter_map(|above| imp::identity(above).ok())
        .collect())
}

/// Renames `from` to `to` unless something has that name already, decided
/// by the system in one step where it can: `renameat2` with
/// `RENAME_NOREPLACE` on Linux, `renameatx_np` with `RENAME_EXCL` on macOS,
/// `MoveFileExW` without its replace flag on Windows. On a Unix file system
/// that knows no such flag a file takes its new name by a hard link, which
/// never replaces either, and what cannot be linked is looked up first. A
/// name that changes only its case, where the file system takes both for
/// one, is a rename like any other.
///
/// # Errors
///
/// `AlreadyExists` when `to` is taken, with both entries as they were;
/// `CrossesDevices` when `to` is on another file system; otherwise the I/O
/// error.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_no_replace(from, to)
}

/// Removes the file or link at `path` itself, never what a link leads to.
/// Windows keeps a symbolic link or junction to a folder as a folder, which
/// only the removal of folders takes away.
///
/// # Errors
///
/// The I/O error, a folder at `path` included.
pub fn remove_file_or_link(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt as _;
        if std::fs::symlink_metadata(path)?
            .file_type()
            .is_symlink_dir()
        {
            return std::fs::remove_dir(path);
        }
    }
    std::fs::remove_file(path)
}

/// Removes the folder at `path` if it is empty, in the one step the system
/// has for it.
///
/// # Errors
///
/// `DirectoryNotEmpty` when something is in it, which stays; otherwise the
/// I/O error, a link or a file at `path` included.
pub fn remove_empty_dir(path: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return Err(io::Error::from(io::ErrorKind::NotADirectory));
    }
    std::fs::remove_dir(path)
}

/// Removes the file at `path` if it holds nothing. Windows keeps writers
/// out between the look and the removal; on Unix nothing can, so a program
/// that writes in that instant is not seen.
///
/// # Errors
///
/// `DirectoryNotEmpty` when the file has content, or is no file; otherwise
/// the I/O error.
pub fn remove_empty_file(path: &Path) -> io::Result<()> {
    if !is_empty_file(&std::fs::symlink_metadata(path)?) {
        return Err(io::Error::from(io::ErrorKind::DirectoryNotEmpty));
    }
    imp::remove_empty_file(path)
}

fn is_empty_file(meta: &std::fs::Metadata) -> bool {
    meta.is_file() && meta.len() == 0
}

/// What [`copy_file`] answers when the target is the source itself.
fn same_file_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "the source and the target are the same file",
    )
}

/// Whether the content of the file at `path` is on this machine: `false`
/// for a file that a cloud drive (`OneDrive`, `iCloud`) lists and would
/// download when it is read. Always `true` on Linux, where nothing marks
/// such a file.
///
/// # Errors
///
/// The I/O error from examining the entry.
pub fn is_downloaded(path: &Path) -> io::Result<bool> {
    imp::is_downloaded(path)
}

/// Creates a symbolic link at `at` pointing to `target`. On Windows the link
/// is a directory link when `target` is a directory.
///
/// # Errors
///
/// The I/O error from creating the link, including `PermissionDenied` on
/// Windows without developer mode or elevation.
pub fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    imp::symlink(target, at)
}

/// The Unix permission bits of an entry (`0o755`), where the platform has
/// them; `None` on Windows.
///
/// # Errors
///
/// The I/O error reading the entry's metadata.
pub fn unix_mode(path: &Path) -> io::Result<Option<u32>> {
    imp::unix_mode(path)
}

/// What an entry is that is neither a file, a folder nor a link: the
/// things a program must not read as it reads a file. Reading a pipe or a
/// socket waits for whoever writes to it, and takes what another program
/// was to receive; a device answers for hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialKind {
    /// A socket (`s` in `ls -l`), as `/run/docker.sock` is.
    Socket,
    /// A named pipe, or FIFO (`p`), as `mkfifo` makes.
    Pipe,
    /// A character device (`c`), as `/dev/tty` is.
    CharDevice,
    /// A block device (`b`), as `/dev/nvme0n1` is.
    BlockDevice,
}

/// What special file `path` is, following links to their end; `None` for
/// a file, a folder, a kind this list does not name, and on Windows. The
/// entry is examined, never opened.
///
/// # Errors
///
/// The I/O error reading the entry's metadata.
pub fn special_kind(path: &Path) -> io::Result<Option<SpecialKind>> {
    imp::special_kind(path)
}

/// Sets the Unix permission bits of an entry, where the platform has them;
/// nothing happens on Windows.
///
/// # Errors
///
/// The I/O error setting the permissions.
pub fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    imp::set_unix_mode(path, mode)
}

/// Whether the platform has NTFS directory junctions and `.lnk` shortcuts
/// besides symbolic links: Windows.
pub const HAS_WINDOWS_LINKS: bool = cfg!(windows);

/// Creates a directory junction at `at` pointing to the folder `target`.
///
/// # Errors
///
/// `Unsupported` outside Windows; the I/O error otherwise.
pub fn junction(target: &Path, at: &Path) -> io::Result<()> {
    imp::junction(target, at)
}

/// Which path [`copy_file`] took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMethod {
    /// Extents are shared with the source; no bytes were copied.
    Reflink,
    /// The kernel copied the bytes without them passing through userspace.
    Kernel,
    /// Read and written through a buffer.
    Buffered,
}

/// Copies one regular file.
///
/// `progress(done, total)` is called as bytes land, with `done` counting
/// logical bytes including holes; returning `false` cancels the copy, which
/// then fails with `ErrorKind::Interrupted` and removes the partial target.
/// Holes in the source stay holes in the target.
///
/// With `overwrite`, what has the name `to` stays as it is until the copy is
/// complete: the bytes go into a hidden file beside it, which reaches the
/// disk and then takes the name in one step. A symbolic link at `to` is
/// itself replaced, not the file it points to.
///
/// The target keeps the source's modification time and, on Linux and macOS,
/// its permissions, extended attributes and access control list, and its
/// owner and group where the system permits that; what the file system
/// cannot store is left out. Until the bytes are in, the target is open to
/// its owner alone. The setuid and setgid bits, and what else Linux keeps
/// among the `security` attributes, are not carried over. In a folder that
/// hands its group down the copy gets that group. On Windows the copy keeps
/// what `CopyFileExW` keeps: times, attributes and alternate streams, with
/// the access rights of the folder it lands in.
///
/// # Errors
///
/// `AlreadyExists` when `to` exists and `overwrite` is `false`, and when
/// `to` is `from` itself, under whatever name, which is left as it is;
/// `IsADirectory` when `to` is a folder; `InvalidInput` when `from` is not a
/// regular file; `Interrupted` without an error of the system behind it when
/// cancelled; otherwise the I/O error.
pub fn copy_file(
    from: &Path,
    to: &Path,
    overwrite: bool,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> io::Result<CopyMethod> {
    let Some(target) = (if overwrite { existing(to)? } else { None }) else {
        return imp::copy_new(from, to, false, progress);
    };
    if target.is_dir() {
        return Err(io::Error::from(io::ErrorKind::IsADirectory));
    }
    if imp::stat(to)?.id == imp::identity(from)? {
        return Err(same_file_error());
    }
    let staged = temporary().make_in(folder_of(to), |path| {
        imp::copy_new(from, path, true, progress)
    })?;
    // Once renamed there is nothing left under the hidden name to remove.
    rename_over(staged.path(), to)?;
    #[cfg(target_os = "macos")]
    if let Err(error) = imp::protect_like(from, to) {
        tracing::debug!(%error, to = %to.display(), "the copy lacks some of the protection");
    }
    Ok(*staged.as_file())
}

/// What is at `path` itself; `None` when nothing is.
fn existing(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The folder `path` is in.
fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// The hidden names of files that are not complete yet.
fn temporary() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".rick-").suffix(".part").rand_bytes(10);
    builder
}

/// Renames `from` to `to` in one step, in place of the file or link that has
/// the name; at no moment is there nothing under it.
///
/// # Errors
///
/// The I/O error, with both entries as they were: `CrossesDevices` when
/// `to` is on another file system, an error when `to` is a folder (on
/// Windows also a link to one) and `from` is not.
pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// A file that is being written and has not got its name yet, or not for
/// good: dropped without [`place`](NewFile::place) it is gone, and what had
/// the name before is as it was.
#[derive(Debug)]
pub struct NewFile {
    /// Where the bytes go.
    at: PathBuf,
    /// The name it takes in place of another file; `None` when it was free
    /// and the bytes went there from the start.
    replaces: Option<PathBuf>,
    placed: bool,
}

impl NewFile {
    /// Begins a file that will be at `to`, returning it open for writing.
    /// Where `to` is taken and `overwrite` is set the file is written under
    /// a hidden name beside it, with the permissions of the file it is to
    /// replace.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` when `to` is taken and `overwrite` is not set,
    /// `IsADirectory` when a folder has the name; otherwise the I/O error.
    pub fn create(to: &Path, overwrite: bool) -> io::Result<(File, Self)> {
        let create = |path: &Path| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
        };
        let Some(old) = (if overwrite { existing(to)? } else { None }) else {
            let new = Self {
                at: to.to_path_buf(),
                replaces: None,
                placed: false,
            };
            // Nothing to clean up if this fails: the file is not ours.
            return match create(to) {
                Ok(file) => Ok((file, new)),
                Err(e) => {
                    std::mem::forget(new);
                    Err(e)
                }
            };
        };
        if old.is_dir() {
            return Err(io::Error::from(io::ErrorKind::IsADirectory));
        }
        let (file, at) = temporary()
            .make_in(folder_of(to), create)?
            .keep()
            .map_err(|e| e.error)?;
        let new = Self {
            at,
            replaces: Some(to.to_path_buf()),
            placed: false,
        };
        if old.is_file()
            && let Some(mode) = imp::unix_mode(to)?
        {
            imp::set_unix_mode(&new.at, mode & 0o777)?;
        }
        Ok((file, new))
    }

    /// Gives the complete file its name. One that replaces another reaches
    /// the disk first.
    ///
    /// # Errors
    ///
    /// The I/O error, after which the new file is gone and the old one is
    /// as it was.
    pub fn place(mut self, file: File) -> io::Result<()> {
        if self.replaces.is_some() {
            imp::to_disk(&file)?;
        }
        #[cfg(unix)]
        unix::closed(&file)?;
        drop(file);
        if let Some(to) = &self.replaces {
            rename_over(&self.at, to)?;
        }
        self.placed = true;
        Ok(())
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        if !self.placed {
            let _ = std::fs::remove_file(&self.at);
        }
    }
}

/// Closes a new folder to everybody but its owner while things are copied
/// into it, until [`copy_folder_metadata`] gives it its permissions; nothing
/// happens on Windows.
///
/// # Errors
///
/// The I/O error setting the permissions.
pub fn make_private(dir: &Path) -> io::Result<()> {
    imp::set_unix_mode(dir, 0o700)
}

/// Gives the folder `to` the times and, as [`copy_file`] does, the other
/// metadata of the folder `from`: to be called once everything is in it,
/// since each entry that arrives changes its time and a folder may be closed
/// to its own owner. A setgid bit stays with the group it was given for.
/// What the file system cannot store is left out.
///
/// # Errors
///
/// The I/O error from opening either folder.
pub fn copy_folder_metadata(from: &Path, to: &Path) -> io::Result<()> {
    imp::copy_folder_metadata(from, to)
}

/// Waits until what is at `path`, and everything below it, has reached the
/// disk: before a source is removed whose only copy it is. `opened` are
/// disks that were [opened](open_disk) before it was written.
///
/// That says nothing of what is no longer in its folder, which is no error.
///
/// # Errors
///
/// The I/O error from writing it out.
pub fn sync_tree(path: &Path, opened: &[Arc<File>]) -> io::Result<()> {
    let mut done = imp::sync_trees(&[path.to_owned()], opened);
    done.pop().unwrap_or(Ok(()))
}

/// [`sync_tree`] for many at once, which costs little more than for one
/// where the system empties a disk's cache as a whole. What became of each,
/// in their order; an error that nobody can put down to one of them is told
/// of all on that disk.
#[must_use]
pub fn sync_trees(paths: &[PathBuf], opened: &[Arc<File>]) -> Vec<io::Result<()>> {
    imp::sync_trees(paths, opened)
}

/// Opens the disk `path` is on, or is going to be on, before something is
/// written to it, and tells which disk it is. Linux says once that a disk
/// could not write out what it had taken, to whichever program asks first,
/// and after that only to those that had the disk open before. `None` where
/// the folder cannot be opened, and on macOS and Windows, where the files
/// themselves are waited for.
#[must_use]
pub fn open_disk(path: &Path) -> Option<(u64, File)> {
    imp::open_disk(path)
}

/// Runs `sync` on every file and folder at and below `path`, links aside.
/// What has gone by then from a folder that is there, which another program
/// may have removed, has nothing left to write out and holds up nothing
/// beside it.
fn sync_each(path: &Path, sync: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let written = || {
        let meta = std::fs::symlink_metadata(path)?;
        if meta.is_dir() {
            for entry in std::fs::read_dir(path)? {
                sync_each(&entry?.path(), sync)?;
            }
        } else if !meta.is_file() {
            return Ok(());
        }
        sync(path)
    };
    match written() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match path.parent() {
            Some(folder) => std::fs::symlink_metadata(folder).map(drop),
            None => Err(e),
        },
        written => written,
    }
}

/// Bytes the entry occupies on disk, which is less than its size for sparse
/// and compressed files.
///
/// # Errors
///
/// The I/O error from examining the entry.
pub fn allocated_size(path: &Path) -> io::Result<u64> {
    imp::allocated_size(path)
}

/// Whether any extent of the file is shared with another file, as a reflink
/// copy on Btrfs or XFS leaves them. `Ok(None)` when the OS or filesystem
/// cannot say.
///
/// # Errors
///
/// The I/O error from examining the file.
pub fn shared_extents(path: &Path) -> io::Result<Option<bool>> {
    imp::shared_extents(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{Seek, SeekFrom, Write};

    #[test]
    fn reader_lists_everything_once_with_attributes() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        fs::write(dir.path().join("a.txt"), b"hello").unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(dir.path().join(".hidden"), b"").unwrap_or_else(|e| panic!("{e}"));

        let mut reader = DirReader::open(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let mut all = Vec::new();
        loop {
            let batch = reader.next_batch(2).unwrap_or_else(|e| panic!("{e}"));
            if batch.is_empty() {
                break;
            }
            assert!(batch.len() <= 2);
            all.extend(batch);
        }
        all.sort_by(|a, b| a.name.cmp(&b.name));
        let names: Vec<_> = all
            .iter()
            .map(|e| e.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [".hidden", "a.txt", "sub"]);
        assert_eq!(all[1].kind, RawKind::File);
        assert_eq!(all[1].size, Some(5));
        assert!(all[1].modified.is_some());
        assert_eq!(all[2].kind, RawKind::Dir);
        assert_ne!(all[1].id, all[2].id);
        assert_eq!(all[1].id, all[1].id);
        let ids: std::collections::HashSet<u128> = all.iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn sockets_pipes_and_devices_are_told_apart_without_being_opened() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let socket = dir.path().join("s");
        let _listener =
            std::os::unix::net::UnixListener::bind(&socket).unwrap_or_else(|e| panic!("{e}"));
        let pipe = dir.path().join("p");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(made.success());
        let link = dir.path().join("to-pipe");
        symlink(&pipe, &link).unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("f");
        fs::write(&file, b"x").unwrap_or_else(|e| panic!("{e}"));

        let kind = |path: &Path| special_kind(path).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(kind(&socket), Some(SpecialKind::Socket));
        // Nobody writes to the pipe: opening it would wait for ever.
        assert_eq!(kind(&pipe), Some(SpecialKind::Pipe));
        assert_eq!(kind(&link), Some(SpecialKind::Pipe), "a link is followed");
        assert_eq!(kind(Path::new("/dev/null")), Some(SpecialKind::CharDevice));
        assert_eq!(kind(&file), None);
        assert_eq!(kind(dir.path()), None);
        assert!(special_kind(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn stat_matches_the_reader_and_links_are_links() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("f.txt");
        fs::write(&file, b"data").unwrap_or_else(|e| panic!("{e}"));
        let link = dir.path().join("l");
        if let Err(e) = symlink(&file, &link) {
            // Windows without developer mode cannot create links; that is the
            // platform's answer, not a bug.
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{e}");
            return;
        }

        let mut reader = DirReader::open(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let listed = reader.next_batch(10).unwrap_or_else(|e| panic!("{e}"));
        let from_reader = listed
            .iter()
            .find(|e| e.name == "f.txt")
            .unwrap_or_else(|| panic!("f.txt"));
        let direct = stat(&file).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(direct.id, from_reader.id);
        assert_eq!(direct.kind, RawKind::File);
        assert_eq!(direct.size, Some(4));
        assert_eq!(direct.name, "f.txt");
        assert_eq!(stat(&link).map(|e| e.kind).ok(), Some(RawKind::Symlink));
        assert_eq!(stat(dir.path()).map(|e| e.kind).ok(), Some(RawKind::Dir));
    }

    /// Windows takes more than 260 characters only with the `\\?\` prefix.
    #[test]
    fn a_long_path_is_listed_looked_up_copied_and_measured() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let deep = (0..4).fold(dir.path().to_path_buf(), |path, _| {
            path.join("a".repeat(100))
        });
        fs::create_dir_all(&deep).unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (deep.join("from.txt"), deep.join("to.txt"));
        fs::write(&from, b"data").unwrap_or_else(|e| panic!("{e}"));

        let found = stat(&from).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((found.kind, found.size), (RawKind::File, Some(4)));
        assert!(same_file(&from, &from).unwrap_or_else(|e| panic!("{e}")));
        allocated_size(&from).unwrap_or_else(|e| panic!("{e}"));
        copy_file(&from, &to, false, &mut |_, _| true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&to).unwrap_or_else(|e| panic!("{e}")), b"data");
        let mut reader = DirReader::open(&deep).unwrap_or_else(|e| panic!("{e}"));
        let listed = reader.next_batch(10).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|entry| entry.id == found.id));
    }

    #[test]
    fn copy_preserves_content_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let from = dir.path().join("src.bin");
        let to = dir.path().join("dst.bin");
        let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&from, &payload).unwrap_or_else(|e| panic!("{e}"));

        let mut reports = Vec::new();
        let method = copy_file(&from, &to, false, &mut |done, total| {
            reports.push((done, total));
            true
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&to).ok(), Some(payload.clone()));
        assert_eq!(reports.last(), Some(&(100_000, 100_000)), "{method:?}");

        let again = copy_file(&from, &to, false, &mut |_, _| true);
        assert!(matches!(again, Err(e) if e.kind() == io::ErrorKind::AlreadyExists));
        copy_file(&from, &to, true, &mut |_, _| true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            fs::metadata(&to).and_then(|m| m.modified()).ok(),
            fs::metadata(&from).and_then(|m| m.modified()).ok()
        );
    }

    /// A copy onto the file itself, whichever way it is reached, would
    /// empty the file before the first byte is read.
    #[test]
    fn a_file_is_not_copied_onto_itself() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("a.txt");
        fs::write(&file, b"precious").unwrap_or_else(|e| panic!("{e}"));
        let hard = dir.path().join("hard.txt");
        fs::hard_link(&file, &hard).unwrap_or_else(|e| panic!("{e}"));
        let mut names = vec![file.clone(), hard];
        // Windows without developer mode has no symbolic links.
        let folder = dir.path().join("folder");
        if symlink(dir.path(), &folder).is_ok() {
            names.push(folder.join("a.txt"));
        }
        for to in &names {
            let refused = copy_file(&file, to, true, &mut |_, _| true);
            assert!(refused.is_err(), "{}: {refused:?}", to.display());
            assert_eq!(
                fs::read(&file).ok().as_deref(),
                Some(&b"precious"[..]),
                "{}",
                to.display()
            );
            assert!(to.exists(), "{}", to.display());
        }
    }

    #[test]
    fn a_folder_is_told_by_what_it_is_not_by_its_path() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir_all(a.join("sub")).unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir(&b).unwrap_or_else(|e| panic!("{e}"));
        let within = |path: &Path, dir: &Path| {
            is_within(path, dir).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        };
        assert!(within(&a, &a));
        assert!(within(&a.join("sub"), &a));
        assert!(within(&a.join("sub/not/there"), &a));
        assert!(!within(&b, &a));
        assert!(!within(&a, &a.join("sub")));
        assert!(!within(&dir.path().join("ab"), &a));
        let above = folders_above(&a.join("sub")).unwrap_or_else(|e| panic!("{e}"));
        let id = |path: &Path| stat(path).map(|e| e.id).ok();
        assert_eq!(above.first().copied(), id(&a.join("sub")));
        assert_eq!(above.get(1).copied(), id(&a));
        assert!(same_file(&a, &a.join("sub/..")).unwrap_or(false));
        assert!(!same_file(&a, &b).unwrap_or(true));
        assert!(!same_file(&a.join("no"), &a.join("no")).unwrap_or(true));
        let link = b.join("link");
        if symlink(&a.join("sub"), &link).is_ok() {
            assert!(same_file(&link, &a.join("sub")).unwrap_or(false));
            assert!(within(&link.join("new"), &a));
            assert!(!within(&link, &b), "the link leads out of it");
        }
    }

    /// A rename lands on a free name or fails; both entries are then as
    /// they were. The same through the way for a file system without the
    /// system's own "do not replace".
    #[test]
    fn a_rename_never_replaces_what_is_there() {
        let ways: &[fn(&Path, &Path) -> io::Result<()>] = &[
            rename_no_replace,
            #[cfg(unix)]
            unix::rename_unless_taken,
        ];
        for rename in ways {
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let at = |name: &str| dir.path().join(name);
            fs::write(at("a"), b"a").unwrap_or_else(|e| panic!("{e}"));
            fs::write(at("b"), b"b").unwrap_or_else(|e| panic!("{e}"));
            fs::create_dir(at("empty")).unwrap_or_else(|e| panic!("{e}"));
            fs::create_dir(at("dir")).unwrap_or_else(|e| panic!("{e}"));
            fs::write(at("dir/inner"), b"i").unwrap_or_else(|e| panic!("{e}"));

            for (from, to) in [("a", "b"), ("a", "empty"), ("dir", "empty"), ("dir", "a")] {
                let refused = rename(&at(from), &at(to));
                assert!(
                    matches!(&refused, Err(e) if e.kind() == io::ErrorKind::AlreadyExists),
                    "{from} to {to}: {refused:?}"
                );
            }
            assert_eq!(fs::read(at("a")).ok().as_deref(), Some(&b"a"[..]));
            assert_eq!(fs::read(at("b")).ok().as_deref(), Some(&b"b"[..]));
            assert!(at("empty").is_dir() && at("dir/inner").exists());

            rename(&at("a"), &at("A2")).unwrap_or_else(|e| panic!("{e}"));
            rename(&at("dir"), &at("dir2")).unwrap_or_else(|e| panic!("{e}"));
            assert!(!at("a").exists() && !at("dir").exists());
            assert_eq!(fs::read(at("A2")).ok().as_deref(), Some(&b"a"[..]));
            assert!(at("dir2/inner").exists());
            let missing = rename(&at("nothing"), &at("c"));
            assert!(
                matches!(&missing, Err(e) if e.kind() == io::ErrorKind::NotFound),
                "{missing:?}"
            );
            assert!(rename(&at("dir2"), &at("dir2/inside")).is_err());
            assert!(at("dir2/inner").exists());
        }
    }

    /// A name that changes only its case: the entry keeps its content on
    /// every file system, those included that take the two for one name.
    #[test]
    fn a_rename_may_change_only_the_case() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (lower, upper) = (dir.path().join("name.txt"), dir.path().join("NAME.txt"));
        fs::write(&lower, b"x").unwrap_or_else(|e| panic!("{e}"));
        rename_no_replace(&lower, &upper).unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap_or_else(|e| panic!("{e}"))
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["NAME.txt"]);
        assert_eq!(fs::read(&upper).ok().as_deref(), Some(&b"x"[..]));
    }

    #[test]
    fn only_what_is_empty_is_removed() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (folder, file) = (dir.path().join("folder"), dir.path().join("file"));
        fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        fs::write(folder.join("inner"), b"").unwrap_or_else(|e| panic!("{e}"));
        fs::write(&file, b"x").unwrap_or_else(|e| panic!("{e}"));
        let kept = |result: io::Result<()>| matches!(result, Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty);
        assert!(kept(remove_empty_dir(&folder)));
        assert!(kept(remove_empty_file(&file)));
        assert!(kept(remove_empty_file(&folder)));
        assert!(remove_empty_dir(&file).is_err());
        assert!(folder.join("inner").exists() && file.exists());

        remove_empty_file(&folder.join("inner")).unwrap_or_else(|e| panic!("{e}"));
        remove_empty_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        assert!(!folder.exists());
    }

    #[test]
    fn cancelled_copy_removes_the_partial_target() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let from = dir.path().join("src.bin");
        let to = dir.path().join("dst.bin");
        fs::write(&from, vec![7u8; 1 << 20]).unwrap_or_else(|e| panic!("{e}"));
        let result = copy_file(&from, &to, false, &mut |_, _| false);
        assert!(
            matches!(result, Err(ref e) if e.kind() == io::ErrorKind::Interrupted),
            "{result:?}"
        );
        assert!(!to.exists());
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("{e}"))
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A replacement that is cancelled leaves the old file as it was, and
    /// nothing beside it; one that ends well has the new content.
    #[test]
    fn a_cancelled_replacement_leaves_the_old_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (dir.path().join("new.bin"), dir.path().join("old.bin"));
        fs::write(&from, vec![7u8; 3 << 20]).unwrap_or_else(|e| panic!("{e}"));
        fs::write(&to, b"the old version").unwrap_or_else(|e| panic!("{e}"));
        let old_is_there = || fs::read(&to).is_ok_and(|content| content == b"the old version");
        let result = copy_file(&from, &to, true, &mut |_, _| {
            assert!(old_is_there(), "while the new one is written");
            false
        });
        assert!(
            matches!(result, Err(ref e) if e.kind() == io::ErrorKind::Interrupted),
            "{result:?}"
        );
        assert!(old_is_there());
        assert_eq!(names_in(dir.path()), ["new.bin", "old.bin"]);

        copy_file(&from, &to, true, &mut |_, _| true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&to).map(|c| c.len()).ok(), Some(3 << 20));
        assert_eq!(names_in(dir.path()), ["new.bin", "old.bin"]);
    }

    /// Replacing a name that is a symbolic link replaces the link; the file
    /// it points to is another file, and stays.
    #[test]
    fn replacing_a_link_leaves_what_it_points_to() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let at = |name: &str| dir.path().join(name);
        fs::write(at("new.txt"), b"new").unwrap_or_else(|e| panic!("{e}"));
        fs::write(at("elsewhere.txt"), b"precious").unwrap_or_else(|e| panic!("{e}"));
        if symlink(&at("elsewhere.txt"), &at("link.txt")).is_err() {
            return; // Windows without developer mode has no links.
        }
        copy_file(&at("new.txt"), &at("link.txt"), true, &mut |_, _| true)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            fs::read(at("elsewhere.txt")).ok().as_deref(),
            Some(&b"precious"[..])
        );
        assert_eq!(
            stat(&at("link.txt")).map(|e| e.kind).ok(),
            Some(RawKind::File)
        );
        assert_eq!(fs::read(at("link.txt")).ok().as_deref(), Some(&b"new"[..]));

        // A link to the file itself: the link becomes a copy of it.
        symlink(&at("new.txt"), &at("own.txt")).unwrap_or_else(|e| panic!("{e}"));
        copy_file(&at("new.txt"), &at("own.txt"), true, &mut |_, _| true)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(at("new.txt")).ok().as_deref(), Some(&b"new"[..]));
        assert_eq!(
            stat(&at("own.txt")).map(|e| e.kind).ok(),
            Some(RawKind::File)
        );
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        unix_mode(path)
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_default()
    }

    /// A copy has its source's permissions, new or in place of another
    /// file, and is closed to everybody else until it is complete. The
    /// setuid and setgid bits are not carried over.
    #[cfg(unix)]
    #[test]
    fn a_copy_keeps_the_permissions_and_is_private_until_it_is_complete() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let at = |name: &str| dir.path().join(name);
        for (name, bits, kept) in [
            ("run.sh", 0o755, 0o755),
            ("id_key", 0o600, 0o600),
            ("locked", 0o444, 0o444),
            ("open", 0o666, 0o666),
            ("su", 0o6755, 0o755),
        ] {
            let (from, to) = (at(name), at(&format!("{name}.copy")));
            fs::write(&from, vec![1u8; 100_000]).unwrap_or_else(|e| panic!("{e}"));
            set_unix_mode(&from, bits).unwrap_or_else(|e| panic!("{e}"));
            for overwrite in [false, true] {
                copy_file(&from, &to, overwrite, &mut |_, _| {
                    for entry in fs::read_dir(dir.path())
                        .unwrap_or_else(|e| panic!("{e}"))
                        .flatten()
                    {
                        let part = entry.file_name().to_string_lossy().starts_with(".rick-");
                        if part || (!overwrite && entry.path() == to) {
                            let mode = mode(&entry.path());
                            // A clone has the source's permissions at once.
                            assert!(mode == 0o600 || mode == kept, "{name}: {mode:o}");
                        }
                    }
                    true
                })
                .unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(mode(&to), kept, "{name}, overwrite: {overwrite}");
            }
        }
    }

    /// A folder's permissions and time are set once its contents are in.
    #[test]
    fn a_folder_takes_the_metadata_of_another() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir(&from).unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir(&to).unwrap_or_else(|e| panic!("{e}"));
        make_private(&to).unwrap_or_else(|e| panic!("{e}"));
        fs::write(to.join("inner"), b"x").unwrap_or_else(|e| panic!("{e}"));
        #[cfg(unix)]
        {
            assert_eq!(mode(&to), 0o700);
            set_unix_mode(&from, 0o1750).unwrap_or_else(|e| panic!("{e}"));
            File::open(&from)
                .and_then(|f| {
                    f.set_modified(
                        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
                    )
                })
                .unwrap_or_else(|e| panic!("{e}"));
        }
        copy_folder_metadata(&from, &to).unwrap_or_else(|e| panic!("{e}"));
        #[cfg(unix)]
        assert_eq!(mode(&to), 0o1750);
        let modified = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
        assert_eq!(modified(&to), modified(&from));
        assert!(to.join("inner").exists());
        sync_tree(&to, &[]).unwrap_or_else(|e| panic!("{e}"));
        sync_tree(&to.join("inner"), &[]).unwrap_or_else(|e| panic!("{e}"));
    }

    /// A folder one may put things into but not list, as a shared drop box
    /// is: what was put there reaches the disk like everything else, also
    /// what cannot be opened itself.
    #[cfg(unix)]
    #[test]
    fn a_copy_in_a_folder_that_cannot_be_listed_reaches_the_disk() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let shared = dir.path().join("incoming");
        fs::create_dir(&shared).unwrap_or_else(|e| panic!("{e}"));
        let (file, link) = (shared.join("f"), shared.join("link"));
        fs::write(&file, b"x").unwrap_or_else(|e| panic!("{e}"));
        symlink(Path::new("nowhere"), &link).unwrap_or_else(|e| panic!("{e}"));
        set_unix_mode(&shared, 0o333).unwrap_or_else(|e| panic!("{e}"));
        let done = [sync_tree(&file, &[]), sync_tree(&link, &[])];
        let holds = fs::read_dir(&shared).is_err();
        set_unix_mode(&shared, 0o755).unwrap_or_else(|e| panic!("{e}"));
        if !holds {
            eprintln!("permissions do not hold this user; nothing is tested");
        }
        assert!(done.iter().all(Result::is_ok), "{done:?}");
    }

    /// What another program removed meanwhile is no failure of the disk, for
    /// itself or for what is beside it.
    #[test]
    fn what_has_gone_has_nothing_to_write_out() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let there = dir.path().join("there");
        fs::write(&there, b"x").unwrap_or_else(|e| panic!("{e}"));
        let done = sync_trees(&[dir.path().join("gone"), there], &[]);
        assert!(
            done.len() == 2 && done.iter().all(Result::is_ok),
            "{done:?}"
        );
        // Without its folder nothing tells what became of it.
        assert!(sync_tree(&dir.path().join("no folder/gone"), &[]).is_err());
    }

    /// A file written through [`NewFile`] is there when it is placed, and
    /// one that is given up leaves what was there before, or nothing.
    #[test]
    fn a_new_file_takes_its_name_when_it_is_complete() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let to = dir.path().join("report.txt");
        let write = |overwrite: bool, content: &[u8]| {
            let (mut file, new) = NewFile::create(&to, overwrite).unwrap_or_else(|e| panic!("{e}"));
            file.write_all(content).unwrap_or_else(|e| panic!("{e}"));
            (file, new)
        };
        let (file, new) = write(false, b"half");
        drop(file);
        drop(new);
        assert_eq!(names_in(dir.path()), [] as [&str; 0]);

        let (file, new) = write(true, b"old");
        new.place(file).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&to).ok().as_deref(), Some(&b"old"[..]));
        #[cfg(unix)]
        set_unix_mode(&to, 0o640).unwrap_or_else(|e| panic!("{e}"));

        assert!(NewFile::create(&to, false).is_err());
        let (file, new) = write(true, b"half");
        assert_eq!(fs::read(&to).ok().as_deref(), Some(&b"old"[..]));
        drop(file);
        drop(new);
        assert_eq!(fs::read(&to).ok().as_deref(), Some(&b"old"[..]));
        assert_eq!(names_in(dir.path()), ["report.txt"]);

        let (file, new) = write(true, b"new");
        new.place(file).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&to).ok().as_deref(), Some(&b"new"[..]));
        assert_eq!(names_in(dir.path()), ["report.txt"]);
        #[cfg(unix)]
        assert_eq!(mode(&to), 0o640, "the permissions of the file it replaced");
    }

    /// Extended attributes, and with them the POSIX ACLs, go with the file
    /// where both file systems have them.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_copy_keeps_extended_attributes_and_acls() {
        use rustix::fs::{XattrFlags, getxattr, setxattr};
        // user::rw-, user:12345:r--, group::---, mask::r--, other::---
        let acl: Vec<u8> = [
            &2u32.to_le_bytes()[..],
            &[1, 0, 6, 0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[2, 0, 4, 0, 0x39, 0x30, 0, 0],
            &[4, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x10, 0, 4, 0, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x20, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF],
        ]
        .concat();
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&from, b"x").unwrap_or_else(|e| panic!("{e}"));
        let mut expected: Vec<(&str, &[u8])> = Vec::new();
        for (name, value) in [
            ("user.tag", &b"holiday"[..]),
            ("system.posix_acl_access", &acl[..]),
        ] {
            // A file system without them has nothing to keep.
            if setxattr(&from, name, value, XattrFlags::empty()).is_ok() {
                expected.push((name, value));
            }
        }
        copy_file(&from, &to, false, &mut |_, _| true).unwrap_or_else(|e| panic!("{e}"));
        for (name, value) in expected {
            let mut buffer = vec![0u8; 256];
            let got =
                getxattr(&to, name, &mut buffer[..]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&buffer[..got], value, "{name}");
        }
    }

    /// A link to a folder goes and the folder stays: a symbolic link, and
    /// on Windows a junction, which needs no right to be made.
    #[test]
    fn a_link_to_a_folder_is_removed_and_not_the_folder() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (folder, link) = (dir.path().join("folder"), dir.path().join("link"));
        fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        fs::write(folder.join("inner"), b"x").unwrap_or_else(|e| panic!("{e}"));
        for make in [symlink, junction] {
            if make(&folder, &link).is_err() {
                continue; // Not on this system, or not without a right.
            }
            remove_file_or_link(&link).unwrap_or_else(|e| panic!("{e}"));
            assert!(fs::symlink_metadata(&link).is_err());
            assert!(folder.join("inner").exists());
        }
        assert!(remove_file_or_link(&folder).is_err());
        remove_file_or_link(&folder.join("inner")).unwrap_or_else(|e| panic!("{e}"));
        assert!(!folder.join("inner").exists());
    }

    /// The access control list goes with the file, also where the copy is a
    /// clone, and where it replaces a file and the list denies the renaming.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_copy_keeps_the_access_control_list() {
        let run = |program: &str, arguments: &[&str], path: &Path| {
            let output = std::process::Command::new(program)
                .args(arguments)
                .arg(path)
                .output()
                .unwrap_or_else(|e| panic!("{e}"));
            assert!(output.status.success(), "{program}: {output:?}");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let at = |name: &str| dir.path().join(name);
        fs::write(at("a"), b"x").unwrap_or_else(|e| panic!("{e}"));
        fs::write(at("old"), b"old").unwrap_or_else(|e| panic!("{e}"));
        run("/bin/chmod", &["+a", "everyone deny delete"], &at("a"));
        for (to, overwrite) in [("new", false), ("old", true)] {
            copy_file(&at("a"), &at(to), overwrite, &mut |_, _| true)
                .unwrap_or_else(|e| panic!("{to}: {e}"));
            assert_eq!(fs::read(at(to)).ok().as_deref(), Some(&b"x"[..]), "{to}");
            let listed = run("/bin/ls", &["-le"], &at(to));
            assert!(listed.contains("deny delete"), "{to}: {listed}");
        }
        // The list would keep the test's folder from being removed.
        for name in ["a", "new", "old"] {
            run("/bin/chmod", &["-N"], &at(name));
        }
    }

    /// A file locked in Finder replaces another, which a locked one cannot
    /// be renamed over, and the copy is locked as every other copy of it.
    /// A folder's lock does not get in the way of its time either.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_locked_file_replaces_another() {
        use std::os::macos::fs::MetadataExt as _;
        let lock = |path: &Path, flag: &str| {
            let done = std::process::Command::new("/usr/bin/chflags")
                .args([flag.as_ref(), path.as_os_str()])
                .status()
                .unwrap_or_else(|e| panic!("{e}"));
            assert!(done.success());
        };
        let locked =
            |path: &Path| fs::metadata(path).is_ok_and(|m| m.st_flags() & libc::UF_IMMUTABLE != 0);
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&from, b"new").unwrap_or_else(|e| panic!("{e}"));
        fs::write(&to, b"old").unwrap_or_else(|e| panic!("{e}"));
        let (folder, other) = (dir.path().join("folder"), dir.path().join("other"));
        fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir(&other).unwrap_or_else(|e| panic!("{e}"));
        lock(&from, "uchg");
        lock(&folder, "uchg");

        let copied = copy_file(&from, &to, true, &mut |_, _| true);
        let kept = copy_folder_metadata(&folder, &other);
        let (names, content) = (names_in(dir.path()), fs::read(&to).ok());
        let are_locked = [&to, &other].map(|path| locked(path));
        // Unlocked first, or the test's folder stays.
        for path in [&from, &to, &folder, &other] {
            lock(path, "nouchg");
        }
        copied.unwrap_or_else(|e| panic!("{e}"));
        kept.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(names, ["a", "b", "folder", "other"]);
        assert_eq!(content.as_deref(), Some(&b"new"[..]));
        assert_eq!(are_locked, [true, true]);
    }

    /// A write is noticed when the time of the last write was set back.
    #[test]
    fn a_change_shows_whatever_the_times_say() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("file");
        fs::write(&path, "old").unwrap_or_else(|e| panic!("{e}"));
        let changed = || change_time(&path).unwrap_or_else(|e| panic!("{e}"));
        let written = || fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        let (first, time) = (changed(), written());
        assert_eq!(changed(), first);
        // On the clock every program reads, on every system.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |now| i128::try_from(now.as_nanos()).unwrap_or(0));
        assert!((now - first).abs() < 60_000_000_000, "{first} at {now}");
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut file = fs::File::create(&path).unwrap_or_else(|e| panic!("{e}"));
        file.write_all(b"new").unwrap_or_else(|e| panic!("{e}"));
        file.set_modified(time.unwrap_or_else(|| panic!("no time")))
            .unwrap_or_else(|e| panic!("{e}"));
        drop(file);
        assert_eq!(written(), time);
        assert!(changed() > first);
        assert!(change_time(&dir.path().join("gone")).is_err());
    }

    #[test]
    fn sparse_files_stay_sparse() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let from = dir.path().join("sparse.bin");
        let to = dir.path().join("copy.bin");
        {
            let mut file = fs::File::create(&from).unwrap_or_else(|e| panic!("{e}"));
            file.write_all(b"head").unwrap_or_else(|e| panic!("{e}"));
            file.seek(SeekFrom::Start(64 << 20))
                .unwrap_or_else(|e| panic!("{e}"));
            file.write_all(b"tail").unwrap_or_else(|e| panic!("{e}"));
            file.set_len(128 << 20).unwrap_or_else(|e| panic!("{e}"));
        }
        copy_file(&from, &to, false, &mut |_, _| true).unwrap_or_else(|e| panic!("{e}"));
        let meta = fs::metadata(&to).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(meta.len(), 128 << 20);
        assert_eq!(
            fs::read(&to)
                .map(|c| (c[..4].to_vec(), c[(64 << 20)..(64 << 20) + 4].to_vec()))
                .ok(),
            Some((b"head".to_vec(), b"tail".to_vec()))
        );
        let allocated = allocated_size(&to).unwrap_or_else(|e| panic!("{e}"));
        let source_allocated = allocated_size(&from).unwrap_or_else(|e| panic!("{e}"));
        // A filesystem without sparse support allocates everything for both;
        // one with it allocates little for both. Either way the copy is no
        // fatter than its source, within a block or two.
        assert!(
            allocated <= source_allocated + (1 << 16),
            "{allocated} vs {source_allocated}"
        );
        let _ = shared_extents(&to).unwrap_or_else(|e| panic!("{e}"));
    }
}
