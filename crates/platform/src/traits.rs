//! The trait set the rest of Rick programs against.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use async_trait::async_trait;
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use types::{CancelToken, Error, VPath};

use crate::instance::Endpoint;
use crate::integration::Integration;
use crate::perms::Permissions;
use crate::shares::{AskShare, ShareAddress};

/// An entry in the trash, with enough to put it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedItem {
    /// Where the entry was before it was trashed.
    pub original: PathBuf,
    /// Where the trash keeps it now.
    pub trashed: PathBuf,
    /// When it was trashed.
    pub deleted_at: SystemTime,
}

/// The platform trash: move to trash, restore, list.
pub trait Trash: Send + Sync {
    /// Moves the entry at `path` to the trash.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when there is no such entry; `Error::Unsupported`
    /// when the entry's volume has no trash; otherwise the I/O error.
    fn trash(&self, path: &Path) -> Result<TrashedItem, Error>;

    /// Puts a trashed entry back at its original path.
    ///
    /// # Errors
    ///
    /// An `AlreadyExists` I/O error when the original path is taken again;
    /// `Error::NotFound` when the item is no longer in the trash.
    fn restore(&self, item: &TrashedItem) -> Result<(), Error>;

    /// Everything currently in the trash the current user can restore.
    /// Where the platform keeps the original paths to itself (macOS), this
    /// is Rick's own record of what it trashed
    /// ([`trash_record`](crate::trash_record)), so items trashed by other
    /// programs are not listed there.
    ///
    /// # Errors
    ///
    /// The I/O error from reading the trash or the record.
    fn list(&self) -> Result<Vec<TrashedItem>, Error>;

    /// Deletes a trashed entry for good, without restoring it.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when the item is no longer in the trash; otherwise
    /// the I/O error.
    fn remove(&self, item: &TrashedItem) -> Result<(), Error>;

    /// Deletes everything in the trash for good.
    ///
    /// # Errors
    ///
    /// The I/O or platform error.
    fn empty(&self) -> Result<(), Error>;
}

/// What kind of volume a mount is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    /// An internal disk or partition that is not the system disk.
    Fixed,
    /// Removable media: a USB stick, a card, an external drive.
    Removable,
    /// An optical disc.
    Optical,
    /// A network file system the OS mounted (NFS, SMB, SSHFS, 9p, …).
    Network,
}

/// A mounted volume: a drive of the machine or a network mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// The label, or the mount point's last component when it has none;
    /// `System` for the disk the operating system runs from.
    pub name: String,
    /// Where the volume is mounted: a mount point, or a drive root such as
    /// `C:\` on Windows.
    pub mount_point: PathBuf,
    /// Removable, network, optical or an internal disk.
    pub kind: VolumeKind,
    /// The file system, as the OS names it (`ext4`, `apfs`, `NTFS`, `cifs`).
    pub fs_type: String,
    /// The block device behind the mount, where the OS has one and the
    /// eject needs it (`/dev/sdb1` on Linux); `None` elsewhere.
    pub device: Option<String>,
    /// Capacity in bytes, when the OS reports it.
    pub total: Option<u64>,
    /// Free bytes available to the user, when the OS reports it.
    pub free: Option<u64>,
    /// Whether the operating system mounted the volume read-only: an
    /// optical disc, a live USB, a mounted ISO (SPEC.md *This Machine*).
    pub read_only: bool,
    /// Whether this is a system volume, which the side panel never lists
    /// and the This Machine overview only while hidden files are shown
    /// (SPEC.md *System volumes*): a further mount of a file system that
    /// is already listed, one of the system's own mount points, a virtual
    /// file system, the mount of an `AppImage`.
    pub system: bool,
}

impl Volume {
    /// Whether this is the mount of a running `AppImage`: a FUSE mount in
    /// a folder named `.mount_*`, which is where an `AppImage`'s runtime
    /// mounts its image, usually under `/tmp`. The mount is there only
    /// while the application runs, and nothing is started from inside it
    /// (SPEC.md *Executables and scripts*).
    #[must_use]
    pub fn is_app_image(&self) -> bool {
        is_app_image_mount(&self.fs_type, &self.mount_point)
    }

    /// Bytes in use, when both the capacity and the free space are known.
    #[must_use]
    pub fn used(&self) -> Option<u64> {
        Some(self.total?.saturating_sub(self.free?))
    }

    /// The share of the capacity in use, 0 to 1, when known.
    #[must_use]
    pub fn utilisation(&self) -> Option<f32> {
        let total = self.total?;
        if total == 0 {
            return None;
        }
        // A share for a bar: the precision loss and the narrowing are fine.
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        Some((self.used()? as f64 / total as f64) as f32)
    }

    /// Whether this is a network share the user can disconnect here
    /// ([`Volumes::disconnect_share`]): on Linux one the desktop connected
    /// to, which `GVfs` keeps in its `gvfs` folder, and not a mount of the
    /// administrator's; on macOS and Windows any.
    #[must_use]
    pub fn can_disconnect(&self) -> bool {
        self.kind == VolumeKind::Network
            && !self.system
            && (!cfg!(target_os = "linux") || self.mount_point.parent().is_some_and(is_gvfs_folder))
    }

    /// Whether the volume is media the user can take out.
    #[must_use]
    pub fn is_removable(&self) -> bool {
        matches!(self.kind, VolumeKind::Removable | VolumeKind::Optical)
    }

    /// The names `volumes` are shown under where they are listed together,
    /// in their order (SPEC.md *System volumes*): each its own name, and
    /// where two or more share a name, each of those with its mount point
    /// after it, `boot (/boot)` and `boot (/var/lib/omarchy/boot)`, so
    /// that no two rows of one list read alike.
    #[must_use]
    pub fn names_among(volumes: &[Self]) -> Vec<String> {
        volumes
            .iter()
            .map(|volume| {
                let shared = volumes.iter().filter(|v| v.name == volume.name).count() > 1;
                if shared {
                    format!("{} ({})", volume.name, volume.mount_point.display())
                } else {
                    volume.name.clone()
                }
            })
            .collect()
    }
}

/// A drive that is plugged in and holds a file system nothing has mounted
/// yet: what the side panel offers to mount
/// ([`Volumes::unmounted_volumes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmountedVolume {
    /// The file system's label, or the drive's model where it has none.
    pub name: String,
    /// The device the system names it by, `/dev/sdb1`, by which it is
    /// mounted.
    pub device: String,
    /// Removable or optical.
    pub kind: VolumeKind,
    /// The file system, as the OS names it (`vfat`, `exfat`, `ext4`).
    pub fs_type: String,
    /// The size of the partition or the medium in bytes, when known.
    pub size: Option<u64>,
}

/// Whether `folder` is the one `GVfs` shows its connections in:
/// `$XDG_RUNTIME_DIR/gvfs`, or `~/.gvfs` without one.
fn is_gvfs_folder(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name == "gvfs" || name == ".gvfs")
}

/// Whether a mount of the file system type `fs_type` at `mount_point` is
/// that of a running `AppImage` ([`Volume::is_app_image`]).
pub(crate) fn is_app_image_mount(fs_type: &str, mount_point: &Path) -> bool {
    (fs_type == "fuse" || fs_type.starts_with("fuse."))
        && mount_point
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".mount_"))
}

/// What [`Volumes::watch_mounts`] calls on each mount and unmount.
pub type MountsChanged = Box<dyn Fn() + Send + Sync>;

/// A running watch of the system's mount and unmount events
/// ([`Volumes::watch_mounts`]). Dropping it ends the watch.
pub struct MountWatch {
    /// What the platform holds its listener by.
    _keep: Box<dyn Send + Sync>,
}

impl MountWatch {
    /// A watch that runs for as long as `keep` lives: whatever the platform
    /// holds its listener by, which ends it when dropped.
    #[must_use]
    pub fn new(keep: impl Send + Sync + 'static) -> Self {
        Self {
            _keep: Box::new(keep),
        }
    }
}

impl std::fmt::Debug for MountWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MountWatch")
    }
}

/// The volumes the OS has mounted, for the side panel's This Machine and
/// Network sections; the plugged-in drives it has not, and mounting one;
/// ejecting removable media; and connecting to a network share through the
/// system.
pub trait Volumes: Send + Sync {
    /// Every mounted volume the user can browse: the system disk, other
    /// internal disks, removable media and network mounts, each with its
    /// name, mount point, file system and space. The system volumes are
    /// among them, flagged [`Volume::system`] and after the others: the
    /// side panel leaves them out, the This Machine overview lists them
    /// while hidden files are shown.
    ///
    /// # Errors
    ///
    /// The I/O or platform error from reading the mount table.
    fn volumes(&self) -> Result<Vec<Volume>, Error>;

    /// Unmounts a removable volume and powers it off or opens the tray where
    /// the OS can, so the medium can be taken out.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` for a volume that is not removable; otherwise
    /// the I/O or platform error, with what the OS said.
    fn eject(&self, volume: &Volume) -> Result<(), Error>;

    /// The file systems on plugged-in removable drives that nothing has
    /// mounted, for a desktop that does not mount them by itself. Only
    /// what the system says the user plugged in: never an internal
    /// partition, one the system hides or keeps for itself, swap, a member
    /// of an array or an encrypted container. Empty where the system
    /// mounts what is plugged in, which macOS and Windows do.
    ///
    /// # Errors
    ///
    /// The I/O or platform error from asking the system.
    fn unmounted_volumes(&self) -> Result<Vec<UnmountedVolume>, Error> {
        Ok(Vec::new())
    }

    /// Mounts the file system on `device`, one of
    /// [`unmounted_volumes`](Self::unmounted_volumes), and returns where.
    /// Blocks until it is mounted, `cancel` is cancelled, or the system
    /// has not answered in good time; the system may ask the user for
    /// permission.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when the device is not offered any more,
    /// `Error::Cancelled`, or the platform error with what the OS said.
    fn mount_volume(&self, device: &str, cancel: &CancelToken) -> Result<PathBuf, Error> {
        let _ = (device, cancel);
        Err(Error::Unsupported("this system mounts drives by itself"))
    }

    /// Hands the address of a network share to the system, which connects
    /// to it, and returns the folder it is at: the one the address names,
    /// below the share's own. Blocks until then; `cancel` ends it, and so
    /// does a system that has nothing to say for too long. A password is
    /// asked for by the system's own dialogue where it has one, and by
    /// `ask` otherwise; it reaches the system through neither a command
    /// line nor the environment, and Rick keeps none.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` where the system lacks what it takes, saying
    /// what; `Error::Cancelled` when `cancel` or the user ended it;
    /// otherwise the platform error with what the OS said.
    fn connect_share(
        &self,
        address: &ShareAddress,
        ask: &AskShare<'_>,
        cancel: &CancelToken,
    ) -> Result<PathBuf, Error> {
        let _ = (address, ask, cancel);
        Err(Error::Unsupported(
            "this system does not connect to network shares",
        ))
    }

    /// Disconnects a network share, one of those
    /// [`Volume::can_disconnect`] says so of.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` for any other volume; otherwise the platform
    /// error with what the OS said, such as files still in use.
    fn disconnect_share(&self, volume: &Volume) -> Result<(), Error> {
        let _ = volume;
        Err(Error::Unsupported("this share cannot be disconnected here"))
    }

    /// Whether the system has a tool of its own for formatting a drive,
    /// which [`open_format_tool`](Self::open_format_tool) opens: GNOME
    /// Disks or the desktop's equivalent on Linux, Disk Utility on macOS,
    /// the format dialogue on Windows. Without one *Format…* is disabled
    /// (SPEC.md *This Machine*).
    fn has_format_tool(&self) -> bool {
        false
    }

    /// Opens the system's own tool for formatting `volume` and returns at
    /// once. Rick formats nothing itself.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` where no such tool is installed; otherwise the
    /// I/O error from starting it.
    fn open_format_tool(&self, volume: &Volume) -> Result<(), Error> {
        let _ = volume;
        Err(Error::Unsupported("no disk utility is installed"))
    }

    /// Listens for the system's mount and unmount events and calls
    /// `changed` on each, until the returned watch is dropped, so that the
    /// caller reads [`volumes`](Self::volumes) again at once: a partition
    /// that mounts a moment after its stick was plugged in is then seen
    /// like the first (SPEC.md *This Machine*). `None` where the platform
    /// has no such listener; the caller is then left with reading the list
    /// at intervals.
    fn watch_mounts(&self, changed: MountsChanged) -> Option<MountWatch> {
        let _ = changed;
        None
    }
}

/// A disk-image format, by the file's extension: what the *Mount* action
/// asks [`Mount::mountable`] about and what the archive provider browses
/// (SPEC.md "Disk images").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// An ISO 9660 or UDF disc image, `.iso`.
    Iso,
    /// A raw image of a disk or a partition, `.img`, `.ima`, `.raw`.
    Img,
    /// An Apple disk image, `.dmg`.
    Dmg,
    /// A Virtual PC or `Hyper-V` disk, `.vhd`.
    Vhd,
    /// A `Hyper-V` disk, `.vhdx`.
    Vhdx,
    /// A `VMware` disk, `.vmdk`.
    Vmdk,
    /// A `VirtualBox` disk, `.vdi`.
    Vdi,
    /// A QEMU copy-on-write disk, `.qcow2` or `.qcow`.
    Qcow2,
}

impl ImageFormat {
    /// Every format, in the order of the spec's Disk images table.
    pub const ALL: [Self; 8] = [
        Self::Iso,
        Self::Img,
        Self::Dmg,
        Self::Vhd,
        Self::Vhdx,
        Self::Vmdk,
        Self::Vdi,
        Self::Qcow2,
    ];

    /// The format a file name's extension names, if any; case does not
    /// matter.
    #[must_use]
    pub fn for_name(name: &str) -> Option<Self> {
        let (stem, ext) = name.rsplit_once('.')?;
        if stem.is_empty() {
            return None;
        }
        Some(match ext.to_ascii_lowercase().as_str() {
            "iso" => Self::Iso,
            "img" | "ima" | "raw" => Self::Img,
            "dmg" => Self::Dmg,
            "vhd" => Self::Vhd,
            "vhdx" => Self::Vhdx,
            "vmdk" => Self::Vmdk,
            "vdi" => Self::Vdi,
            "qcow2" | "qcow" => Self::Qcow2,
            _ => return None,
        })
    }

    /// The format's name for messages: `ISO`, `raw image`, `DMG`, …
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Iso => "ISO",
            Self::Img => "raw image",
            Self::Dmg => "DMG",
            Self::Vhd => "VHD",
            Self::Vhdx => "VHDX",
            Self::Vmdk => "VMDK",
            Self::Vdi => "VDI",
            Self::Qcow2 => "QCOW2",
        }
    }
}

/// Mounting a disk image through the operating system's own mechanism and
/// nothing else: `Mount-DiskImage` on Windows (ISO, VHD, VHDX), `hdiutil
/// attach` on macOS (DMG, ISO, raw images), `udisksctl loop-setup` on
/// Linux (ISO and raw images). No qemu-nbd, no FUSE. The mounted image
/// shows up in [`Volumes::volumes`] as a removable volume, and that
/// volume's [`Volumes::eject`] unmounts it; there is no separate unmount.
pub trait Mount: Send + Sync {
    /// The formats this operating system mounts natively; the *Mount*
    /// action hides itself on any other file.
    fn mountable(&self) -> &'static [ImageFormat];

    /// Mounts the image file at `path` through the OS and returns the
    /// volume it became, as [`Volumes::volumes`] lists it.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` for a format this OS does not mount, or when
    /// the mechanism is missing (udisks not installed on Linux); otherwise
    /// the platform error with what the OS said (a refused or damaged
    /// image).
    fn mount_image(&self, path: &Path) -> Result<Volume, Error>;
}

/// A folder the operating system sets aside for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StandardFolder {
    /// The home directory.
    Home,
    /// Documents.
    Documents,
    /// Pictures.
    Pictures,
    /// Music.
    Music,
    /// Video (`Videos` on Linux, `Movies` on macOS).
    Video,
    /// Downloads.
    Downloads,
    /// The desktop.
    Desktop,
}

impl StandardFolder {
    /// Every folder, in the order the side panel's defaults list them.
    pub const ALL: [Self; 7] = [
        Self::Home,
        Self::Documents,
        Self::Pictures,
        Self::Music,
        Self::Video,
        Self::Downloads,
        Self::Desktop,
    ];

    /// The title the side panel gives the folder.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Documents => "Documents",
            Self::Pictures => "Pictures",
            Self::Music => "Music",
            Self::Video => "Video",
            Self::Downloads => "Downloads",
            Self::Desktop => "Desktop",
        }
    }
}

/// The user's standard folders, from the platform's conventions: XDG
/// user-dirs on Linux, the known folders on Windows, the fixed directories
/// under the home on macOS.
pub trait StandardFolders: Send + Sync {
    /// Where the folder is, when the platform names it and it exists.
    fn standard_folder(&self, folder: StandardFolder) -> Option<PathBuf>;
}

/// One entry of the system's recently-used list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentItem {
    /// The file or folder.
    pub path: PathBuf,
    /// When the user last used it.
    pub used_at: SystemTime,
}

/// The system's recently-used list: the XDG `recently-used.xbel` on Linux,
/// Spotlight's last-used dates on macOS, the Recent folder's shortcuts on
/// Windows. Rick keeps no list of its own.
pub trait RecentlyUsed: Send + Sync {
    /// The items the system remembers, newest first, those that still exist.
    ///
    /// # Errors
    ///
    /// The I/O or platform error from reading the list; `Error::Unsupported`
    /// where the platform keeps none.
    fn recently_used(&self) -> Result<Vec<RecentItem>, Error>;
}

/// An application the platform knows for a file type, or one the user
/// named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    /// What the user sees: `Text Editor`, `Preview`, `Notepad`.
    pub name: String,
    /// What launches it: a desktop file's path on Linux, an application
    /// bundle's path on macOS, an executable's path on Windows; or any
    /// executable the user typed, on every platform.
    pub id: String,
}

impl Application {
    /// An application from an executable the user typed, named after it.
    #[must_use]
    pub fn executable(command: &str) -> Self {
        let name = command
            .split_whitespace()
            .next()
            .and_then(|program| Path::new(program).file_name())
            .map_or_else(|| command.to_owned(), |n| n.to_string_lossy().into_owned());
        Self {
            name,
            id: command.to_owned(),
        }
    }
}

/// Handing entries to other applications.
pub trait OpenWith: Send + Sync {
    /// Opens the entry with the system default application.
    ///
    /// # Errors
    ///
    /// Fails when the platform refuses or has no handler for the entry.
    fn open(&self, path: &Path) -> Result<(), Error>;

    /// Shows the entry, selected, in the system file manager.
    ///
    /// # Errors
    ///
    /// Fails when the platform refuses or has no file manager.
    fn reveal(&self, path: &Path) -> Result<(), Error>;

    /// The applications the platform offers for the entry's type, the
    /// default first: the desktop files registered for its MIME type on
    /// Linux, Launch Services' list on macOS, the shell's handlers for its
    /// extension on Windows. Empty when the platform knows none.
    ///
    /// # Errors
    ///
    /// The platform error from reading the registrations.
    fn applications(&self, path: &Path) -> Result<Vec<Application>, Error>;

    /// Opens the entry with one application: one of
    /// [`applications`](Self::applications), or any executable the user
    /// named ([`Application::executable`]), which is run with the entry's
    /// path as its argument.
    ///
    /// # Errors
    ///
    /// Fails when the application cannot be started.
    fn open_with(&self, path: &Path, app: &Application) -> Result<(), Error>;

    /// Whether a file's execute bit says it is a program here, so that
    /// opening it runs it (SPEC.md *Executables and scripts*). Windows has
    /// no such bit: there every file is handed to the system, which runs a
    /// program and decides about a script by its association.
    fn has_execute_bit(&self) -> bool {
        false
    }

    /// Starts `program` with `args`, detached from Rick and with `dir` as
    /// its working directory, and returns at once: a binary the user
    /// opened, or the editor they named.
    ///
    /// # Errors
    ///
    /// The I/O error from starting it.
    fn run_detached(&self, program: &Path, args: &[OsString], dir: &Path) -> Result<(), Error> {
        let mut child = std::process::Command::new(program)
            .args(args)
            .current_dir(dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(Error::from_io)?;
        // Nobody waits for it but this thread, so that it leaves no
        // zombie behind when it ends before Rick does.
        std::thread::Builder::new()
            .name("rick-child".to_owned())
            .spawn(move || {
                let _ = child.wait();
            })
            .map(drop)
            .map_err(Error::from_io)
    }

    /// Opens `paths` for editing where the user named no editor (SPEC.md
    /// *Open in editor*), by the system's own rule. Linux: each file with
    /// the default application for its own MIME type, then for its parent
    /// types, and with the application registered for plain text only
    /// where there is none, so files of different types may open in
    /// different applications. macOS: all of them in the default text
    /// editor (`open -t`). Windows: each in Notepad. On those two the
    /// default application of a script's type would run it.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` where the system names no application for a
    /// file; otherwise the error from starting it.
    fn open_in_text_editor(&self, paths: &[PathBuf]) -> Result<(), Error> {
        let _ = paths;
        Err(Error::Unsupported("no text editor is registered"))
    }
}

/// The user's terminal emulator.
pub trait Terminal: Send + Sync {
    /// Opens a terminal window in `dir`, running `command` in it when one
    /// is given and the user's shell otherwise: `$TERMINAL` or a known
    /// emulator on Linux, Terminal.app on macOS, Windows Terminal or
    /// `cmd` on Windows.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no terminal emulator is found; otherwise
    /// the error from starting it.
    fn open_terminal(&self, dir: &Path, command: Option<&[String]>) -> Result<(), Error>;
}

/// What a command run elevated produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElevatedOutput {
    /// The exit code, when the process ended by itself.
    pub code: Option<i32>,
    /// What it wrote to standard output.
    pub stdout: Vec<u8>,
    /// What it wrote to standard error.
    pub stderr: Vec<u8>,
}

impl ElevatedOutput {
    /// Whether the command ended with exit code 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Running one command as the administrator through the platform's own
/// prompt, for the few steps that need it (the privileged helper of a
/// system-wide install): `pkexec` and its polkit prompt on Linux. Rick
/// itself never runs elevated; the program does, and it is a helper that
/// validates its input.
pub trait Elevate: Send + Sync {
    /// Runs `program` with `args` elevated and waits for it to end: through
    /// `pkexec` and its polkit prompt on Linux, Authorization Services on
    /// macOS, User Account Control on Windows. An elevated process on
    /// Windows shares no pipes with this one, so there the arguments get
    /// `--output <file>` appended and the file's contents come back as the
    /// standard output: a program run this way must honour that flag, as
    /// `rick-perms` does.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` where the platform offers no prompt (no
    /// `pkexec` on Linux); `Error::PermissionDenied` when the user dismissed
    /// the prompt or is not allowed; otherwise the error from starting the
    /// program.
    fn run_elevated(&self, program: &Path, args: &[OsString]) -> Result<ElevatedOutput, Error>;
}

/// What showing properties did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertiesOutcome {
    /// The platform opened its own dialogue (Windows Properties, macOS Get
    /// Info).
    Native,
    /// The platform has no dialogue; Rick shows these label and value rows.
    Rows(Vec<(String, String)>),
}

/// The system properties of an entry.
pub trait Properties: Send + Sync {
    /// Shows the platform's properties dialogue, or returns the rows for
    /// Rick's own.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when there is no such entry; otherwise the I/O or
    /// platform error.
    fn show(&self, path: &Path) -> Result<PropertiesOutcome, Error>;
}

/// Where Rick keeps its configuration.
pub trait ConfigDir: Send + Sync {
    /// The directory of `rick.toml` and the extension TOML files:
    /// `$XDG_CONFIG_HOME/rick` on Linux, `~/Library/Application Support/Rick`
    /// on macOS, `%APPDATA%\Rick` on Windows. Not created.
    fn config_dir(&self) -> PathBuf;

    /// The user's home directory: `$HOME` on Linux and macOS, the profile
    /// directory (`%USERPROFILE%`) on Windows; the current directory when
    /// neither is set.
    fn home_dir(&self) -> PathBuf;
}

/// A file-type filter for a file dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogFilter {
    /// What the user sees, e.g. `"Images"`.
    pub name: &'static str,
    /// Extensions without the dot, e.g. `&["png", "jpg"]`.
    pub extensions: &'static [&'static str],
}

/// The platform's own file dialogues. Async because the UI thread never
/// blocks: the dialogue runs while the window keeps painting.
#[async_trait]
pub trait NativeDialogs: Send + Sync {
    /// Asks for a directory; `None` when dismissed.
    async fn pick_folder(&self, title: &str) -> Option<PathBuf>;

    /// Asks for a directory with the dialogue starting in `start`: the
    /// Downloads folder for *Download…*. The default starts wherever the
    /// platform's dialogue does.
    async fn pick_folder_in(&self, title: &str, start: &Path) -> Option<PathBuf> {
        let _ = start;
        self.pick_folder(title).await
    }

    /// Asks for one or more files; empty when dismissed.
    async fn pick_files(&self, title: &str, filters: &[DialogFilter]) -> Vec<PathBuf>;

    /// Asks where to save a file; `None` when dismissed.
    async fn save_file(&self, title: &str, suggested: &str) -> Option<PathBuf>;
}

/// One item of [`ClipboardFiles`]: the provider's id and the path, or the
/// key, within it. The id is a name another program may have written, so
/// it is text until somebody finds the provider it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardEntry {
    /// The provider's id, `local` for the files of this machine.
    pub provider: String,
    /// The path inside the provider's tree.
    pub path: VPath,
}

/// Files on the clipboard (specs/system-integration.md §5).
///
/// Written, it is everything at once: `entries` go out as Rick's own type,
/// `paths` as the platform's native file list and `text` as plain text.
/// Read, it is one of the two: `entries` when Rick's type is there, `paths`
/// when only a native list is; `text` stays empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardFiles {
    /// The files are to be moved: they were cut, not copied.
    pub cut: bool,
    /// The items with their providers.
    pub entries: Vec<ClipboardEntry>,
    /// The items that have a path on this machine, for other programs.
    pub paths: Vec<PathBuf>,
    /// The path or URL of every item, one per line.
    pub text: String,
}

/// The system clipboard, as far as Rick needs it: text and files.
pub trait Clipboard: Send + Sync {
    /// Replaces the clipboard's contents with `text`.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no clipboard is reachable (no display
    /// server); otherwise the platform error.
    fn set_text(&self, text: &str) -> Result<(), Error>;

    /// The clipboard's text, `None` when it holds none.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no clipboard is reachable; otherwise the
    /// platform error.
    fn text(&self) -> Result<Option<String>, Error>;

    /// Replaces the clipboard's contents with `files`, every format of the
    /// platform in one transaction: `text/uri-list`,
    /// `x-special/gnome-copied-files` and `application/x-kde-cutselection`
    /// on Linux, `CF_HDROP` with `Preferred DropEffect` on Windows, file
    /// URLs on macOS, and Rick's own `application/x-rick-entries`
    /// everywhere. Items without a path on this machine are in Rick's type
    /// only; the text is written on Linux always, and on Windows and macOS
    /// when there is such an item.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no clipboard is reachable; otherwise the
    /// platform error.
    fn set_files(&self, files: &ClipboardFiles) -> Result<(), Error>;

    /// The files on the clipboard: Rick's own type when it is there, the
    /// native file list otherwise, `None` when it holds neither. Waits for
    /// the program that owns the clipboard, up to some seconds: never
    /// called on the UI's thread.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no clipboard is reachable, when the list
    /// names a file of another machine and when it is too large;
    /// `Error::Io` when the owner does not answer.
    fn files(&self) -> Result<Option<ClipboardFiles>, Error>;

    /// Whether there may be files to paste: `false` only when the clipboard
    /// is known to hold none. For a menu that is being drawn: it looks at
    /// the formats, never at the contents, and does not wait for a program
    /// that is slow to answer.
    fn holds_files(&self) -> bool;

    /// Empties the clipboard if it still holds what [`set_files`] of this
    /// process put there, and leaves it alone otherwise.
    ///
    /// [`set_files`]: Clipboard::set_files
    ///
    /// # Errors
    ///
    /// The platform error.
    fn clear_files(&self) -> Result<(), Error>;
}

/// Which side of the title row the window controls sit on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlsSide {
    /// Minimise, maximise and close on the left, as on macOS.
    Left,
    /// On the right, as on Windows and most Linux desktops.
    Right,
}

/// How the window's chrome is drawn when Rick draws its own title row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowChrome {
    /// Where the window controls are.
    pub controls: ControlsSide,
    /// The system keeps drawing its own controls (the macOS traffic lights)
    /// and Rick leaves room for them; otherwise Rick draws minimise,
    /// maximise and close itself.
    pub native_controls: bool,
    /// Width in logical points to leave free for the native controls.
    pub native_controls_width: f32,
}

/// A monitor as the system has it: which one it is, where it is on the
/// desktop and what of it is free for windows (SPEC.md *Window geometry*).
/// The rectangles are `[x, y, width, height]` in the logical pixels a
/// window is placed in.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// What tells the monitor from the others across restarts: the name of
    /// its output (`DP-1`), its device (`\\.\DISPLAY1`) or the name the
    /// system shows for it.
    pub id: String,
    /// Whether the system calls it the primary one.
    pub primary: bool,
    /// The whole monitor.
    pub bounds: [f32; 4],
    /// The working area: the monitor less the system's panels, dock and
    /// task bar.
    pub work: [f32; 4],
}

/// Window chrome placement, per platform.
pub trait Chrome: Send + Sync {
    /// How this platform's windows are decorated when the title bar is
    /// Rick's own.
    fn window_chrome(&self) -> WindowChrome;

    /// Whether the windows are X11 windows, as against Wayland ones on
    /// Linux; `false` on every other platform. It matters for the frame
    /// Rick draws around a window: on X11 a transparent window is blended
    /// with the desktop only while a compositing manager runs, and its
    /// surface offers an alpha mode whether one runs or not, so what the
    /// surface says about transparency cannot be relied on there. Asked
    /// before the first window exists.
    fn on_x11(&self) -> bool {
        false
    }

    /// The monitors that are connected, for placing a window: in the
    /// logical pixels of a window whose scale is `pixels_per_point`. Empty
    /// where the platform tells an application no position and lets it set
    /// none — a Wayland session — and there the placing is the system's.
    /// Called on the thread that runs the windows.
    fn monitors(&self, pixels_per_point: f32) -> Vec<Monitor> {
        let _ = pixels_per_point;
        Vec::new()
    }
}

/// The window a drag starts from or a drop lands in, as the windowing
/// backend describes it: `winit`'s raw window and display handles, and the
/// window's scale. Only the thread that runs the window's event loop may
/// use it, which is the thread every [`DragSource`] and [`DropTarget`]
/// method is called on.
#[derive(Debug, Clone, Copy)]
pub struct WindowRef {
    /// The window: an `NSView` on macOS, an `HWND` on Windows, a
    /// `wl_surface` or an X11 window id on Linux.
    pub window: RawWindowHandle,
    /// The display the window is on: the `wl_display`, the X11 display.
    pub display: RawDisplayHandle,
    /// Physical pixels per logical point of the window, for the backends
    /// that report positions in pixels (X11).
    pub scale: f32,
}

/// A position inside a window, in logical points from its top-left corner,
/// the coordinates egui works in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// From the left edge.
    pub x: f32,
    /// From the top edge.
    pub y: f32,
}

/// Starting a drag the rest of the desktop can receive: the half of
/// drag-and-drop the windowing backend does not do for Rick. An
/// `NSDraggingSession` on macOS, OLE's `DoDragDrop` with a `CF_HDROP` on
/// Windows, a `wl_data_source` on Wayland and an XDND source on X11, each
/// from the window `winit` hands out through its raw window handle.
///
/// The drag carries the items' `file://` URIs and the receiver decides what
/// to do with them. The windowing backend never sees the button come up
/// after a drag it did not run, so the UI polls
/// [`DragSource::drag_in_progress`] and puts its pointer state right when
/// the drag ends. Every method is called on the thread that runs the
/// window's event loop.
pub trait DragSource: Send + Sync {
    /// Tells the platform the window drags may start from, once the window
    /// exists. Where starting a drag needs something only seen before the
    /// drag (on Wayland, the serial of the button press that started it),
    /// this is where the platform starts listening for it. `wake` asks the
    /// UI for a frame; the platform calls it, from any thread, when a drag
    /// it watches has news the UI would otherwise not hear of (a drag from
    /// outside entering a Wayland window while the pointer is quiet).
    fn attach(&self, window: &WindowRef, wake: Arc<dyn Fn() + Send + Sync>);

    /// Starts a platform drag of `paths` from `window`, as `file://` URIs,
    /// so another application or another Rick process can take them when
    /// the cursor leaves the window. Returns once the drag is the
    /// platform's: on Windows, where `DoDragDrop` runs its own loop, that is
    /// when the drag has ended; elsewhere the drag goes on in the event
    /// loop and [`drag_in_progress`](Self::drag_in_progress) says when it
    /// has ended.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported`, with the reason, when the platform gives Rick no
    /// way to start one from this window (no display connection, no button
    /// press seen, a window handle of another backend); the UI then keeps
    /// the drag inside the window.
    fn start_drag(&self, window: &WindowRef, paths: &[PathBuf]) -> Result<(), Error>;

    /// Whether a drag started through [`start_drag`](Self::start_drag) is
    /// still running. Polled every frame while one is, so the platform can
    /// do what the drag needs in between (answer the receiver's request for
    /// the data, move the XDND source along).
    fn drag_in_progress(&self) -> bool;
}

/// Files another application drags over or drops on a window, as far as the
/// platform receives them itself. Empty where the windowing backend does
/// that and hands them to egui as hovered and dropped files (macOS, Windows,
/// X11); on Wayland, where `winit` 0.30 has no drop target, the platform's
/// own data device fills these.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncomingFiles {
    /// A drag from outside is over one of the windows, its files perhaps
    /// not read yet; the UI keeps asking while this holds.
    pub hovering: bool,
    /// The files of the drag over the window right now, once read.
    pub hovered: Vec<PathBuf>,
    /// The files dropped on the window since the last call.
    pub dropped: Vec<PathBuf>,
}

/// The receiving half of a drag from outside the process: where the cursor
/// is, which the windowing backend reports with no position, and the files
/// themselves where the backend reports nothing at all. Every method is
/// called on the thread that runs the window's event loop.
pub trait DropTarget: Send + Sync {
    /// The files a drag from outside hovers over or dropped on Rick's
    /// windows, where the platform tracks them itself (see
    /// [`IncomingFiles`]). Cheap; polled every frame.
    fn incoming_files(&self) -> IncomingFiles;

    /// Where the cursor of a drag from outside is over `window` right now,
    /// for the files the backend or [`incoming_files`](Self::incoming_files)
    /// reports as hovered or dropped. `None` where the platform cannot tell:
    /// the UI then lets the drop land in the focused pane's folder, as the
    /// spec's Drag and drop table says.
    fn drop_position(&self, window: &WindowRef) -> Option<Point>;
}

/// The platform keychain: secrets by a stable key, never in a TOML file.
/// Secret Service on Linux, Keychain on macOS, Credential Manager on
/// Windows; the fake keeps them in memory. The key is the caller's: the
/// connection plugins use `<provider>/<connection>/<field>`.
pub trait Secrets: Send + Sync {
    /// Stores `secret` under `key`, replacing what was there.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable (no Secret Service
    /// on the bus); otherwise the platform error.
    fn store_secret(&self, key: &str, secret: &str) -> Result<(), Error>;

    /// The secret stored under `key`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable; otherwise the
    /// platform error.
    fn get_secret(&self, key: &str) -> Result<Option<String>, Error>;

    /// Forgets the secret under `key`; a key without a secret is fine.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable; otherwise the
    /// platform error.
    fn remove_secret(&self, key: &str) -> Result<(), Error>;
}

/// A font file the system names: its bytes, the face index inside a
/// collection (`.ttc`), and the family the desktop shows it as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFile {
    /// The family name, `Inter`, `Segoe UI`, `Menlo`.
    pub family: String,
    /// The file's bytes, unparsed.
    pub bytes: Vec<u8>,
    /// The face in a collection; 0 for a single-face file.
    pub index: u32,
}

/// The fonts the desktop sets its own windows in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fonts {
    /// The UI font, for everything that is not code.
    pub ui: Option<FontFile>,
    /// The monospace font, for hashes, paths and code.
    pub mono: Option<FontFile>,
}

/// A font file the system has, by its place on the disk: what
/// [`SystemFonts::fallback_fonts`] answers with, so that a file of tens of
/// megabytes is read only when it is its turn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontSource {
    /// The family name, `Noto Sans CJK JP`, `Microsoft YaHei`.
    pub family: String,
    /// The file.
    pub path: PathBuf,
    /// The face in a collection; 0 for a single-face file.
    pub index: u32,
}

/// The system's fonts (SPEC.md *Look and feel*, Typography).
pub trait SystemFonts: Send + Sync {
    /// The system's UI font and its monospace font, each when the platform
    /// can name one; the caller keeps its bundled fonts for the rest and
    /// validates the bytes before it uses them.
    fn system_fonts(&self) -> Fonts;

    /// The fonts to try for the characters of `missing`, which the fonts in
    /// use have no glyph for, the best one first; none when the system has
    /// no font to offer. `language` is the user's, `ja-JP`: it decides
    /// between the Chinese, Japanese and Korean forms of a character they
    /// share, where the platform does not know it by itself.
    ///
    /// A font that is offered need not have every character, or any: the
    /// caller reads it ([`FontSource::read`](crate::FontSource::read)),
    /// looks, and asks again with what is still missing. It may start a
    /// program and read directories, so it is not for the UI thread.
    fn fallback_fonts(&self, missing: &str, language: &str) -> Vec<FontSource>;
}

/// The system's reduce-motion setting.
pub trait Motion: Send + Sync {
    /// Whether the user asked the system for less motion: Rick's loading
    /// animations then stand still (SPEC.md *Loading animations*).
    fn reduce_motion(&self) -> bool;
}

/// Light or dark: the desktop's preference for its apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    /// Dark text on light backgrounds.
    Light,
    /// Light text on dark backgrounds.
    Dark,
}

/// Called with each answer of the desktop: `None` where it gives none.
pub type SchemeChanged = std::sync::Arc<dyn Fn(Option<ColorScheme>) + Send + Sync>;

/// Called with each accent colour of the desktop, red, green and blue:
/// `None` where it reports none.
pub type AccentChanged = std::sync::Arc<dyn Fn(Option<[u8; 3]>) + Send + Sync>;

/// The colours of the desktop's theme, where the desktop has one Rick
/// reads: Omarchy's `colors.toml` (issue 362). Each colour is red, green
/// and blue, and `None` where the theme does not name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ThemeColours {
    /// Whether the theme is a light one: its `mode` (or `theme_type`),
    /// else a `light.mode` file beside it, else a light `background`.
    pub light: bool,
    /// `background`.
    pub background: Option<[u8; 3]>,
    /// `foreground`.
    pub foreground: Option<[u8; 3]>,
    /// `accent`.
    pub accent: Option<[u8; 3]>,
    /// `selection`, or `selection_background` in an older theme.
    pub selection: Option<[u8; 3]>,
    /// `selection_foreground`, which only an older theme has.
    pub selection_foreground: Option<[u8; 3]>,
    /// `red`, or `color1` in an older theme.
    pub red: Option<[u8; 3]>,
    /// `green`, or `color2` in an older theme.
    pub green: Option<[u8; 3]>,
    /// `yellow`, or `color3` in an older theme.
    pub yellow: Option<[u8; 3]>,
}

/// Called with the colours of the desktop's theme: `None` where it has
/// none that reads.
pub type ThemeChanged = std::sync::Arc<dyn Fn(Option<ThemeColours>) + Send + Sync>;

/// The desktop's light-or-dark answer, where the window system does not
/// carry it (specs/gui-look.md: the scheme follows the system). On Linux
/// winit asks the desktop nothing, on Wayland or X11, so the answer comes
/// from here; on macOS and Windows the window system already carries it
/// and this answers nothing.
pub trait Appearance: Send + Sync {
    /// Starts following the desktop's answer: `changed` is called off the
    /// calling thread with the answer as it is now, then with every later
    /// one for as long as Rick runs. Where the desktop gives no answer it
    /// is called with `None` or not at all; the default does nothing.
    fn watch_color_scheme(&self, changed: SchemeChanged) {
        let _ = changed;
    }

    /// Starts following the desktop's colours, as
    /// [`watch_color_scheme`](Self::watch_color_scheme) follows its light
    /// or dark: `accent` hears its accent colour (issue 339), `theme` the
    /// colours of its theme where it has one Rick reads (issue 362), each
    /// now and with every change. The default does nothing.
    fn watch_colours(&self, accent: AccentChanged, theme: ThemeChanged) {
        let _ = (accent, theme);
    }
}

/// The single-instance endpoint (specs/system-integration.md §3): where
/// the one Rick of this user and config directory listens for the command
/// line of a second launch.
pub trait SingleInstance: Send + Sync {
    /// The endpoint for `config_dir`: a Unix socket in `$XDG_RUNTIME_DIR`
    /// (Linux) or the user's temporary directory (macOS), a named pipe
    /// under `\\.\pipe\` (Windows), named after the user and the
    /// directory, so two installs with different config directories
    /// coexist. The fake answers one inside its own directory.
    fn instance_endpoint(&self, config_dir: &Path) -> Endpoint;
}

/// Raising a window the system did not focus itself
/// (specs/system-integration.md §3): what the running instance does when
/// a second launch hands it a path, so the tab it opened is seen.
pub trait Activation: Send + Sync {
    /// Raises and focuses `window`: `xdg_activation_v1` with the launcher's
    /// `token` on Wayland, `_NET_ACTIVE_WINDOW` on X11, `NSApp.activate`
    /// with the window made key on macOS, `SetForegroundWindow` on
    /// Windows.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the platform cannot raise the window
    /// (no token on Wayland, a handle of another windowing system), the
    /// I/O error of the display connection otherwise; the caller still
    /// asks its windowing backend to focus the window.
    fn activate_window(&self, window: &WindowRef, token: Option<&str>) -> Result<(), Error>;

    /// What a launch does before it hands its command line to the running
    /// instance, so the instance may take the foreground:
    /// `AllowSetForegroundWindow` on Windows, nothing elsewhere.
    fn allow_activation(&self);
}

/// The desktop's background picture (SPEC.md *Set as desktop background*).
pub trait DesktopBackground: Send + Sync {
    /// The image formats this desktop takes as its background, as the
    /// lower-case extensions of their files. Empty where Rick cannot set
    /// the background: on Linux, any desktop but GNOME and KDE Plasma.
    fn background_formats(&self) -> &'static [&'static str];

    /// Points the desktop of every screen at `image`, where it lies:
    /// nothing is copied. Called on the application's thread, which is
    /// the main thread and the one macOS wants the call on.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` where
    /// [`background_formats`](Self::background_formats) is empty;
    /// otherwise what the system's call or tool answered.
    fn set_desktop_background(&self, image: &Path) -> Result<(), Error>;
}

/// All platform services behind one object.
pub trait Platform:
    Trash
    + OpenWith
    + Terminal
    + Elevate
    + Properties
    + Permissions
    + ConfigDir
    + NativeDialogs
    + Clipboard
    + Chrome
    + DragSource
    + DropTarget
    + Volumes
    + Mount
    + StandardFolders
    + RecentlyUsed
    + Secrets
    + SystemFonts
    + Motion
    + Appearance
    + SingleInstance
    + Activation
    + Integration
    + DesktopBackground
{
}

impl<
    T: Trash
        + OpenWith
        + Terminal
        + Elevate
        + Properties
        + Permissions
        + ConfigDir
        + NativeDialogs
        + Clipboard
        + Chrome
        + DragSource
        + DropTarget
        + Volumes
        + Mount
        + StandardFolders
        + RecentlyUsed
        + Secrets
        + SystemFonts
        + Motion
        + Appearance
        + SingleInstance
        + Activation
        + Integration
        + DesktopBackground,
> Platform for T
{
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(name: &str, mount_point: &str) -> Volume {
        Volume {
            name: name.to_owned(),
            mount_point: PathBuf::from(mount_point),
            kind: VolumeKind::Fixed,
            fs_type: "btrfs".to_owned(),
            device: None,
            total: None,
            free: None,
            read_only: false,
            system: false,
        }
    }

    /// Issue 367: on the A16 the boot partition and the subvolume at
    /// `/var/lib/omarchy/boot` both read *boot*. Volumes that share a name
    /// show their mount point after it; the others keep theirs.
    #[test]
    fn volumes_of_one_name_are_told_apart_by_their_mount_point() {
        let volumes = [
            volume("System", "/"),
            volume("boot", "/boot"),
            volume("log", "/var/log"),
            volume("boot", "/var/lib/omarchy/boot"),
        ];
        assert_eq!(
            Volume::names_among(&volumes),
            [
                "System",
                "boot (/boot)",
                "log",
                "boot (/var/lib/omarchy/boot)"
            ]
        );
        // Alone in its list, a volume has its name and nothing else.
        assert_eq!(
            Volume::names_among(&volumes[..3]),
            ["System", "boot", "log"]
        );
        assert_eq!(Volume::names_among(&[]), [""; 0]);
    }
}
