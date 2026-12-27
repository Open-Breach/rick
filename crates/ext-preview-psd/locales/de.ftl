# ext-preview-psd — Deutsch. Anrede: du.

preview-psd-file-info = Dateiinfo
# Der Abschnitt mit den Namen der Ebenen und Gruppen.
preview-psd-layers = Ebenen

# Die Zeilen der Dateiinfo.
preview-psd-format = Format
preview-psd-dimensions = Abmessungen
preview-psd-colour-mode = Farbmodus
preview-psd-depth = Farbtiefe
preview-psd-resolution = Auflösung
preview-psd-size = Größe
preview-psd-bits = { $bits } Bit pro Kanal

# Was eine Zeile des Abschnitts Ebenen nennt.
preview-psd-layer = Ebene
preview-psd-group = Gruppe
# Die letzte Zeile einer gekürzten Liste.
preview-psd-more = Weitere
preview-psd-more-count = { $count } nicht aufgeführt
preview-psd-unread = Der Rest der Liste ist beschädigt.

# Die Farbmodi, wie Photoshop sie nennt.
preview-psd-bitmap = Bitmap
preview-psd-grey = Graustufen
preview-psd-indexed = Indiziert
preview-psd-rgb = RGB
preview-psd-cmyk = CMYK
preview-psd-multichannel = Mehrkanal
preview-psd-duotone = Duplex
preview-psd-lab = Lab

# Die Zeile unter dem Bild: der Farbmodus mit seiner Tiefe, die Ebenen und
# was nicht wie in Photoshop aussieht.
preview-psd-mode = { $mode } { $bits } Bit
preview-psd-layer-count = { $count ->
    [one] { $count } Ebene
   *[other] { $count } Ebenen
}
preview-psd-simple-colours = Farben vereinfacht umgerechnet
preview-psd-in-greys = in Graustufen gezeigt
preview-psd-no-spots = ohne die Volltonfarben
preview-psd-no-profile = Farbprofil nicht angewendet
preview-psd-partly-damaged = teilweise beschädigt
preview-psd-maybe-blank = vielleicht leer: als Datei ohne Gesamtbild gekennzeichnet

# Warum kein Bild zu sehen ist; Sätze im Bereich.
preview-psd-no-picture = Diese Datei enthält kein Gesamtbild: Sie wurde in Photoshop ohne „Kompatibilität maximieren“ gespeichert.
preview-psd-unsupported = Bilder im Farbmodus { $mode } mit { $bits } Bit pro Kanal lassen sich nicht zeigen.
preview-psd-packed = Das Gesamtbild ist auf eine Art gepackt, die nicht unterstützt wird.
preview-psd-damaged = Diese Datei ist beschädigt oder unvollständig.
preview-psd-unknown = Das ist keine Photoshop-Datei einer bekannten Art.
preview-psd-too-large = Dieses Bild ist zu groß für eine Vorschau: { $width } × { $height } Pixel.
preview-psd-too-large-to-hold = Dateien über { $size } lassen sich nur aus einem Ordner auf diesem Computer zeigen.
preview-psd-changed = Diese Datei wurde inzwischen geändert.
# Vor dem kleinen Bild, das stattdessen zu sehen ist.
preview-psd-thumbnail-instead = Das Vorschaubild in der Datei:
# Dasselbe Bild für Vorleseprogramme.
preview-psd-thumbnail = Vorschaubild

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-psd-name = Photoshop-Vorschau
plugin-preview-psd-description = Zeigt Photoshop-Dateien, PSD und PSB: das Gesamtbild und die Namen der Ebenen.
