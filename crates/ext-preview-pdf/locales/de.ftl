# ext-preview-pdf — Deutsch. Anrede: du.

preview-pdf-file-info = Dateiinfo
preview-pdf-library = pdfium-Bibliothek (Datei oder Ordner)

# Die Zeilen der Dateiinfo
preview-pdf-name = Name
preview-pdf-title = Titel
preview-pdf-author = Autor
preview-pdf-subject = Thema
preview-pdf-producer = Erstellt mit
preview-pdf-page-count = Seiten
preview-pdf-page-size = Seitengröße
preview-pdf-size = Größe
preview-pdf-preview = Vorschau
preview-pdf-library-not-found = { $name } nicht gefunden

# Die Statuszeile
preview-pdf-pages = { $count ->
    [one] { $count } Seite
   *[other] { $count } Seiten
}

# Die Karte auf einem Rechner ohne pdfium
preview-pdf-library-needed = { $name } wird gebraucht, um diese Datei anzuzeigen, und wurde nicht gefunden.
preview-pdf-how-to-install = Lade { $archive } von der Adresse oben herunter, entpacke es und lege { $library } neben das Programm rick, oder wähle die Datei über „Durchsuchen…“ aus.
preview-pdf-looked-in = Gesucht in:
preview-pdf-not-there = { $path }: nicht vorhanden
preview-pdf-system-loader = Bibliothekssuche des Systems: { $error }

preview-pdf-too-large = die PDF-Datei ist größer als 1 GiB
preview-pdf-encrypted = die PDF-Datei ist mit einem Passwort geschützt und lässt sich nicht anzeigen
preview-pdf-damaged = die PDF-Datei ist beschädigt oder unvollständig
preview-pdf-unread = die PDF-Datei ließ sich nicht lesen
preview-pdf-library-filter = pdfium-Bibliothek

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-pdf-name = PDF-Vorschau
plugin-preview-pdf-description = Zeigt PDF-Dateien Seite für Seite mit pdfium, mit Suche im Text.
