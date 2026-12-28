# ext-installer — Deutsch. Anrede: du.

installer-install-as-application = Als Anwendung installieren…
installer-run = Ausführen
installer-fuse2-title = Dieses AppImage braucht FUSE 2
installer-fuse2-text =
    Dieses AppImage nutzt die ältere AppImage-Laufzeit; sie braucht die Bibliothek libfuse.so.2, um ihr Abbild zu öffnen. Die Bibliothek ist auf diesem System nicht installiert, und Rick installiert nichts von sich aus.

    Installiere sie mit der Paketverwaltung deiner Distribution:

    Debian und Ubuntu:        sudo apt install libfuse2
    Ubuntu 24.04 und neuer:   sudo apt install libfuse2t64
    Fedora:                   sudo dnf install fuse-libs
    Arch:                     sudo pacman -S fuse2

    Mehr in der AppImage-Dokumentation zu FUSE:
    { $link }
installer-installed-apps = Installierte Anwendungen…
view-apps = Anwendungen
installer-open-install-folder = Installationsordner öffnen
installer-launch = Starten
installer-update-from-archive = Aus Archiv aktualisieren…
installer-revert-to-previous-version = Zur vorigen Version zurückkehren
installer-edit-launcher = Starter bearbeiten…
installer-uninstall = Deinstallieren…
installer-repair = Reparieren
installer-forget = Vergessen
installer-remove-staging-folder = Zwischenordner entfernen
installer-no-previous-version-is-kept = keine vorige Version aufbewahrt
installer-nothing-to-repair = nichts zu reparieren
installer-reinstall = Neu installieren
installer-install-for = Installieren für
installer-just-me = Nur mich
installer-all-users = Alle Benutzer
installer-what-rick-will-do = Was Rick tun wird
installer-advanced-options = Erweiterte Optionen
installer-advanced-summary = Kategorie, StartupWMClass, Befehle, PATH-Variable, SHA-256, Überschreiben, Downgrade
installer-commands-to-link = Zu verknüpfende Befehle
installer-version-hint = z. B. 2026.2.4.1
installer-version-missing = Die Version konnte nicht aus dem Archiv gelesen werden — bitte eingeben.
installer-version-missing-appimage = Die Version konnte nicht aus dem AppImage gelesen werden — bitte eingeben.
installer-archive-note = Archiv: { $name }
installer-appimage-note = AppImage: { $name }
installer-no-icon-generated = Kein Symbol gefunden · erzeugt
installer-overwrite-command-links-and-desktop-entries = Befehle und Starter-Einträge ersetzen, die im Weg sind
installer-menu = Installer
installer-version = Version
installer-kind = Art
installer-scope = Installiert für
installer-state = Zustand
installer-commands = Befehle
installer-installed-app = Installierte Anwendung
installer-update = Aktualisieren
installer-install = Installieren
installer-name = Name
installer-app-id = App-ID
installer-main-executable = Hauptprogramm
installer-icon = Symbol
installer-icon-file = Symboldatei
installer-images = Bilder
installer-category-gui = Kategorie (GUI)
installer-startupwmclass-gui = StartupWMClass (GUI)
installer-commands-cli = Befehle (Kommandozeile)
installer-variable-path-mode = Variable (PATH-Modus)
installer-expected-sha-256 = Erwartete SHA-256
installer-this-is-an-update-of = Dies ist eine Aktualisierung von…
installer-allow-downgrade = Downgrade erlauben
installer-category = Kategorie
installer-startupwmclass = StartupWMClass
installer-uninstall-2 = Deinstallieren

# Der Installationsdialog
installer-reading-archive = Archiv wird gelesen…
installer-reading-appimage = AppImage wird gelesen…
installer-install-title = { $name } als Anwendung installieren
installer-update-title = { $name } { $old } ist installiert — auf { $version } aktualisieren?
installer-update-title-no-version = { $name } { $old } ist installiert — auf eine neue Version aktualisieren?
installer-name-hint = Der Name im Starter
installer-app-id-hint = kleinbuchstaben-mit-bindestrichen
installer-gui-application = GUI-Anwendung
installer-command-line-tool = Kommandozeilenprogramm
installer-choose-one = (bitte wählen)
installer-no-program-found = (kein Programm gefunden)
installer-no-icon = (keines)
installer-icon-scalable = skalierbar
installer-link-command = Befehl { $name } verknüpfen → current/{ $target }
installer-main-executable-to-pick = <Hauptprogramm>
installer-more-commands = { $count ->
    [one] Ein weiterer Befehl in bin/ wird nicht verknüpft; der PATH-Modus nimmt alle in den PATH auf
   *[other] { $count } weitere Befehle in bin/ werden nicht verknüpft; der PATH-Modus nimmt alle in den PATH auf
}
installer-startupwmclass-hint = später unter „Installierte Anwendungen“ änderbar
installer-symlinks-in = Symbolische Verknüpfungen in { $dir }
installer-bin-folder-on-path = Den Ordner bin in den PATH neuer Shells aufnehmen
installer-variable-hint = JAVA_HOME, zeigt auf den Versionsordner
installer-expected-sha-256-hint = optional; die Prüfsumme, die der Hersteller veröffentlicht
installer-new-install = Neue Installation
installer-category-utility = Dienstprogramme
installer-category-development = Entwicklung
installer-category-network = Netzwerk
installer-category-office = Büro
installer-category-graphics = Grafik
installer-category-audiovideo = Audio und Video
installer-category-game = Spiele
installer-category-education = Bildung
installer-category-science = Wissenschaft
installer-category-settings = Einstellungen
installer-category-system = System

# Was Rick tun wird
installer-copied-as-it-is = { $name }, wird unverändert kopiert; nichts darin wird ausgeführt
installer-unsafe-entries = { $count ->
    [one] ein Eintrag mit unsicherem Pfad wird ausgelassen
   *[other] { $count } Einträge mit unsicheren Pfaden werden ausgelassen
}
installer-no-program = das Archiv enthält kein Programm, das auf diesem Rechner läuft
installer-mode-new = neue Installation
installer-mode-update = Aktualisierung: { $name } { $old } ist installiert und wird auf { $version } aktualisiert
installer-older-version = { $name } { $old } ist installiert und { $version } ist älter; zum Fortfahren „Downgrade erlauben“ ankreuzen
installer-name-empty = der Name ist leer
installer-app-id-invalid = die App-ID „{ $id }“ darf nur aus Kleinbuchstaben, Ziffern und Bindestrichen bestehen
installer-version-invalid = die Version „{ $version }“ eignet sich nicht als Ordnername
installer-none-chosen = keines gewählt
installer-pick-main-executable = bitte das Hauptprogramm wählen
installer-tick-to-replace = Kreuze „{ $option }“ an, um das zu ersetzen.
installer-tick-or-untick = Kreuze „{ $option }“ an, um das zu ersetzen, oder wähle „Befehl { $name } verknüpfen“ ab, um ohne diesen Befehl zu installieren.
installer-tick-in-the-dialog = Kreuze im Dialog „{ $option }“ an, um das zu ersetzen.
installer-entry-of-the-appimage = der des AppImage, mit Exec und Icon über current
installer-entry-of-the-vendor = der des Herstellers, mit Exec und Icon über current
installer-entry-generated = erzeugt
installer-icon-into-theme = { $path } → hicolor-Thema als { $id }
installer-icon-none = keines
installer-not-on-your-path = { $dir } ist nicht in deinem PATH; Rick ändert keine Shell-Profile
installer-adds-to-path = { $file } nimmt { $folder } in den PATH neuer Shells auf
installer-not-a-variable-name = „{ $name }“ ist kein Variablenname
installer-verified-before-extraction = wird vor dem Entpacken geprüft
installer-sha-256-invalid = die erwartete SHA-256 besteht aus 64 Hexadezimalziffern
installer-script-not-run = { $script } liegt im Archiv und wird nicht ausgeführt
installer-needs-an-emulator = { $problem }; zum Starten ist ein Emulator nötig
installer-fuse2-warning = Dieses AppImage braucht FUSE 2: Die Bibliothek libfuse.so.2 ist nicht installiert. Debian und Ubuntu: sudo apt install libfuse2 (libfuse2t64 ab Ubuntu 24.04); Fedora: sudo dnf install fuse-libs; Arch: sudo pacman -S fuse2. Siehe { $link }

# Was im Weg ist
installer-way-unreadable = etwas, das Rick nicht lesen kann
installer-way-link = eine Verknüpfung auf { $target }
installer-way-dangling-link = eine Verknüpfung auf { $target }, deren Ziel es nicht mehr gibt
installer-way-folder = ein Ordner
installer-way-program = ein Programm oder Skript ({ $size })
installer-way-file = eine Datei ({ $size })
installer-bytes = { $count ->
    [one] 1 Byte
   *[other] { $count } Bytes
}
installer-machine-type = Maschinentyp { $number }
installer-unknown-machine = unbekannt

# Vorgänge
installer-job-install = { $name } { $version } installieren
installer-job-update = { $name } auf { $version } aktualisieren
installer-job-revert = { $name } auf { $version } zurücksetzen
installer-job-uninstall = { $name } deinstallieren
installer-job-repair = { $name } reparieren
installer-checking = { $name } wird geprüft
installer-copying = { $name } wird kopiert
installer-extracting = { $name } wird entpackt
installer-installing = { $name } { $version } wird installiert
installer-done-installed = { $name } { $version } wurde installiert.
installer-done-updated = { $name } wurde auf { $version } aktualisiert.
installer-done-script = { $script } aus dem Archiv wurde nicht ausgeführt; führe es selbst aus, falls die Anwendung es braucht.
installer-done-library = Diese Anwendung braucht { $library }, das nicht installiert ist.
installer-done-left-out = { $count ->
    [one] Ein Eintrag wurde ausgelassen:
   *[other] { $count } Einträge wurden ausgelassen:
}
installer-done-resumed = Die beim letzten Mal entpackten Dateien wurden verwendet.
installer-done-new-shells = Die PATH-Änderung gilt für neue Shells.
installer-skipped-unsafe-path = der Pfad ist absolut oder führt aus dem Ordner hinaus
installer-skipped-behind-a-link = liegt hinter einer Verknüpfung, die aus dem Ordner der Anwendung hinausführt
installer-skipped-twice = steht doppelt im Archiv
installer-skipped-no-target = eine Verknüpfung ohne Ziel
installer-skipped-link-outside = eine Verknüpfung auf { $target }, außerhalb des Ordners der Anwendung
installer-skipped-link-outside-by-another = eine Verknüpfung, die über eine andere aus dem Ordner der Anwendung hinausführt
installer-skipped-hard-link-outside = eine harte Verknüpfung auf etwas außerhalb des Ordners der Anwendung
installer-skipped-special = eine Gerätedatei, ein FIFO oder ein anderer besonderer Eintrag

# Installierte Anwendungen
installer-view = Installierte Anwendungen
installer-unfinished = { $id } ({ $version }, unvollständig)
installer-orphaned-staging-folder = verwaister Zwischenordner
installer-kind-command-line-tool = Kommandozeilenprogramm
installer-user-space = nur mich
installer-system-wide = alle Benutzer
installer-folder-on-path = { $folder } im PATH
installer-folder = Ordner
installer-source = Quelle
installer-previous-version = Vorige Version
installer-state-ok = in Ordnung
installer-problem-version = Versionsordner fehlt
installer-problem-current = Verknüpfung current führt ins Leere
installer-problem-main-executable = Hauptprogramm fehlt
installer-problem-entry = Desktop-Eintrag fehlt
installer-problem-icon = Symbol fehlt
installer-problem-symlink = Verknüpfung { $name } defekt
installer-update-from-archive-title = { $name } aus Archiv aktualisieren
installer-edit-launcher-title = Starter von { $name } bearbeiten
installer-save = Speichern
installer-icon-file-hint = Pfad einer PNG- oder SVG-Datei, die das Symbol ersetzt
installer-window-class-hint = die Fensterklasse, sobald die Anwendung einmal lief
installer-uninstall-question = { $name } { $version } deinstallieren? Entfernt wird genau das:
installer-uninstall-data-stays = Eigene Einstellungen und Daten der Anwendung, etwa unter ~/.config und ~/.local/share, bleiben unberührt.
installer-uninstall-profile-line = Dies ist die letzte Anwendung im PATH-Modus: Auch die Zeile, die Rick in ~/.profile eingefügt hat, wird entfernt.
installer-left-in-place = Nicht entfernt, weil das, was jetzt dort liegt, nicht von Rick stammt:
installer-forget-question = { $name } vergessen? Nur der Installationseintrag wird gelöscht; die Dateien bleiben, wo sie sind.
installer-remove-staging-question = { $folder } entfernen? Der Ordner ist von einer abgebrochenen Installation von { $id } { $version } übrig geblieben.
installer-repair-version = zur aufbewahrten Version wechseln
installer-repair-current = Verknüpfung current neu anlegen
installer-repair-main-executable = das Hauptprogramm fehlt; eine Neuinstallation ist nötig
installer-repair-entry = Desktop-Eintrag neu schreiben
installer-repair-icon = Symbol erneut kopieren
installer-repair-symlink = Verknüpfung { $name } neu anlegen
installer-repaired = Repariert: { $done }
installer-repaired-version = zur aufbewahrten Version { $version } gewechselt
installer-repaired-current = Verknüpfung current
installer-repaired-entry = Desktop-Eintrag
installer-repaired-icon = Symbol
installer-repaired-symlink = Verknüpfung { $name }
installer-no-version-left = von { $name } ist kein Versionsordner mehr da; „Vergessen“ entfernt den Installationseintrag

# Fehler
installer-error-source = Dieses Archiv enthält Quellcode und muss erst kompiliert werden; Rick kann es nicht installieren.
installer-error-architecture = das Hauptprogramm ist für { $found } gebaut; dieser Rechner ist { $running }
installer-error-appimage-architecture = dieses AppImage ist für { $found } gebaut; dieser Rechner ist { $running }
installer-error-checksum = die SHA-256 des Archivs ist { $actual }, nicht wie erwartet { $expected }
installer-error-disk-full = nicht genug freier Platz in { $at }: Entpackt braucht das Archiv { $needed }, frei sind { $free }
installer-error-storage-full = der Datenträger ist voll
installer-error-corrupt = das Archiv ist beschädigt oder keines, das Rick lesen kann: { $reason }
installer-corrupt-misnamed = die Datei heißt wie ein { $format }-Archiv, beginnt aber nicht wie eines
installer-corrupt-no-archive = kein tar- oder zip-Archiv
installer-corrupt-too-many = mehr als { $count } Einträge
installer-corrupt-larger = entpackt ist das Archiv weit größer, als es angibt
installer-error-folder-grew = der Ordner { $folder } ist gewachsen, während Rick daraus kopiert wurde; schließe, was hineinschreibt, und versuche es noch einmal
installer-error-collision = { $what } ist schon belegt, und zwar nicht von Rick: { $holder }. { $fix }
installer-error-running = { $name } läuft; beende die Anwendung und starte die Aktualisierung erneut (das Entpackte bleibt erhalten)
installer-error-no-main-executable = das Hauptprogramm { $name } ist im Archiv nicht als ELF-Programm vorhanden
installer-error-system-unavailable = für systemweite Installationen ist das Hilfsprogramm rick-install-helper mit erhöhten Rechten nötig, das in dieser Version nicht enthalten ist
installer-error-unsupported = auf dieser Plattform nicht unterstützt
installer-error-no-record = kein Installationseintrag für { $name }
installer-error-no-previous = von { $name } ist keine vorige Version vorhanden, zu der du zurückkehren könntest
installer-error-not-a-program = diese Datei heißt wie ein AppImage, ist aber kein Programm: Sie hat keinen ELF-Header
installer-source-kinds = die Datei muss ein Archiv (tar, auch mit gz, xz, bz2 oder zst, oder zip) oder ein AppImage sein
installer-archive-not-a-file = das Archiv muss eine Datei sein
installer-no-rick-in-folder = im Ordner muss das Programm rick liegen
installer-select-one-source = ein tar- oder zip-Archiv oder ein AppImage auf einem lokalen Datenträger auswählen
installer-select-one-appimage = ein AppImage auf einem lokalen Datenträger auswählen
installer-no-desktop-entry = die Anwendung hat keinen Desktop-Eintrag, über den sie sich starten lässt; „Reparieren“ schreibt einen
installer-gio-failed = gio launch ist fehlgeschlagen ({ $status })
installer-gio-missing = gio ist nicht installiert; es startet Anwendungen über ihren Desktop-Eintrag
installer-use-uninstall = eine installierte Anwendung entfernst du mit „Deinstallieren“

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-installer-name = Installer
plugin-installer-description = Installiert ein tar- oder zip-Archiv oder ein AppImage als Anwendung unter ~/.local/opt, mit Starter-Eintrag, Symbol und Befehlen, und aktualisiert, repariert und deinstalliert sie oder kehrt zur vorigen Version zurück; startet ein AppImage auch ohne Installation. Nur unter Linux.
