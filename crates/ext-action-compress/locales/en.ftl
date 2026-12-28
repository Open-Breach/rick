# ext-action-compress — English, the fallback language.

compress-menu = Compress
compress-compress = Compress
compress-compress-to = Compress to…
compress-extract-here = Extract here
compress-extract-to-folder = Extract to folder
compress-extract-to = Extract to…
compress-select-what-to-compress-first = select what to compress first
compress-extract = Extract
compress-archive-name = Archive name
compress-format = Format
compress-into = Into
compress-left-out = { $count ->
    [one] Everything was extracted but one entry: { $items }
   *[other] Everything was extracted but { $count } entries: { $items }
}
compress-left-out-more = { $items }; and { $count } more
compress-left-out-outside = { $path } (a link leads out of the folder)
compress-left-out-hard-link = { $path } (a hard link to something that was not extracted)
compress-items = { $count } items
compress-what = Compress { $what }
compress-extract-what = Extract { $what }
compress-archive-name-hint = without the extension
compress-archive-name-missing = name the archive
compress-local-only = archives are made and unpacked on the local disk
compress-no-such-format = no such format
compress-folder-missing = name the folder to extract to

# The plugin itself, in the Extensions dialogue and the settings.
plugin-action-compress-name = Compress and extract
plugin-action-compress-description = Compresses the selection into zip, tar.gz, tar.zst, 7z and other archives, and extracts an archive here, into a folder of its own or to a folder you choose.
