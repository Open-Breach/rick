# ext-preview-ebook

`ext-preview-ebook` previews EPUB books, version 2 and 3: first the cover
with title and author, then the chapters, one at a time through the pane's
switcher, in reading order and with the names of the table of contents. A
chapter shows as an HTML file does, through the reader of
`ext-preview-markup`, with the pictures the book holds, except SVG ones,
which show their alternative text; the book's own fonts and styles are left
out. File info has author, publisher, language, date and ISBN, *Copy* gives
the text of the chapter shown, and the Icons view the cover. Nothing outside
the file is read, no script runs, and what a part of the book may unpack to
is bounded. A book with copy protection (DRM) shows what can be read and
says that its text, or some of it, is protected. It is a plugin (`cdylib`,
loaded from `plugins/preview-ebook/`) and an `rlib` for the binary's opt-in
`preview-ebook` feature. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask` builds it with the feature
`boundary`, apart from `ext-preview-markup`, whose entry point would be a
second one in the same library. It depends on `ext`, `types`,
`ext-preview-markup` and `ext-preview-code` only, and for that feature on
`plugin-sdk`; `rick` (behind the feature) and `tests` link it, and the
plugin host loads it.
