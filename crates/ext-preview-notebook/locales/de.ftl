# ext-preview-notebook — Deutsch. Anrede: du.

preview-notebook-file-info = Dateiinfo
# Der Schalter zwischen dem Dokument und dem Quelltext.
preview-notebook-rendered = Gerendert

# Die Zeilen der Dateiinfo.
preview-notebook-format = Format
preview-notebook-title = Titel
preview-notebook-kernel = Kernel
preview-notebook-language = Sprache
preview-notebook-cells = Zellen
preview-notebook-size = Größe
preview-notebook-source = Quelltext
preview-notebook-first = die ersten { $size } gezeigt
preview-notebook-preview = Vorschau

# Die Zeile unter dem Notebook.
preview-notebook-cell-count = { $count ->
    [one] { $count } Zelle
   *[other] { $count } Zellen
}
preview-notebook-cells-shown = { $count ->
    [one] erste Zelle gezeigt
   *[other] erste { $count } Zellen gezeigt
}
preview-notebook-left-out = { $count ->
    [one] { $count } Bild nicht gezeigt
   *[other] { $count } Bilder nicht gezeigt
}

# Zeilen im Dokument, anstelle dessen, was dort fehlt.
preview-notebook-empty = Dieses Notebook hat keine Zellen.
preview-notebook-more-cells = Das Notebook geht weiter: { $shown } seiner { $count } Zellen sind gezeigt.
preview-notebook-more-outputs = { $count ->
    [one] { $count } weiteres Ergebnis, nicht gezeigt
   *[other] { $count } weitere Ergebnisse, nicht gezeigt
}
preview-notebook-cut = Hier abgeschnitten, in der Datei geht es weiter.
preview-notebook-interactive = interaktive Ausgabe, nicht gezeigt
preview-notebook-no-picture = Bild, nicht gezeigt
# $kind ist ein Dateityp: SVG, application/pdf.
preview-notebook-not-shown = Ausgabe vom Typ { $kind }, nicht gezeigt

# Warum ein Notebook als Quelltext gezeigt wird.
preview-notebook-old = nur Quelltext, das Notebook hat das alte Format { $version }
preview-notebook-damaged = nur Quelltext, das Notebook ist beschädigt oder unvollständig ({ $reason })
preview-notebook-too-large = nur Quelltext, das Notebook ist größer als { $size }

# Der Grund in Klammern; „es“ ist das Notebook.
preview-notebook-reason-ends = es bricht in Zeile { $line } ab
preview-notebook-reason-syntax = Zeile { $line }, Spalte { $column }
preview-notebook-reason-no-cells = es hat keine Zellen
preview-notebook-reason-unread = es ließ sich nicht lesen

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-notebook-name = Notebook-Vorschau
plugin-preview-notebook-description = Zeigt Jupyter-Notebooks: den Text, den Code und seine Ergebnisse, mit einem Schalter zum Quelltext.
