# ext-installer — Deutsch: die Aktionen der Kontextmenüs; was fehlt, erscheint auf Englisch.

installer-install-as-application = Als Anwendung installieren…
installer-run = Ausführen
installer-fuse2-title = Dieses AppImage braucht FUSE 2
installer-fuse2-text =
    Dieses AppImage nutzt die ältere AppImage-Laufzeit; sie braucht die Bibliothek libfuse.so.2, um ihr Abbild zu öffnen. Die Bibliothek ist auf diesem System nicht installiert, und Rick installiert nichts von sich aus.

    Installieren Sie sie mit der Paketverwaltung Ihrer Distribution:

    Debian und Ubuntu:        sudo apt install libfuse2
    Ubuntu 24.04 und neuer:   sudo apt install libfuse2t64
    Fedora:                   sudo dnf install fuse-libs
    Arch:                     sudo pacman -S fuse2

    Mehr in der AppImage-Dokumentation zu FUSE:
    { $link }
installer-installed-apps = Installierte Anwendungen…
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
