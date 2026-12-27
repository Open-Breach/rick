//! The hosts: the user's OpenSSH configuration merged with Rick's own,
//! and the plugin's settings.
//!
//! The configuration hosts come from `~/.ssh/config` ([`config`]), re-read
//! when the file's modification time changes, by those who may wait for a
//! file ([`Hosts::fresh`]); the rest take them as last read. Rick's own are the
//! connections the application hands the connector (`[[connections]]`
//! tables of `rick.toml` with `provider = "ssh"`), whose fields are the
//! host editor's ([`field`]). A Rick host with the alias of a configuration
//! host hides it. The settings (`ssh.toml`, which Rick reads) say
//! whether the configuration is read at all, how long an idle connection
//! stays open and the preview size cap.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use ext::Text;
use ext::{Connection, ConnectionSchema, Field, SettingsStore, Value};
use types::Error;

use crate::config::{self, ConfigHost, Env, Hop, IdentityAgent};

/// The field keys of the host editor and the `[[connections]]` table.
pub mod field {
    /// The host name or address.
    pub const HOST: &str = "host";
    /// The port, 22 by default.
    pub const PORT: &str = "port";
    /// The user name; the local user when empty.
    pub const USER: &str = "user";
    /// The remote folder the host opens at; the remote home when empty.
    pub const DEFAULT_DIR: &str = "default_dir";
    /// An OpenSSH private key file, tried before the default ones.
    pub const IDENTITY_FILE: &str = "identity_file";
    /// The alias of the host to jump through, Rick-defined or from the
    /// configuration; empty for none.
    pub const JUMP: &str = "jump";
    /// Whether a password typed into the prompt is kept in the keychain.
    pub const REMEMBER_PASSWORD: &str = "remember_password";
    /// The preview size cap for this host in MiB; 0 for the setting's.
    pub const PREVIEW_CAP: &str = "preview_size_cap_mib";
    /// *Always preview*: whole-file previews on this host ignore the cap.
    pub const PREVIEW_ALWAYS: &str = "preview_always";
    /// The password, in the keychain.
    pub const PASSWORD: &str = "password";
    /// The passphrase of the identity file, in the keychain.
    pub const PASSPHRASE: &str = "passphrase";
}

/// The keys of `ssh.toml`, the settings the plugin declares.
pub mod setting {
    /// Whether `~/.ssh/config` is read.
    pub const READ_OPENSSH_CONFIG: &str = "read_openssh_config";
    /// Minutes an idle connection stays open.
    pub const IDLE_TIMEOUT_MINUTES: &str = "idle_timeout_minutes";
    /// The size above which a whole-file preview asks first, in MiB.
    pub const PREVIEW_CAP_MIB: &str = "preview_size_cap_mib";
}

/// The plugin's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Whether the OpenSSH configuration's hosts are listed.
    pub read_openssh_config: bool,
    /// How long a connection without a channel stays open.
    pub idle_timeout: Duration,
    /// The default preview size cap in bytes.
    pub preview_cap: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            read_openssh_config: true,
            idle_timeout: Duration::from_mins(10),
            preview_cap: 4 * 1024 * 1024,
        }
    }
}

impl Settings {
    /// What `store` holds; a value that is missing takes its default.
    fn of(store: &dyn SettingsStore) -> Self {
        let number = |key| match store.get(crate::ID, key) {
            Some(Value::Integer(number)) => u64::try_from(number).ok(),
            _ => None,
        };
        let mut settings = Self::default();
        if let Some(Value::Check(on)) = store.get(crate::ID, setting::READ_OPENSSH_CONFIG) {
            settings.read_openssh_config = on;
        }
        if let Some(minutes) = number(setting::IDLE_TIMEOUT_MINUTES) {
            settings.idle_timeout = Duration::from_secs(minutes.saturating_mul(60));
        }
        if let Some(mib) = number(setting::PREVIEW_CAP_MIB) {
            settings.preview_cap = mib.saturating_mul(1024 * 1024);
        }
        settings
    }
}

/// Where a host comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `~/.ssh/config`: read-only in Rick.
    Config,
    /// Rick's own list: editable from the Network section.
    Rick,
}

/// One host, from either source, with what a connection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// The alias: the row's name and the first component of its locations.
    pub alias: String,
    /// The host name or address connected to.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The user; the local user when `None`.
    pub user: Option<String>,
    /// The remote folder the host opens at; the remote home when `None`.
    pub default_dir: Option<String>,
    /// The identity files to try before the default `~/.ssh/id_*` set.
    pub identity_files: Vec<PathBuf>,
    /// The agent to use, when the configuration says.
    pub identity_agent: Option<IdentityAgent>,
    /// The hops to jump through, in order.
    pub jump: Vec<Hop>,
    /// Where it comes from.
    pub source: Source,
    /// Whether a password typed into the prompt is kept in the keychain.
    pub remember_password: bool,
    /// The preview size cap for this host, when it overrides the setting.
    pub preview_cap: Option<u64>,
    /// *Always preview*: the cap does not apply on this host.
    pub preview_always: bool,
}

impl Host {
    /// The host as a configuration entry describes it.
    fn from_config(entry: &ConfigHost) -> Self {
        Self {
            alias: entry.alias.clone(),
            host: entry.host().to_owned(),
            port: entry.port.unwrap_or(22),
            user: entry.user.clone(),
            default_dir: None,
            identity_files: entry.identity_files.clone(),
            identity_agent: entry.identity_agent.clone(),
            jump: entry.proxy_jump.iter().map(|h| Hop::parse(h)).collect(),
            source: Source::Config,
            remember_password: false,
            preview_always: false,
            preview_cap: None,
        }
    }

    /// Takes the preview switches of a Rick entry that carries no host
    /// name: Rick's own settings for a host of `~/.ssh/config`, which the
    /// cap message and the row's menu write for a host Rick cannot edit.
    fn overlay(&mut self, connection: &Connection) {
        if connection.get(field::PREVIEW_ALWAYS) == Some("true") {
            self.preview_always = true;
        }
        if let Some(cap) = connection
            .get(field::PREVIEW_CAP)
            .and_then(|c| c.parse::<u64>().ok())
            .filter(|c| *c > 0)
        {
            self.preview_cap = Some(cap.saturating_mul(1024 * 1024));
        }
    }

    /// The host as a Rick connection describes it; `None` without a host
    /// name.
    fn from_connection(connection: &Connection, env: &Env) -> Option<Self> {
        let host = connection.get(field::HOST)?.to_owned();
        let port = connection
            .get(field::PORT)
            .and_then(|p| p.parse().ok())
            .unwrap_or(22);
        let identity_files = connection
            .get(field::IDENTITY_FILE)
            .map_or_default(|f| vec![expand_home(f, env)]);
        let jump = connection.get(field::JUMP).map_or_default(|j| {
            j.split(',')
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(Hop::parse)
                .collect()
        });
        let preview_cap = connection
            .get(field::PREVIEW_CAP)
            .and_then(|c| c.parse::<u64>().ok())
            .filter(|c| *c > 0)
            .map(|mib| mib.saturating_mul(1024 * 1024));
        Some(Self {
            alias: connection.name.clone(),
            host,
            port,
            user: connection.get(field::USER).map(str::to_owned),
            default_dir: connection.get(field::DEFAULT_DIR).map(str::to_owned),
            identity_files,
            identity_agent: None,
            jump,
            source: Source::Rick,
            remember_password: connection.get(field::REMEMBER_PASSWORD) == Some("true"),
            preview_always: connection.get(field::PREVIEW_ALWAYS) == Some("true"),
            preview_cap,
        })
    }

    /// The `ssh` command line that reaches this host from a terminal:
    /// `ssh <alias>` for a configuration host, which `ssh` resolves itself;
    /// the explicit form for a Rick host.
    #[must_use]
    pub fn ssh_command(&self) -> Vec<String> {
        let mut words = vec!["ssh".to_owned()];
        if self.source == Source::Config {
            words.push(self.alias.clone());
            return words;
        }
        if self.port != 22 {
            words.push("-p".to_owned());
            words.push(self.port.to_string());
        }
        for file in &self.identity_files {
            words.push("-i".to_owned());
            words.push(file.to_string_lossy().into_owned());
        }
        if !self.jump.is_empty() {
            words.push("-J".to_owned());
            words.push(
                self.jump
                    .iter()
                    .map(|hop| {
                        let mut text = String::new();
                        if let Some(user) = &hop.user {
                            text.push_str(user);
                            text.push('@');
                        }
                        text.push_str(&hop.host);
                        if let Some(port) = hop.port {
                            text.push(':');
                            text.push_str(&port.to_string());
                        }
                        text
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        match &self.user {
            Some(user) => words.push(format!("{user}@{}", self.host)),
            None => words.push(self.host.clone()),
        }
        words
    }
}

/// `~` and `~/x` as the home directory.
fn expand_home(value: &str, env: &Env) -> PathBuf {
    if value == "~" {
        env.home.clone()
    } else if let Some(rest) = value.strip_prefix("~/") {
        env.home.join(rest)
    } else {
        PathBuf::from(value)
    }
}

/// The local user name, from the environment.
fn local_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

/// The configuration file as last read, with the modification time it
/// had.
#[derive(Debug, Default)]
struct ConfigCache {
    modified: Option<SystemTime>,
    hosts: Vec<ConfigHost>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The host list: the configuration's hosts and Rick's, with the settings.
pub struct Hosts {
    /// What Rick lends the plugin: the keychain, the terminal, the folders.
    services: Arc<dyn ext::Host>,
    /// The user's home directory.
    home: PathBuf,
    /// Rick's settings; the defaults hold without them.
    settings: Option<Arc<dyn SettingsStore>>,
    rick: Mutex<Vec<Connection>>,
    config: Mutex<ConfigCache>,
    /// Held while the configuration is read.
    reading: Mutex<()>,
    /// Whether it will be read soon anyway.
    soon: AtomicBool,
}

impl std::fmt::Debug for Hosts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hosts")
            .field("rick", &lock(&self.rick).len())
            .field("config", &lock(&self.config).hosts.len())
            .finish_non_exhaustive()
    }
}

impl Hosts {
    /// An empty list over `services`, whose home holds `~/.ssh/config`,
    /// with the plugin's settings from `settings`. The configuration is not
    /// read yet.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when Rick lends no home directory.
    pub fn new(
        services: Arc<dyn ext::Host>,
        settings: Option<Arc<dyn SettingsStore>>,
    ) -> Result<Self, Error> {
        Ok(Self {
            home: services.home_dir()?,
            settings,
            services,
            rick: Mutex::new(Vec::new()),
            config: Mutex::new(ConfigCache::default()),
            reading: Mutex::new(()),
            soon: AtomicBool::new(false),
        })
    }

    /// What Rick lends the plugin: the keychain, the terminal.
    #[must_use]
    pub fn services(&self) -> &Arc<dyn ext::Host> {
        &self.services
    }

    /// The user's home directory.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The token environment: the home directory and the local user.
    #[must_use]
    pub fn env(&self) -> Env {
        Env {
            home: self.home.clone(),
            user: local_user(),
        }
    }

    /// `~/.ssh/config`.
    #[must_use]
    pub fn config_path(&self) -> PathBuf {
        self.home.join(".ssh").join("config")
    }

    /// `~/.ssh/known_hosts`.
    #[must_use]
    pub fn known_hosts_path(&self) -> PathBuf {
        self.home.join(".ssh").join("known_hosts")
    }

    /// The settings, as Rick holds them now.
    #[must_use]
    pub fn settings(&self) -> Settings {
        let store = self.settings.as_deref();
        store.map_or_else(Settings::default, Settings::of)
    }

    /// Replaces Rick's own hosts with the connections the application
    /// keeps.
    pub fn update(&self, connections: Vec<Connection>) {
        *lock(&self.rick) = connections;
    }

    /// The configuration's hosts as last read; none when the setting says
    /// not to read it. It waits for no file: [`read_config`](Self::read_config)
    /// does.
    #[must_use]
    pub fn config_hosts(&self) -> Vec<ConfigHost> {
        if !self.settings().read_openssh_config {
            return Vec::new();
        }
        lock(&self.config).hosts.clone()
    }

    /// Reads the configuration again when the file changed on disk, and not
    /// at all when the setting says so. For the blocking pool.
    pub fn read_config(&self) {
        if !self.settings().read_openssh_config {
            return;
        }
        // One reader at a time; whoever wants the hosts waits for none.
        let _reading = lock(&self.reading);
        let path = self.config_path();
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if modified.is_some() && lock(&self.config).modified == modified {
            return;
        }
        let hosts = config::load(&path, &self.env());
        *lock(&self.config) = ConfigCache { modified, hosts };
    }

    /// [`read_config`](Self::read_config) for whoever can wait: a listing
    /// and a connection know the configuration as it is now.
    pub async fn fresh(self: &Arc<Self>) -> &Self {
        let hosts = Arc::clone(self);
        let read = ext::runtime::handle().spawn_blocking(move || hosts.read_config());
        if let Err(error) = read.await {
            tracing::warn!(%error, "the SSH configuration was not read");
        }
        self
    }

    /// [`read_config`](Self::read_config) for whoever cannot, and takes the
    /// hosts as last read: the next one to ask has them as they are now.
    pub fn read_config_soon(self: &Arc<Self>) {
        if self.soon.swap(true, Ordering::AcqRel) {
            return;
        }
        let hosts = Arc::clone(self);
        ext::runtime::handle().spawn_blocking(move || {
            hosts.soon.store(false, Ordering::Release);
            hosts.read_config();
        });
    }

    /// Every host, Rick's first in the order the settings hold them, then
    /// the configuration's in file order, an alias listed once. A Rick
    /// entry without a host name is no host of its own: it carries Rick's
    /// preview switches for the configuration host of its alias.
    #[must_use]
    pub fn all(&self) -> Vec<Host> {
        let env = self.env();
        let config = self.config_hosts();
        let rick = lock(&self.rick);
        let mut hosts: Vec<Host> = rick
            .iter()
            .filter_map(|c| Host::from_connection(c, &env))
            .collect();
        for entry in config {
            if !hosts.iter().any(|h| h.alias == entry.alias) {
                let mut host = Host::from_config(&entry);
                if let Some(overlay) = rick
                    .iter()
                    .find(|c| c.name == entry.alias && c.get(field::HOST).is_none())
                {
                    host.overlay(overlay);
                }
                hosts.push(host);
            }
        }
        hosts
    }

    /// The host called `alias`, if any.
    #[must_use]
    pub fn get(&self, alias: &str) -> Option<Host> {
        self.all().into_iter().find(|h| h.alias == alias)
    }

    /// The host a `ProxyJump` hop names: the host of that alias with the
    /// hop's user and port over it, or a host made from the hop alone.
    #[must_use]
    pub fn hop_host(&self, hop: &Hop) -> Host {
        let mut host = self.get(&hop.host).unwrap_or_else(|| Host {
            alias: hop.host.clone(),
            host: hop.host.clone(),
            port: 22,
            user: None,
            default_dir: None,
            identity_files: Vec::new(),
            identity_agent: None,
            jump: Vec::new(),
            source: Source::Config,
            remember_password: false,
            preview_always: false,
            preview_cap: None,
        });
        if let Some(user) = &hop.user {
            host.user = Some(user.clone());
        }
        if let Some(port) = hop.port {
            host.port = port;
        }
        host
    }

    /// The fields of the host editor, with the jump host chosen from the
    /// hosts known right now.
    #[must_use]
    pub fn schema(&self) -> ConnectionSchema {
        let mut jumps: Vec<String> = vec![String::new()];
        jumps.extend(self.all().into_iter().map(|h| h.alias));
        ConnectionSchema {
            title: Text("ssh-ssh"),
            fields: vec![
                Field::text(field::HOST, Text("ssh-host-name"), "", "").required(),
                Field::integer(field::PORT, Text("ssh-port"), 22, 1, 65535),
                Field::text(field::USER, Text("ssh-user"), "", ""),
                Field::text(field::DEFAULT_DIR, Text("ssh-default-directory"), "", ""),
                Field::file(
                    field::IDENTITY_FILE,
                    Text("ssh-identity-file"),
                    "",
                    Vec::new(),
                ),
                Field::choice(field::JUMP, Text("ssh-jump-host"), jumps, 0),
                Field::secret(field::PASSWORD, Text("ssh-password")),
                Field::check(
                    field::REMEMBER_PASSWORD,
                    Text("ssh-remember-password-in-the-os-keychain"),
                    false,
                ),
                Field::integer(
                    field::PREVIEW_CAP,
                    Text("ssh-preview-size-cap-mib-0-for"),
                    0,
                    0,
                    1_000_000,
                ),
                Field::check(field::PREVIEW_ALWAYS, Text("ssh-always-preview"), false),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use platform::{ConfigDir as _, Fake};

    use super::*;

    fn rick(name: &str, fields: &[(&str, &str)]) -> Connection {
        Connection {
            name: name.into(),
            settings: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn rick_hosts_and_config_hosts_merge_with_rick_first() {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let ssh = fake.home_dir().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            ssh.join("config"),
            "Host nas\n  HostName 10.0.0.2\n  User serge\nHost bastion\n  Port 2200\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let hosts =
            Hosts::new(platform::lend(fake.clone()), None).unwrap_or_else(|e| panic!("{e}"));
        hosts.read_config();
        assert_eq!(
            hosts.all().iter().map(|h| &h.alias).collect::<Vec<_>>(),
            ["nas", "bastion"]
        );
        hosts.update(vec![
            rick(
                "prod-db",
                &[
                    ("host", "10.0.3.12"),
                    ("user", "ops"),
                    ("jump", "bastion"),
                    ("default_dir", "/srv"),
                    ("identity_file", "~/.ssh/id_prod"),
                    ("remember_password", "true"),
                    ("preview_size_cap_mib", "1"),
                    ("preview_always", "true"),
                ],
            ),
            rick("nas", &[("host", "192.168.1.20"), ("port", "2222")]),
            rick("broken", &[("user", "nobody")]),
            // Rick's preview switches for a host of the configuration.
            rick(
                "bastion",
                &[("preview_always", "true"), ("preview_size_cap_mib", "2")],
            ),
        ]);
        let all = hosts.all();
        let aliases: Vec<&str> = all.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(
            aliases,
            ["prod-db", "nas", "bastion"],
            "a Rick host hides the config host of its alias; one without a host is no host"
        );
        let db = &all[0];
        assert_eq!(db.source, Source::Rick);
        assert_eq!(db.jump, [Hop::parse("bastion")]);
        assert_eq!(db.default_dir.as_deref(), Some("/srv"));
        assert_eq!(db.identity_files, [fake.home_dir().join(".ssh/id_prod")]);
        assert!(db.remember_password);
        assert_eq!(db.preview_cap, Some(1024 * 1024));
        assert!(db.preview_always);
        assert_eq!(
            db.ssh_command(),
            [
                "ssh",
                "-i",
                &fake.home_dir().join(".ssh/id_prod").to_string_lossy(),
                "-J",
                "bastion",
                "ops@10.0.3.12"
            ]
        );
        let nas = &all[1];
        assert_eq!(nas.port, 2222);
        assert_eq!(nas.user, None);
        assert!(!nas.preview_always);
        assert_eq!(nas.ssh_command(), ["ssh", "-p", "2222", "192.168.1.20"]);
        let bastion = &all[2];
        assert_eq!(bastion.source, Source::Config);
        assert_eq!(bastion.ssh_command(), ["ssh", "bastion"]);
        assert!(bastion.preview_always, "Rick's switch for a config host");
        assert_eq!(bastion.preview_cap, Some(2 * 1024 * 1024));
        let hop = hosts.hop_host(&Hop::parse("ops@bastion:2201"));
        assert_eq!(
            (hop.alias.as_str(), hop.user.as_deref(), hop.port),
            ("bastion", Some("ops"), 2201)
        );
        let unknown = hosts.hop_host(&Hop::parse("jump.example.com"));
        assert_eq!(unknown.host, "jump.example.com");
        assert_eq!(unknown.port, 22);

        // The schema offers the known aliases as jump hosts.
        let schema = hosts.schema();
        assert_eq!(schema.title.key(), "ssh-ssh");
        assert!(matches!(
            schema.field("jump").map(|f| &f.kind),
            Some(ext::FieldKind::Choice { options, .. })
                if options == &["", "prod-db", "nas", "bastion"]
        ));
        assert_eq!(schema.secret_fields().collect::<Vec<_>>(), ["password"]);

        // The config file is re-read when it changes.
        std::fs::write(ssh.join("config"), "Host other\n").unwrap_or_else(|e| panic!("{e}"));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2);
        std::fs::File::options()
            .write(true)
            .open(ssh.join("config"))
            .and_then(|f| f.set_modified(later))
            .unwrap_or_else(|e| panic!("{e}"));
        hosts.read_config();
        assert_eq!(
            hosts.all().iter().map(|h| &h.alias).collect::<Vec<_>>(),
            ["prod-db", "nas", "other"]
        );
    }

    /// The interface calls these on its own thread, and the home directory
    /// may be on a network that hangs.
    #[test]
    fn what_the_interface_asks_waits_for_no_file() {
        use ext::{Connector as _, Provider as _};
        use types::Location;
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let config = fake.home_dir().join(".ssh").join("config");
        std::fs::create_dir_all(fake.home_dir().join(".ssh")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&config, "Host nas\n").unwrap_or_else(|e| panic!("{e}"));
        let hosts = Hosts::new(platform::lend(fake), None).map_or_else(|e| panic!("{e}"), Arc::new);
        let pool = crate::connection::Pool::new(Arc::clone(&hosts), None);
        let connector = crate::connection::SshConnector::new(Arc::clone(&pool));
        let provider = crate::provider::SshProvider::new(pool);
        ext::runtime::block_on(hosts.fresh());

        // Another file, and a reader that does not come back from it.
        std::fs::write(&config, "Host another\n").unwrap_or_else(|e| panic!("{e}"));
        let later = SystemTime::now() + Duration::from_secs(2);
        std::fs::File::options()
            .write(true)
            .open(&config)
            .and_then(|file| file.set_modified(later))
            .unwrap_or_else(|e| panic!("{e}"));
        let reading = lock(&hosts.reading);
        let jumps = || {
            let schema = connector.schema();
            match schema.field(field::JUMP).map(|f| f.kind.clone()) {
                Some(ext::FieldKind::Choice { options, .. }) => options,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(jumps(), ["", "nas"]);
        connector.update(vec![rick("box", &[("host", "192.0.2.1")])]);
        assert_eq!(jumps(), ["", "box", "nas"]);
        let nas = Location::new(crate::PROVIDER_ID, "/nas/x");
        assert!(provider.source_properties(&nas).preview_cap.is_some());

        // The dialogue asked for the file, so a later one knows it.
        drop(reading);
        let start = std::time::Instant::now();
        while jumps() != ["", "box", "another"] {
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}", jumps());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Rick's settings, which know those of one plugin.
    #[derive(Default)]
    struct Holds(Mutex<BTreeMap<String, Value>>);

    impl SettingsStore for Holds {
        fn get(&self, ext: types::ExtId, key: &str) -> Option<Value> {
            assert_eq!(ext, crate::ID);
            lock(&self.0).get(key).cloned()
        }
        fn set(&self, _: types::ExtId, key: &str, value: Value) -> Result<(), Error> {
            lock(&self.0).insert(key.to_owned(), value);
            Ok(())
        }
    }

    #[test]
    fn settings_are_ricks_with_defaults() {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let config = fake.home_dir().join(".ssh").join("config");
        std::fs::create_dir_all(fake.home_dir().join(".ssh")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(config, "Host hidden\n").unwrap_or_else(|e| panic!("{e}"));
        let store = Arc::new(Holds::default());
        let hosts =
            Hosts::new(platform::lend(fake), Some(store.clone())).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(hosts.settings(), Settings::default());
        let set = |key, value| {
            let set = store.set(crate::ID, key, value);
            set.unwrap_or_else(|e| panic!("{e}"));
        };
        set(setting::READ_OPENSSH_CONFIG, Value::Check(false));
        set(setting::IDLE_TIMEOUT_MINUTES, Value::Integer(3));
        set(setting::PREVIEW_CAP_MIB, Value::Integer(1));
        let settings = hosts.settings();
        assert!(!settings.read_openssh_config);
        assert_eq!(settings.idle_timeout, Duration::from_mins(3));
        assert_eq!(settings.preview_cap, 1024 * 1024);
        hosts.read_config();
        assert_eq!(lock(&hosts.config).hosts, [], "the file is not read then");
        set(setting::READ_OPENSSH_CONFIG, Value::Check(true));
        hosts.read_config();
        assert_eq!(hosts.config_hosts().len(), 1);
        // One that was read before the setting was turned off is not listed.
        set(setting::READ_OPENSSH_CONFIG, Value::Check(false));
        assert_eq!(hosts.config_hosts(), []);
        // Values of another kind and numbers below nothing.
        set(setting::IDLE_TIMEOUT_MINUTES, Value::Integer(-1));
        set(setting::PREVIEW_CAP_MIB, Value::Text("1".into()));
        set(setting::READ_OPENSSH_CONFIG, Value::Integer(0));
        assert_eq!(hosts.settings(), Settings::default());
    }
}
