# Scope

Related: specs/gui-windows.md, specs/gui-preview.md, specs/plugins.md, specs/plugin-boundary.md, specs/core-types.md

## Decisions so far

Rust with egui, Linux-first, native previews, and a small kernel that every feature plugs into.

| Area | Decision | Why |
| --- | --- | --- |
| Language | Rust | Performance; one language from syscalls to UI |
| GUI toolkit | egui (eframe) with egui\_dock for tabs, split panes and tear-out windows | Self-rendered, identical on all platforms, native Wayland through winit + wgpu; only visible rows are laid out |
| Reference platform | Linux, Wayland-native | Priority platform; no GTK or WebKitGTK in the rendering path |
| Previews | Decoded in Rust and uploaded as GPU textures; PDF through pdfium-render; video through GStreamer on all three platforms (bundled runtime on macOS and Windows) | Zero-copy path; same result on every OS |
| Core shape | Small kernel with five extension points (Provider, Decorator, Action, Previewer, SearchIndex); built-in features are extensions | Keeps the core small and the extension API honest |
| UI to core | Explicit Command and Event types between the egui layer and the core | Core stays testable; UI stays replaceable |
| Third-party plugins | Native libraries behind the C interface of `specs/plugin-boundary.md`, loaded once the user allows it; whether a WASM host comes too is open (`specs/open.md`) | One build serves many releases of Rick; WASM does not fit the plugins that need GStreamer, pdfium, the GPU or a terminal |

Ruled out: iced (the preferred architecture, but no docking or tab tear-out today) and Tauri (WebKitGTK on Linux needs workarounds that disable accelerated rendering, no zero-copy preview path, 2 to 3 times the memory).

## Supported scope

Rick runs on Linux, macOS and Windows and must work correctly on every file system, mount, archive and file type below. It does not implement file systems: the OS mounts them, and "supported" means correct behaviour on each (naming rules, attributes, copy fast paths, limits) plus mount and connect actions through the platform layer.

### Platforms

Linux (reference platform), macOS, Windows.

### Local file systems

| File system | Where it appears | Rick behaviour |
| --- | --- | --- |
| ext2, ext3, ext4 | Linux | Standard POSIX semantics |
| XFS | Linux | Reflink copies (instant, space-shared) |
| Btrfs | Linux | Reflink copies; subvolumes shown as folders |
| ZFS | Linux (OpenZFS) | Datasets appear as mounts |
| NTFS | Windows; Linux via ntfs3 | Case-insensitive names, hidden attribute, ACLs |
| FAT12/16/32, exFAT | Removable media on all OSes | Case-insensitive, no permissions; FAT32 4 GB file limit flagged before a copy |
| HFS+, APFS | macOS | Case-insensitive by default; clonefile copies on APFS |
| ISO9660, UDF | Optical discs and .iso images | Read-only; an .iso file can also be browsed as an archive without mounting |

### Network file systems

NFS v3/v4, SMB/CIFS, CephFS, GlusterFS, SSHFS (FUSE) and 9p are mounted by the OS. Rick treats them as remote-latency mounts: no eager stat, background metadata, no thumbnailing by default, and connect, mount and unmount actions (udisks2 and GVFS on Linux). iSCSI is out of scope: it is block storage, and whatever the OS mounts on the attached disk is handled as a local file system.

### Object storage

| Service | Plugin | Notes |
| --- | --- | --- |
| AWS S3, Cloudflare R2, MinIO and other S3-compatible stores | `ext-vfs-s3` | One plugin with an endpoint setting; flat keys shown as folders by prefix; a connection can name its buckets, for a key that may not list them, and the provider is recognised from the endpoint (`specs/s3-connection.md`) |
| Azure Blob | `ext-vfs-azure` | Containers as top-level folders |
| Google Cloud Storage | `ext-vfs-gcs` | Buckets as top-level folders |

Each cloud is its own plugin implementing `Provider` directly, so a user installs only the clouds they use; there is no shared object-storage crate — the overlap (prefix-to-folder mapping, chunked upload, credential storage) is small, and a shared crate may be extracted later if the second plugin shows real duplication. Object stores have no change notifications (polling). Download and upload are ordinary cross-provider copies to and from the local provider, streamed through the machine. **Transfers inside one account never pass through the machine:** a copy or move between two locations of the same provider instance — within a bucket, or across two buckets or containers of the same account — is submitted to the service as a server-side operation (S3 `CopyObject`, Azure's asynchronous Copy Blob, GCS `Rewrite`; move adds a delete), and Rick's job only tracks its progress, polling where the service reports it and cancelling where the service allows. This is the `NATIVE_TRANSFER` capability of the Provider contract, not cloud-specific code: `ext-ssh` runs its same-host `cp` and `mv` through the same hook.

**Creating, downloading and searching.** What an object-storage location offers follows its capabilities (*Capabilities decide what is offered* under Core types), so nothing is offered that then fails. At the root of an Azure Blob account *New folder* creates a container: the name is given in the usual inline edit and checked against the service's container naming rules before any request goes out — 3 to 63 characters, lowercase letters, digits and hyphens, a letter or a digit first and last, no two hyphens in a row — and a name that breaks them is refused in place, like a clashing one, with the rule it breaks. *New file* is not offered at an account root: it is disabled with the tooltip *Files live inside a container* — *inside a bucket* on S3 and GCS. A bucket is not created from Rick, since it needs a region or a project the connection does not hold: at the root of an S3 or GCS account *New folder* is disabled too, with *Buckets are created in the provider's console*. Inside a container or a bucket *New folder* and *New file* work at every depth. A folder is a zero-byte placeholder blob named after the folder with a trailing slash — the convention of the Azure portal and Storage Explorer, and of the S3 and GCS consoles — and a new file is an empty blob; both are there after a refresh, and a listing shows the placeholder as the folder, never as an entry of its own. A plugin's own path check accepts every name its service accepts. All three plugins announce `SEARCH_SUBTREE`, because one listing with the location as its prefix and no delimiter returns everything beneath it, and `DOWNLOAD`; `ext-ssh` announces `DOWNLOAD` and, for now, not `SEARCH_SUBTREE`.

### Archives and compression

| Format | Browse in place | Extract | Create | Crate |
| --- | --- | --- | --- | --- |
| zip (DEFLATE, zstd) | Yes | Yes | Yes | `zip` |
| tar, tar.gz, tar.zst, tar.xz, tar.bz2, tar.lz4 | Yes | Yes | Yes | `tar` + codec crates |
| 7z | Yes | Yes | Yes (LZMA, LZMA2) | `sevenz-rust` |
| RAR | Yes | Yes | No | `unrar`; creation is not licensable |
| gzip, zstd, xz/LZMA, bzip2, LZ4, Brotli, Snappy (single file) | — | Decompress | Compress | Preview by streaming decompression |

Enter on an archive enters it in the current tab by default; the setting `archives.on_open` can hand it to the system instead (see *Opening files* under General behaviour). An entry whose path has a `..` in it is not listed, so that nothing copied out of an archive lands beside the folder it is copied to.

### Disk images

Disk images are browsed exactly like archives — listed in the preview pane on selection, entered on Enter, the same `archives.on_open` setting — read-only, through `ext-vfs-archive` and `ext-preview-archive`, without mounting anything. The list is pinned; WIM and SquashFS are out.

| Format | Browse in place | Reader | *Mount* through the OS |
| --- | --- | --- | --- |
| ISO (ISO 9660, UDF) | Yes | Native, as today | Windows, macOS, Linux |
| Raw IMG | Yes | 7-Zip library | macOS, Linux |
| DMG | Yes | 7-Zip library | macOS |
| VHD, VHDX | Yes | 7-Zip library | Windows |
| VMDK, VDI, QCOW2 | Yes | 7-Zip library | — |

The 7-Zip library (`7z.so` / `7z.dll`, LGPL) is bundled in the plugins directory and loaded dynamically as *Third-party libraries* describes; it parses the image containers and the file systems inside them (FAT, NTFS, ext, HFS+, APFS, ISO), which no mature Rust crate does. The formats the native crates already read keep their readers. The *Mount* action and *Eject* are specified under *Disk images and Mount* in General behaviour.

### Preview support

| Category | Formats | How |
| --- | --- | --- |
| Text | Any text file, encoding detected | Native text view |
| CSV | CSV, TSV | Virtualised grid, delimiter sniffed, first row as header; the source one toggle away (`ext-preview-markup`) |
| Markup | Markdown, HTML | Rendered by default, the source one toggle away (`ext-preview-markup`). HTML is a basic reader — headings, paragraphs, lists, links, images, tables — with no browser engine, no JavaScript and no CSS fidelity |
| Notebooks | Jupyter (`.ipynb`), format 4 | `ext-preview-notebook`, a separate plugin: the cells in order, Markdown rendered with its formulas as written, code with the notebook's language and its number (`In [3]`), and under each cell its results: printed text and errors without colour codes, PNG and JPEG pictures, HTML tables. A result only a script or another program can show is named (*interactive output, not shown*), SVG too. No code or script runs and nothing is loaded from the network. Long results and notebooks are cut with a line that says so. The source is one *Rendered* toggle away and is what *Copy* gives; an older format, a damaged file and one above 128 MiB show their source and say why. Footer: `Notebook · Python 3 · 42 cells · 1.8 MiB`. With the plugin disabled it is text |
| Code | JavaScript, TypeScript, Java, Rust, C#, F#, VB, C, C++, Perl, PHP, JSON, XML, YAML, HTML, Markdown, TOML, INI, Shell, Batch, Python, Ruby, Go, Lua, Kotlin, Swift, Scala, Groovy, Dart, Zig, Haskell, Elixir, Julia, R, CSS, SCSS, Less, Vue, Svelte, SQL, GraphQL, Protocol Buffers, Terraform, Nix, CMake, LaTeX, diffs; Dockerfile, Containerfile, Makefile and CMakeLists.txt by their name | Syntax highlighting (syntect, with the grammars of `two-face`); VB is plain text; for Markdown and HTML this is the source view the markup previewer toggles to, and what shows when that plugin is disabled |
| PDF | PDF | pdfium-render, page by page, text layer for search and selection |
| Office | DOCX, XLSX, PPTX, ODT, ODS, ODP | Converted to PDF by LibreOffice headless when it is installed (never bundled), then the PDF path; without it, the missing-library message of *Third-party libraries* |
| Spreadsheets | XLSX, XLSM, XLS, ODS | `ext-preview-sheet`: the sheet as a virtualised grid with the columns A, B, C, without LibreOffice; values as stored, formulas with their last result, dates as dates; the sheets through the switcher (*Parts of a document*), hidden ones marked; at most 1,048,576 rows and 256 MiB of cells, a cut sheet says so; *Copy* puts the shown sheet on the clipboard as tab-separated text. With the plugin disabled, the Office row applies to XLSX and ODS; XLSM and XLS have no previewer then |
| Databases | SQLite (`.sqlite`, `.sqlite3`, `.db`, `.db3`), Parquet | `ext-preview-data`, a separate download: recognised by content, shown as a virtualised grid with the first 10,000 rows. SQLite is compiled in and opens the file read-only and immutable, so it is neither locked nor changed and no file appears beside it; the tables and views through the switcher (*Parts of a document*), a view runs only when it is picked and stops when the selection moves on; where a `-wal` or `-journal` file shows that changes are on their way, the footer says that recent changes may be missing. Parquet is read without Arrow, nested columns as text; *File info* has the rows, row groups, compression, writer and the columns with their types, and how many columns could not be read and why; a file with more than 2,000 columns shows the first 2,000 and says so. A missing value shows as `NULL`, a blob as its size; *Copy* puts the shown rows on the clipboard as tab-separated text. No extension is loaded, and rows, memory and unpacked sizes are limited; a file from an archive or another machine may have 128 MiB. An encrypted database says that it cannot be read. With the plugin disabled the hex view shows these files |
| Images | JPEG, PNG, WebP, BMP, GIF (animated), AVIF (the first picture of an animated one) | `image` crate, `avif-decode` for AVIF, downscaled to the pane, EXIF shown |
| Camera RAW | CR2, CR3, NEF, ARW, DNG | `ext-preview-raw`, a separate download: the largest JPEG the camera embedded, turned as the RAW file says, never developed; the footer names it as the preview and gives both sizes (`NEF · 6048 × 4024 · preview 1620 × 1080`); camera, lens, exposure and date in *File info*; thumbnails from the smallest embedded picture that is large enough; only the parts needed are read; a file without an embedded picture says so. Chosen by name and header together, so an ordinary TIFF stays with the image previewer; with the plugin disabled the files preview as before |
| HEIC photos | HEIC, as iPhones take them | `ext-preview-heic`, a separate download: decoded by the `libheif` of the user's machine, which Rick neither ships nor installs (*Third-party libraries*, `specs/plugins.md`); turned and mirrored as the container says; camera, lens, exposure and date in *File info*; thumbnails from the small picture in the file where that is large enough. Known by its content, so an AVIF stays with the image previewer and a JPEG named `.heic` too |
| Photoshop | PSD, PSB | `ext-preview-psd`, a separate download: the merged picture Photoshop keeps in the file, in Fit and 1:1, with its transparency; layers are not put together. Bitmap, greyscale, indexed, RGB, CMYK, Lab and duotone; the footer says where it differs from Photoshop (CMYK converted simply, duotone in greys, no spot colours); colour profiles are not applied, which the footer says where one would change the colours. The footer has format, size, colour mode with depth, number of layers and file size; *File info* also the resolution and the names of the layers, at most 500. A file saved without *Maximize Compatibility*, a multichannel one and a damaged one say so and show the thumbnail in the file where there is one. Where only a part beside the picture is damaged, the picture shows and the footer says *partly damaged*. A file that is not on this computer is previewed up to 512 MiB. With the plugin disabled it shows in hex |
| Vector images | SVG, SVGZ | `resvg`, rasterised at the size the pane asks for and again at every size change, so it is sharp at any zoom; the source one toggle away (see *Vector images*) |
| Icon containers | ICO, CUR, ICNS, XPM | `ext-preview-icons`: every embedded variant, stepped through as pages, magnified pixel-sharp (see *Icon containers*) |
| E-books | EPUB | `ext-preview-ebook`: the cover with title and author first, then the chapters through the switcher (*Parts of a document*), named and cut as the table of contents says, in reading order, each rendered like an HTML file with the pictures of the book, except SVG ones, which show their alternative text; nothing outside the file is loaded and no script runs; a chapter shows its first 1 MiB; *Copy* puts the text of the chapter on the clipboard; the thumbnail is the cover. A book with DRM shows what is readable and says that its text is protected. With the plugin disabled it is listed as the archive it is |
| E-mail | EML | `ext-preview-mail`, a separate plugin: subject, From, To, Cc and the date with its offset on top, the address always beside the name, then the text, then the attachments as a table of name, type and size, which are not opened or saved. A message in HTML is rendered like an HTML file, with the pictures the message holds; nothing is loaded from the web, tracking pictures included, no script runs, and the status line counts the pictures left out. The source is one toggle away, as for Markdown, and is what *Copy* gives. Claimed by the extension and the mail headers at the start; any other `.eml` stays with the text previewer. A signed, an encrypted and a damaged message say so; signatures are not checked and nothing is decrypted. A message above 128 MiB and an empty file stay with the text previewer; of the text the first 1 MiB is shown. Parsed by `mail-parser` |
| Fonts | TTF, OTF, TTC, OTC, WOFF, WOFF2 | `ext-preview-font`: the font's name, the alphabet, the digits, the punctuation and one sentence from small to large, in the font itself and the text colour of the scheme; a font without Latin letters, or one of symbols, shows the characters it has; the fonts of a collection as pages; what the font says about itself in *File info*; *Aa* in the Icons view. The font is never installed. A font of bitmaps or coloured pictures only says that it has no outlines |
| Audio | MP3, WAV, FLAC, Ogg (Vorbis, FLAC), Opus, AAC | Waveform and playback |
| Video | MP4, AVI, MKV, WebM, Ogg (Theora) | GStreamer on all platforms, hardware-decoded where available, frames to texture |
| 3D models | STL, OBJ, 3MF, STEP (`.stp`, `.step`) | Parsed natively, shaded mesh rendered through wgpu; orbit, zoom; triangle count and bounding box (0.2). A STEP file's surfaces are turned into triangles in its own colours, assemblies in place; faces that cannot be read are counted in the footer, and the source is one toggle away |

### Source code repositories

| System | Integration | What Rick shows |
| --- | --- | --- |
| Git | Native, `gix` | Status badges per entry, folder roll-ups, branch and ahead/behind, stage/unstage/discard/diff actions |
| SVN | `svn` command line | Status badges, update and commit actions |
| TFVC | `tf` command line (Azure DevOps) | Deferred: not at launch, later as a plugin on demand (pending changes, check-in) |
