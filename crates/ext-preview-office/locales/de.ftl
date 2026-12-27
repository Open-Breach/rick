# ext-preview-office — Deutsch. Anrede: du.

preview-office-file-info = Dateiinfo
preview-office-soffice = LibreOffice-Programm (soffice, Datei oder Ordner)

# Die Formate
preview-office-docx = Word-Dokument
preview-office-xlsx = Excel-Arbeitsmappe
preview-office-pptx = PowerPoint-Präsentation
preview-office-odt = OpenDocument-Text
preview-office-ods = OpenDocument-Tabelle
preview-office-odp = OpenDocument-Präsentation

# Die Zeilen der Dateiinfo
preview-office-kind = Typ
preview-office-title = Titel
preview-office-subject = Thema
preview-office-author = Autor
preview-office-last-modified-by = Zuletzt geändert von
preview-office-created = Erstellt
preview-office-modified = Geändert
preview-office-keywords = Schlagwörter
preview-office-words = Wörter
preview-office-application = Anwendung
preview-office-page-count = Seiten
preview-office-sheet-count = Tabellenblätter
preview-office-slide-count = Folien
preview-office-size = Größe
preview-office-preview = Vorschau
preview-office-converted = von LibreOffice in PDF umgewandelt
preview-office-converted-cached = von LibreOffice in PDF umgewandelt (zwischengespeichert)

# Die Statuszeile
preview-office-pages = { $count ->
    [one] { $count } Seite
   *[other] { $count } Seiten
}
preview-office-sheets = { $count ->
    [one] { $count } Tabellenblatt
   *[other] { $count } Tabellenblätter
}
preview-office-slides = { $count ->
    [one] { $count } Folie
   *[other] { $count } Folien
}

# Warum es keine Seiten gibt
preview-office-not-installed = { $name } ist nicht installiert
preview-office-too-large = das Dokument ist größer als { $limit }
preview-office-timed-out = LibreOffice hat länger als { $seconds } s gebraucht
preview-office-no-pdf = LibreOffice hat kein PDF erzeugt
preview-office-no-pdf-because = LibreOffice hat kein PDF erzeugt: { $reason }
preview-office-not-started = Start fehlgeschlagen: { $error }

# Die Karte auf einem Rechner ohne LibreOffice oder pdfium
preview-office-what-libreoffice-does = Rick zeigt Office-Dokumente, indem es sie mit LibreOffice in PDF umwandelt ({ $address }). Gesucht wurde hier:
preview-office-how-to-install-pdfium = Lade das Paket für diesen Rechner von der Adresse oben herunter, entpacke es und lege { $library } neben das Programm rick, oder wähle die Datei über „Durchsuchen…“ aus.
preview-office-looked-in = Gesucht in:
preview-office-not-there = { $path }: nicht vorhanden
preview-office-system-loader = Bibliothekssuche des Systems: { $error }

preview-office-not-office = das ist kein Office-Dokument
preview-office-pdf-unread = das PDF von LibreOffice ließ sich nicht lesen
preview-office-soffice-filter = LibreOffice-Programm
preview-office-pdfium-filter = pdfium-Bibliothek

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-office-name = Office-Vorschau
plugin-preview-office-description = Zeigt Office-Dokumente, Word, Excel, PowerPoint und OpenDocument, und wandelt sie dafür mit LibreOffice um.
