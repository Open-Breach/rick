# ext-installer — English, the fallback language.

installer-menu = Installer
installer-version = Version
installer-kind = Kind
installer-scope = Scope
installer-state = State
installer-commands = Commands
installer-installed-app = Installed app
installer-install-as-application = Install as application…
installer-run = Run
installer-fuse2-title = FUSE 2 is required to run this AppImage
installer-fuse2-text =
    This AppImage is built on the older AppImage runtime, which needs the library libfuse.so.2 to open its image. The library is not installed on this system, and Rick installs nothing for you.

    Install it with your distribution's package manager:

    Debian and Ubuntu:        sudo apt install libfuse2
    Ubuntu 24.04 and later:   sudo apt install libfuse2t64
    Fedora:                   sudo dnf install fuse-libs
    Arch:                     sudo pacman -S fuse2

    More in the AppImage documentation on FUSE:
    { $link }
installer-installed-apps = Installed Apps…
view-apps = Apps
installer-open-install-folder = Open install folder
installer-launch = Launch
installer-update-from-archive = Update from archive…
installer-revert-to-previous-version = Revert to previous version
installer-edit-launcher = Edit launcher…
installer-uninstall = Uninstall…
installer-repair = Repair
installer-forget = Forget
installer-remove-staging-folder = Remove staging folder
installer-no-previous-version-is-kept = no previous version is kept
installer-nothing-to-repair = nothing to repair
installer-update = Update
installer-install = Install
installer-name = Name
installer-app-id = App id
installer-main-executable = Main executable
installer-icon = Icon
installer-icon-file = Icon file
installer-images = Images
installer-category-gui = Category (GUI)
installer-startupwmclass-gui = StartupWMClass (GUI)
installer-commands-cli = Commands (CLI)
installer-variable-path-mode = Variable (PATH mode)
installer-expected-sha-256 = Expected SHA-256
installer-this-is-an-update-of = This is an update of…
installer-overwrite-command-links-and-desktop-entries = Replace commands and launcher entries that are in the way
installer-allow-downgrade = Allow downgrade
installer-category = Category
installer-startupwmclass = StartupWMClass
installer-uninstall-2 = Uninstall
installer-reinstall = Reinstall
installer-install-for = Install for
installer-just-me = Just me
installer-all-users = All users
installer-what-rick-will-do = What Rick will do
installer-advanced-options = Advanced options
installer-advanced-summary = Category, StartupWMClass, commands, PATH variable, SHA-256, overwrite, downgrade
installer-commands-to-link = Commands to link
installer-version-hint = e.g. 2026.2.4.1
installer-version-missing = Couldn't read the version from the archive — please enter it.
installer-version-missing-appimage = Couldn't read the version from the AppImage — please enter it.
installer-archive-note = Archive: { $name }
installer-appimage-note = AppImage: { $name }
installer-no-icon-generated = No icon found · generated

# Install dialogue
installer-reading-archive = Reading archive…
installer-reading-appimage = Reading AppImage…
installer-install-title = Install { $name } as application
installer-update-title = { $name } { $old } is installed — update to { $version }?
installer-update-title-no-version = { $name } { $old } is installed — update to a new version?
installer-name-hint = The name in the launcher
installer-app-id-hint = lowercase-with-hyphens
installer-gui-application = GUI application
installer-command-line-tool = Command-line tool
installer-choose-one = (choose one)
installer-no-program-found = (no program found)
installer-no-icon = (none)
installer-icon-scalable = scalable
installer-link-command = Link command { $name } → current/{ $target }
installer-main-executable-to-pick = <main executable>
installer-more-commands = { $count } more commands in bin/ are not linked; PATH mode puts them all on the PATH
installer-startupwmclass-hint = editable later in Installed Apps
installer-symlinks-in = Symlinks in { $dir }
installer-bin-folder-on-path = Add the bin folder to the PATH of new shells
installer-variable-hint = JAVA_HOME, pointing at the version folder
installer-expected-sha-256-hint = optional; the hash the vendor publishes
installer-new-install = New install
installer-category-utility = Utility
installer-category-development = Development
installer-category-network = Network
installer-category-office = Office
installer-category-graphics = Graphics
installer-category-audiovideo = AudioVideo
installer-category-game = Game
installer-category-education = Education
installer-category-science = Science
installer-category-settings = Settings
installer-category-system = System

# What Rick will do
installer-copied-as-it-is = { $name }, copied as it is; nothing in it is run
installer-unsafe-entries = { $count } entries with unsafe paths will be left out
installer-no-program = the archive holds no program this machine can run
installer-mode-new = new install
installer-mode-update = update: { $name } { $old } is installed, update to { $version }
installer-older-version = { $name } { $old } is installed and { $version } is older; tick Allow downgrade to continue
installer-name-empty = the name is empty
installer-app-id-invalid = the app id "{ $id }" must be lowercase letters, digits and hyphens
installer-version-invalid = the version "{ $version }" cannot name a folder
installer-none-chosen = none chosen
installer-pick-main-executable = pick the main executable
installer-tick-to-replace = Tick “{ $option }” to replace it.
installer-tick-or-untick = Tick “{ $option }” to replace it, or untick “Link command { $name }” to install without this command.
installer-tick-in-the-dialog = Tick “{ $option }” in the dialog to replace it.
installer-entry-of-the-appimage = the AppImage's own, with Exec and Icon through current
installer-entry-of-the-vendor = the vendor's, with Exec and Icon through current
installer-entry-generated = generated
installer-icon-into-theme = { $path } → hicolor theme as { $id }
installer-icon-none = none
installer-not-on-your-path = { $dir } is not on your PATH; Rick does not edit shell profiles
installer-adds-to-path = { $file } adds { $folder } to the PATH of new shells
installer-not-a-variable-name = "{ $name }" is not a variable name
installer-verified-before-extraction = verified before extraction
installer-sha-256-invalid = the expected SHA-256 is 64 hex digits
installer-script-not-run = { $script } is in the archive and will not be run
installer-needs-an-emulator = { $problem }; it needs an emulator to start
installer-fuse2-warning = FUSE 2 is required to run this AppImage: it needs libfuse.so.2, which is not installed. Debian and Ubuntu: sudo apt install libfuse2 (libfuse2t64 on Ubuntu 24.04 and later); Fedora: sudo dnf install fuse-libs; Arch: sudo pacman -S fuse2. See { $link }

# What is in the way
installer-way-unreadable = something Rick cannot read
installer-way-link = a link to { $target }
installer-way-dangling-link = a link to { $target }, which no longer exists
installer-way-folder = a folder
installer-way-program = a program or script ({ $size })
installer-way-file = a file ({ $size })
installer-bytes = { $count } bytes
installer-machine-type = machine type { $number }
installer-unknown-machine = unknown

# Jobs
installer-job-install = Install { $name } { $version }
installer-job-update = Update { $name } to { $version }
installer-job-revert = Revert { $name } to { $version }
installer-job-uninstall = Uninstall { $name }
installer-job-repair = Repair { $name }
installer-checking = Checking { $name }
installer-copying = Copying { $name }
installer-extracting = Extracting { $name }
installer-installing = Installing { $name } { $version }
installer-done-installed = { $name } { $version } installed.
installer-done-updated = { $name } updated to { $version }.
installer-done-script = The archive's { $script } was not run; run it by hand if the app needs it.
installer-done-library = This app needs { $library }, which is not installed.
installer-done-left-out = { $count } entries were left out:
installer-done-resumed = The files extracted last time were used.
installer-done-new-shells = The PATH change applies to new shells.
installer-skipped-unsafe-path = its path is absolute or leaves the folder
installer-skipped-behind-a-link = it lies behind a link that leads outside the app's folder
installer-skipped-twice = written twice by the archive
installer-skipped-no-target = a link without a target
installer-skipped-link-outside = a link to { $target }, outside the app's folder
installer-skipped-link-outside-by-another = a link that leads outside the app's folder by way of another
installer-skipped-hard-link-outside = a hard link to something outside the app's folder
installer-skipped-special = a device node, FIFO or other special entry

# Installed Apps
installer-view = Installed Apps
installer-unfinished = { $id } (unfinished { $version })
installer-orphaned-staging-folder = orphaned staging folder
installer-kind-command-line-tool = command-line tool
installer-user-space = user space
installer-system-wide = system-wide
installer-folder-on-path = { $folder } on PATH
installer-folder = Folder
installer-source = Source
installer-previous-version = Previous version
installer-state-ok = ok
installer-problem-version = version folder missing
installer-problem-current = current symlink dangling
installer-problem-main-executable = main executable missing
installer-problem-entry = desktop entry missing
installer-problem-icon = icon missing
installer-problem-symlink = symlink { $name } broken
installer-update-from-archive-title = Update { $name } from archive
installer-edit-launcher-title = Edit launcher of { $name }
installer-save = Save
installer-icon-file-hint = a PNG or SVG path, to replace the icon
installer-window-class-hint = the window class, once the app has run
installer-uninstall-question = Uninstall { $name } { $version }? This removes exactly:
installer-uninstall-data-stays = The app's own settings and data, for instance under ~/.config and ~/.local/share, are left untouched.
installer-uninstall-profile-line = This is the last PATH-mode toolchain: the line Rick added to ~/.profile is removed too.
installer-left-in-place = Left in place, as Rick did not create what is there now:
installer-forget-question = Forget { $name }? Only its record is deleted; the files stay where they are.
installer-remove-staging-question = Remove { $folder }? It is what an interrupted install of { $id } { $version } left behind.
installer-repair-version = switch to the kept version
installer-repair-current = rewrite the current symlink
installer-repair-main-executable = the main executable is gone; a reinstall is needed
installer-repair-entry = rewrite the desktop entry
installer-repair-icon = copy the icon again
installer-repair-symlink = rewrite the symlink { $name }
installer-repaired = Repaired: { $done }
installer-repaired-version = switched to the kept version { $version }
installer-repaired-current = current symlink
installer-repaired-entry = desktop entry
installer-repaired-icon = icon
installer-repaired-symlink = symlink { $name }
installer-no-version-left = no version folder of { $name } remains; Forget removes the record

# Errors
installer-error-source = This archive contains source code and needs to be compiled; Rick can't install it.
installer-error-architecture = the main executable is built for { $found }; this machine is { $running }
installer-error-appimage-architecture = this AppImage is built for { $found }; this machine is { $running }
installer-error-checksum = the archive's SHA-256 is { $actual }, not the expected { $expected }
installer-error-disk-full = not enough free space at { $at }: the archive unpacks to { $needed }, { $free } is free
installer-error-storage-full = the disk is full
installer-error-corrupt = the archive is damaged or not an archive Rick reads: { $reason }
installer-corrupt-misnamed = the file is named like a { $format } archive but does not start like one
installer-corrupt-no-archive = not a tar or zip archive
installer-corrupt-too-many = more than { $count } entries
installer-corrupt-larger = the archive unpacks to far more than it declares
installer-error-folder-grew = the folder { $folder } grew while Rick was copied from it; close what writes into it and try again
installer-error-collision = { $what } is already taken by { $holder }, which Rick did not create. { $fix }
installer-error-running = { $name } is running; close it and run the update again (what was extracted is kept)
installer-error-no-main-executable = the main executable { $name } is not in the archive as an ELF program
installer-error-system-unavailable = system-wide installs need the privileged helper rick-install-helper, which is not part of this version
installer-error-unsupported = unsupported on this platform
installer-error-no-record = no install record for { $name }
installer-error-no-previous = { $name } has no previous version to revert to
installer-error-not-a-program = this file is named like an AppImage but is not a program: it has no ELF header
installer-source-kinds = the file must be a tar (gz, xz, bz2, zst) or zip archive or an AppImage
installer-archive-not-a-file = the archive must be a file
installer-no-rick-in-folder = the folder must hold the rick binary
installer-select-one-source = select one tar or zip archive or one AppImage on the local disk
installer-select-one-appimage = select one AppImage on the local disk
installer-no-desktop-entry = the app has no desktop entry to launch through; Repair writes one
installer-gio-failed = gio launch ended with { $status }
installer-gio-missing = gio is not installed; it launches apps through their desktop entries
installer-use-uninstall = use Uninstall to remove an installed app

# The plugin itself, in the Extensions dialogue and the settings.
plugin-installer-name = Installer
plugin-installer-description = Installs a tar or zip archive or an AppImage as an application under ~/.local/opt, with its desktop entry, icon and commands, and updates, reverts, repairs and uninstalls it; runs an AppImage as it is. Linux only.
