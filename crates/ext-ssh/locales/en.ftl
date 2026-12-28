# ext-ssh — English, the fallback language.

ssh-menu = SSH
ssh-open-console-here = Open console here
ssh-open-in-external-terminal = Open in external terminal
ssh-identity-file-passphrase = Key passphrase
ssh-identity-file-passphrase-note = For the identity file, when it has one.
ssh-hosts-from-ssh-config = Hosts from ~/.ssh/config
ssh-close-idle-connections-after-minutes = Close idle connections after (minutes)
ssh-preview-size-cap-for-whole-file = Preview size cap for whole-file previews (MiB)
ssh-ssh = SSH
ssh-host-name = Host name
ssh-port = Port
ssh-user = User
ssh-default-directory = Default directory
ssh-identity-file = Identity file
ssh-jump-host = Jump host
ssh-password = Password
ssh-remember-password-in-the-os-keychain = Remember password
ssh-remember-password-note = In the keychain of this system.
ssh-preview-size-cap-mib-0-for = Preview size cap
ssh-preview-size-cap-note = In MiB. 0 for the default.
ssh-always-preview = Always preview
ssh-always-preview-note = No size cap on this host.
ssh-no-subfolder-search-yet = Subfolder search is not available over SSH yet
ssh-hosts-come-from-the-side-panel = Hosts are added in the side panel

# The host key questions. $host is the alias with its address and port.
ssh-cancel = Cancel
ssh-host-key-unknown = Unknown host key
ssh-host-key-unknown-text =
    { $host } is not in { $file }.

    Key type: { $kind }
    SHA256 fingerprint: { $fingerprint }

    Trust and save adds the key to known_hosts; Trust once connects without saving it.
ssh-trust-and-save = Trust and save
ssh-trust-once = Trust once
ssh-host-key-changed = Host key changed
ssh-host-key-changed-text =
    WARNING: the host key of { $host } has changed.

    Saved key (line { $line } of { $file }): { $kind } { $saved }
    Offered key: { $kind } { $offered }

    Someone could be eavesdropping, or the host's key was replaced. Cancel unless you know the key changed.
ssh-connect-once = Connect once
ssh-replace-saved-key = Replace saved key…
ssh-replace-question = Replace the saved host key?
ssh-replace-text = Line { $line } of { $file } will be replaced with the { $kind } key { $fingerprint }.
ssh-replace = Replace

# Why a connection was refused over the host key.
ssh-known-hosts-unread = { $file } could not be read: { $error }
ssh-host-key-revoked = the { $kind } host key { $fingerprint } of { $host } is revoked at line { $line } of { $file }
ssh-host-key-unknown-unasked = the host key of { $host } is not in { $file } and nobody can be asked
ssh-host-key-not-trusted = the host key of { $host } was not trusted
ssh-host-key-changed-unasked = the host key of { $host } changed (line { $line } of { $file } holds another) and nobody can be asked
ssh-changed-key-not-accepted = the changed host key of { $host } was not accepted

# The passphrase and password questions.
ssh-passphrase-title = Passphrase for { $file }
ssh-passphrase-text = The identity file for { $host } is encrypted. Enter its passphrase.
ssh-host-asks = { $host } asks
ssh-password-title = Password for { $user }@{ $host }
ssh-password-text = { $alias } ({ $host }:{ $port }) asks for the password of { $user }.

# What went wrong with a connection.
ssh-reached-through = { $host } (reached through { $hops })
ssh-no-answer = { $label }: { $host }:{ $port } did not answer in time
ssh-no-tunnel = { $alias }: no tunnel to { $host }:{ $port }: { $error }
ssh-jump-loop = ProxyJump loops back to { $host }: { $chain }
ssh-jump-host-failed = jump host { $host }: { $error }
ssh-no-user = { $host }: no user name; set User in ~/.ssh/config or the host editor
ssh-no-such-host = no host called { $alias }
ssh-refused = { $host }:{ $port } refused every authentication of { $user }: { $methods }
ssh-method-agent = agent
ssh-method-identity-files = identity files
ssh-method-password = password
ssh-command-failed = the command exited with status { $status }
ssh-no-stat = the host has no stat the SSH plugin knows; Unix-like hosts only
ssh-upload-channel-gone = the upload channel is gone

# The plugin itself, in the Extensions dialogue and the settings.
plugin-ssh-name = SSH
plugin-ssh-description = Browses remote hosts over SSH as folders: the hosts of ~/.ssh/config and your own in the Network section, with a console on the host.
plugin-ssh-connection = SSH server
