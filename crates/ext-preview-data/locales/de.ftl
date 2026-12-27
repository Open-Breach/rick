# ext-preview-data — Deutsch. Anrede: du.

preview-data-file-info = Dateiinfo
preview-data-schema = Schema
preview-data-kind = Typ
preview-data-sqlite = SQLite-Datenbank
preview-data-parquet = Parquet-Datei
preview-data-tables = Tabellen
preview-data-views = Sichten
preview-data-encoding = Textkodierung
preview-data-columns = Spalten
preview-data-row-count = Zeilen
preview-data-row-groups = Zeilengruppen
preview-data-compression = Komprimierung
preview-data-uncompressed = keine
preview-data-hidden = Nicht angezeigte Spalten
preview-data-hidden-reason = { $shown } ({ $reason })
preview-data-writer = Geschrieben von
preview-data-size = Größe

# Der Umschalter zwischen den Tabellen und seine Einträge, die keine sind.
preview-data-table = Tabelle
preview-data-view = { $name } (Sicht)
preview-data-overview = Übersicht
# Der Titel der einzigen Spalte der Übersicht.
preview-data-name = Name

# $count ist die Zahl, $shown dieselbe, wie sie geschrieben wird.
preview-data-table-count = { $count ->
    [one] { $shown } Tabelle
   *[other] { $shown } Tabellen
}
preview-data-column-count = { $count ->
    [one] { $shown } Spalte
   *[other] { $shown } Spalten
}
preview-data-first-columns = die ersten { $shown } von { $total } Spalten
preview-data-rows = { $count ->
    [one] { $shown } Zeile
   *[other] { $shown } Zeilen
}
preview-data-first-rows = { $count ->
    [one] erste Zeile
   *[other] erste { $shown } Zeilen
}
preview-data-more = { $count ->
    [one] { $shown } weitere Spalte
   *[other] { $shown } weitere Spalten
}
preview-data-pending = neueste Änderungen fehlen vielleicht
# In jeder Zelle einer Spalte, die sich nicht lesen lässt.
preview-data-cell-not-shown = (nicht angezeigt)

preview-data-encrypted = die Datei ist verschlüsselt und lässt sich deshalb nicht lesen
preview-data-no-database = die Datei ist verschlüsselt oder keine Datenbank und lässt sich deshalb nicht lesen
preview-data-damaged = die Datei ist beschädigt oder unvollständig ({ $reason })
preview-data-changing = ein anderes Programm ändert diese Datenbank gerade oder wurde dabei unterbrochen; versuche es später noch einmal
preview-data-too-large = das ist zu groß für eine Vorschau ({ $reason })
preview-data-not-shown = diese Tabelle lässt sich nicht anzeigen ({ $reason })

# Der Grund in Klammern, für die Datei oder die Tabelle.
preview-data-reason-empty = nichts ist darin
preview-data-reason-ends-early = das Ende fehlt
preview-data-reason-structure = ein Teil davon ist nicht, was er sein sollte
preview-data-reason-memory = nötig wären über 512 MiB Speicher
preview-data-reason-value = einer der Werte ist zu lang
preview-data-reason-remote = aus einem Archiv oder von einem anderen Rechner sind es höchstens 128 MiB
preview-data-reason-lists = die Beschreibung des Inhalts ist zu lang
preview-data-reason-depth = die Spalten sind zu tief verschachtelt
preview-data-reason-page = ein Abschnitt davon ist über 64 MiB groß
preview-data-reason-values = ein Abschnitt oder eine Zeile davon hat über 4 Millionen Werte
preview-data-reason-unpacks = alles zu lesen würde zu lange dauern
preview-data-reason-column = eine Spalte davon bräuchte über 1 GiB Speicher
preview-data-reason-elsewhere = die Werte liegen in einer anderen Datei
preview-data-reason-codec = gepackt mit { $name }

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-data-name = Datenbank-Vorschau
plugin-preview-data-description = Zeigt SQLite-Datenbanken und Parquet-Dateien als Tabelle, eine nach der anderen, ohne sie zu ändern oder zu sperren.
