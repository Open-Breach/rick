# ext-vfs-azure — Deutsch. Anrede: du.

azure-azure-blob = Azure Blob
azure-storage-account = Speicherkonto
azure-account-key = Kontoschlüssel
azure-endpoint-empty-for-azure = Endpunkt
azure-endpoint-note = Leer für Azure.
azure-files-live-in-a-container = Dateien liegen in einem Container
azure-accounts-come-from-the-side-panel = Konten werden in der Seitenleiste hinzugefügt
azure-container-name-length = Ein Containername ist 3 bis 63 Zeichen lang
azure-container-name-characters = Ein Containername besteht nur aus Kleinbuchstaben, Ziffern und Bindestrichen
azure-container-name-edges = Ein Containername beginnt und endet mit einem Buchstaben oder einer Ziffer
azure-container-name-hyphens = Ein Containername hat keine zwei Bindestriche hintereinander

# Der Verbindungstest.
azure-test-reachable = Der Host ist erreichbar
azure-test-credentials = Die Zugangsdaten werden akzeptiert
azure-test-list-containers = Die Container des Kontos lassen sich auflisten
azure-test-timeout = Keine Antwort innerhalb von { $seconds ->
    [one] einer Sekunde
   *[other] { $seconds } Sekunden
}.
azure-test-no-key = Der Kontoschlüssel fehlt.

# Was an den Angaben der Verbindung nicht stimmt.
azure-no-key-in-keychain = zur Verbindung { $name } liegt kein Kontoschlüssel im Schlüsselbund
azure-no-account = die Verbindung { $name } hat kein Speicherkonto
azure-key-not-base64 = der Kontoschlüssel ist kein Base64: { $error }
azure-endpoint-invalid = Endpunkt { $endpoint }: { $error }

# Ein Kopieren oder Hochladen, das nicht fertig wurde; $status ist das Wort
# des Dienstes.
azure-copy-ended = das Kopieren von { $name } endete mit „{ $status }“
azure-upload-ended = das Hochladen endete ohne Rückmeldung

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-vfs-azure-name = Azure Blob
plugin-vfs-azure-description = Zeigt Konten von Azure Blob Storage als Ordner. Ganz oben stehen die Container; innerhalb eines Kontos kopiert und verschiebt der Server selbst.
