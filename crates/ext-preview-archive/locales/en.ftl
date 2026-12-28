# ext-preview-archive — English, the fallback language.

preview-archive-file-info = File info

# The rows of File info
preview-archive-name = Name
preview-archive-format = Format
preview-archive-entry-count = Entries
preview-archive-file-count = Files
preview-archive-folder-count = Folders
preview-archive-uncompressed = Uncompressed
preview-archive-compressed = Compressed
preview-archive-ratio = Ratio
preview-archive-size = Size
preview-archive-encrypted = Encrypted
preview-archive-encrypted-list = the file list itself
preview-archive-solid = Solid
preview-archive-yes = Yes
preview-archive-shown = Shown
preview-archive-first-entries = first { $count } entries
preview-archive-preview = Preview
preview-archive-library-not-found = { $name } not found
preview-archive-comment = Comment
preview-archive-layout = Layout
preview-archive-volume-label = Volume label
preview-archive-publisher = Publisher
preview-archive-created = Created
preview-archive-names = Names
preview-archive-names-primary = ISO 9660, Rock Ridge where present
preview-archive-raw-disk-image = raw disk image

# The status line and the line above the list. $shown is the number as it is
# written, "256+" where the list was cut.
preview-archive-entries = { $count ->
    [one] { $shown } entry
   *[other] { $shown } entries
}
preview-archive-status-encrypted = encrypted
preview-archive-list-needs-a-password = Encrypted archive: the list of files needs a password
preview-archive-files = { $count ->
    [one] { $count } file
   *[other] { $count } files
}
preview-archive-folders = { $count ->
    [one] { $count } folder
   *[other] { $count } folders
}
preview-archive-size-compressed = ({ $size } compressed)
preview-archive-count-encrypted = { $count } encrypted
preview-archive-first-entries-shown = first { $count } entries shown

# In the list as text
preview-archive-entry-encrypted = (encrypted)
preview-archive-and-more = … and { $count } more

preview-archive-too-large = archive on a remote provider larger than 256 MiB
preview-archive-not-an-archive = not an archive this previewer lists
preview-archive-damaged = the archive is damaged, incomplete or of an unknown kind

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-archive-name = Archive preview
plugin-preview-archive-description = Lists what is inside archives and disk images, zip, the tar family, 7z, RAR, ISO and more, without extracting or mounting them.
