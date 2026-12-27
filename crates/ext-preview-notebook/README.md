# ext-preview-notebook

`ext-preview-notebook` previews Jupyter notebooks (`.ipynb`, format 4) as
documents: the cells in order, text through the Markdown reader of
`ext-preview-markup` with its formulas as written, code with the notebook's
language and its number, and under it what it gave: printed text and errors
without colour codes, PNG and JPEG pictures, HTML tables. What only a script
or another program can show is named and left out. The source is one
*Rendered* toggle away and is what *Copy* gives; a notebook of an older
format, a damaged one and one above 128 MiB show their source and say why. No
code and no script runs, nothing is loaded from the network, and what is read
and shown is bounded, with a line where something was cut. It is a plugin
(`cdylib`, loaded from `plugins/preview-notebook/`) and an `rlib` for the
binary's opt-in `preview-notebook` feature. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask` builds it with the feature
`boundary`. It depends on `ext`, `types`, `ext-preview-markup` and
`ext-preview-code` only, and for that feature on `plugin-sdk`; `rick` (behind
the feature) and `tests` link it, and the plugin host loads it.
