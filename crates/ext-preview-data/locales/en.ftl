# ext-preview-data — English, the fallback language.

preview-data-file-info = File info
preview-data-schema = Schema
preview-data-kind = Kind
preview-data-sqlite = SQLite database
preview-data-parquet = Parquet file
preview-data-tables = Tables
preview-data-views = Views
preview-data-encoding = Text encoding
preview-data-columns = Columns
preview-data-row-count = Rows
preview-data-row-groups = Row groups
preview-data-compression = Compression
preview-data-uncompressed = none
preview-data-hidden = Columns not shown
preview-data-hidden-reason = { $shown } ({ $reason })
preview-data-writer = Written by
preview-data-size = Size

# The switcher between the tables, and its entries that are no table.
preview-data-table = Table
preview-data-view = { $name } (view)
preview-data-overview = Overview
# The title of the only column of the overview.
preview-data-name = Name

# $count is the number, $shown the same as it is written: 1,204.
preview-data-table-count = { $count ->
    [one] { $shown } table
   *[other] { $shown } tables
}
preview-data-column-count = { $count ->
    [one] { $shown } column
   *[other] { $shown } columns
}
preview-data-first-columns = first { $shown } of { $total } columns
preview-data-rows = { $count ->
    [one] { $shown } row
   *[other] { $shown } rows
}
preview-data-first-rows = { $count ->
    [one] first row
   *[other] first { $shown } rows
}
preview-data-more = { $count ->
    [one] { $shown } more column
   *[other] { $shown } more columns
}
preview-data-pending = recent changes may be missing
# In every cell of a column that cannot be read.
preview-data-cell-not-shown = (not shown)

preview-data-encrypted = the file is encrypted, so it cannot be read
preview-data-no-database = the file is encrypted or not a database, so it cannot be read
preview-data-damaged = the file is damaged or incomplete ({ $reason })
preview-data-changing = another program is changing this database, or was stopped while it did; try again later
preview-data-too-large = this is too large to preview ({ $reason })
preview-data-not-shown = this table cannot be shown ({ $reason })

# The reason in brackets, of the file or the table.
preview-data-reason-empty = it is empty
preview-data-reason-ends-early = it ends too early
preview-data-reason-structure = a part of it is not what it should be
preview-data-reason-memory = it needs over 512 MiB of memory
preview-data-reason-value = one of its values is too long
preview-data-reason-remote = a file from an archive or another machine may have 128 MiB
preview-data-reason-lists = its description is too long
preview-data-reason-depth = its columns are nested too deep
preview-data-reason-page = a page of it is over 64 MiB
preview-data-reason-values = a page or a row of it has over 4 million values
preview-data-reason-unpacks = reading all of it would take too long
preview-data-reason-column = a column of it needs over 1 GiB of memory
preview-data-reason-elsewhere = its values are in another file
preview-data-reason-codec = it is packed with { $name }

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-data-name = Database preview
plugin-preview-data-description = Previews SQLite databases and Parquet files as a table, one table at a time, without changing or locking them.
