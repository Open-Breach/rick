# ext-vfs-gcs — Deutsch. Anrede: du.

gcs-google-cloud-storage = Google Cloud Storage
gcs-project = Projekt
gcs-service-account-key-json-or-its = Schlüssel des Dienstkontos
gcs-key-note = Das JSON des Schlüssels oder der Pfad seiner Datei.
gcs-endpoint-empty-for-google = Endpunkt
gcs-endpoint-note = Leer für Google.
gcs-files-live-in-a-bucket = Dateien liegen in einem Bucket
gcs-buckets-come-from-the-console = Buckets werden in der Konsole des Anbieters angelegt
gcs-projects-come-from-the-side-panel = Projekte werden in der Seitenleiste hinzugefügt

# Der Verbindungstest.
gcs-test-reachable = Der Host ist erreichbar
gcs-test-credentials = Die Zugangsdaten werden akzeptiert
gcs-test-list-buckets = Die Buckets des Projekts lassen sich auflisten
gcs-test-timeout = Keine Antwort innerhalb von { $seconds ->
    [one] einer Sekunde
   *[other] { $seconds } Sekunden
}.
gcs-test-key-file = Die Schlüsseldatei { $path } konnte nicht gelesen werden: { $error }

# Was an den Angaben der Verbindung nicht stimmt.
gcs-no-project = die Verbindung { $name } hat kein Projekt
gcs-key-file = Schlüsseldatei { $path }: { $error }
gcs-endpoint-invalid = Endpunkt { $endpoint }: { $error }
gcs-key-not-json = der Schlüssel des Dienstkontos ist nicht das JSON eines solchen: { $error }
gcs-key-not-pem = der private Schlüssel ist kein PEM: { $error }
gcs-key-not-rsa = der private Schlüssel ist kein RSA-Schlüssel im Format PKCS#8: { $error }
gcs-clock-before-1970 = die Uhr steht vor 1970

# Die Anmeldung am Token-Endpunkt von Google.
gcs-token-no-answer = der Token-Endpunkt hat nicht geantwortet: { $error }
gcs-token-refused = der Token-Endpunkt hat das Dienstkonto abgelehnt ({ $status }): { $answer }

gcs-upload-ended = das Hochladen endete ohne Rückmeldung

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-vfs-gcs-name = Google Cloud Storage
plugin-vfs-gcs-description = Zeigt Projekte von Google Cloud Storage als Ordner. Ganz oben stehen die Buckets; innerhalb eines Projekts kopiert und verschiebt der Server selbst.
