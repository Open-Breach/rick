# ext-installer

`ext-installer` is the installer of tarballs and AppImages of
`specs/ext-installer.md`: the
action *Install as application…* on a tar (gz, xz, bz2, zst) or zip archive
returns at once and the job *Reading archive…*, with byte progress over
the file and a cancel, reads the archive's index and the first bytes of
its candidate files in one streaming pass to guess whether it is a
prebuilt GUI application or a command-line toolchain, its main executable
and icon (a binary or icon names the app when its stem is a word of the
app name or a suffix of the app id; every PNG and SVG stays a choice, the
best preselected only when detection trusts it), name and version; when
the job is done the install form opens with every guess editable, the
command defaults following the chosen kind, and a summary of what will be
written; the install
under the archive-safety rules (no path escapes, no outside-pointing links,
no special entries, set-uid stripped, nothing executed), verifies the main
executable's ELF machine type against the running machine, renames the
staging folder into `~/.local/opt/<app-id>/<version>/`, writes
`rick-install.toml` beside it, flips the `current` symlink atomically and
writes the desktop entry, the icon into the hicolor theme and the command
symlinks in `~/.local/bin` (or the PATH-mode file `~/.config/rick/path.sh`
for toolchains, in which the block the `rick` command of the integration
items keeps is carried over as it is), all pointing through `current`. An archive that matches an
installed app opens the same form in update mode; one previous version is
kept and *Revert* flips back to it; *Uninstall* removes exactly the files
the record lists and the app folder; *Repair* rewrites what a messy state
is missing. An unpacked folder is one more source beside tar and
zip (`Format::Folder`, walked as an archive whose entries are its files, so
the same index, safety rules, staging and `current` link apply): `rick
install-rick <folder> <version>` installs the Rick unpacked in a folder to
`~/.local/opt/rick/<version>` without a form and without a launcher entry
or command link, which are integration items of Rick's own; it is what the
integration dialog's *Install to the standard location* runs. The Installed Apps view, `rick://apps`, lists every record with
its version, kind, scope, state and commands, browsable into the install
folder, with the per-row actions; *Installed Apps…* opens it from the
command palette and the burger menu's *Installer* submenu. System-wide
installs are shown as unavailable until the privileged helper of the
spec's own milestone exists.
An AppImage, told by a name ending in `.AppImage` or by the magic in its
ELF header and never taken for an archive, has two actions. *Run* starts
it as it is: the file's machine type is compared with the running
machine, the execute bit is set for the owner when it is missing, and the
file is started detached in its folder through the host; Enter and a
double-click on an AppImage run the same action. *Install as application…*
installs it on the same model as an archive (`Format::AppImage`, an
archive whose only entry is the file): the job *Reading AppImage…* reads
the desktop entry, the icon (`.DirIcon`, or the one the entry names) and
the AppStream metainfo out of the SquashFS image that starts where the
file's ELF ends, with the `backhand` crate and with links followed only
inside the image, and nothing from the file is run; the version is
`X-AppImage-Version`, then the newest release of the metainfo, then the
file name, and is typed when none has one; an image that cannot be read
leaves the file name's name and version and no icon. The version folder
holds the AppImage itself as `<app-id>.AppImage`, so the path through
`current` and the desktop entry stay the same from one update to the next;
the AppImage's own desktop entry is reused without its `TryExec`, and the
downloaded file is only read. An AppImage on the older runtime needs
`libfuse.so.2`, which is read from its runtime as the name it opens the
library by: where the loader cache and the library folders lack it, *Run*
stops with the warning and its install lines, and an install works and
carries the warning in its summary.
The plugin loads on every platform, and its actions are hidden and its view
answers "unsupported on this platform" anywhere but Linux. It ships behind
the C interface (specs/plugin-boundary.md): `cargo xtask boundary` builds it
with the feature `boundary`. It may depend on `ext`, `types` and `sys`, and
with `boundary` on `plugin-sdk` (the tar and zip crates and the SquashFS
reader are its own); `rick` (behind `installer`) and `tests` link it, and the plugin
host loads it.
