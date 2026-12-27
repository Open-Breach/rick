# ext-action-compress — Deutsch. Anrede: du.

compress-menu = Komprimieren
compress-compress = Komprimieren
compress-compress-to = Komprimieren nach…
compress-extract-here = Hier entpacken
compress-extract-to-folder = In Ordner entpacken
compress-extract-to = Entpacken nach…
compress-select-what-to-compress-first = zuerst auswählen, was komprimiert werden soll
compress-extract = Entpacken
compress-archive-name = Archivname
compress-format = Format
compress-into = Zielordner
compress-left-out = { $count ->
    [one] Alles bis auf einen Eintrag wurde entpackt: { $items }
   *[other] Alles bis auf { $count } Einträge wurde entpackt: { $items }
}
compress-left-out-more = { $items }; und { $count } weitere
compress-left-out-outside = { $path } (eine Verknüpfung führt aus dem Ordner hinaus)
compress-left-out-hard-link = { $path } (eine harte Verknüpfung auf etwas, das nicht entpackt wurde)
compress-items = { $count } Elemente
compress-what = { $what } komprimieren
compress-extract-what = { $what } entpacken
compress-archive-name-hint = ohne die Endung
compress-archive-name-missing = dem Archiv einen Namen geben
compress-local-only = Archive lassen sich nur auf einem lokalen Datenträger erstellen und entpacken
compress-no-such-format = dieses Format gibt es nicht
compress-folder-missing = den Ordner angeben, in den entpackt werden soll

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-action-compress-name = Komprimieren und entpacken
plugin-action-compress-description = Komprimiert die Auswahl in zip, tar.gz, tar.zst, 7z und andere Archive und entpackt ein Archiv hier, in einen eigenen Ordner oder in einen Ordner deiner Wahl.
