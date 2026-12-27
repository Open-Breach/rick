# ext-ssh — Deutsch. Anrede: du.

ssh-menu = SSH
ssh-open-console-here = Konsole hier öffnen
ssh-open-in-external-terminal = Im externen Terminal öffnen
ssh-identity-file-passphrase = Passphrase des Schlüssels
ssh-identity-file-passphrase-note = Für die Identitätsdatei, falls sie eine hat.
ssh-hosts-from-ssh-config = Hosts aus ~/.ssh/config
ssh-close-idle-connections-after-minutes = Unbenutzte Verbindungen schließen nach (Minuten)
ssh-preview-size-cap-for-whole-file = Größengrenze für Vorschauen ganzer Dateien (MiB)
ssh-ssh = SSH
ssh-host-name = Hostname
ssh-port = Port
ssh-user = Benutzer
ssh-default-directory = Startordner
ssh-identity-file = Identitätsdatei
ssh-jump-host = Jump-Host
ssh-password = Passwort
ssh-remember-password-in-the-os-keychain = Passwort merken
ssh-remember-password-note = Im Schlüsselbund dieses Systems.
ssh-preview-size-cap-mib-0-for = Größengrenze für Vorschauen
ssh-preview-size-cap-note = In MiB. 0 für die Vorgabe.
ssh-always-preview = Vorschau immer anzeigen
ssh-always-preview-note = Keine Größengrenze auf diesem Host.
ssh-no-subfolder-search-yet = Die Suche in Unterordnern gibt es über SSH noch nicht
ssh-hosts-come-from-the-side-panel = Hosts werden in der Seitenleiste hinzugefügt

# Die Fragen zum Host-Schlüssel. $host ist der Alias mit Adresse und Port.
ssh-cancel = Abbrechen
ssh-host-key-unknown = Unbekannter Host-Schlüssel
ssh-host-key-unknown-text =
    { $host } steht nicht in { $file }.

    Schlüsseltyp: { $kind }
    SHA256-Fingerabdruck: { $fingerprint }

    „Vertrauen und speichern“ trägt den Schlüssel in known_hosts ein; „Einmal vertrauen“ verbindet, ohne ihn zu speichern.
ssh-trust-and-save = Vertrauen und speichern
ssh-trust-once = Einmal vertrauen
ssh-host-key-changed = Host-Schlüssel geändert
ssh-host-key-changed-text =
    WARNUNG: Der Host-Schlüssel von { $host } hat sich geändert.

    Gespeicherter Schlüssel (Zeile { $line } von { $file }): { $kind } { $saved }
    Angebotener Schlüssel: { $kind } { $offered }

    Jemand könnte die Verbindung abhören, oder der Schlüssel des Hosts wurde ersetzt. Brich ab, außer du weißt, dass der Schlüssel geändert wurde.
ssh-connect-once = Einmal verbinden
ssh-replace-saved-key = Gespeicherten Schlüssel ersetzen…
ssh-replace-question = Gespeicherten Host-Schlüssel ersetzen?
ssh-replace-text = Zeile { $line } von { $file } wird durch den { $kind }-Schlüssel { $fingerprint } ersetzt.
ssh-replace = Ersetzen

# Warum eine Verbindung wegen des Host-Schlüssels abgelehnt wurde.
ssh-known-hosts-unread = { $file } konnte nicht gelesen werden: { $error }
ssh-host-key-revoked = der { $kind }-Host-Schlüssel { $fingerprint } von { $host } ist in Zeile { $line } von { $file } als widerrufen eingetragen
ssh-host-key-unknown-unasked = der Host-Schlüssel von { $host } steht nicht in { $file }, und niemand kann gefragt werden
ssh-host-key-not-trusted = dem Host-Schlüssel von { $host } wurde nicht vertraut
ssh-host-key-changed-unasked = der Host-Schlüssel von { $host } hat sich geändert (in Zeile { $line } von { $file } steht ein anderer), und niemand kann gefragt werden
ssh-changed-key-not-accepted = der geänderte Host-Schlüssel von { $host } wurde nicht akzeptiert

# Die Fragen nach Passphrase und Passwort.
ssh-passphrase-title = Passphrase für { $file }
ssh-passphrase-text = Die Identitätsdatei für { $host } ist verschlüsselt. Gib ihre Passphrase ein.
ssh-host-asks = { $host } fragt
ssh-password-title = Passwort für { $user }@{ $host }
ssh-password-text = { $alias } ({ $host }:{ $port }) fragt nach dem Passwort von { $user }.

# Was an einer Verbindung scheiterte.
ssh-reached-through = { $host } (erreicht über { $hops })
ssh-no-answer = { $label }: { $host }:{ $port } hat nicht rechtzeitig geantwortet
ssh-no-tunnel = { $alias }: kein Tunnel zu { $host }:{ $port }: { $error }
ssh-jump-loop = ProxyJump führt im Kreis zurück zu { $host }: { $chain }
ssh-jump-host-failed = Jump-Host { $host }: { $error }
ssh-no-user = { $host }: kein Benutzername; trag ihn als User in ~/.ssh/config oder in den Verbindungseinstellungen des Hosts ein
ssh-no-such-host = es gibt keinen Host namens { $alias }
ssh-refused = { $host }:{ $port } hat jede Anmeldung von { $user } abgelehnt: { $methods }
ssh-method-agent = Agent
ssh-method-identity-files = Identitätsdateien
ssh-method-password = Passwort
ssh-command-failed = der Befehl endete mit Status { $status }
ssh-no-stat = auf dem Rechner gibt es kein stat, das das SSH-Plugin kennt; es geht nur mit Unix-artigen Systemen
ssh-upload-channel-gone = der Kanal für das Hochladen ist nicht mehr da

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-ssh-name = SSH
plugin-ssh-description = Zeigt entfernte Rechner über SSH als Ordner: die Hosts aus ~/.ssh/config und deine eigenen im Abschnitt „Netzwerk“, mit einer Konsole auf dem Host.
plugin-ssh-connection = SSH-Server
