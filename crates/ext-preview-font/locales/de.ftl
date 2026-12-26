# ext-preview-font — Deutsch. Anrede: du.

preview-font-file-info = Dateiinfo
# Ein Satz, der jeden Buchstaben benutzt.
preview-font-sentence = Franz jagt im komplett verwahrlosten Taxi quer durch Bayern

# Die Zeilen der Dateiinfo.
preview-font-format = Format
preview-font-font = Schrift
preview-font-family = Familie
preview-font-style = Schnitt
preview-font-version = Version
preview-font-glyphs = Glyphen
preview-font-variable-axes = Variable Achsen
preview-font-designer = Designer
preview-font-licence = Lizenz
preview-font-embedding = Einbettung
preview-font-size = Größe
preview-font-truetype = { $format }, TrueType-Umrisse
preview-font-postscript = { $format }, PostScript-Umrisse
preview-font-one-of = { $number } von { $count }
preview-font-unnamed = Schrift ohne Namen
preview-font-axis = { $name } { $from } bis { $to }
preview-font-more = { $count } weitere
# $count ist die Zahl, $shown dieselbe, wie sie geschrieben wird.
preview-font-count = { $count ->
    [one] { $shown } Glyphe
   *[other] { $shown } Glyphen
}

# Ob ein Dokument die Schrift enthalten darf.
preview-font-embedding-ask = Nicht ohne Erlaubnis
preview-font-embedding-bitmaps = Nur für ihre Rasterbilder erlaubt
preview-font-embedding-all = Erlaubt
preview-font-embedding-edit = Erlaubt, das Dokument darf bearbeitet werden
preview-font-embedding-view = Zum Ansehen und Drucken erlaubt

# Warum sich eine Schrift nicht zeigen lässt.
preview-font-not-a-font = die Datei ist keine Schrift in TrueType, OpenType, WOFF oder WOFF2
preview-font-damaged = die Schrift ist beschädigt oder unvollständig ({ $reason })
preview-font-too-large = die Schrift ist zu groß für eine Vorschau ({ $reason })
preview-font-no-characters = die Schrift verzeichnet ihre Zeichen auf eine Art, die hier nicht lesbar ist
preview-font-no-outlines = die Schrift hat keine Umrisse zum Zeichnen; Bilder und farbige Glyphen werden nicht gezeigt

# Der Grund in Klammern; „sie“ ist die Schrift.
preview-font-reason-unpacks-not = sie lässt sich nicht entpacken
preview-font-reason-tables-unread = das Verzeichnis ihrer Tabellen ist nicht lesbar
preview-font-reason-no-font = sie enthält keine Schrift
preview-font-reason-cut-off = sie ist abgeschnitten
preview-font-reason-no-size = sie sagt nicht, wie groß ihre Zeichen sind
preview-font-reason-characters-unread = das Verzeichnis ihrer Zeichen ist nicht lesbar
preview-font-reason-unpacks-too-large = entpackt ist sie größer als 128 MiB
preview-font-reason-list-too-large = das Verzeichnis ihrer Schriften ist größer als 1 MiB
preview-font-reason-picture = das Bild
preview-font-reason-file-too-large = die Datei ist größer als 128 MiB
preview-font-reason-unread = sie ließ sich nicht lesen

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-font-name = Schriften-Vorschau
plugin-preview-font-description = Zeigt Schriften, TTF, OTF, TTC, WOFF und WOFF2, als Muster ihrer Zeichen, ohne sie zu installieren.
