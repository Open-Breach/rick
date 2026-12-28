# ext-preview-3d — Deutsch. Anrede: du.

preview-3d-file-info = Dateiinfo
preview-3d-triangle-budget-for-previews = Höchstzahl der Dreiecke in der Vorschau

# Die Zeilen der Dateiinfo
preview-3d-format = Format
preview-3d-stl-binary = STL (binär)
preview-3d-face-count = Flächen
preview-3d-missing-face-count = Nicht angezeigte Flächen
preview-3d-triangle-count = Dreiecke
preview-3d-bounding-box = Hüllquader
preview-3d-object-count = Objekte
preview-3d-units = Einheit
preview-3d-micron = Mikrometer
preview-3d-millimeter = Millimeter
preview-3d-centimeter = Zentimeter
preview-3d-inch = Zoll
preview-3d-foot = Fuß
preview-3d-meter = Meter
preview-3d-preview = Vorschau
preview-3d-decimated-to = auf { $triangles } Dreiecke verringert (höchstens { $budget })
preview-3d-renderer = Renderer
preview-3d-renderer-not-available = nicht verfügbar: { $reason }
preview-3d-adapter-through = { $adapter } über { $backend }
preview-3d-size = Größe
preview-3d-rendering = Darstellung

# Was eine STEP-Datei über sich sagt
preview-3d-step-schema = Schema
preview-3d-step-parts = Teile
preview-3d-step-different-parts = { $parts }, davon { $different } verschiedene
preview-3d-step-author = Autor
preview-3d-step-program = Programm

# Was eine 3MF über sich sagt: die Namen, die das Format seinen Metadaten gibt
preview-3d-3mf-title = Titel
preview-3d-3mf-designer = Designer
preview-3d-3mf-description = Beschreibung
preview-3d-3mf-copyright = Copyright
preview-3d-3mf-license-terms = Lizenzbedingungen
preview-3d-3mf-rating = Bewertung
preview-3d-3mf-creation-date = Erstellt
preview-3d-3mf-modification-date = Geändert
preview-3d-3mf-application = Anwendung

# Die Statuszeile. $count ist die Zahl, $shown dieselbe, wie sie geschrieben
# wird: 1 500 000.
preview-3d-faces = { $count ->
    [one] { $shown } Fläche
   *[other] { $shown } Flächen
}
preview-3d-triangles = { $shown } Dreiecke
preview-3d-missing-faces = { $count ->
    [one] { $shown } Fläche nicht angezeigt
   *[other] { $shown } Flächen nicht angezeigt
}
preview-3d-objects = { $count ->
    [one] { $shown } Objekt
   *[other] { $shown } Objekte
}
preview-3d-decimated = für die Vorschau auf { $triangles } Dreiecke verringert
preview-3d-first-shown = die ersten { $size } angezeigt

# Warum es kein Bild gibt
preview-3d-not-available = 3D-Darstellung ist nicht verfügbar: { $reason }
preview-3d-not-rendered = nicht dargestellt: { $reason }
preview-3d-not-stl = keine STL-Datei: { $reason }
preview-3d-not-obj = keine OBJ-Datei: { $reason }
preview-3d-not-3mf = keine 3MF-Datei: { $reason }
preview-3d-step-cancelled = abgebrochen
preview-3d-step-damaged = die Datei ist beschädigt oder unvollständig
preview-3d-step-header = der Kopf der Datei konnte nicht gelesen werden
preview-3d-step-empty = die Datei enthält keine Flächen, die sich darstellen lassen
preview-3d-step-broken = { $missing } von { $total } Flächen konnten nicht gelesen werden
preview-3d-step-too-large = das Modell ist zu groß für eine Vorschau
preview-3d-step-too-slow = das Lesen des Modells dauert zu lange
preview-3d-step-busy = andere STEP-Dateien werden noch gelesen
preview-3d-step-failed = die Datei konnte nicht gelesen werden
preview-3d-no-adapter = keine Grafikkarte: { $error }
preview-3d-no-device = kein Zugriff auf die Grafikkarte: { $error }
preview-3d-graphics-error = Grafikfehler: { $error }
preview-3d-out-of-memory = Grafikspeicher erschöpft: { $error }
preview-3d-not-read-back = das Bild konnte nicht zurückgelesen werden: { $error }

# Warum eine 3MF-Datei kein Bild hat; der Schalter zwischen Bild und Quelltext.
preview-3d-3mf-no-zip = kein zip-Archiv: { $error }
preview-3d-3mf-no-model = das Paket enthält kein 3D-Modell
preview-3d-3mf-too-large = das Modell ist größer als { $bytes } Bytes
preview-3d-3mf-unread = das Modell ließ sich nicht lesen: { $error }
preview-3d-3mf-encoding = das Modell ist nicht in UTF-8 geschrieben
preview-3d-3mf-xml = das Modell ist kein gültiges XML: { $error }
preview-3d-3mf-no-element = dem Modell fehlt das Element „model“
preview-3d-rendered = Gerendert

preview-3d-file-too-large = das 3D-Modell ist größer als 1 GiB
preview-3d-not-a-model = das ist kein 3D-Modell, das diese Vorschau darstellen kann

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-3d-name = 3D-Modell-Vorschau
