//! The address of a network share, as the user types it, and what is asked
//! while the system connects to it.
//!
//! Rick mounts no network share itself (specs/engineering.md): an address
//! goes to the system, [`Volumes::connect_share`](crate::Volumes::connect_share),
//! which on Linux is `GVfs` through `gio mount`, on macOS the system's own
//! *mount volume* and on Windows the network provider of the UNC path.
//! What reaches a command is never the typed text but what this module
//! read out of it and wrote anew: a scheme of a fixed list, a host, a port
//! and path segments, each percent-encoded. A password in an address is
//! refused, so none ends up in a command line, a log or a history.
//!
//! ```
//! use platform::{AddressProblem, ShareAddress};
//!
//! let address = ShareAddress::parse(r"\\nas\projects\2026 plans").unwrap();
//! assert_eq!(address.uri(), "smb://nas/projects/2026%20plans");
//! assert_eq!(address.label(), "projects on nas");
//! assert_eq!(
//!     ShareAddress::parse("smb://me:secret@nas/projects"),
//!     Err(AddressProblem::Password)
//! );
//! ```

use std::fmt;

use crate::paths::{percent_decode, percent_encode};

/// The kinds of share an address can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShareScheme {
    /// Windows file sharing: `smb://` and `\\host\share`.
    Smb,
    /// An NFS export: `nfs://`.
    Nfs,
    /// `WebDAV` over HTTP: `dav://`.
    Dav,
    /// `WebDAV` over HTTPS: `davs://`.
    Davs,
}

impl ShareScheme {
    /// Every scheme that is accepted; no other reaches the system.
    pub const ALL: [Self; 4] = [Self::Smb, Self::Nfs, Self::Dav, Self::Davs];

    /// The scheme as an address spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Smb => "smb",
            Self::Nfs => "nfs",
            Self::Dav => "dav",
            Self::Davs => "davs",
        }
    }

    /// The port that goes without saying. NFS has none here: `GVfs` keeps
    /// the port of an NFS address, whichever it is, and drops these.
    const fn own_port(self) -> Option<u16> {
        match self {
            Self::Smb => Some(445),
            Self::Nfs => None,
            Self::Dav => Some(80),
            Self::Davs => Some(443),
        }
    }
}

/// Why a text is no address of a share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressProblem {
    /// There is no text.
    Empty,
    /// It is neither `\\host\share` nor one of the [`ShareScheme`]s.
    Scheme,
    /// The host is missing or is no host name, or the port is no port.
    Host,
    /// The address names a host and no share on it.
    Share,
    /// The address carries a password. The system asks for it instead.
    Password,
    /// A path that leads elsewhere (`..`) or holds a control character.
    Path,
}

impl fmt::Display for AddressProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "there is no address",
            Self::Scheme => "not an address of a network share",
            Self::Host => "the address names no valid host",
            Self::Share => "the address names no share on the host",
            Self::Password => "the address carries a password",
            Self::Path => "the path in the address is not valid",
        })
    }
}

impl std::error::Error for AddressProblem {}

/// The address of a network share, or of a folder on one, taken apart and
/// checked. There is no password in it, so it can be logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareAddress {
    /// How the share is reached.
    pub scheme: ShareScheme,
    /// The domain or workgroup of the user, for SMB.
    pub domain: Option<String>,
    /// The user to sign in as, when the address names one.
    pub user: Option<String>,
    /// The host: a name or an IP address, an IPv6 one in its brackets.
    pub host: String,
    /// The port, when it is not the scheme's own.
    pub port: Option<u16>,
    /// The path on the host, one name per folder, decoded; for SMB the
    /// first is the share.
    pub path: Vec<String>,
}

/// The longest user name, host or folder name that is taken.
const LONGEST: usize = 255;

impl ShareAddress {
    /// Whether `text` is written as the address of a share, valid or not:
    /// one of the schemes with `://` and, except on Windows, where it is a
    /// path of the system's own, `\\host\share`. What the path bar asks
    /// before it takes the text for a path.
    #[must_use]
    pub fn looks_like(text: &str) -> bool {
        let text = text.trim();
        scheme_of(text).is_some() || (!cfg!(windows) && text.starts_with(r"\\"))
    }

    /// Reads an address: `smb://host/share`, `nfs://host/export`,
    /// `dav://host/path`, `davs://host/path`, each with a user and a port
    /// if need be (`smb://DOMAIN;user@host:4455/share`), and the Windows
    /// spelling `\\host\share`, for which `//host/share` does too.
    ///
    /// # Errors
    ///
    /// The [`AddressProblem`]; it never repeats the text, which may hold a
    /// password.
    pub fn parse(text: &str) -> Result<Self, AddressProblem> {
        let text = text.trim();
        if text.is_empty() {
            return Err(AddressProblem::Empty);
        }
        let unc = text.starts_with(r"\\") || text.starts_with("//");
        let (scheme, rest) = if unc {
            (ShareScheme::Smb, text[2..].replace('\\', "/"))
        } else {
            let (scheme, rest) = scheme_of(text).ok_or(AddressProblem::Scheme)?;
            (scheme, rest.to_owned())
        };
        let (authority, path) = rest.split_once('/').unwrap_or((&rest, ""));
        let (login, host) = match authority.rsplit_once('@') {
            Some((login, host)) => (Some(login), host),
            None => (None, authority),
        };
        let (domain, user) = match login {
            // The user part of a URI ends at the colon, where a password
            // starts.
            Some(login) if login.contains(':') => return Err(AddressProblem::Password),
            Some(login) => split_user(login, scheme).ok_or(AddressProblem::Host)?,
            None => (None, None),
        };
        let (host, port) = split_port(host).ok_or(AddressProblem::Host)?;
        let port = port.filter(|port| Some(*port) != scheme.own_port());
        let path = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(|segment| {
                if unc {
                    Some(segment.to_owned())
                } else {
                    decoded(segment)
                }
            })
            .map(|segment| segment.filter(|s| is_name(s)))
            .collect::<Option<Vec<String>>>()
            .ok_or(AddressProblem::Path)?;
        if path.is_empty() && matches!(scheme, ShareScheme::Smb | ShareScheme::Nfs) {
            return Err(AddressProblem::Share);
        }
        Ok(Self {
            scheme,
            domain,
            user,
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }

    /// The address with `login` as its user, as a form's own field gives
    /// it: `user`, `DOMAIN\user` or, as an address has it, `DOMAIN;user`.
    /// An empty one leaves the address as it is.
    ///
    /// # Errors
    ///
    /// [`AddressProblem::Host`] for a name that is none.
    pub fn with_user(mut self, login: &str) -> Result<Self, AddressProblem> {
        let login = login.trim();
        if login.is_empty() {
            return Ok(self);
        }
        let (domain, user) = match login.split_once(['\\', ';']) {
            Some((domain, user)) => (Some(domain), user),
            None => (None, login),
        };
        if !is_name(user) || !domain.is_none_or(is_name) {
            return Err(AddressProblem::Host);
        }
        self.domain = domain.map(str::to_owned);
        self.user = Some(user.to_owned());
        Ok(self)
    }

    /// The address as a URI, written anew from its parts: the scheme, then
    /// everything the user gave percent-encoded. It starts with the scheme,
    /// so no command reads it as an option.
    #[must_use]
    pub fn uri(&self) -> String {
        self.uri_as(self.scheme.name())
    }

    /// [`uri`](Self::uri) under another scheme's name: macOS calls
    /// `WebDAV` `http`.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub(crate) fn uri_as(&self, scheme: &str) -> String {
        let mut uri = format!("{scheme}://");
        if let Some(user) = &self.user {
            if let Some(domain) = &self.domain {
                uri.push_str(&encoded(domain));
                uri.push(';');
            }
            uri.push_str(&encoded(user));
            uri.push('@');
        }
        uri.push_str(&self.host);
        if let Some(port) = self.port {
            uri.push(':');
            uri.push_str(&port.to_string());
        }
        for segment in &self.path {
            uri.push('/');
            uri.push_str(&encoded(segment));
        }
        uri
    }

    /// The path Windows knows the share by: `\\host\share\folder`, and for
    /// `WebDAV` the one of its own client, `\\host@SSL\DavWWWRoot\folder`.
    /// `None` where Windows has none: an NFS export, and SMB on a port of
    /// its own.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub(crate) fn unc(&self) -> Option<String> {
        let (host, root) = match (self.scheme, self.port) {
            (ShareScheme::Nfs, _) | (ShareScheme::Smb, Some(_)) => return None,
            (ShareScheme::Smb, None) => (self.host.clone(), ""),
            (ShareScheme::Dav, None) => (self.host.clone(), r"\DavWWWRoot"),
            (ShareScheme::Dav, Some(port)) => (format!("{}@{port}", self.host), r"\DavWWWRoot"),
            (ShareScheme::Davs, None) => (format!("{}@SSL", self.host), r"\DavWWWRoot"),
            (ShareScheme::Davs, Some(port)) => {
                (format!("{}@SSL@{port}", self.host), r"\DavWWWRoot")
            }
        };
        // Windows has no such characters in a name; `*` and `?` would be
        // wildcards, a colon a stream.
        let odd = |c: char| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*');
        if host.starts_with('[') || self.path.iter().any(|name| name.contains(odd)) {
            return None;
        }
        let mut path = format!(r"\\{host}{root}");
        for segment in &self.path {
            path.push('\\');
            path.push_str(segment);
        }
        Some(path)
    }

    /// The share's name for the user: `projects on nas`, or the host alone
    /// where the address has no path.
    #[must_use]
    pub fn label(&self) -> String {
        let name = match self.scheme {
            ShareScheme::Smb => self.path.first(),
            _ => self.path.last(),
        };
        label(name.map(String::as_str), &self.host)
    }
}

impl fmt::Display for ShareAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.uri())
    }
}

/// The name a share is listed under: `projects on nas`.
pub(crate) fn label(share: Option<&str>, host: &str) -> String {
    match share {
        Some(share) => format!("{share} on {host}"),
        None => host.to_owned(),
    }
}

/// The name of the connection Windows lists as `remote`, a UNC path, and
/// its kind: `\\nas\projects` is *projects on nas*. `None` for what holds no
/// files: the `IPC$` every host has.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn unc_label(remote: &str) -> Option<(String, &'static str)> {
    let mut parts = remote
        .strip_prefix(r"\\")?
        .split('\\')
        .filter(|part| !part.is_empty());
    let host = parts.next()?;
    let share = parts.next()?;
    if share.eq_ignore_ascii_case("IPC$") {
        return None;
    }
    let (name, at) = host.split_once('@').unwrap_or((host, ""));
    if !share.eq_ignore_ascii_case("DavWWWRoot") {
        return Some((label(Some(share), name), "smb"));
    }
    let secure = at.split('@').any(|part| part.eq_ignore_ascii_case("SSL"));
    Some((
        label(parts.next_back(), name),
        if secure { "davs" } else { "dav" },
    ))
}

/// The scheme of an address and what follows its `://`.
fn scheme_of(text: &str) -> Option<(ShareScheme, &str)> {
    let (name, rest) = text.split_once("://")?;
    ShareScheme::ALL
        .into_iter()
        .find(|scheme| scheme.name().eq_ignore_ascii_case(name))
        .map(|scheme| (scheme, rest))
}

/// The user of an address, for SMB with the domain in front of a
/// semicolon.
fn split_user(login: &str, scheme: ShareScheme) -> Option<(Option<String>, Option<String>)> {
    if login.is_empty() {
        return Some((None, None));
    }
    let (domain, user) = match login.split_once(';') {
        Some((domain, user)) if scheme == ShareScheme::Smb => (Some(decoded(domain)?), user),
        _ => (None, login),
    };
    let user = decoded(user)?;
    (is_name(&user) && domain.as_deref().is_none_or(is_name)).then_some((domain, Some(user)))
}

/// The host and the port of `text`: a name of letters, digits, dots,
/// hyphens and underscores that starts with none of the marks, or an IPv6
/// address in brackets.
fn split_port(text: &str) -> Option<(&str, Option<u16>)> {
    let end = if text.starts_with('[') {
        let end = text.find(']')?;
        text[1..end].parse::<std::net::Ipv6Addr>().ok()?;
        end + 1
    } else {
        let end = text.find(':').unwrap_or(text.len());
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_');
        let host = &text[..end];
        if !host.starts_with(char::is_alphanumeric) || !host.chars().all(plain) {
            return None;
        }
        end
    };
    let (host, rest) = text.split_at(end);
    if host.len() > LONGEST {
        return None;
    }
    if rest.is_empty() {
        return Some((host, None));
    }
    let port = rest.strip_prefix(':')?;
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse().ok().filter(|port| *port != 0)?;
    Some((host, Some(port)))
}

/// Whether `text` can be the name of a user or of one folder: not empty,
/// not `.` or `..`, and without a separator or a control character.
fn is_name(text: &str) -> bool {
    !matches!(text, "" | "." | "..")
        && text.len() <= LONGEST
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}

/// `text` percent-decoded; a `%` that starts no escape is one the user
/// typed and stays. `None` where the bytes are no text.
fn decoded(text: &str) -> Option<String> {
    match percent_decode(text) {
        Some(bytes) => String::from_utf8(bytes).ok(),
        None => Some(text.to_owned()),
    }
}

/// One name, percent-encoded.
fn encoded(name: &str) -> String {
    percent_encode(name.as_bytes())
}

/// What the system wants to know while it connects to a share, for a
/// platform where Rick has to ask it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareQuestion {
    /// The password of `user`, `None` where the system did not name one.
    Password {
        /// Whom the password is for.
        user: Option<String>,
        /// Whether an empty password connects as a guest: the address
        /// names no user.
        guest: bool,
        /// Whether the password given before was refused.
        again: bool,
    },
    /// A question with fixed answers, as the system words it: a
    /// certificate that is not trusted.
    Choice {
        /// The question.
        text: String,
        /// The answers.
        options: Vec<String>,
    },
}

/// The user's answer to a [`ShareQuestion`]. A password goes to the system
/// and nowhere else: it is not stored and not logged, and the debug text
/// does not show it.
#[derive(Clone, PartialEq, Eq)]
pub enum ShareAnswer {
    /// The password.
    Password(String),
    /// The index of the answer picked.
    Choice(usize),
}

impl fmt::Debug for ShareAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(_) => f.write_str("Password(…)"),
            Self::Choice(index) => f.debug_tuple("Choice").field(index).finish(),
        }
    }
}

/// Who answers a [`ShareQuestion`]: called on the thread that connects,
/// which waits. `None` when the user dismissed it, which ends the attempt.
pub type AskShare<'a> = dyn Fn(ShareQuestion) -> Option<ShareAnswer> + Send + Sync + 'a;

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> ShareAddress {
        ShareAddress::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn problem(text: &str) -> AddressProblem {
        match ShareAddress::parse(text) {
            Ok(address) => panic!("{text} was taken as {address:?}"),
            Err(problem) => problem,
        }
    }

    #[test]
    fn the_spellings_of_an_smb_share_are_one_address() {
        for text in [
            "smb://nas/projects",
            "SMB://NAS/projects/",
            r"\\nas\projects",
            r"\\NAS\projects\",
            "//nas/projects",
            "  smb://nas//projects  ",
        ] {
            let address = address(text);
            assert_eq!(address.uri(), "smb://nas/projects", "{text}");
            assert_eq!(address.label(), "projects on nas", "{text}");
        }
    }

    #[test]
    fn user_domain_port_and_folders_are_read_and_written_encoded() {
        let one = address("smb://WORK;ann@nas.local:4455/pro%20jects/2026 plans/a#b?c");
        assert_eq!(one.domain.as_deref(), Some("WORK"));
        assert_eq!(one.user.as_deref(), Some("ann"));
        assert_eq!(one.port, Some(4455));
        assert_eq!(one.path, ["pro jects", "2026 plans", "a#b?c"]);
        assert_eq!(
            one.uri(),
            "smb://WORK;ann@nas.local:4455/pro%20jects/2026%20plans/a%23b%3Fc"
        );
        assert_eq!(address(&one.uri()), one);
        // A mail address as the user, and a `%` that is only a `%`.
        assert_eq!(
            address("davs://ann@example.org@cloud.example.org/files/100%").uri(),
            "davs://ann%40example.org@cloud.example.org/files/100%25"
        );
        assert_eq!(
            address("nfs://[fe80::1]:2049/export").uri(),
            "nfs://[fe80::1]:2049/export"
        );
        // A UNC path is not percent-encoded.
        assert_eq!(address(r"\\nas\a%20b").path, ["a%20b"]);
        // WebDAV needs no path.
        assert_eq!(
            address("davs://cloud.example.org").label(),
            "cloud.example.org"
        );
    }

    #[test]
    fn a_port_that_is_the_scheme_s_own_is_left_out() {
        for (text, uri) in [
            ("smb://nas:445/projects", "smb://nas/projects"),
            ("dav://nas:80/x", "dav://nas/x"),
            ("davs://ann@nas:443/files", "davs://ann@nas/files"),
            ("dav://nas:443/x", "dav://nas:443/x"),
            ("davs://nas:80/x", "davs://nas:80/x"),
        ] {
            assert_eq!(address(text).uri(), uri, "{text}");
        }
        assert_eq!(
            address("smb://nas:445/projects").unc().as_deref(),
            Some(r"\\nas\projects"),
            "Windows can reach it"
        );
    }

    #[test]
    fn a_form_s_user_field_takes_a_domain_too() {
        let with = |login: &str| address("smb://nas/x").with_user(login).map(|a| a.uri());
        assert_eq!(with("").as_deref(), Ok("smb://nas/x"));
        assert_eq!(with(" ann ").as_deref(), Ok("smb://ann@nas/x"));
        assert_eq!(with(r"WORK\ann").as_deref(), Ok("smb://WORK;ann@nas/x"));
        assert_eq!(with(r"WORK\"), Err(AddressProblem::Host));
        // What would end the user part of an address is encoded.
        assert_eq!(with("a:b@c").as_deref(), Ok("smb://a%3Ab%40c@nas/x"));
    }

    #[test]
    fn a_password_in_an_address_is_refused_and_never_repeated() {
        for text in [
            "smb://ann:hunter2@nas/projects",
            "davs://ann:hunter2@cloud.example.org/",
            "smb://ann:hun@ter2@nas/projects",
            r"\\ann:hunter2@nas\projects",
        ] {
            let problem = problem(text);
            assert_eq!(problem, AddressProblem::Password, "{text}");
            assert!(!format!("{problem} {problem:?}").contains("hunter2"));
        }
        assert!(!format!("{:?}", ShareAnswer::Password("hunter2".into())).contains("hunter2"));
    }

    /// Only the listed schemes, and nothing a command could take for an
    /// option, a second argument or another host.
    #[test]
    fn what_is_no_address_of_a_share_is_refused() {
        use AddressProblem::{Empty, Host, Path, Scheme, Share};
        for (text, expected) in [
            ("", Empty),
            ("   ", Empty),
            ("nas/projects", Scheme),
            ("/mnt/projects", Scheme),
            ("file:///etc/passwd", Scheme),
            ("sftp://nas/x", Scheme),
            ("http://nas/x", Scheme),
            ("--unmount-all", Scheme),
            ("-a smb://nas/x", Scheme),
            ("trash:///", Scheme),
            ("smb://", Host),
            ("smb:///projects", Host),
            ("smb://-a/projects", Host),
            ("smb://--force/projects", Host),
            (r"\\-a\projects", Host),
            (r"\\?\C:\Users", Host),
            (r"\\.\PhysicalDrive0", Host),
            ("smb://nas host/projects", Host),
            ("smb://nas\n/projects", Host),
            ("smb://nas$(id)/projects", Host),
            ("smb://nas;id/projects", Host),
            ("smb://nas%2Fother/projects", Host),
            ("smb://nas:0/projects", Host),
            ("smb://nas:99999/projects", Host),
            ("smb://nas:+4455/projects", Host),
            ("smb://nas:/projects", Host),
            ("smb://[nas]/projects", Host),
            ("smb://[::1]x/projects", Host),
            ("smb://[::1/projects", Host),
            ("smb://a%0Ab@nas/projects", Host),
            ("smb://nas", Share),
            ("smb://nas/", Share),
            (r"\\nas", Share),
            ("nfs://nas/", Share),
            ("smb://nas/projects/../../etc", Path),
            ("smb://nas/%2e%2e/etc", Path),
            ("smb://nas/a%2Fb", Path),
            ("smb://nas/a%5Cb", Path),
            ("smb://nas/a%00b", Path),
            ("smb://nas/a\tb", Path),
            ("smb://nas/%FF", Path),
        ] {
            assert_eq!(problem(text), expected, "{text:?}");
        }
    }

    #[test]
    fn the_path_bar_tells_an_address_from_a_path() {
        for text in ["smb://nas/x", "Davs://x", " nfs://", "smb://a:b@c/d"] {
            assert!(ShareAddress::looks_like(text), "{text}");
        }
        for text in ["/home/me", "rick://trash", "C:\\x", "smb:/x", "a//b", ""] {
            assert!(!ShareAddress::looks_like(text), "{text}");
        }
        assert_eq!(ShareAddress::looks_like(r"\\nas\x"), !cfg!(windows));
    }

    #[test]
    fn the_connections_windows_lists_have_readable_names() {
        for (remote, expected) in [
            (r"\\nas\projects", Some(("projects on nas", "smb"))),
            (r"\\nas\c$", Some(("c$ on nas", "smb"))),
            (
                r"\\cloud.example.org@SSL\DavWWWRoot\files",
                Some(("files on cloud.example.org", "davs")),
            ),
            (r"\\nas@8080\DavWWWRoot", Some(("nas", "dav"))),
            (r"\\nas\IPC$", None),
            (r"\\nas", None),
            ("Z:", None),
        ] {
            let label = unc_label(remote);
            assert_eq!(
                label.as_ref().map(|(name, kind)| (name.as_str(), *kind)),
                expected,
                "{remote}"
            );
        }
    }

    #[test]
    fn windows_knows_a_share_by_its_unc_path() {
        let unc = |text: &str| address(text).unc();
        assert_eq!(
            unc("smb://ann@nas/pro%20jects/a").as_deref(),
            Some(r"\\nas\pro jects\a")
        );
        assert_eq!(
            unc("davs://cloud.example.org/files").as_deref(),
            Some(r"\\cloud.example.org@SSL\DavWWWRoot\files")
        );
        assert_eq!(
            unc("davs://cloud.example.org:8443").as_deref(),
            Some(r"\\cloud.example.org@SSL@8443\DavWWWRoot")
        );
        assert_eq!(
            unc("dav://nas:8080/x").as_deref(),
            Some(r"\\nas@8080\DavWWWRoot\x")
        );
        for text in [
            "nfs://nas/x",
            "smb://nas:4455/x",
            "smb://nas/a*",
            "smb://nas/a:b",
        ] {
            assert_eq!(unc(text), None, "{text}");
        }
    }
}
