# ext-vfs-s3 — Deutsch. Anrede: du.

s3-s3 = S3
s3-endpoint-empty-for-aws = Endpunkt
s3-region = Region
s3-access-key = Zugriffsschlüssel
s3-secret-key = Geheimer Schlüssel
s3-buckets = Buckets
s3-buckets-note = Namen, durch Kommas getrennt. Leer zeigt alle Buckets.
s3-path-style-addressing = Bucket im Pfad statt im Hostnamen
s3-files-live-in-a-bucket = Dateien liegen in einem Bucket
s3-buckets-come-from-the-console = Buckets werden in der Konsole des Anbieters angelegt
s3-accounts-come-from-the-side-panel = Konten werden in der Seitenleiste hinzugefügt

# Was eine Ablehnung sagt; $code ist der Fehlercode des Dienstes.
s3-error-list-buckets-denied = Dieser Schlüssel darf Buckets nicht auflisten. Trag die Namen der Buckets im Feld „Buckets“ der Verbindung ein. ({ $code })
s3-error-access-denied = Der Zugriff auf diesen Bucket oder dieses Objekt wurde verweigert. ({ $code })
s3-error-invalid-access-key = Der Zugriffsschlüssel ist nicht bekannt. ({ $code })
s3-error-signature = Die Signatur wurde abgelehnt, meist wegen eines falschen geheimen Schlüssels. ({ $code })
s3-error-no-such-bucket = Den Bucket gibt es nicht; prüfe den Namen. ({ $code })
s3-error-other = { $code } ({ $status }): { $message }
s3-error-http = HTTP { $status }: { $message }

# Der am Endpunkt erkannte Anbieter.
s3-provider-aws = Amazon S3
s3-provider-r2 = Cloudflare R2
s3-provider-b2 = Backblaze B2
s3-provider-wasabi = Wasabi
s3-provider-spaces = DigitalOcean Spaces
s3-provider-scaleway = Scaleway
s3-provider-ovh = OVHcloud
s3-provider-gcs = Google Cloud Storage (S3-kompatibel)

# Der Verbindungstest.
s3-test-reachable = Der Host ist erreichbar
s3-test-credentials = Die Zugangsdaten werden akzeptiert
s3-test-list-buckets = Der Schlüssel darf Buckets auflisten
s3-test-buckets = Jeder unter „Buckets“ genannte Bucket lässt sich öffnen
s3-test-bucket = Der Bucket { $name } lässt sich öffnen
s3-test-timeout = Keine Antwort innerhalb von { $seconds ->
    [one] einer Sekunde
   *[other] { $seconds } Sekunden
}.
s3-test-list-denied-info = Dieser Schlüssel darf Buckets nicht auflisten. Die Verbindung zeigt die im Feld „Buckets“ genannten. ({ $code })
s3-test-no-secret = Der geheime Schlüssel fehlt.

# Was an den Angaben der Verbindung nicht stimmt.
s3-no-secret-in-keychain = zur Verbindung { $name } liegt kein geheimer Schlüssel im Schlüsselbund
s3-no-access-key = die Verbindung { $name } hat keinen Zugriffsschlüssel
s3-endpoint-invalid = Endpunkt { $endpoint }: { $error }
s3-endpoint-no-host = der Endpunkt { $endpoint } nennt keinen Host
s3-bucket-as-host = Bucket { $bucket } als Hostname: { $error }

# Ein Hochladen, das nicht ganz ankam.
s3-upload-short = { $key }: Der Dienst hat { $kept } von { $sent } Bytes aus { $parts ->
    [one] einem Teil
   *[other] { $parts } Teilen
} behalten ({ $list })
s3-upload-ended = das Hochladen endete ohne Rückmeldung
s3-too-many-parts = ein Objekt hat höchstens 10.000 Teile

# Das Plugin selbst, unter Erweiterungen und in den Einstellungen.
plugin-vfs-s3-name = S3
plugin-vfs-s3-description = Zeigt Amazon S3 und S3-kompatible Speicher als Ordner. Ganz oben stehen die Buckets; innerhalb eines Kontos kopiert und verschiebt der Server selbst.
