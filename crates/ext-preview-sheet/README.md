# ext-preview-sheet

`ext-preview-sheet` previews spreadsheets, XLSX, XLSM, XLS and ODS, as a
table with the columns A, B, C, one sheet at a time, without LibreOffice.
Cells show their values as the file holds them: a formula its last result,
a date as a date; charts, pictures, colours and merged cells are left out.
A workbook of several sheets has the pane's switcher, hidden sheets marked;
it opens on the first one that is not hidden. The format is told from the
content, so an XLSX saved as `.xls` opens too. XLSX is read with `calamine`,
ODS and XLS by readers of its own, on `quick-xml` and on `cfb`, a sheet at a
time, since `calamine` unfolds all of their sheets in memory. A sheet shows at
most 1,048,576 rows and 256 MiB of cells and says when there is more; a
file made to unpack to gigabytes is refused, an encrypted one says that it
needs a password, and a damaged one that it is damaged. *Copy* puts the
shown sheet on the clipboard as tab-separated text. It is a plugin
(`cdylib`, loaded from `plugins/preview-sheet/`) and an `rlib` for the
binary's opt-in `preview-sheet` feature. It depends on `ext` and `types`
only; `rick` (behind the feature) and `tests` link it, and the plugin host
loads it.
