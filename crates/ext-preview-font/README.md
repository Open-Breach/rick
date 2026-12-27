# ext-preview-font

`ext-preview-font` previews fonts, TTF, OTF, the collections TTC and OTC,
WOFF and WOFF2, as a sample of their characters: the font's name, the
alphabet, the digits, the punctuation and one sentence at several sizes, in
the text colour of the scheme. A font without Latin letters, or one of
symbols, shows the characters it has, never an empty box; the fonts of a
collection are the pages of the pager; *File info* says what the font says
about itself; the Icons view shows *Aa*. The format is told from the
content. The font is read with `skrifa`, drawn with `tiny-skia` and, as WOFF
or WOFF2, unpacked by `wuff`; it is never installed or registered with the
system. What a file unpacks to, the steps a glyph takes and the work of
drawing them have limits, so that no file can fill the memory or keep the
preview busy; a damaged one says that it is damaged, and a font of bitmaps
or coloured pictures only that it has no outlines. It is a plugin
(`cdylib`, loaded from `plugins/preview-font/`) and an `rlib` for the
binary's opt-in `preview-font` feature. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask` builds it with the feature
`boundary`. It depends on `ext` and `types` only, and for that feature on
`plugin-sdk`; `rick` (behind the feature) and `tests` link it, and the
plugin host loads it. The fonts of its tests are made by
`tests/fixtures/make.py`.
