# ext-preview-archive — Deutsch. Anrede: du.

preview-archive-file-info = Dateiinfo

# Die Zeilen der Dateiinfo
preview-archive-name = Name
preview-archive-format = Format
preview-archive-entry-count = Einträge
preview-archive-file-count = Dateien
preview-archive-folder-count = Ordner
preview-archive-uncompressed = Entpackt
preview-archive-compressed = Gepackt
preview-archive-ratio = Verhältnis
preview-archive-size = Größe
preview-archive-encrypted = Verschlüsselt
preview-archive-encrypted-list = die Dateiliste selbst
preview-archive-solid = Solides Archiv
preview-archive-yes = Ja
preview-archive-shown = Angezeigt
preview-archive-first-entries = { $count ->
    [one] der erste Eintrag
   *[other] die ersten { $count } Einträge
}
preview-archive-preview = Vorschau
preview-archive-library-not-found = { $name } nicht gefunden
preview-archive-comment = Kommentar
preview-archive-layout = Aufbau
preview-archive-volume-label = Datenträgername
preview-archive-publisher = Herausgeber
preview-archive-created = Erstellt
preview-archive-names = Namen
preview-archive-names-primary = ISO 9660, Rock Ridge wo vorhanden
preview-archive-raw-disk-image = Raw-Datenträgerabbild

# Die Statuszeile und die Zeile über der Liste. $shown ist die Zahl, wie sie
# geschrieben wird, „256+“, wo die Liste gekürzt wurde.
preview-archive-entries = { $count ->
    [one] { $shown } Eintrag
   *[other] { $shown } Einträge
}
preview-archive-status-encrypted = verschlüsselt
preview-archive-list-needs-a-password = Verschlüsseltes Archiv: Die Dateiliste braucht ein Passwort
preview-archive-files = { $count ->
    [one] { $count } Datei
   *[other] { $count } Dateien
}
preview-archive-folders = { $count ->
    [one] { $count } Ordner
   *[other] { $count } Ordner
}
preview-archive-size-compressed = ({ $size } gepackt)
preview-archive-count-encrypted = { $count } verschlüsselt
preview-archive-first-entries-shown = { $count ->
    [one] der erste Eintrag angezeigt
   *[other] die ersten { $count } Einträge angezeigt
}

# In der Liste als Text
preview-archive-entry-encrypted = (verschlüsselt)
preview-archive-and-more = … und { $count } weitere

preview-archive-too-large = das Archiv liegt auf einem anderen Rechner und ist größer als 256 MiB
preview-archive-not-an-archive = das ist kein Archiv, das diese Vorschau auflisten kann
preview-archive-damaged = das Archiv ist beschädigt, unvollständig oder von unbekannter Art

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-preview-archive-name = Archiv-Vorschau
plugin-preview-archive-description = Listet auf, was in Archiven und Datenträgerabbildern steckt, in zip, der tar-Familie, 7z, RAR, ISO und anderen, ohne sie zu entpacken oder einzuhängen.
