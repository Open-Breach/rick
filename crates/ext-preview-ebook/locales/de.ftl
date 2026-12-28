# ext-preview-ebook — Deutsch. Anrede: du.

preview-ebook-file-info = Dateiinfo
# Die Auswahl zwischen den Teilen eines Buchs.
preview-ebook-chapter = Kapitel
# Der erste Teil eines Buchs: Umschlag, Titel und Autor.
preview-ebook-cover = Umschlag
preview-ebook-protected = Der Text dieses Buchs ist geschützt (DRM) und kann nicht gezeigt werden.
preview-ebook-partly-protected = Ein Teil dieses Buchs ist geschützt (DRM) und kann nicht gezeigt werden.

# Die Zeilen der Dateiinfo.
preview-ebook-format = Format
preview-ebook-title = Titel
preview-ebook-author = Autor
preview-ebook-authors = Autoren
preview-ebook-publisher = Verlag
preview-ebook-published = Erschienen
preview-ebook-language = Sprache
preview-ebook-isbn = ISBN
preview-ebook-protection = Schutz
preview-ebook-size = Größe

# Die Zeile unter dem Buch.
preview-ebook-chapters = { $count ->
    [one] { $count } Kapitel
   *[other] { $count } Kapitel
}
preview-ebook-locked = geschützt (DRM)
preview-ebook-first = die ersten { $size } des Kapitels gezeigt
preview-ebook-left-out = { $count ->
    [one] { $count } Bild nicht gezeigt
   *[other] { $count } Bilder nicht gezeigt
}

# Warum sich ein Buch oder ein Kapitel nicht zeigen lässt.
preview-ebook-part-protected = dieser Teil des Buchs ist geschützt (DRM) und lässt sich nicht zeigen
preview-ebook-damaged = das Buch ist beschädigt oder unvollständig ({ $reason })
preview-ebook-too-large = das Buch ist zu groß für eine Vorschau ({ $reason })

# Der Grund in Klammern; „es“ ist das Buch.
preview-ebook-reason-no-chapters = es nennt keine Kapitel
preview-ebook-reason-no-package = ihm fehlt die Paketdatei
preview-ebook-reason-no-such-chapter = es hat kein solches Kapitel
preview-ebook-reason-no-cover = sein Umschlag ist kein Bild
preview-ebook-reason-no-text = { $file } ist keine Textseite
preview-ebook-reason-missing = { $file } fehlt
preview-ebook-reason-package-too-large = seine Paketdatei ist größer als 8 MiB
preview-ebook-reason-unread = es ließ sich nicht lesen

preview-ebook-file-too-large = das Buch ist größer als 256 MiB

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-ebook-name = E-Book-Vorschau
plugin-preview-ebook-description = Zeigt Bücher im Format EPUB: den Umschlag, die Angaben zum Buch und die Kapitel, eines nach dem anderen.
