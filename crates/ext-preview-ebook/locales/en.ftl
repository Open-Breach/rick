# ext-preview-ebook — English, the fallback language.

preview-ebook-file-info = File info
# The switcher between the parts of a book.
preview-ebook-chapter = Chapter
# The first part of a book: its cover, title and author.
preview-ebook-cover = Cover
preview-ebook-protected = The text of this book is protected (DRM), so it cannot be shown.
preview-ebook-partly-protected = Some of this book is protected (DRM) and cannot be shown.

# The rows of the file info.
preview-ebook-format = Format
preview-ebook-title = Title
preview-ebook-author = Author
preview-ebook-authors = Authors
preview-ebook-publisher = Publisher
preview-ebook-published = Published
preview-ebook-language = Language
preview-ebook-isbn = ISBN
preview-ebook-protection = Protection
preview-ebook-size = Size

# The line under the book.
preview-ebook-chapters = { $count ->
    [one] { $count } chapter
   *[other] { $count } chapters
}
preview-ebook-locked = protected (DRM)
preview-ebook-first = first { $size } of the chapter shown
preview-ebook-left-out = { $count ->
    [one] { $count } picture not shown
   *[other] { $count } pictures not shown
}

# Why a book or a chapter could not be shown.
preview-ebook-part-protected = this part of the book is protected (DRM), so it cannot be shown
preview-ebook-damaged = the book is damaged or incomplete ({ $reason })
preview-ebook-too-large = the book is too large to preview ({ $reason })

# The reason in brackets, of the book.
preview-ebook-reason-no-chapters = it names no chapters
preview-ebook-reason-no-package = it has no package file
preview-ebook-reason-no-such-chapter = it has no such chapter
preview-ebook-reason-no-cover = its cover is no picture
preview-ebook-reason-no-text = { $file } is no page of text
preview-ebook-reason-missing = { $file } is missing
preview-ebook-reason-package-too-large = its package file is over 8 MiB
preview-ebook-reason-unread = reading it failed

preview-ebook-file-too-large = book larger than 256 MiB

# The plugin itself, under Extensions and in the settings.
plugin-preview-ebook-name = E-book preview
plugin-preview-ebook-description = Previews EPUB books: the cover, the facts and the chapters, one at a time.
