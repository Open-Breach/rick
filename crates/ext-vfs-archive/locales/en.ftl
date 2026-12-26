# ext-vfs-archive — English, the fallback language.

vfs-archive-sevenzip-library = 7-Zip library (7z.so / 7z.dll) for disk images
vfs-archive-name-taken = an entry with that name is in the archive

# The 7-Zip library behind the disk images: the message when it is missing
# and what the preview pane says about it. $hint is one of the ways to
# install it below, $looked the places Rick looked in.
vfs-archive-library-name = 7-Zip library
vfs-archive-library-missing = The 7-Zip library ({ $file }) is not installed or not where Rick looks. It reads disk images (VHD, VHDX, VMDK, VDI, QCOW2, DMG, raw) and the file systems inside them; to install it, { $hint }; or set `{ $setting }` in { $settings } to its path. Looked in: { $looked }
vfs-archive-library-detail = It reads disk images (VHD, VHDX, VMDK, VDI, QCOW2, DMG, raw) and the file systems inside them. Looked for { $file }: { $looked }
vfs-archive-library-not-loaded = Found but not loaded: { $errors }
vfs-archive-install-linux = install the 7zip package (`sudo apt install 7zip`, `sudo dnf install 7zip`), which puts 7z.so under /usr/lib/7zip, or build 7z.so from the 7-Zip sources at https://7-zip.org
vfs-archive-install-macos = build 7z.so from the 7-Zip sources at https://7-zip.org (`make -f ../../cmpl_mac_arm64.mak` in CPP/7zip/Bundles/Format7zF) or install p7zip from Homebrew
vfs-archive-install-windows = install 7-Zip from https://7-zip.org, which puts 7z.dll in C:\Program Files\7-Zip
vfs-archive-no-handler = the 7-Zip library at { $path } has no { $handler } handler
vfs-archive-no-file-system = no partition table or file system the 7-Zip library knows

# The plugin itself, in the Extensions dialogue and the settings.
plugin-vfs-archive-name = Archives
plugin-vfs-archive-description = Opens archives and disk images as folders: zip, the tar family, 7z, RAR, ISO and more, with zip, tar and 7z writable.
