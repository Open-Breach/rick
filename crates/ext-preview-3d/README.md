# ext-preview-3d

`ext-preview-3d` previews STL (ASCII and binary, through `stl_io`), OBJ
(through `tobj`, materials read for their colour and nothing else), 3MF
(the zip's model part read with `roxmltree`, the declared unit and the
build transforms honoured) and STEP (`.stp`, `.step`, through
`oxideav-step`: the surfaces turned into triangles, every part of an
assembly in its place and in its colours) files. `open` reads and parses the file off the
UI thread; `render` draws the mesh through wgpu into an off-screen target of
the requested size, a shaded solid in a neutral material over a ground
grid, and reads it back as an RGBA frame the host uploads, so the plugin
never touches egui. The document claims three pointer gestures as
`PreviewControl::Pointer` controls, orbit by drag, zoom by wheel and reset
by double-click, which the preview pane forwards through
`set_control` with no 3D code of their own; the view lives in the document
and so is kept per file while it is open. The status bar shows the format,
the triangle count, the bounding box in millimetres and, for OBJ, the
number of objects; the File info section adds the 3MF unit and metadata, or
the schema, parts, author and program of a STEP file. A STEP file shows its
source one *Rendered* toggle away, says how many faces could not be drawn,
and falls to the source with the reason when there is nothing right to
draw; its reader runs on a thread of its own, one file at a time in the
order they came and none longer than thirty seconds. A
model above the triangle budget (`triangle_budget` in `preview-3d.toml`,
2 000 000 by default, read through the host's settings) is decimated for the preview by vertex clustering
and the status bar says so. Without a graphics adapter the preview shows
the facts and says that rendering is unavailable. It is a plugin
(`cdylib`, loaded from `plugins/preview-3d/`) and an `rlib` for the
binary's opt-in `preview-3d` feature. The plugin ships behind the C
interface (specs/plugin-boundary.md): `cargo xtask boundary` builds it with
the feature `boundary`. It may depend on `ext` and `types`, and with that
feature on `plugin-sdk`; `rick` (behind the feature) and `tests` link it,
and the plugin host loads it.
