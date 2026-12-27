# ext-preview-raw

`ext-preview-raw` previews camera RAW photos, CR2, CR3, NEF, ARW and DNG,
through the JPEG picture the camera put in the file: the largest one, turned
as the RAW file says, with the camera, the lens, the exposure and the date in
File info. The footer says that it is the embedded picture and gives both
sizes. A thumbnail comes from the smallest embedded picture that is large
enough, and only the parts of the file that are needed are read. A file with
no JPEG but a small picture without compression shows that one. Nothing is
developed: a file without an embedded picture says so. It wins over the image
previewer by the file's name and header together, so an ordinary TIFF stays
with that one. It is a plugin (`cdylib`, loaded from `plugins/preview-raw/`),
a separate download, and an `rlib` for the binary's opt-in `preview-raw`
feature. It ships behind the C interface (specs/plugin-boundary.md): `cargo
xtask` builds it with the feature `boundary`. It depends on `ext` and `types`
only, and for that feature on `plugin-sdk`; `rick` (behind the feature) and
`tests` link it, and the plugin host loads it.
