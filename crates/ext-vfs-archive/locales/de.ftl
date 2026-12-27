# ext-vfs-archive — Deutsch. Anrede: du.

vfs-archive-sevenzip-library = 7-Zip-Bibliothek (7z.so / 7z.dll) für Datenträgerabbilder
vfs-archive-name-taken = im Archiv gibt es schon einen Eintrag mit diesem Namen
vfs-archive-no-root = das Stammverzeichnis kann nicht komprimiert werden
vfs-archive-not-created = Archive in diesem Format lassen sich nicht erstellen
vfs-archive-one-file-not-several = eine komprimierte Datei enthält genau eine Datei; nimm für mehrere ein Archiv
vfs-archive-one-file-not-a-folder = eine komprimierte Datei enthält genau eine Datei; nimm für einen Ordner ein Archiv
vfs-archive-path-leaves = der Pfad eines Eintrags führt aus dem Ordner hinaus, in den entpackt wird
vfs-archive-not-an-archive = kein Archiv

# Die 7-Zip-Bibliothek hinter den Datenträgerabbildern: die Meldung, wenn sie
# fehlt, und was der Vorschaubereich dazu sagt.
vfs-archive-library-name = 7-Zip-Bibliothek
vfs-archive-library-missing = Die 7-Zip-Bibliothek ({ $file }) ist nicht installiert oder liegt nicht dort, wo Rick sucht. Sie liest Datenträgerabbilder (VHD, VHDX, VMDK, VDI, QCOW2, DMG, raw) und die Dateisysteme darin. So kommt sie auf den Rechner: { $hint }. Oder trag in { $settings } unter `{ $setting }` ihren Pfad ein. Gesucht in: { $looked }
vfs-archive-library-detail = Sie liest Datenträgerabbilder (VHD, VHDX, VMDK, VDI, QCOW2, DMG, raw) und die Dateisysteme darin. Gesucht wurde { $file }: { $looked }
vfs-archive-library-not-loaded = Gefunden, aber nicht geladen: { $errors }
vfs-archive-install-linux = das Paket 7zip installieren (`sudo apt install 7zip`, `sudo dnf install 7zip`), das 7z.so unter /usr/lib/7zip ablegt, oder 7z.so aus den 7-Zip-Quellen von https://7-zip.org bauen
vfs-archive-install-macos = 7z.so aus den 7-Zip-Quellen von https://7-zip.org bauen (`make -f ../../cmpl_mac_arm64.mak` in CPP/7zip/Bundles/Format7zF) oder p7zip mit Homebrew installieren
vfs-archive-install-windows = 7-Zip von https://7-zip.org installieren, das 7z.dll in C:\Program Files\7-Zip ablegt
vfs-archive-no-handler = die 7-Zip-Bibliothek unter { $path } kann das Format { $handler } nicht lesen
vfs-archive-no-file-system = keine Partitionstabelle und kein Dateisystem, das die 7-Zip-Bibliothek kennt
vfs-archive-extract-failed = 7-Zip: Entpacken fehlgeschlagen: { $reason }
vfs-archive-result-method = das Verfahren wird nicht unterstützt
vfs-archive-result-data = die Daten sind beschädigt
vfs-archive-result-crc = die Prüfsumme (CRC) stimmt nicht
vfs-archive-result-unavailable = die Daten sind nicht verfügbar
vfs-archive-result-end = die Daten enden zu früh
vfs-archive-result-after-end = nach dem Ende stehen noch Daten
vfs-archive-result-headers = die Kopfdaten sind beschädigt
vfs-archive-result-password = das Passwort ist falsch
vfs-archive-result-unknown = unbekannter Fehler

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-vfs-archive-name = Archive
plugin-vfs-archive-description = Öffnet Archive und Datenträgerabbilder als Ordner: zip, die tar-Familie, 7z, RAR, ISO und andere; zip, tar und 7z lassen sich auch ändern.
