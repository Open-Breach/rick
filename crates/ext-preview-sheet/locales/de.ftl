# ext-preview-sheet — Deutsch. Anrede: du.

preview-sheet-file-info = Dateiinfo
preview-sheet-sheet = Tabellenblatt
preview-sheet-kind = Typ
preview-sheet-workbook = { $format }-Arbeitsmappe
preview-sheet-title = Titel
preview-sheet-subject = Thema
preview-sheet-author = Autor
preview-sheet-last-modified-by = Zuletzt geändert von
preview-sheet-created = Erstellt
preview-sheet-modified = Geändert
preview-sheet-application = Anwendung
preview-sheet-sheets = Tabellenblätter
preview-sheet-size = Größe
preview-sheet-hidden = { $name } (ausgeblendet)
# $count ist die Zahl, $shown dieselbe, wie sie geschrieben wird.
preview-sheet-count = { $count ->
    [one] { $shown } Tabellenblatt
   *[other] { $shown } Tabellenblätter
}
preview-sheet-empty = leeres Tabellenblatt
preview-sheet-cut = das Tabellenblatt ist größer, dies ist sein Anfang
preview-sheet-encrypted = die Arbeitsmappe ist verschlüsselt und lässt sich deshalb nicht anzeigen
preview-sheet-damaged = die Arbeitsmappe ist beschädigt oder unvollständig ({ $reason })
preview-sheet-too-large = die Arbeitsmappe ist zu groß für eine Vorschau ({ $reason })
preview-sheet-no-sheets = die Arbeitsmappe hat kein Tabellenblatt mit Zellen

# Der Grund in Klammern; „sie“ ist die Arbeitsmappe.
preview-sheet-reason-unpacks-too-large = ein Teil davon ist entpackt über 1 GiB groß
preview-sheet-reason-nested-too-deep = ihre Tags sind zu tief verschachtelt
preview-sheet-reason-ends-early = sie bricht zu früh ab
preview-sheet-reason-too-many-attributes = ein Tag hat zu viele Attribute
preview-sheet-reason-no-spreadsheet = es ist kein Tabellendokument
preview-sheet-reason-unread = sie ließ sich nicht lesen
preview-sheet-reason-too-many-hidden = mehr als 10.000 ausgeblendete Tabellenblätter
preview-sheet-reason-too-many-sheets = mehr als 10.000 Tabellenblätter
preview-sheet-reason-no-workbook = sie enthält keine Arbeitsmappe
preview-sheet-reason-list-breaks-off = die Liste ihrer Tabellenblätter bricht ab
preview-sheet-reason-cell-unread = eine Zelle davon ist nicht lesbar
preview-sheet-reason-part-misplaced = ein Teil davon beginnt an der falschen Stelle
preview-sheet-reason-endless-names = die Namen ihrer Tabellenblätter nehmen kein Ende
preview-sheet-reason-too-much-text = ihre Texte belegen über 512 MiB
preview-sheet-reason-text-missing = ein Text darin fehlt
preview-sheet-reason-endless-parts = die Namen ihrer Teile nehmen kein Ende
preview-sheet-reason-too-many-formats = mehr als 1.000.000 Zellformate
preview-sheet-reason-beginning-unread = ihr Anfang ist nicht lesbar
preview-sheet-reason-no-part = der Teil { $name } fehlt

preview-sheet-file-too-large = die Arbeitsmappe ist größer als 128 MiB

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-sheet-name = Tabellen-Vorschau
plugin-preview-sheet-description = Zeigt Tabellendokumente, XLSX, XLSM, XLS und ODS, als Tabelle, ein Blatt nach dem anderen, ohne LibreOffice.
