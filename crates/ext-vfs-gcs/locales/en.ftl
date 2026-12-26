# ext-vfs-gcs — English, the fallback language.

gcs-google-cloud-storage = Google Cloud Storage
gcs-project = Project
gcs-service-account-key-json-or-its = Service account key
gcs-key-note = The key's JSON, or the path of its file.
gcs-endpoint-empty-for-google = Endpoint
gcs-endpoint-note = Empty for Google.
gcs-files-live-in-a-bucket = Files live inside a bucket
gcs-buckets-come-from-the-console = Buckets are created in the provider's console
gcs-projects-come-from-the-side-panel = Projects are added in the side panel

# The connection test (specs/s3-connection.md Part 3).
gcs-test-reachable = The host is reachable
gcs-test-credentials = The credentials are accepted
gcs-test-list-buckets = The project's buckets can be listed
gcs-test-timeout = No answer within { $seconds } seconds.
gcs-test-key-file = The key file { $path } could not be read: { $error }

# What is wrong with a connection's own settings.
gcs-no-project = connection { $name } has no project
gcs-key-file = key file { $path }: { $error }
gcs-endpoint-invalid = endpoint { $endpoint }: { $error }
gcs-key-not-json = the service account key is not the JSON of one: { $error }
gcs-key-not-pem = the private key is not PEM: { $error }
gcs-key-not-rsa = the private key is not an RSA PKCS#8 key: { $error }
gcs-clock-before-1970 = the clock is before 1970

# Signing in at Google's token endpoint.
gcs-token-no-answer = the token endpoint did not answer: { $error }
gcs-token-refused = the token endpoint refused the service account ({ $status }): { $answer }

gcs-upload-ended = the upload ended without a word

# The plugin itself, in the Extensions dialogue and the settings.
plugin-vfs-gcs-name = Google Cloud Storage
plugin-vfs-gcs-description = Browse Google Cloud Storage projects as folders. Buckets appear at the root; copy and move inside one project run server-side.
