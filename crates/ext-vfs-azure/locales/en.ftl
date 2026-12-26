# ext-vfs-azure — English, the fallback language.

azure-azure-blob = Azure Blob
azure-storage-account = Storage account
azure-account-key = Account key
azure-endpoint-empty-for-azure = Endpoint
azure-endpoint-note = Empty for Azure.
azure-files-live-in-a-container = Files live inside a container
azure-accounts-come-from-the-side-panel = Accounts are added in the side panel
azure-container-name-length = A container name is 3 to 63 characters long
azure-container-name-characters = A container name has lowercase letters, digits and hyphens only
azure-container-name-edges = A container name starts and ends with a letter or a digit
azure-container-name-hyphens = A container name has no two hyphens in a row

# The connection test (specs/s3-connection.md Part 3).
azure-test-reachable = The host is reachable
azure-test-credentials = The credentials are accepted
azure-test-list-containers = The account's containers can be listed
azure-test-timeout = No answer within { $seconds } seconds.
azure-test-no-key = The account key is missing.

# What is wrong with a connection's own settings.
azure-no-key-in-keychain = connection { $name } has no account key in the keychain
azure-no-account = connection { $name } has no storage account
azure-key-not-base64 = the account key is not base64: { $error }
azure-endpoint-invalid = endpoint { $endpoint }: { $error }

# A copy or an upload that did not finish; $status is the service's word.
azure-copy-ended = the copy of { $name } ended { $status }
azure-upload-ended = the upload ended without a word

# The plugin itself, in the Extensions dialogue and the settings.
plugin-vfs-azure-name = Azure Blob
plugin-vfs-azure-description = Browse Azure Blob Storage accounts as folders. Containers appear at the root; copy and move inside one account run server-side.
