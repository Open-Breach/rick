# ext-preview-psd

`ext-preview-psd` previews Photoshop files, PSD and PSB, as the merged
picture Photoshop keeps in them, with *Fit* and *1:1*, its transparency and a
thumbnail in the Icons view; layers are not put together by Rick. Bitmap,
greyscale, indexed, RGB, CMYK, Lab and duotone files show at every depth they
have; CMYK is converted simply, a duotone is shown in greys and spot colours
are left out, which the footer says; a colour profile is not applied, and the
footer says so where it would change the colours. A file saved without the
merged picture (without *Maximize Compatibility*), one in another colour mode
and one that is damaged say so and show the small thumbnail of the file where
there is one. File info has the size, the colour mode, the depth, the
resolution and the names of the layers. The picture is read by the crate
itself, row by row and shrunk on the way, and the pixels of the layers are
passed over, so memory does not grow with the file. It is a plugin (`cdylib`,
loaded from `plugins/preview-psd/`) and an `rlib` for the binary's opt-in
`preview-psd` feature. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask` builds it with the feature
`boundary`. It depends on `ext` and `types` only, and for that feature on
`plugin-sdk`; `rick` (behind the feature) and `tests` link it, and the
plugin host loads it.
