//! Filesystem fast paths the local provider needs and no portable API offers.
//!
//! - [`DirReader`] lists a directory in batches with every attribute the
//!   `Entry` type carries, from one bulk syscall per batch where the OS has
//!   one (`getattrlistbulk`, `GetFileInformationByHandleEx`) and from
//!   `getdents` plus `statx` on Linux.
//! - [`copy_file`] copies one regular file the fastest way the volume allows:
//!   a reflink (`FICLONE`, `clonefile`), an in-kernel copy
//!   (`copy_file_range`, `CopyFileExW`), or a buffered copy, skipping holes
//!   so sparse files stay sparse.
//! - [`allocated_size`] and [`shared_extents`] answer what a copy did.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use types::Attrs;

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
pub(crate) mod windows;
#[cfg(windows)]
use windows as imp;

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

/// Creates a `.lnk` shortcut file at `at` pointing to `target`.
///
/// # Errors
///
/// `Unsupported` outside Windows; the I/O error otherwise.
pub fn shortcut(target: &Path, at: &Path) -> io::Result<()> {
    imp::shortcut(target, at)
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
/// Holes in the source stay holes in the target. The target keeps the
/// source's modification time.
///
/// # Errors
///
/// `AlreadyExists` when `to` exists and `overwrite` is `false`, and when
/// `to` is `from` itself, under whatever name, which is left as it is;
/// `InvalidInput` when `from` is not a regular file; `Interrupted` when
/// cancelled; otherwise the I/O error.
pub fn copy_file(
    from: &Path,
    to: &Path,
    overwrite: bool,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> io::Result<CopyMethod> {
    imp::copy_file(from, to, overwrite, progress)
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
        let (soft, folder) = (dir.path().join("soft.txt"), dir.path().join("folder"));
        if symlink(&file, &soft).is_ok() && symlink(dir.path(), &folder).is_ok() {
            names.push(soft);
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
