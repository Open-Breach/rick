# ext-preview-data

`ext-preview-data` previews SQLite databases and Parquet files as a table,
the one spreadsheets and CSV files have. A database has the pane's switcher
with its tables and views; a view runs only when it is picked. At most the
first 10,000 rows are read, a missing value shows as `NULL`, a blob as its
size, and a nested Parquet column as text. File info has the number of tables
and views or, for Parquet, the rows, row groups, compression and writer, and
the columns with their types; *Copy* gives the shown rows as tab-separated
text. A file on this machine is opened in place, read-only and immutable, so
it is neither locked nor changed and no file appears beside it; one from an
archive or another machine is read whole, up to 128 MiB. No extension is
loaded, no other file is reached, and rows, memory and what a page unpacks to
have limits. SQLite is compiled in (`rusqlite`, bundled), Parquet is read
with the `parquet` crate without Arrow. It is a plugin (`cdylib`, loaded from
`plugins/preview-data/`, a separate download) and an `rlib` for the binary's
opt-in `preview-data` feature. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask` builds it with the feature
`boundary`. It depends on `ext`, `types` and `sys`, and for that feature on
`plugin-sdk`; `rick` (behind the feature) and `tests` link it, and the
plugin host loads it.
