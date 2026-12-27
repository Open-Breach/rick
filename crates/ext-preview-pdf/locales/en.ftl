# ext-preview-pdf — English, the fallback language.

preview-pdf-file-info = File info
preview-pdf-library = pdfium library (file or folder)

# The rows of File info
preview-pdf-name = Name
preview-pdf-title = Title
preview-pdf-author = Author
preview-pdf-subject = Subject
preview-pdf-producer = Producer
preview-pdf-page-count = Pages
preview-pdf-page-size = Page size
preview-pdf-size = Size
preview-pdf-preview = Preview
preview-pdf-library-not-found = { $name } not found

# The status line
preview-pdf-pages = { $count ->
    [one] { $count } page
   *[other] { $count } pages
}

# The card of a machine without pdfium
preview-pdf-library-needed = { $name } is needed to show this file and was not found.
preview-pdf-how-to-install = Download { $archive } from the address above, unpack it and put { $library } beside the rick binary, or browse to it.
preview-pdf-looked-in = Looked in:
preview-pdf-not-there = { $path }: not there
preview-pdf-system-loader = the system loader: { $error }

preview-pdf-too-large = PDF larger than 1 GiB
preview-pdf-encrypted = the PDF is protected with a password and cannot be shown
preview-pdf-damaged = the PDF is damaged or incomplete
preview-pdf-unread = the PDF could not be read
preview-pdf-library-filter = pdfium library

# The plugin itself, in the Extensions dialogue and the settings.
plugin-preview-pdf-name = PDF preview
plugin-preview-pdf-description = Previews PDF files page by page with pdfium, with find in the text.
