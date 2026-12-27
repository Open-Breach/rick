# ext-preview-heic — Deutsch. Anrede: du.

preview-heic-file-info = Dateiinfo
preview-heic-exif = EXIF
preview-heic-library = libheif-Bibliothek (Datei oder Ordner)

# Die Zeilen der Dateiinfo.
preview-heic-name = Name
preview-heic-format = Format
preview-heic-dimensions = Abmessungen
preview-heic-size = Größe
preview-heic-camera = Kamera
preview-heic-model = Modell
preview-heic-lens = Objektiv
preview-heic-taken = Aufgenommen
preview-heic-exposure = Belichtung
preview-heic-aperture = Blende
preview-heic-iso = ISO
preview-heic-focal-length = Brennweite
preview-heic-preview = Vorschau

# Warum sich ein Foto nicht zeigen lässt.
preview-heic-damaged = dieses Foto ist beschädigt oder unvollständig
# $version ist die der libheif auf diesem Rechner, $reason sind ihre eigenen Worte.
preview-heic-unread = libheif { $version } kann dieses Foto nicht lesen: { $reason }
preview-heic-too-large = dieses Foto ist zu groß für eine Vorschau ({ $size } Pixel)
preview-heic-file-too-large = dieses Foto ist größer als { $size }
preview-heic-no-decoder = libheif kann dieses Foto nicht dekodieren: { $reason }

# Die Karte auf einem Rechner ohne die Bibliothek oder ihren Decoder. Der
# Decoder steht, wo sonst der Name einer Bibliothek steht: „Benötigt …“.
preview-heic-decoder = HEVC-Decoder für libheif
preview-heic-not-found = { $name } nicht gefunden
preview-heic-needed = { $name } wird gebraucht, um diese Datei anzuzeigen, und wurde nicht gefunden.
preview-heic-what-libheif-does = Rick zeigt HEIC-Fotos mit libheif und dessen HEVC-Decoder ({ $address }). Rick bringt beides nicht mit.
preview-heic-looked-in = Gesucht in:
preview-heic-not-there = { $path }: nicht vorhanden
preview-heic-without-decoder = { $path }: libheif { $version } ohne HEVC-Decoder
preview-heic-after-restart = { $path }: eine andere libheif ist geladen; wähle diese über „Durchsuchen…“ und starte Rick neu
preview-heic-system-loader = Bibliothekssuche des Systems: { $error }

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-heic-name = HEIC-Vorschau
plugin-preview-heic-description = Zeigt HEIC-Fotos, wie sie iPhones aufnehmen, mit ihren EXIF-Daten. Braucht libheif mit einem HEVC-Decoder auf deinem Rechner.
