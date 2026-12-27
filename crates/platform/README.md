# platform

`platform` holds every line of per-OS code in Rick behind one trait set
(`Permissions`: an entry's owner, group, mode bits and ACL — POSIX and
NFSv4 through extended attributes, macOS's own through `acl_to_text`,
NTFS through the security API — read and changed, with the users and
groups to choose from; `Elevate`: one command run as the administrator
through `pkexec`, Authorization Services or User Account Control, which
`perms::helper` uses for `rick-perms`, the helper that applies a permission
change the user may not make by themselves and reports what the entries
had):
`Trash` (trash, restore, list, remove, empty; on macOS `list` is Rick's own
record of what it trashed, `trash.toml` in the config directory, since the
system keeps the original paths to itself), `OpenWith`, `Properties`,
`ConfigDir`, `NativeDialogs`, `Clipboard` (text through `arboard`, and file
lists in one transaction as the platform's own list and Rick's own type
together: the Wayland data-control protocol or an X11 selection owner on
Linux, `CF_HDROP` and `Preferred DropEffect`, `NSPasteboard` file URLs; what
is read is bounded and checked), `Chrome`, `DragSource` (starting a
drag other applications receive, from the window `winit` describes through
its raw handles: an `NSDraggingSession`, OLE's `DoDragDrop` with a `CF_HDROP`,
a Wayland `wl_data_source`, an XDND source), `DropTarget` (where the cursor
of a drag from outside is, since the windowing backend reports its hovered
and dropped files without a position, and on Wayland, where `winit` 0.30
receives no drops at all, the files themselves through Rick's own
`wl_data_device`), `Volumes` (every mounted volume with its file system and space,
the system's own flagged as system volumes,
from `/proc/mounts` and sysfs, `NSFileManager.mountedVolumeURLs`, or
`GetLogicalDrives`, and ejecting removable media through `udisksctl`,
`diskutil` or `DeviceIoControl`; the plugged-in drives nothing has mounted
and mounting one, through udisks2, since macOS and Windows mount them by
themselves; and connecting to a network share by its checked
`ShareAddress`, which the system does: `gio mount` and the shares `GVfs`
shows on Linux, *mount volume* on macOS, `WNetAddConnection3W` on Windows,
with the system's own question for the password or the caller's), `Mount` (which disk-image formats this
OS mounts natively and mounting one through the OS and nothing else:
`udisksctl loop-setup` for ISO and raw images on Linux, `hdiutil attach`
for DMG, ISO and raw images on macOS, `Mount-DiskImage` for ISO, VHD and
VHDX on Windows; the mounted image is a removable volume whose Eject
unmounts it), `StandardFolders` (XDG user-dirs, the known
folders, the fixed directories under the macOS home), `RecentlyUsed` (the
XDG `recently-used.xbel`, Spotlight's last-used dates, the Recent folder's
shortcuts), `Secrets` (a secret by a stable key in the platform keychain
through the `keyring` crate: Secret Service, Keychain, Credential Manager;
the fake keeps them in memory) and `SystemFonts` (the files of the desktop's
UI and monospace fonts: fontconfig's `sans-serif` and `monospace` matches
through `fc-match`, the San Francisco files, Segoe UI and Consolas; the
fake answers like the machine it runs on; `fonts::medium` has the UI font's
medium weight where that is a file of its own), and `Motion` (the system's
reduce-motion setting, read once from the desktop, which stills Rick's
loading animations), `SingleInstance` (the endpoint of the one Rick per
user and config directory: a Unix socket in `$XDG_RUNTIME_DIR` or the
user's temporary directory, a named pipe on Windows; the `instance` module
frames the one message a second launch hands over it, *run command with
arguments*, as length-prefixed JSON with a protocol version, reclaims a
stale socket and gives an unresponsive instance up after a second),
`Activation` (raising the window a second launch's path opened in:
`xdg_activation_v1` with the launcher's token on Wayland,
`_NET_ACTIVE_WINDOW` on X11, the window made key and `NSApp.activate` on
macOS, `SetForegroundWindow` on Windows after the launch's
`AllowSetForegroundWindow`), `Integration` (the integration items of
specs/system-integration.md §6 and §7: list those of this platform and
desktop, check one without changing anything, perform one and answer a
receipt of what was written, undo one from its receipt; Linux has the six
of §7.1 — the install location, which the installer plugin performs and
the platform only checks, the launcher entry and icons, the default file
manager in `mimeapps.list`, the `org.freedesktop.FileManager1` activation
file, the `rick` link with the shell function of `path.sh`, and the dock
favourite of GNOME, KDE Plasma, COSMIC and Cinnamon with `gsettings`
behind a trait — on a `LinuxEnv` of the caller's choosing, so tests run on
a temporary home; Windows and macOS list none yet; `FakeIntegration` is
the scripted one; performing and undoing are there for the launcher entry
(the packaged desktop entry with `Exec` naming this Rick, the icons,
`update-desktop-database` and `gtk-update-icon-cache` when installed), the
default file manager (the two keys of `mimeapps.list`, what they named
before put back by the undo), the `rick` command (the link, and the
shell function as a marked block of `path.sh` and the fish drop-in, with
the profile line that sources it), *"Show in folder"* (the activation
file, which starts this Rick with `--dbus-service`, the session bus
asked to read its services again) and the dock favourite (Rick appended
to the desktop's list and taken out of it again by the undo, the rest of
the list left as it is; Plasma's shell asked to start over from its
configuration); a file of another origin in an item's
way is replaced only when the request says the user agreed),
`DesktopBackground` (the image formats the desktop takes as its
background, and pointing every screen at a file where it lies:
`gsettings` for the two picture keys of GNOME,
`plasma-apply-wallpaperimage` on KDE Plasma and nothing on any other
Linux desktop, which takes no format; `NSWorkspace` for each screen on
macOS; `SystemParametersInfoW` on Windows), the
`file_manager` module that serves `org.freedesktop.FileManager1` on the
session bus and hands each call (`ShowItems`, `ShowFolders`,
`ShowItemProperties`) to the caller's closure, waiting in the queue when
another file manager owns the name (Linux, through `zbus`; `Unsupported`
elsewhere), the `process` module that asks whether a console's shell has handed its
terminal to a job (`/proc/<pid>/stat`, `proc_pidinfo`; Windows cannot say),
the `loader` module that tells the system's loader where to look for the
libraries a library links, for the plugin host: on Windows the search of
the process is limited to the binary's folder, the folders named to it and
the system's (`SetDefaultDllDirectories`), and a plugin's folder is named
(`AddDllDirectory`), so that Rick's `PATH` stays as it was; Linux and
macOS, where a library says itself where its libraries are, need neither,
and the `agent` module that opens the SSH
agent's socket (`SSH_AUTH_SOCK`, or OpenSSH's named pipe on Windows),
implemented for Linux (XDG trash, `xdg-open`), macOS
(`NSFileManager`, `open`) and Windows (`IFileOperation`, `ShellExecute`), plus
a `Fake` for tests. It also owns the
filesystem fast paths other crates program against: the bulk directory reader
(`statx`, `getattrlistbulk`, `GetFileInformationByHandleEx`), the native copy
(`FICLONE`/`copy_file_range`, `clonefile`, `CopyFileExW`), which keeps the
file's metadata and replaces another file only once it is complete, allocated sizes and
extent sharing, where a path below a folder leads through the links on its
way, the names the file system of a folder refuses, the `VPath` ↔ `Path` conversion and `file://` URIs both
ways (`paths::from_uri` decodes a `file:///…` or `rick:///…` URI to a
path of this machine), and `cache_dir`, where Rick keeps what it fetched
and can fetch again (`$XDG_CACHE_HOME/rick`, `~/Library/Caches/Rick`,
`%LOCALAPPDATA%\Rick\Cache`). It is the only crate
allowed `unsafe` and `cfg(target_os)`. It depends on `types` and `runtime`;
`vfs`, `vfs-local` and the crates above them may depend on it. It also uses
`raw-window-handle`, `wayland-client` and `x11rb` on Linux, `objc2-app-kit`
on macOS and the `windows` crate on Windows for the drag and drop halves the
backend leaves to it, and `zbus` on Linux for the session bus.
