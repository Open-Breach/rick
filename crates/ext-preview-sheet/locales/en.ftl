# ext-preview-sheet — English, the fallback language.

preview-sheet-file-info = File info
preview-sheet-sheet = Sheet
preview-sheet-kind = Kind
preview-sheet-workbook = { $format } workbook
preview-sheet-title = Title
preview-sheet-subject = Subject
preview-sheet-author = Author
preview-sheet-last-modified-by = Last modified by
preview-sheet-created = Created
preview-sheet-modified = Modified
preview-sheet-application = Application
preview-sheet-sheets = Sheets
preview-sheet-size = Size
preview-sheet-hidden = { $name } (hidden)
# $count is the number, $shown the same as it is written: 1,204.
preview-sheet-count = { $count ->
    [one] { $shown } sheet
   *[other] { $shown } sheets
}
preview-sheet-empty = empty sheet
preview-sheet-cut = the sheet is larger, this is its beginning
preview-sheet-encrypted = the workbook is encrypted, so it cannot be previewed
preview-sheet-damaged = the workbook is damaged or incomplete ({ $reason })
preview-sheet-too-large = the workbook is too large to preview ({ $reason })
preview-sheet-no-sheets = the workbook has no sheet with cells

# The reason in brackets, of the workbook.
preview-sheet-reason-unpacks-too-large = a part of it unpacks to over 1 GiB
preview-sheet-reason-nested-too-deep = its tags are nested too deep
preview-sheet-reason-ends-early = it ends too early
preview-sheet-reason-too-many-attributes = a tag has too many attributes
preview-sheet-reason-no-spreadsheet = it is no spreadsheet file
preview-sheet-reason-unread = reading it failed
preview-sheet-reason-too-many-hidden = more than 10,000 hidden sheets
preview-sheet-reason-too-many-sheets = more than 10,000 sheets
preview-sheet-reason-no-workbook = it holds no workbook
preview-sheet-reason-list-breaks-off = its list of sheets breaks off
preview-sheet-reason-cell-unread = a cell of it cannot be read
preview-sheet-reason-part-misplaced = a part of it does not begin where it should
preview-sheet-reason-endless-names = the names of its sheets are endless
preview-sheet-reason-too-much-text = its texts take over 512 MiB
preview-sheet-reason-text-missing = a text of it is missing
preview-sheet-reason-endless-parts = the names of its parts are endless
preview-sheet-reason-too-many-formats = more than 1,000,000 cell formats
preview-sheet-reason-beginning-unread = its beginning cannot be read
preview-sheet-reason-no-part = it has no part { $name }

preview-sheet-file-too-large = workbook larger than 128 MiB

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-sheet-name = Spreadsheet preview
plugin-preview-sheet-description = Previews spreadsheets, XLSX, XLSM, XLS and ODS, as a table, one sheet at a time, without LibreOffice.
