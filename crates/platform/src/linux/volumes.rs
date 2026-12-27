//! The mounted volumes from `/proc/mounts`, with the removable flag from
//! sysfs (`/sys/block/<disk>/removable`, which is what udisks2 reads), the
//! free space from `statvfs`, and ejecting through `udisksctl`: a drive is
//! unmounted and powered off, a mounted disk image (a loop device the
//! *Mount* action set up) is unmounted and its loop device deleted.
//!
//! A mount point is not a drive (SPEC.md *System volumes*). The kernel's
//! own interfaces and the file systems that live in memory, tmpfs and
//! ramfs, are left out. Of the rest, one mount per file system is the
//! drive, and the others are flagged as system volumes with the system's
//! own mount points, the virtual file systems and the mounts of running
//! `AppImage`s; what is removable or mounted where users mount is never
//! one, except the mount of an `AppImage` or of another packaged image
//! (erofs, squashfuse), which is one wherever it is. The system disk
//! itself is listed as `System`; network file systems and anything the
//! kernel calls removable are marked as such.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::pipe::{PipeFlags, pipe_with};
use tracing::debug;
use types::Error;

use crate::traits::{MountWatch, MountsChanged, Volume, VolumeKind};

/// File system types that are the kernel's own interfaces and hold no
/// files of the user's: never listed. `GVfs`' mount is among them because
/// what is listed is what it holds, each share on its own ([`list`]).
const KERNEL: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fuse.gvfsd-fuse",
    "fuse.portal",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "proc",
    "pstore",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "sysfs",
    "tracefs",
];

/// File systems that live in memory: `/run`, `/run/user/<uid>`, `/tmp`,
/// `/dev/shm`, the credential mounts under `/run/credentials`. Never
/// listed, like [`KERNEL`], wherever they are mounted.
const MEMORY: &[&str] = &["ramfs", "tmpfs"];

/// Virtual file systems, with no disk behind them: system volumes.
const VIRTUAL: &[&str] = &["overlay", "squashfs"];

/// Read-only packaged images an application mounts, the kernel's erofs
/// and the FUSE readers of erofs and squashfs: system volumes wherever
/// they are mounted, like the mount of an `AppImage`. No other FUSE type
/// is here: a cloud or network drive mounted through FUSE is a drive.
const IMAGE: &[&str] = &[
    "erofs",
    "fuse.erofsfuse",
    "fuse.squashfuse",
    "fuse.squashfuse_ll",
];

/// The system's own mount points, each with everything under it.
const SYSTEM_DIRS: &[&str] = &[
    "/boot", "/dev", "/efi", "/etc", "/gnu", "/nix", "/ostree", "/proc", "/root", "/run", "/snap",
    "/sys", "/sysroot", "/tmp", "/usr", "/var",
];

/// The folders under [`SYSTEM_DIRS`] that are not the system's: where the
/// desktop mounts what the user plugs in, and the home of an image-based
/// system.
const NOT_SYSTEM_DIRS: &[&str] = &["/run/media", "/var/home"];

/// Where users mount, besides their own home folder.
const USER_DIRS: &[&str] = &["/media", "/run/media", "/mnt", "/home", "/var/home"];

/// File system types that are network mounts.
const NETWORK: &[&str] = &[
    "9p",
    "afs",
    "ceph",
    "cifs",
    "fuse.sshfs",
    "glusterfs",
    "fuse.glusterfs",
    "nfs",
    "nfs4",
    "smb3",
    "smbfs",
];

/// One line of `/proc/mounts`, decoded.
struct MountLine {
    device: String,
    mount_point: PathBuf,
    fs_type: String,
    /// The mount options, `rw,relatime` and the like.
    options: String,
}

impl MountLine {
    /// Whether the mount carries the option `ro`.
    fn read_only(&self) -> bool {
        self.options.split(',').any(|option| option == "ro")
    }
}

/// `/proc/mounts` escapes space, tab, newline and backslash as octal.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && let Ok(value) = u8::from_str_radix(&field[i + 1..i + 4], 8)
        {
            out.push(value);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse(text: &str) -> Vec<MountLine> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let device = unescape(fields.next()?);
            let mount_point = PathBuf::from(unescape(fields.next()?));
            let fs_type = fields.next()?.to_owned();
            let options = fields.next().unwrap_or_default().to_owned();
            Some(MountLine {
                device,
                mount_point,
                fs_type,
                options,
            })
        })
        .collect()
}

/// The block device name without its partition: `sdb1` → `sdb`, `nvme0n1p2`
/// → `nvme0n1`, `mmcblk0p1` → `mmcblk0`.
fn disk_of(device: &str) -> Option<String> {
    let name = device.strip_prefix("/dev/")?;
    if name.contains('/') {
        return None;
    }
    let disk = if let Some((disk, part)) = name.rsplit_once('p')
        && part.bytes().all(|b| b.is_ascii_digit())
        && disk.bytes().last().is_some_and(|b| b.is_ascii_digit())
    {
        disk.to_owned()
    } else {
        name.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_owned()
    };
    (!disk.is_empty()).then_some(disk)
}

/// Whether a disk that a user can plug in is there with something on it,
/// by `/sys/block` at `sys`: one the kernel calls removable, or one on
/// USB, `FireWire` or a card reader. Asking this costs next to nothing, so
/// udisks is asked for its drives only when it may have one to offer.
pub(super) fn has_pluggable_disk(sys: &Path) -> bool {
    let read = |disk: &Path, name: &str| {
        fs::read_to_string(disk.join(name)).map_or_default(|text| text.trim().to_owned())
    };
    let Ok(disks) = fs::read_dir(sys) else {
        return false;
    };
    disks.flatten().map(|entry| entry.path()).any(|disk| {
        if matches!(read(&disk, "size").as_str(), "" | "0") {
            // A card reader without a card, a drive without a disc.
            return false;
        }
        // The disk's own folder names the way to it, bus by bus.
        let bus = fs::canonicalize(&disk).unwrap_or_default();
        let pluggable = |part: std::path::Component<'_>| {
            let part = part.as_os_str().to_string_lossy();
            ["usb", "mmc", "fw"].iter().any(|bus| {
                part.strip_prefix(bus)
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            })
        };
        read(&disk, "removable") == "1" || bus.components().any(pluggable)
    })
}

/// Whether the kernel flags the disk behind `device` as removable.
fn removable(device: &str) -> bool {
    disk_of(device)
        .and_then(|disk| fs::read_to_string(format!("/sys/block/{disk}/removable")).ok())
        .is_some_and(|flag| flag.trim() == "1")
}

/// The kind of a mount, from its type, device and mount point.
fn kind_of(line: &MountLine) -> VolumeKind {
    let fs_type = line.fs_type.as_str();
    if NETWORK.contains(&fs_type) || fs_type.starts_with("nfs") || line.device.contains("://") {
        return VolumeKind::Network;
    }
    if matches!(fs_type, "iso9660" | "udf") {
        return VolumeKind::Optical;
    }
    let under_media = line.mount_point.starts_with("/media")
        || line.mount_point.starts_with("/run/media")
        || line.mount_point.starts_with("/mnt");
    if removable(&line.device) || (under_media && !line.device.starts_with("/dev/mapper")) {
        return VolumeKind::Removable;
    }
    VolumeKind::Fixed
}

/// The volume's display name: its mount point's last component, `System`
/// for the root mount.
fn name_of(line: &MountLine) -> String {
    if line.mount_point == Path::new("/") {
        return "System".to_owned();
    }
    line.mount_point
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| line.device.clone())
}

/// Whether `path` is one of `dirs` or under one.
fn within(path: &Path, dirs: &[&str]) -> bool {
    dirs.iter().any(|dir| path.starts_with(dir))
}

/// Whether the mount is where users mount: under `/media`, `/run/media`,
/// `/mnt` or a home folder, `home` being the user's own.
fn user_mounted(mount_point: &Path, home: Option<&Path>) -> bool {
    within(mount_point, USER_DIRS)
        // A home of `/` would make every mount the user's.
        || home.is_some_and(|home| home.components().count() > 1 && mount_point.starts_with(home))
}

/// Whether the mount is that of a running `AppImage`, or another FUSE
/// mount in a folder named `.mount_*`.
fn app_image(line: &MountLine) -> bool {
    crate::traits::is_app_image_mount(&line.fs_type, &line.mount_point)
}

/// Whether the mount is a system volume on its own account, whatever else
/// is mounted: the mount of an `AppImage` or of a packaged image, a
/// virtual file system, a loop device, or one of the system's own mount
/// points. The root never is, nor what is removable or mounted where users
/// mount, the `AppImage` and the packaged image apart.
fn system_mount(line: &MountLine, kind: VolumeKind, home: Option<&Path>) -> bool {
    let mount_point = line.mount_point.as_path();
    if mount_point == Path::new("/") {
        return false;
    }
    if app_image(line) || IMAGE.contains(&line.fs_type.as_str()) {
        return true;
    }
    if user_mounted(mount_point, home)
        || matches!(kind, VolumeKind::Removable | VolumeKind::Optical)
    {
        return false;
    }
    VIRTUAL.contains(&line.fs_type.as_str())
        || loop_device(&line.device).is_some()
        || within(mount_point, SYSTEM_DIRS) && !within(mount_point, NOT_SYSTEM_DIRS)
}

/// What names the file system behind a mount, so that its further mounts
/// are told: the block device, which the subvolumes of one btrfs file
/// system and a bind mount share, or the pool of a ZFS dataset. `None`
/// for a mount with neither, which is a file system of its own.
fn file_system_of(line: &MountLine) -> Option<&str> {
    if line.fs_type == "zfs" {
        return line.device.split('/').next();
    }
    line.device.starts_with("/dev/").then_some(&line.device)
}

/// A mount that is listed, before it is a [`Volume`].
struct Listed {
    line: MountLine,
    kind: VolumeKind,
    /// A system volume: on its own account, or as a further mount of a
    /// file system that is listed already.
    system: bool,
}

/// Flags every mount of a file system but one as a system volume: the one
/// kept is the mount at `/` where the file system has one, otherwise the
/// one with the shortest mount point that is not a system volume already.
fn one_per_file_system(listed: &mut [Listed]) {
    // The rank of each mount among those of its file system, read before
    // any is flagged; the least is kept.
    let ranks: Vec<_> = listed
        .iter()
        .map(|entry| {
            let mount_point = entry.line.mount_point.as_path();
            (
                mount_point != Path::new("/"),
                entry.system,
                mount_point.components().count(),
                mount_point.to_path_buf(),
            )
        })
        .collect();
    for index in 0..listed.len() {
        let Some(file_system) = file_system_of(&listed[index].line) else {
            continue;
        };
        let further = listed.iter().zip(&ranks).any(|(other, rank)| {
            file_system_of(&other.line) == Some(file_system) && *rank < ranks[index]
        });
        if further {
            listed[index].system = true;
        }
    }
}

/// The mounts of `text` that are volumes, the system disk first and the
/// system volumes last; `home` is the user's home folder.
fn volumes_from(
    text: &str,
    home: Option<&Path>,
    space: &dyn Fn(&Path) -> Option<(u64, u64)>,
) -> Vec<Volume> {
    let mut listed: Vec<Listed> = Vec::new();
    for line in parse(text) {
        let fs_type = line.fs_type.as_str();
        if KERNEL.contains(&fs_type)
            || MEMORY.contains(&fs_type)
            || listed
                .iter()
                .any(|l| l.line.mount_point == line.mount_point)
        {
            continue;
        }
        let kind = if line.mount_point == Path::new("/") {
            VolumeKind::Fixed
        } else {
            kind_of(&line)
        };
        let system = system_mount(&line, kind, home);
        listed.push(Listed { line, kind, system });
    }
    one_per_file_system(&mut listed);
    let mut out: Vec<Volume> = listed
        .into_iter()
        .map(|Listed { line, kind, system }| {
            let (total, free) =
                space(&line.mount_point).map_or((None, None), |(t, f)| (Some(t), Some(f)));
            let device = line
                .device
                .starts_with("/dev/")
                .then(|| line.device.clone());
            Volume {
                name: name_of(&line),
                kind,
                read_only: line.read_only(),
                fs_type: line.fs_type,
                device,
                mount_point: line.mount_point,
                total,
                free,
                system,
            }
        })
        .collect();
    out.sort_by(|a, b| (a.system, &a.mount_point).cmp(&(b.system, &b.mount_point)));
    out
}

/// Every mounted volume the user can browse, the system disk first, then
/// the shares the desktop is connected to, the system volumes last.
pub(super) fn list() -> Result<Vec<Volume>, Error> {
    let text = fs::read_to_string("/proc/mounts").map_err(Error::from_io)?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    Ok(volumes_and_shares(
        &text,
        home.as_deref(),
        &crate::volumes::space,
    ))
}

/// [`volumes_from`] the mount table `text`, with the shares `GVfs` shows in
/// its own mounts after the drives.
fn volumes_and_shares(
    text: &str,
    home: Option<&Path>,
    space: &dyn Fn(&Path) -> Option<(u64, u64)>,
) -> Vec<Volume> {
    let mut volumes = volumes_from(text, home, space);
    let mut shares: Vec<Volume> = gvfs_mounts_of(text)
        .iter()
        .flat_map(|mount| super::gvfs::shares_in(mount))
        .collect();
    if !shares.is_empty() {
        shares.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        let at = volumes.partition_point(|volume| !volume.system);
        volumes.splice(at..at, shares);
    }
    volumes
}

/// Where `GVfs` shows its connections, by the mount table `text`: one
/// mount per user. It is never a volume itself, see [`KERNEL`].
fn gvfs_mounts_of(text: &str) -> Vec<PathBuf> {
    parse(text)
        .into_iter()
        .filter(|line| line.fs_type == "fuse.gvfsd-fuse")
        .map(|line| line.mount_point)
        .collect()
}

/// [`gvfs_mounts_of`] the system's mount table.
pub(super) fn gvfs_mounts() -> Vec<PathBuf> {
    gvfs_mounts_of(&fs::read_to_string("/proc/mounts").unwrap_or_default())
}

/// Listens for mounts and unmounts and calls `changed` on each, until the
/// returned watch is dropped.
///
/// The kernel's mount table is pollable: on every mount and unmount in this
/// process's namespace a `poll` on `/proc/self/mounts` reports a priority
/// event, once. A thread waits for that and for the end of the watch, which
/// it sees as the hang-up of a pipe whose other end the watch holds.
pub(super) fn watch_mounts(changed: MountsChanged) -> Option<MountWatch> {
    listen(changed).map(|(watch, _)| watch)
}

/// [`watch_mounts`], with the listening thread's handle.
fn listen(changed: MountsChanged) -> Option<(MountWatch, std::thread::JoinHandle<()>)> {
    let table = fs::File::open("/proc/self/mounts")
        .inspect_err(|error| debug!(%error, "the mount table cannot be watched"))
        .ok()?;
    let (ended, keep) = pipe_with(PipeFlags::CLOEXEC)
        .inspect_err(|error| debug!(%error, "the mount table cannot be watched"))
        .ok()?;
    let thread = std::thread::Builder::new()
        .name("rick-mounts".into())
        .spawn(move || {
            loop {
                let mut fds = [
                    PollFd::new(&table, PollFlags::PRI),
                    PollFd::new(&ended, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Ok(_) => {}
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(error) => {
                        debug!(%error, "the watch of the mount table ended");
                        break;
                    }
                }
                let [table_events, ended_events] = [fds[0].revents(), fds[1].revents()];
                if !ended_events.is_empty() {
                    break;
                }
                if table_events.contains(PollFlags::PRI) {
                    changed();
                } else if !table_events.is_empty() {
                    // An error without the event: nothing to wait for.
                    debug!(?table_events, "the watch of the mount table ended");
                    break;
                }
            }
        })
        .inspect_err(|error| debug!(%error, "the mount table cannot be watched"))
        .ok()?;
    Some((MountWatch::new(keep), thread))
}

/// Runs `program` to its end; what it wrote to its standard error is the
/// error when it fails.
pub(super) fn run(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), Error> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(Error::from_io)?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    Err(Error::Io(std::io::Error::other(if said.is_empty() {
        format!("{program} exited with {}", output.status)
    } else {
        said.to_owned()
    })))
}

/// Whether `program` is on the path.
fn available(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// The disk utilities *Format…* opens, in the order they are looked for:
/// GNOME Disks, then the desktop's equivalents, KDE Partition Manager and
/// `GParted`.
const FORMAT_TOOLS: &[&str] = &["gnome-disks", "partitionmanager", "gparted"];

/// The disk utility that is installed, if one is.
pub(super) fn format_tool() -> Option<&'static str> {
    FORMAT_TOOLS.iter().copied().find(|tool| available(tool))
}

/// The arguments that take `tool` to `device`: GNOME Disks opens its
/// format dialogue on it, the others open with the device selected.
fn format_args(tool: &str, device: Option<&str>) -> Vec<String> {
    match (tool, device) {
        (_, None) => Vec::new(),
        ("gnome-disks", Some(device)) => vec![
            "--block-device".to_owned(),
            device.to_owned(),
            "--format-device".to_owned(),
        ],
        ("partitionmanager", Some(device)) => vec!["--device".to_owned(), device.to_owned()],
        (_, Some(device)) => vec![device.to_owned()],
    }
}

/// Opens the installed disk utility on the volume's device. Rick formats
/// nothing itself: what happens next is the tool's and the user's.
pub(super) fn open_format_tool(volume: &Volume) -> Result<(), Error> {
    let tool = format_tool().ok_or(Error::Unsupported("no disk utility is installed"))?;
    let args = format_args(tool, volume.device.as_deref());
    let args: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
    super::spawn_detached(tool, &args)
}

/// The loop device behind a partition or loop device name: `/dev/loop3`
/// for `/dev/loop3p1` and for itself; `None` for any other device.
fn loop_device(device: &str) -> Option<String> {
    let name = device.strip_prefix("/dev/loop")?;
    let digits: String = name.chars().take_while(char::is_ascii_digit).collect();
    let rest = &name[digits.len()..];
    let is_partition = rest
        .strip_prefix('p')
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    (!digits.is_empty() && (rest.is_empty() || is_partition)).then(|| format!("/dev/loop{digits}"))
}

/// Unmounts the volume and powers its drive off: `udisksctl unmount` and
/// `udisksctl power-off` where udisks2 is installed, which needs no
/// privilege for media the user plugged in; a plain `umount` otherwise. A
/// mounted disk image sits on a loop device, which is deleted instead of
/// powered off, so the image file is released.
pub(super) fn eject(volume: &Volume) -> Result<(), Error> {
    if !volume.is_removable() {
        return Err(Error::Unsupported("only removable media can be ejected"));
    }
    let mount_point = volume.mount_point.as_os_str();
    match &volume.device {
        Some(device) if available("udisksctl") => {
            let loop_device = loop_device(device);
            let device = std::ffi::OsStr::new(device);
            run(
                "udisksctl",
                &[
                    std::ffi::OsStr::new("unmount"),
                    std::ffi::OsStr::new("-b"),
                    device,
                ],
            )?;
            if let Some(loop_device) = loop_device {
                // A disk image: give the loop device back.
                if let Err(error) = run(
                    "udisksctl",
                    &[
                        std::ffi::OsStr::new("loop-delete"),
                        std::ffi::OsStr::new("-b"),
                        std::ffi::OsStr::new(&loop_device),
                    ],
                ) {
                    tracing::debug!(%error, "loop-delete refused; unmounted only");
                }
                return Ok(());
            }
            // Powering the drive off is the eject proper; a drive that does
            // not support it (an SD reader) is unmounted all the same.
            if let Err(error) = run(
                "udisksctl",
                &[
                    std::ffi::OsStr::new("power-off"),
                    std::ffi::OsStr::new("-b"),
                    device,
                ],
            ) {
                tracing::debug!(%error, "power-off refused; unmounted only");
            }
            Ok(())
        }
        _ => run("umount", &[mount_point]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue 149, *Format…*: Rick opens the system's own tool on the
    /// drive and formats nothing itself. GNOME Disks is taken to its
    /// format dialogue for the device, the others to the device.
    /// Waits up to five seconds for `done`.
    fn within_five_seconds(done: impl Fn() -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        done()
    }

    #[test]
    fn the_watch_of_the_mount_table_ends_with_its_watch() {
        let rung = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&rung);
        let Some((watch, thread)) = listen(Box::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })) else {
            panic!("the mount table is not watched");
        };
        assert!(!thread.is_finished());
        drop(watch);
        assert!(within_five_seconds(|| thread.is_finished()));
    }

    /// A mount needs the right to mount: the test runs where it has it (as
    /// root, in a container that allows it) and says so where it has not.
    #[test]
    fn a_mount_and_an_unmount_ring_the_watch() {
        let rung = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&rung);
        let Some((watch, _thread)) = listen(Box::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })) else {
            panic!("the mount table is not watched");
        };
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mounted = Command::new("mount")
            .args(["-t", "tmpfs", "none"])
            .arg(dir.path())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !mounted {
            eprintln!("skipped: this user may not mount a file system");
            return;
        }
        let after_mount =
            within_five_seconds(|| rung.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        let before = rung.load(std::sync::atomic::Ordering::SeqCst);
        let unmounted = Command::new("umount")
            .arg(dir.path())
            .status()
            .is_ok_and(|status| status.success());
        assert!(unmounted, "the test's file system stays mounted");
        assert!(after_mount, "the mount did not ring the watch");
        assert!(
            within_five_seconds(|| rung.load(std::sync::atomic::Ordering::SeqCst) > before),
            "the unmount did not ring the watch"
        );
        drop(watch);
    }

    #[test]
    fn the_format_tools_are_taken_to_the_device() {
        assert_eq!(
            format_args("gnome-disks", Some("/dev/sdb1")),
            ["--block-device", "/dev/sdb1", "--format-device"]
        );
        assert_eq!(
            format_args("partitionmanager", Some("/dev/sdb1")),
            ["--device", "/dev/sdb1"]
        );
        assert_eq!(format_args("gparted", Some("/dev/sdb1")), ["/dev/sdb1"]);
        assert_eq!(format_args("gnome-disks", None), Vec::<String>::new());
    }

    const SAMPLE: &str = "\
proc /proc proc rw,relatime 0 0
sysfs /sys sysfs rw,relatime 0 0
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
/dev/nvme0n1p1 /boot/efi vfat rw 0 0
tmpfs /run tmpfs rw 0 0
/dev/sdb1 /media/me/USB\\040STICK vfat rw 0 0
server:/export /mnt/nfs nfs4 rw 0 0
//box/share /run/user/1000/gvfs/smb cifs rw 0 0
/dev/sr0 /media/me/DISC iso9660 ro 0 0
/dev/sda1 /data ext4 rw 0 0
";

    /// What a volume list comes to: name, mount point, kind, file system
    /// and whether it is a system volume.
    fn rows(volumes: &[Volume]) -> Vec<(&str, &str, VolumeKind, &str, bool)> {
        volumes
            .iter()
            .map(|v| {
                (
                    v.name.as_str(),
                    v.mount_point.to_str().unwrap_or_default(),
                    v.kind,
                    v.fs_type.as_str(),
                    v.system,
                )
            })
            .collect()
    }

    /// The mount points of `text` that are drives, and those that are
    /// system volumes, for the user at `/home/serge`.
    fn drives_and_system(text: &str) -> (Vec<String>, Vec<String>) {
        let volumes = volumes_from(text, Some(Path::new("/home/serge")), &|_| None);
        let of = |system: bool| {
            volumes
                .iter()
                .filter(|v| v.system == system)
                .map(|v| v.mount_point.display().to_string())
                .collect()
        };
        (of(false), of(true))
    }

    #[test]
    fn kernel_and_memory_mounts_are_left_out_and_the_system_volumes_come_last() {
        let volumes = volumes_from(SAMPLE, None, &|p| {
            (p == Path::new("/data")).then_some((100, 40))
        });
        assert_eq!(
            rows(&volumes),
            [
                ("System", "/", VolumeKind::Fixed, "ext4", false),
                ("data", "/data", VolumeKind::Fixed, "ext4", false),
                (
                    "DISC",
                    "/media/me/DISC",
                    VolumeKind::Optical,
                    "iso9660",
                    false
                ),
                (
                    "USB STICK",
                    "/media/me/USB STICK",
                    VolumeKind::Removable,
                    "vfat",
                    false
                ),
                ("nfs", "/mnt/nfs", VolumeKind::Network, "nfs4", false),
                // The system's own: the boot partition and a share mounted
                // under `/run`. The tmpfs at `/run` is listed nowhere.
                ("efi", "/boot/efi", VolumeKind::Fixed, "vfat", true),
                (
                    "smb",
                    "/run/user/1000/gvfs/smb",
                    VolumeKind::Network,
                    "cifs",
                    true
                ),
            ]
        );
        let data = volumes
            .iter()
            .find(|v| v.name == "data")
            .map(|v| (v.total, v.free, v.device.clone()));
        assert_eq!(data, Some((Some(100), Some(40), Some("/dev/sda1".into()))));
        // The disc is mounted `ro`, the rest `rw`.
        let read_only: Vec<&str> = volumes
            .iter()
            .filter(|v| v.read_only)
            .map(|v| v.name.as_str())
            .collect();
        assert_eq!(read_only, ["DISC"]);
        let nfs = volumes.iter().find(|v| v.name == "nfs");
        assert_eq!(nfs.and_then(|v| v.device.clone()), None);
        assert!(matches!(
            eject(nfs.unwrap_or_else(|| panic!("nfs"))),
            Err(Error::Unsupported(_))
        ));
    }

    /// Issue 359: the mount table of the A16 (Omarchy: btrfs on LUKS with
    /// the subvolumes `@`, `@home`, `@log`, `@pkg` and `@omarchy-boot`, the
    /// top of the file system mounted under `/run`, a boot partition and a
    /// running `AppImage`), with a stick plugged in. This Machine listed
    /// System, home, pkg, log, boot (`/var/lib/omarchy/boot`) and
    /// `.mount_t3-codgOBDJn` as drives.
    const A16: &str = "\
proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
sys /sys sysfs rw,nosuid,nodev,noexec,relatime 0 0
dev /dev devtmpfs rw,nosuid,relatime,size=15G,mode=755 0 0
run /run tmpfs rw,nosuid,nodev,relatime,mode=755 0 0
efivarfs /sys/firmware/efi/efivars efivarfs rw,nosuid,nodev,noexec,relatime 0 0
/dev/mapper/root / btrfs rw,noatime,compress=zstd:3,ssd,subvolid=256,subvol=/@ 0 0
securityfs /sys/kernel/security securityfs rw,nosuid,nodev,noexec,relatime 0 0
tmpfs /dev/shm tmpfs rw,nosuid,nodev 0 0
devpts /dev/pts devpts rw,nosuid,noexec,relatime,gid=5,mode=620 0 0
cgroup2 /sys/fs/cgroup cgroup2 rw,nosuid,nodev,noexec,relatime 0 0
systemd-1 /proc/sys/fs/binfmt_misc autofs rw,relatime,fd=40,pgrp=1 0 0
tmpfs /tmp tmpfs rw,nosuid,nodev,nr_inodes=1048576 0 0
/dev/mapper/root /home btrfs rw,noatime,compress=zstd:3,ssd,subvolid=257,subvol=/@home 0 0
/dev/mapper/root /var/log btrfs rw,noatime,compress=zstd:3,ssd,subvolid=258,subvol=/@log 0 0
/dev/mapper/root /var/cache/pacman/pkg btrfs rw,noatime,compress=zstd:3,ssd,subvolid=259,subvol=/@pkg 0 0
/dev/mapper/root /var/lib/omarchy/boot btrfs rw,noatime,compress=zstd:3,ssd,subvolid=260,subvol=/@omarchy-boot 0 0
/dev/mapper/root /run/omarchy-boot/top btrfs rw,noatime,compress=zstd:3,ssd,subvolid=5,subvol=/ 0 0
/dev/nvme0n1p1 /boot vfat rw,relatime,fmask=0022,dmask=0022 0 0
tmpfs /run/user/1000 tmpfs rw,nosuid,nodev,relatime,size=3G,mode=700,uid=1000,gid=1000 0 0
portal /run/user/1000/doc fuse.portal rw,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
t3-code.AppImage /tmp/.mount_t3-codgOBDJn fuse.t3-code.AppImage ro,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
/dev/sda1 /run/media/serge/STICK exfat rw,nosuid,nodev,relatime,uid=1000,gid=1000 0 0
";

    #[test]
    fn the_subvolumes_of_the_system_disk_are_one_drive() {
        let volumes = volumes_from(A16, Some(Path::new("/home/serge")), &|_| None);
        let drives: Vec<_> = rows(&volumes).into_iter().filter(|row| !row.4).collect();
        assert_eq!(
            drives,
            [
                ("System", "/", VolumeKind::Fixed, "btrfs", false),
                (
                    "STICK",
                    "/run/media/serge/STICK",
                    VolumeKind::Removable,
                    "exfat",
                    false
                ),
            ]
        );
        // The system volumes follow the drives: the subvolumes, both
        // boots and the `AppImage`. What lives in memory is not among
        // them (issue 367): `/run`, `/run/user/1000`, `/tmp`, `/dev/shm`.
        let system: Vec<&str> = volumes
            .iter()
            .skip(drives.len())
            .map(|v| {
                assert!(v.system, "{} follows the drives", v.name);
                v.mount_point.to_str().unwrap_or_default()
            })
            .collect();
        assert_eq!(
            system,
            [
                "/boot",
                "/home",
                "/run/omarchy-boot/top",
                "/tmp/.mount_t3-codgOBDJn",
                "/var/cache/pacman/pkg",
                "/var/lib/omarchy/boot",
                "/var/log",
            ]
        );
    }

    #[test]
    fn a_partition_of_its_own_is_a_drive_wherever_users_mount() {
        // A home and a data disk that are partitions of their own, a
        // second disk mounted in the home folder, and the home of an
        // image-based system.
        let (drives, system) = drives_and_system(
            "/dev/nvme0n1p2 / ext4 rw 0 0
/dev/nvme0n1p3 /home ext4 rw 0 0
/dev/sda1 /data xfs rw 0 0
/dev/nvme1n1p1 /home/serge/Games ext4 rw 0 0
/dev/nvme0n1p4 /var ext4 rw 0 0
/dev/nvme0n1p5 /var/home ext4 rw 0 0
/dev/nvme0n1p1 /efi vfat rw 0 0
",
        );
        assert_eq!(
            drives,
            ["/", "/data", "/home", "/home/serge/Games", "/var/home"]
        );
        assert_eq!(system, ["/efi", "/var"]);
    }

    #[test]
    fn a_file_system_mounted_twice_is_listed_once() {
        // Without a mount at `/`: the shortest mount point that is not the
        // system's stands for the file system, here and for a ZFS pool; a
        // bind mount is a further mount like a subvolume.
        let (drives, system) = drives_and_system(
            "/dev/nvme0n1p2 / ext4 rw 0 0
/dev/sdb1 /srv/pool/photos btrfs rw,subvol=/photos 0 0
/dev/sdb1 /srv/pool btrfs rw,subvol=/ 0 0
/dev/sdb1 /var/lib/backup btrfs rw,subvol=/backup 0 0
/dev/nvme0n1p2 /srv/chroot/etc ext4 rw 0 0
tank /tank zfs rw,xattr,noacl 0 0
tank/media /tank/media zfs rw,xattr,noacl 0 0
other/data /other zfs rw,xattr,noacl 0 0
/dev/sdc1 /var/lib/one btrfs rw 0 0
/dev/sdc1 /var/lib/one/two btrfs rw 0 0
",
        );
        assert_eq!(drives, ["/", "/other", "/srv/pool", "/tank"]);
        assert_eq!(
            system,
            [
                "/srv/chroot/etc",
                "/srv/pool/photos",
                "/tank/media",
                // Only at the system's own mount points: a system volume
                // each, the further mount and the one it follows.
                "/var/lib/backup",
                "/var/lib/one",
                "/var/lib/one/two",
            ]
        );
    }

    /// Issue 367: tmpfs and ramfs are listed nowhere, not as system
    /// volumes and not where users mount either. The credential mounts
    /// showed a full grey bar at 0 %, since Rick may not read them.
    #[test]
    fn memory_file_systems_are_never_listed() {
        let volumes = volumes_from(A16, Some(Path::new("/home/serge")), &|_| None);
        let in_memory: Vec<&str> = volumes
            .iter()
            .filter(|v| matches!(v.fs_type.as_str(), "tmpfs" | "ramfs"))
            .map(|v| v.mount_point.to_str().unwrap_or_default())
            .collect();
        assert_eq!(in_memory, [""; 0]);
        let (drives, system) = drives_and_system(
            "/dev/nvme0n1p2 / ext4 rw 0 0
tmpfs /run tmpfs rw,nosuid,nodev 0 0
tmpfs /run/user/1000 tmpfs rw,nosuid,nodev 0 0
tmpfs /dev/shm tmpfs rw,nosuid,nodev 0 0
tmpfs /tmp tmpfs rw,nosuid,nodev 0 0
none /run/credentials/systemd-journald.service ramfs ro,nosuid,nodev,noexec 0 0
tmpfs /run/credentials/getty@tty1.service tmpfs ro,nosuid,nodev,noexec 0 0
tmpfs /mnt/ramdisk tmpfs rw,size=1G 0 0
tool.AppImage /tmp/.mount_toolAbCdEf fuse.tool.AppImage ro,nosuid,nodev 0 0
/dev/sda1 /run/media/serge/STICK exfat rw,nosuid,nodev 0 0
",
        );
        // What is mounted on a tmpfs is listed as before: the stick under
        // `/run/media` and the `AppImage` under `/tmp`, which is FUSE.
        assert_eq!(drives, ["/", "/run/media/serge/STICK"]);
        assert_eq!(system, ["/tmp/.mount_toolAbCdEf"]);
    }

    #[test]
    fn virtual_file_systems_are_system_volumes_unless_the_user_mounted_them() {
        let (drives, system) = drives_and_system(
            "/dev/nvme0n1p2 / ext4 rw 0 0
/dev/loop3 /snap/core22/1380 squashfs ro,nodev,relatime 0 0
overlay /var/lib/docker/overlay2/abc/merged overlay rw,relatime 0 0
/dev/loop7 /opt/image ext4 rw 0 0
overlay /mnt/merged overlay rw,relatime 0 0
/dev/loop8 /run/media/serge/Fedora iso9660 ro,nosuid,nodev,relatime 0 0
/dev/loop9p1 /run/media/serge/disk ext4 rw,nosuid,nodev,relatime 0 0
remote:photos /home/serge/Photos fuse.rclone rw,nosuid,nodev,relatime 0 0
/dev/sdd1 /home/serge/ntfs fuseblk rw,nosuid,nodev,relatime 0 0
tool.AppImage /home/serge/.cache/.mount_toolAbCdEf fuse.tool.AppImage ro,nosuid,nodev 0 0
gocryptfs /opt/vault fuse.gocryptfs rw,nosuid,nodev,relatime 0 0
",
        );
        assert_eq!(
            drives,
            [
                "/",
                "/home/serge/Photos",
                "/home/serge/ntfs",
                "/mnt/merged",
                // A FUSE mount is a system volume by its folder's name only.
                "/opt/vault",
                // The disk images *Mount* set up.
                "/run/media/serge/Fedora",
                "/run/media/serge/disk",
            ]
        );
        assert_eq!(
            system,
            [
                "/home/serge/.cache/.mount_toolAbCdEf",
                "/opt/image",
                "/snap/core22/1380",
                "/var/lib/docker/overlay2/abc/merged",
            ]
        );
    }

    /// Issue 381: the A16 listed `rootfs`, the erofs image an application
    /// mounts through FUSE, as a drive without a size. A packaged image is
    /// a system volume wherever it is mounted, the home folder and `/mnt`
    /// included; a cloud or network drive mounted through FUSE stays a
    /// drive.
    #[test]
    fn image_mounts_are_system_volumes_wherever_they_are_and_fuse_drives_are_not() {
        let (drives, system) = drives_and_system(
            "/dev/nvme0n1p2 / ext4 rw 0 0
erofsfuse /home/serge/.local/share/app/rootfs fuse.erofsfuse ro,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
squashfuse /home/serge/.cache/tool/image fuse.squashfuse ro,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
squashfuse_ll /mnt/image fuse.squashfuse_ll ro,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
/dev/loop4 /run/media/serge/image erofs ro,relatime 0 0
/dev/loop5 /opt/app/rootfs erofs ro,relatime 0 0
tresorit-fuse /home/serge/Tresorit fuse.tresorit rw,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
serge@box:/srv /home/serge/box fuse.sshfs rw,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
remote:photos /home/serge/Photos fuse.rclone rw,nosuid,nodev,relatime,user_id=1000,group_id=1000 0 0
",
        );
        assert_eq!(
            drives,
            [
                "/",
                "/home/serge/Photos",
                "/home/serge/Tresorit",
                "/home/serge/box",
            ]
        );
        assert_eq!(
            system,
            [
                "/home/serge/.cache/tool/image",
                "/home/serge/.local/share/app/rootfs",
                "/mnt/image",
                "/opt/app/rootfs",
                "/run/media/serge/image",
            ]
        );
    }

    #[test]
    fn a_home_at_the_root_makes_no_mount_the_users() {
        let home = Some(Path::new("/"));
        assert!(!user_mounted(Path::new("/var/log"), home));
        assert!(user_mounted(Path::new("/mnt/data"), home));
        assert!(user_mounted(
            Path::new("/root/data"),
            Some(Path::new("/root"))
        ));
    }

    /// Issue 369: the mount of a running `AppImage` is told by the volume
    /// itself, so that nothing is started from inside it. A disc, a stick
    /// and the system's own mounts are none.
    #[test]
    fn the_mount_of_an_appimage_says_so() {
        let volumes = volumes_from(A16, Some(Path::new("/home/serge")), &|_| None);
        let app_images: Vec<&str> = volumes
            .iter()
            .filter(|v| v.is_app_image())
            .map(|v| v.mount_point.to_str().unwrap_or_default())
            .collect();
        assert_eq!(app_images, ["/tmp/.mount_t3-codgOBDJn"]);
        let volumes = volumes_from(SAMPLE, None, &|_| None);
        assert!(!volumes.iter().any(Volume::is_app_image), "{volumes:?}");
    }

    /// A share opened in Nautilus is a folder of one FUSE mount: the mount
    /// is no volume, each of its shares is one under Network.
    #[test]
    fn the_shares_the_desktop_is_connected_to_are_listed_one_by_one() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mount = dir.path().join("gvfs");
        let projects = mount.join("smb-share:server=nas,share=projects,user=ann");
        for folder in [
            projects.clone(),
            mount.join("dav:host=cloud.example.org,ssl=true"),
            mount.join("mtp:host=Phone"),
        ] {
            fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
        }
        let table = format!(
            "/dev/nvme0n1p2 / ext4 rw 0 0\n\
             /dev/nvme0n1p1 /boot vfat rw 0 0\n\
             gvfsd-fuse {} fuse.gvfsd-fuse rw,user_id=1000 0 0\n\
             gvfsd-fuse /nonexistent/gvfs fuse.gvfsd-fuse rw,user_id=1001 0 0\n",
            mount.display()
        );
        let listed = || volumes_and_shares(&table, None, &|_| Some((2, 1)));
        let names = |volumes: &[Volume]| -> Vec<(String, VolumeKind)> {
            volumes.iter().map(|v| (v.name.clone(), v.kind)).collect()
        };
        let volumes = listed();
        assert_eq!(
            names(&volumes),
            [
                ("System".to_owned(), VolumeKind::Fixed),
                ("cloud.example.org".to_owned(), VolumeKind::Network),
                ("projects on nas".to_owned(), VolumeKind::Network),
                ("boot".to_owned(), VolumeKind::Fixed),
            ]
        );
        let share = &volumes[2];
        assert_eq!(share.mount_point, projects);
        assert_eq!(share.fs_type, "smb");
        assert!(share.can_disconnect() && !share.system);
        // Nothing is asked of the host for the list.
        assert_eq!((share.total, share.free), (None, None));
        // Disconnected somewhere else: gone here.
        fs::remove_dir(&projects).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listed().len(), 3);
    }

    #[test]
    fn udisks_is_asked_only_where_a_disk_can_be_plugged_in() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let sys = dir.path().join("block");
        fs::create_dir_all(&sys).unwrap_or_else(|e| panic!("{e}"));
        let disk = |bus: &str, name: &str, removable: &str, size: &str| {
            let own = dir
                .path()
                .join("devices")
                .join(bus)
                .join("block")
                .join(name);
            fs::create_dir_all(&own).unwrap_or_else(|e| panic!("{e}"));
            for (file, text) in [("removable", removable), ("size", size)] {
                fs::write(own.join(file), format!("{text}\n")).unwrap_or_else(|e| panic!("{e}"));
            }
            std::os::unix::fs::symlink(&own, sys.join(name)).unwrap_or_else(|e| panic!("{e}"));
        };
        let unplug = |name: &str| {
            fs::remove_file(sys.join(name)).unwrap_or_else(|e| panic!("{e}"));
        };
        assert!(!has_pluggable_disk(&dir.path().join("nowhere")));
        disk("pci0000:00/0000:00:17.0/ata1/host0", "sda", "0", "1000");
        disk("virtual", "loop0", "0", "8");
        disk("pci0000:00/ata2/host1", "sr0", "1", "0");
        assert!(!has_pluggable_disk(&sys));
        // A stick, a USB disk that does not call itself removable, a card.
        disk("pci0000:00/usb2/2-1/host6", "sdb", "1", "1000");
        assert!(has_pluggable_disk(&sys));
        unplug("sdb");
        assert!(!has_pluggable_disk(&sys));
        disk("pci0000:00/usb2/2-2/host7", "sdc", "0", "1000");
        assert!(has_pluggable_disk(&sys));
        unplug("sdc");
        disk("platform/mmc_host/mmc0/mmc0:0001", "mmcblk0", "0", "1000");
        assert!(has_pluggable_disk(&sys));
    }

    #[test]
    fn loop_devices_are_told_from_drives() {
        assert_eq!(loop_device("/dev/loop3").as_deref(), Some("/dev/loop3"));
        assert_eq!(loop_device("/dev/loop12p1").as_deref(), Some("/dev/loop12"));
        assert_eq!(loop_device("/dev/loop3x"), None);
        assert_eq!(loop_device("/dev/sdb1"), None);
        assert_eq!(loop_device("/dev/loop"), None);
    }

    #[test]
    fn devices_reduce_to_their_disk() {
        assert_eq!(disk_of("/dev/sdb1").as_deref(), Some("sdb"));
        assert_eq!(disk_of("/dev/nvme0n1p2").as_deref(), Some("nvme0n1"));
        assert_eq!(disk_of("/dev/mmcblk0p1").as_deref(), Some("mmcblk0"));
        assert_eq!(disk_of("/dev/sr0").as_deref(), Some("sr"));
        assert_eq!(disk_of("server:/export"), None);
        assert_eq!(unescape("a\\040b\\134c"), "a b\\c");
    }
}
