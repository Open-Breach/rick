# ext-preview-heic

`ext-preview-heic` previews HEIC photos, which iPhones take, through
`libheif` on the user's machine: upright as the file says, with the camera,
the lens, the exposure and the date in File info. Rick does not ship the
library, nor the HEVC decoder it needs, which some systems package apart
from it; while either is missing the pane says which one and how to install
it. The library is looked for on the first photo, and the hit goes into the
plugin's setting. A photo is known by its content, so an AVIF, which has the
same container, stays with the image previewer. A thumbnail comes from the
small picture in the file when that is large enough. It is a plugin
(`cdylib`, loaded from `plugins/preview-heic/`), a separate download, and an
`rlib` for the binary's opt-in `preview-heic` feature. It ships behind the C
interface (specs/plugin-boundary.md): `cargo xtask` builds it with the
feature `boundary`. It depends on `ext`, `sys` (the binding) and `types`
only, and for that feature on `plugin-sdk`; `rick` (behind the feature) and
`tests` link it, and the plugin host loads it.
