# ext-preview-office — English, the fallback language.

preview-office-file-info = File info
preview-office-soffice = LibreOffice program (soffice, file or folder)

# The formats
preview-office-docx = Word document
preview-office-xlsx = Excel workbook
preview-office-pptx = PowerPoint presentation
preview-office-odt = OpenDocument text
preview-office-ods = OpenDocument spreadsheet
preview-office-odp = OpenDocument presentation

# The rows of File info
preview-office-kind = Kind
preview-office-title = Title
preview-office-subject = Subject
preview-office-author = Author
preview-office-last-modified-by = Last modified by
preview-office-created = Created
preview-office-modified = Modified
preview-office-keywords = Keywords
preview-office-words = Words
preview-office-application = Application
preview-office-page-count = Pages
preview-office-sheet-count = Sheets
preview-office-slide-count = Slides
preview-office-size = Size
preview-office-preview = Preview
preview-office-converted = converted to PDF by LibreOffice
preview-office-converted-cached = converted to PDF by LibreOffice (cached)

# The status line
preview-office-pages = { $count ->
    [one] { $count } page
   *[other] { $count } pages
}
preview-office-sheets = { $count ->
    [one] { $count } sheet
   *[other] { $count } sheets
}
preview-office-slides = { $count ->
    [one] { $count } slide
   *[other] { $count } slides
}

# Why there are no pages
preview-office-not-installed = { $name } is not installed
preview-office-too-large = the document is larger than { $limit }
preview-office-timed-out = LibreOffice took longer than { $seconds } s
preview-office-no-pdf = LibreOffice did not produce a PDF
preview-office-no-pdf-because = LibreOffice did not produce a PDF: { $reason }
preview-office-not-started = could not start: { $error }

# The card of a machine without LibreOffice or pdfium
preview-office-what-libreoffice-does = Rick shows office documents by converting them to PDF with LibreOffice ({ $address }). It was looked for at:
preview-office-how-to-install-pdfium = Download the build for this machine from the address above, unpack it and put { $library } beside the rick binary, or browse to it.
preview-office-looked-in = Looked in:
preview-office-not-there = { $path }: not there
preview-office-system-loader = the system loader: { $error }

preview-office-not-office = not an office document
preview-office-pdf-unread = the PDF from LibreOffice could not be read
preview-office-soffice-filter = LibreOffice program
preview-office-pdfium-filter = pdfium library

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-office-name = Office preview
plugin-preview-office-description = Previews office documents, Word, Excel, PowerPoint and OpenDocument, by converting them with LibreOffice.
