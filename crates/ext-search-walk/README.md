# ext-search-walk

`ext-search-walk` is the non-indexed subdirectory search of the spec's Main
area as a plugin: one `SearchIndex` whose scope is `Under` the local
provider's root, so it answers only queries that carry a root and streams
the entries below it whose name contains the text, or the text files
whose contents do when the query asks for contents, found by the `ignore`
crate's parallel walker and handed over in batches as the walk proceeds,
with the pane's hidden-files toggle and the `[search] ignore` list of
`rick.toml` arriving as the query's `NoHidden` and `SkipNames` filters. The
filter bar's *Search in subdirectories* goes through it; the title-row
search box, which queries the platform indexes, leaves it alone
(QUESTIONS.md 118). In 0.1 the same walk lived in `vfs-local`. It ships
behind the C interface (specs/plugin-boundary.md): `cargo xtask boundary`
builds it with the feature `boundary`. It may depend on `ext`, `types` and
`sys`, and with `boundary` on `plugin-sdk`; `rick` (behind `search-walk`)
and `tests` link it, and the plugin host loads it.
