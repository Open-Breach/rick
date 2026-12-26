//! Network shares through `GVfs`, the desktop's own service for them: what
//! it is connected to, connecting and disconnecting.
//!
//! `GVfs` shows every connection as a folder of one FUSE mount,
//! `$XDG_RUNTIME_DIR/gvfs`, whoever made it: Rick, Nautilus, a terminal.
//! The folders' names say what they are, `smb-share:server=nas,
//! share=projects`, which is where the list is read from ([`shares_in`]).
//! Connecting is `gio mount <uri>` and disconnecting `gio mount -u
//! <folder>`, the command line of `GLib`, which the desktops ship. It asks
//! for a password on its standard output and reads it from its standard
//! input ([`run`]), so none is ever on a command line, and `GVfs` itself
//! looks into the user's keyring before it asks.

use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use types::{CancelToken, Error};

use crate::paths::percent_decode;
use crate::shares::{AskShare, ShareAddress, ShareAnswer, ShareQuestion, ShareScheme, label};
use crate::traits::{Volume, VolumeKind};

/// How long `gio` may say nothing before it is given up: a host that does
/// not answer. The time the user takes to answer a question does not count.
const SILENCE: Duration = Duration::from_secs(60);
/// How often a waiting call looks whether it was cancelled.
const LOOK: Duration = Duration::from_millis(50);
/// How long the folder of a new connection may take to show.
const FOLDER_WAIT: Duration = Duration::from_secs(3);

/// Said where `GVfs` is not there, or its part for the kind of share.
const NO_BACKEND: &str = "the system cannot connect to this kind of share; it takes GVfs \
     with its network backends (the package gvfs-backends, or gvfs-smb and gvfs-nfs)";

/// One connection of `GVfs`, read from the name of its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Share {
    /// The protocol, as the volume's file system: `smb`, `nfs`, `davs`.
    kind: &'static str,
    host: String,
    port: Option<u16>,
    user: Option<String>,
    /// The SMB share, or the folders of an NFS or `WebDAV` connection's
    /// root.
    path: Vec<String>,
}

impl Share {
    /// Reads a folder name of the `gvfs` mount, a kind and its settings,
    /// percent-encoded: `dav:host=cloud.example.org,ssl=true,
    /// prefix=%2Ffiles`. `None` for what is not reached over a network, a
    /// phone or a camera, and for what is no connection to files.
    fn parse(name: &str) -> Option<Self> {
        let (kind, settings) = name.split_once(':')?;
        let get = |key: &str| -> Option<String> {
            settings.split(',').find_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                (name == key)
                    .then(|| percent_decode(value))?
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .filter(|value| !value.is_empty())
            })
        };
        let secure = get("ssl").as_deref() == Some("true");
        let kind = match kind {
            "smb-share" => "smb",
            "nfs" => "nfs",
            "dav" | "dav+sd" | "davs+sd" if secure => "davs",
            "dav" | "dav+sd" => "dav",
            "sftp" => "sftp",
            "ftp" => "ftp",
            "ftps" | "ftpis" => "ftps",
            "afp-volume" => "afp",
            "google-drive" => "google-drive",
            "onedrive" => "onedrive",
            _ => return None,
        };
        let path = match kind {
            "smb" => vec![get("share")?],
            "afp" => vec![get("volume")?],
            _ => get("prefix").map_or_default(|prefix| {
                prefix
                    .split('/')
                    .filter(|segment| !segment.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
        };
        Some(Self {
            kind,
            host: get("server").or_else(|| get("host"))?,
            port: get("port").and_then(|port| port.parse().ok()),
            user: get("user"),
            path,
        })
    }

    /// What the user reads: `projects on nas`; for a drive that is an
    /// account, the account.
    fn label(&self) -> String {
        match (self.kind, &self.user) {
            ("google-drive" | "onedrive", Some(user)) => format!("{user}@{}", self.host),
            _ => label(self.path.last().map(String::as_str), &self.host),
        }
    }

    /// The folders `address` names below this connection's root; `None`
    /// when it is another connection's.
    fn folders_of<'a>(&self, address: &'a ShareAddress) -> Option<&'a [String]> {
        let same = |a: &str, b: &str| {
            if address.scheme == ShareScheme::Smb {
                a.to_lowercase() == b.to_lowercase()
            } else {
                a == b
            }
        };
        let here = self.kind == address.scheme.name()
            && self.host.eq_ignore_ascii_case(&address.host)
            && self.port == address.port
            // An address without a user takes the connection there is.
            && address
                .user
                .as_deref()
                .is_none_or(|user| self.user.as_deref().is_some_and(|own| same(own, user)))
            && self.path.len() <= address.path.len()
            && self.path.iter().zip(&address.path).all(|(a, b)| same(a, b));
        here.then(|| &address.path[self.path.len()..])
    }
}

/// The connections in the `gvfs` mount at `mount`, with their folders.
fn connections(mount: &Path) -> Vec<(Share, PathBuf)> {
    // Another user's mount cannot be read, and is none of ours. Nothing is
    // asked of a connection itself: one whose host is gone would answer
    // only after its timeout, and hold up the list of every volume.
    std::fs::read_dir(mount)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let share = Share::parse(entry.file_name().to_str()?)?;
            Some((share, entry.path()))
        })
        .collect()
}

/// The connections in the `gvfs` mount at `mount`, as volumes of the
/// Network section. Their space is not known, see [`connections`].
pub(super) fn shares_in(mount: &Path) -> Vec<Volume> {
    connections(mount)
        .into_iter()
        .map(|(share, mount_point)| Volume {
            name: share.label(),
            mount_point,
            kind: VolumeKind::Network,
            fs_type: share.kind.to_owned(),
            device: None,
            total: None,
            free: None,
            read_only: false,
            system: false,
        })
        .collect()
}

/// The folder of `address` in one of the `gvfs` mounts, when it is
/// connected.
fn folder_of(address: &ShareAddress, mounts: &[PathBuf]) -> Option<PathBuf> {
    mounts
        .iter()
        .flat_map(|mount| connections(mount))
        .find_map(|(share, folder)| {
            let below = share.folders_of(address)?;
            Some(below.iter().fold(folder, |path, name| path.join(name)))
        })
}

/// Connects to `address` through `gio`, or finds it connected already.
pub(super) fn connect(
    address: &ShareAddress,
    ask: &AskShare<'_>,
    cancel: &CancelToken,
) -> Result<PathBuf, Error> {
    connect_with(
        OsStr::new("gio"),
        &super::volumes::gvfs_mounts,
        address,
        ask,
        cancel,
    )
}

/// [`connect`] with the `gio` and the `gvfs` mounts of the caller's.
fn connect_with(
    gio: &OsStr,
    mounts: &dyn Fn() -> Vec<PathBuf>,
    address: &ShareAddress,
    ask: &AskShare<'_>,
    cancel: &CancelToken,
) -> Result<PathBuf, Error> {
    if let Some(folder) = folder_of(address, &mounts()) {
        return Ok(folder);
    }
    let uri = address.uri();
    let guest = address.user.is_none();
    if run(gio, &["mount", &uri], guest, ask, cancel, SILENCE)? == Ended::Guest {
        run(
            gio,
            &["mount", "--anonymous", &uri],
            false,
            ask,
            cancel,
            SILENCE,
        )?;
    }
    let started = Instant::now();
    loop {
        if let Some(folder) = folder_of(address, &mounts()) {
            return Ok(folder);
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if started.elapsed() > FOLDER_WAIT {
            return Err(Error::Unsupported(
                "the system is connected to the share and shows no folder for it; \
                 that takes the FUSE part of GVfs (the package gvfs-fuse)",
            ));
        }
        std::thread::sleep(LOOK);
    }
}

/// Disconnects the share at `volume`'s folder.
pub(super) fn disconnect(volume: &Volume) -> Result<(), Error> {
    if !volume.can_disconnect() {
        return Err(Error::Unsupported(
            "this share was not connected by the desktop; the administrator mounted it",
        ));
    }
    // The folder is absolute, so it is no option. A question, such as what
    // to do about open files, is answered with leaving the share connected.
    run_command(
        Command::new("gio")
            .args(["mount", "-u"])
            .arg(&volume.mount_point),
        false,
        &|_| None,
        &CancelToken::new(),
        SILENCE,
    )
    .map(drop)
    .map_err(|error| match error {
        Error::Cancelled => Error::Io(std::io::Error::other("files on the share are in use")),
        error => error,
    })
}

/// How a run of `gio` came to its end.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// It did what it was started for.
    Done,
    /// The user gave no password where a guest needs none: it is to be
    /// run again as one.
    Guest,
}

/// Runs `gio` with `args`; see [`run_command`].
fn run(
    gio: &OsStr,
    args: &[&str],
    guest: bool,
    ask: &AskShare<'_>,
    cancel: &CancelToken,
    silence: Duration,
) -> Result<Ended, Error> {
    run_command(Command::new(gio).args(args), guest, ask, cancel, silence)
}

/// Runs a `gio` command to its end and answers what it asks: the password
/// and a choice through `ask`, the user and the domain with the default it
/// offers, which are those of the address or the user's own. With `guest`
/// an empty password ends the run as [`Ended::Guest`].
fn run_command(
    command: &mut Command,
    guest: bool,
    ask: &AskShare<'_>,
    cancel: &CancelToken,
    silence: Duration,
) -> Result<Ended, Error> {
    // The questions are recognised by their English words.
    let child = command
        .env("LC_ALL", "C.UTF-8")
        .env("LANGUAGE", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::Unsupported(
                    "`gio` was not found, and Rick connects to network shares through \
                     nothing else; it comes with GLib (the package libglib2.0-bin or glib2)",
                )
            } else {
                Error::from_io(error)
            }
        })?;
    // Ended with the run, however it ends.
    let mut child = Running(child);
    let said = child.0.stdout.take().map(chunks);
    let errors = child.0.stderr.take().map(chunks);
    let mut text = String::new();
    let mut heard = Instant::now();
    let mut user = None;
    let mut asked = false;
    let status = loop {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match said.as_ref().map(|said| said.recv_timeout(LOOK)) {
            Some(Ok(chunk)) => {
                text.push_str(&String::from_utf8_lossy(&chunk));
                heard = Instant::now();
            }
            Some(Err(RecvTimeoutError::Timeout)) => {}
            Some(Err(RecvTimeoutError::Disconnected)) | None => std::thread::sleep(LOOK),
        }
        if let Some(prompt) = Prompt::at_the_end_of(&text) {
            let answer = match prompt {
                Prompt::User(Some(default)) => {
                    user = Some(default);
                    String::new()
                }
                // Nobody to sign in as: a WebDAV host has no default.
                Prompt::User(None) => {
                    return Err(Error::Io(std::io::Error::other(
                        "the host asks for a user name; give one with the address",
                    )));
                }
                Prompt::Domain => String::new(),
                Prompt::Password => {
                    let question = ShareQuestion::Password {
                        user: user.clone(),
                        guest,
                        again: std::mem::replace(&mut asked, true),
                    };
                    match ask(question) {
                        Some(ShareAnswer::Password(password)) if password.is_empty() && guest => {
                            return Ok(Ended::Guest);
                        }
                        // A line break would answer the next question too.
                        Some(ShareAnswer::Password(password))
                            if !password.contains(['\n', '\r', '\0']) =>
                        {
                            password
                        }
                        _ => return Err(Error::Cancelled),
                    }
                }
                Prompt::Choice { text, options } => {
                    match ask(ShareQuestion::Choice { text, options }) {
                        Some(ShareAnswer::Choice(index)) => (index + 1).to_string(),
                        _ => return Err(Error::Cancelled),
                    }
                }
            };
            text.clear();
            if let Some(stdin) = child.0.stdin.as_mut() {
                // A `gio` that is gone says so with its status.
                let _ = stdin
                    .write_all(format!("{answer}\n").as_bytes())
                    .and_then(|()| stdin.flush());
            }
            heard = Instant::now();
            continue;
        }
        if let Some(status) = child.0.try_wait().map_err(Error::from_io)? {
            break status;
        }
        if heard.elapsed() > silence {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the host did not answer in time",
            )));
        }
    };
    if status.success() {
        return Ok(Ended::Done);
    }
    Err(failure(&errors.map_or_default(|rx| rest_of(&rx)), status))
}

/// A child that does not outlive its run.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// What `pipe` gives, as it comes, read on a thread of its own.
fn chunks(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("rick-gio".into())
        .spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = pipe.read(&mut buffer) {
                if read == 0 || tx.send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
    rx
}

/// What a pipe of an ended process still gives. A process it left behind
/// may hold the pipe open, so this does not wait for its end for ever.
fn rest_of(rx: &Receiver<Vec<u8>>) -> String {
    let mut bytes = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(Duration::from_millis(500)) {
        bytes.extend(chunk);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A question of `gio mount`, which waits for a line.
#[derive(Debug, PartialEq, Eq)]
enum Prompt {
    /// `User [ann]: `, with the default.
    User(Option<String>),
    /// `Domain [WORKGROUP]: `.
    Domain,
    /// `Password: `.
    Password,
    /// `Choice: ` under the numbered answers.
    Choice { text: String, options: Vec<String> },
}

impl Prompt {
    /// The question `text`, which is what `gio` wrote since the last
    /// answer, ends with; `None` while it has not asked one.
    fn at_the_end_of(text: &str) -> Option<Self> {
        let (before, line) = text.rsplit_once('\n').unwrap_or(("", text));
        // The answers before are not echoed, so the questions stand in one
        // line behind another: only the last is open.
        let line = line.strip_suffix(": ")?;
        let (name, default) = match line.rsplit_once(" [") {
            Some((name, default)) => (name, default.strip_suffix(']')),
            None => (line, None),
        };
        match name {
            "User" => Some(Self::User(
                default.filter(|name| !name.is_empty()).map(str::to_owned),
            )),
            "Domain" => Some(Self::Domain),
            "Password" => Some(Self::Password),
            "Choice" => {
                let (options, lines): (Vec<_>, Vec<_>) = before
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(|line| {
                        let numbered = line.strip_prefix('[').and_then(|l| l.split_once("] "));
                        match numbered {
                            Some((n, option)) if n.bytes().all(|b| b.is_ascii_digit()) => {
                                (Some(option), line)
                            }
                            _ => (None, line),
                        }
                    })
                    .partition(|(option, _)| option.is_some());
                Some(Self::Choice {
                    text: lines
                        .into_iter()
                        .map(|(_, line)| line)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    options: options
                        .into_iter()
                        .filter_map(|(option, _)| option.map(str::to_owned))
                        .collect(),
                })
            }
            _ => None,
        }
    }
}

/// The error of a `gio` that failed: the last line of its own, `gio:
/// <uri>: <reason>`, down to the reason.
fn failure(errors: &str, status: ExitStatus) -> Error {
    let reason = errors
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("gio: "))
        // The address, or the folder, ends at the first colon with a space.
        .map(|line| line.split_once(": ").map_or(line, |(_, reason)| reason));
    let Some(reason) = reason else {
        return Error::Io(std::io::Error::other(format!(
            "gio could not connect ({status})"
        )));
    };
    // What GLib says when no backend takes the address.
    let missing = ["implement mount", "not mountable", "not supported"];
    if missing.iter().any(|words| reason.contains(words)) {
        return Error::Unsupported(NO_BACKEND);
    }
    Error::Io(std::io::Error::other(reason.to_owned()))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn address(text: &str) -> ShareAddress {
        ShareAddress::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn share(name: &str) -> Share {
        Share::parse(name).unwrap_or_else(|| panic!("{name} is no share"))
    }

    #[test]
    fn the_folders_of_gvfs_have_readable_names() {
        for (folder, name, kind) in [
            (
                "smb-share:server=nas,share=projects",
                "projects on nas",
                "smb",
            ),
            (
                "smb-share:domain=WORK,port=4455,server=10.0.0.2,share=pro%20jects,user=ann",
                "pro jects on 10.0.0.2",
                "smb",
            ),
            (
                "dav:host=cloud.example.org,ssl=true,user=ann,prefix=%2Fremote.php%2Ffiles",
                "files on cloud.example.org",
                "davs",
            ),
            ("dav:host=nas,ssl=false", "nas", "dav"),
            (
                "nfs:host=nas,prefix=%2Fexport%2Fmedia",
                "media on nas",
                "nfs",
            ),
            ("sftp:host=server,user=ann", "server", "sftp"),
            ("ftp:host=ftp.example.org", "ftp.example.org", "ftp"),
            ("afp-volume:host=mac,volume=Work", "Work on mac", "afp"),
            (
                "google-drive:host=example.org,user=ann",
                "ann@example.org",
                "google-drive",
            ),
        ] {
            let share = share(folder);
            assert_eq!(
                (share.label().as_str(), share.kind),
                (name, kind),
                "{folder}"
            );
        }
        // A phone, a camera, a browsed network, no connection at all.
        for folder in [
            "mtp:host=Google_Pixel",
            "gphoto2:host=Canon",
            "smb-server:server=nas",
            "network",
            "smb-share:server=nas",
            "smb-share:share=x",
            "",
        ] {
            assert_eq!(Share::parse(folder), None, "{folder}");
        }
    }

    #[test]
    fn an_address_finds_its_connection_and_the_folder_below_it() {
        let find = |folder: &str, text: &str| {
            share(folder)
                .folders_of(&address(text))
                .map(<[String]>::to_vec)
        };
        let projects = "smb-share:server=nas,share=projects,user=ann";
        assert_eq!(find(projects, r"\\NAS\Projects"), Some(vec![]));
        assert_eq!(
            find(projects, "smb://ann@nas/projects/a/b"),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(find(projects, "smb://bob@nas/projects"), None);
        assert_eq!(find(projects, "smb://nas/project"), None);
        assert_eq!(find(projects, "smb://nas:4455/projects"), None);
        // GVfs leaves the usual port out of the folder's name.
        assert_eq!(find(projects, "smb://nas:445/projects"), Some(vec![]));
        assert_eq!(find(projects, "nfs://nas/projects"), None);
        // A user the connection does not name is another user.
        assert_eq!(
            find(
                "smb-share:server=nas,share=projects",
                "smb://ann@nas/projects"
            ),
            None
        );
        let dav = "dav:host=cloud.example.org,ssl=true,prefix=%2Ffiles";
        assert_eq!(
            find(dav, "davs://cloud.example.org/files/ann"),
            Some(vec!["ann".to_owned()])
        );
        assert_eq!(
            find(dav, "davs://cloud.example.org:443/files"),
            Some(vec![])
        );
        assert_eq!(find("dav:host=nas,ssl=false", "dav://nas:80"), Some(vec![]));
        assert_eq!(find(dav, "dav://cloud.example.org/files/ann"), None);
        assert_eq!(find(dav, "davs://cloud.example.org/Files"), None);
    }

    /// What `gio mount` of `GLib` 2.80 writes.
    #[test]
    fn the_questions_of_gio_are_recognised() {
        let intro = "Authentication Required\nEnter password for share “p” on “nas”:\n";
        let at = Prompt::at_the_end_of;
        assert_eq!(at(""), None);
        assert_eq!(at(intro), None);
        assert_eq!(
            at(&format!("{intro}User [ann]: ")),
            Some(Prompt::User(Some("ann".into())))
        );
        assert_eq!(at("User: "), Some(Prompt::User(None)));
        assert_eq!(at("User []: "), Some(Prompt::User(None)));
        assert_eq!(at("Domain [WORKGROUP]: "), Some(Prompt::Domain));
        assert_eq!(at("Password: "), Some(Prompt::Password));
        assert_eq!(at("Password:"), None);
        assert_eq!(at("Password: \n"), None);
        assert_eq!(
            at("Certificate problem\nThe certificate is unknown.\n[1] Yes\n[2] No\nChoice: "),
            Some(Prompt::Choice {
                text: "Certificate problem\nThe certificate is unknown.".into(),
                options: vec!["Yes".into(), "No".into()],
            })
        );
    }

    #[test]
    fn a_failure_says_the_reason_or_what_is_missing() {
        use std::os::unix::process::ExitStatusExt as _;
        let status = ExitStatus::from_raw(2 << 8);
        let noise = "Kerberos auth with 'x' to access 'nas' not possible\n";
        let refused = failure(
            &format!("{noise}gio: smb://nas:4455/p/: Failed to mount Windows share: Refused\n"),
            status,
        );
        assert_eq!(
            refused.to_string(),
            "I/O error: Failed to mount Windows share: Refused"
        );
        assert!(matches!(
            failure("gio: smb://nas/p: volume doesn’t implement mount\n", status),
            Error::Unsupported(text) if text.contains("gvfs-backends")
        ));
        assert!(
            failure("", status)
                .to_string()
                .contains("could not connect")
        );
    }

    /// A stand-in for `gio`: a script that writes its arguments and what it
    /// reads into `dir` and then behaves as `script` says.
    ///
    /// A shell writes the file, not this process: a program that another
    /// test starts meanwhile would inherit the file open for writing, and
    /// Linux does not run a file that is ("Text file busy").
    fn gio(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("gio");
        let text = format!(
            "#!/bin/sh\ncd '{}'\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> args\n{script}\n",
            dir.display()
        );
        let written = Command::new("sh")
            .args(["-c", "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\""])
            .arg(&path)
            .arg(text)
            .status()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(written.success(), "{written}");
        path
    }

    fn read(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    /// Runs `connect_with` on a stand-in, with `answers` for the questions
    /// in their order; returns the questions too.
    fn connect_to(
        dir: &Path,
        text: &str,
        script: &str,
        answers: Vec<Option<ShareAnswer>>,
    ) -> (Result<PathBuf, Error>, Vec<ShareQuestion>) {
        let program = gio(dir, script);
        let answers = Mutex::new(answers.into_iter());
        let questions = Mutex::new(Vec::new());
        let mount = dir.join("gvfs");
        let result = connect_with(
            program.as_os_str(),
            &|| vec![mount.clone()],
            &address(text),
            &|question| {
                questions.lock().ok()?.push(question);
                answers.lock().ok()?.next().flatten()
            },
            &CancelToken::new(),
        );
        (result, questions.into_inner().unwrap_or_default())
    }

    #[test]
    fn a_password_goes_to_gio_through_its_input_alone() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // Refused once, then right.
        let script = "for n in 1 2; do\n\
             printf 'Authentication Required\\nEnter it:\\nUser [me]: '; read user\n\
             printf 'Domain [WORKGROUP]: '; read domain\n\
             printf 'Password: '; read -r password; echo\n\
             printf '%s|%s|%s\\n' \"$user\" \"$domain\" \"$password\" >> read\n\
             env >> environment\n\
             done\n\
             mkdir -p 'gvfs/smb-share:server=nas,share=projects'";
        let password = |text: &str| Some(ShareAnswer::Password(text.to_owned()));
        let (result, questions) = connect_to(
            dir.path(),
            "smb://nas/projects/plans",
            script,
            vec![password("wrong"), password("se cret\\")],
        );
        let folder = result.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            folder,
            dir.path()
                .join("gvfs/smb-share:server=nas,share=projects/plans")
        );
        assert_eq!(read(dir.path(), "read"), "||wrong\n||se cret\\\n");
        assert_eq!(
            read(dir.path(), "args"),
            "mount\nsmb://nas/projects/plans\n"
        );
        assert!(!read(dir.path(), "environment").contains("cret"));
        let question = |again| ShareQuestion::Password {
            user: Some("me".into()),
            guest: true,
            again,
        };
        assert_eq!(questions, [question(false), question(true)]);
        // Connected now: `gio` is not started again.
        let (again, questions) = connect_to(dir.path(), r"\\nas\projects", "exit 1", vec![]);
        assert!(again.is_ok(), "{again:?}");
        assert_eq!(questions, []);
        assert_eq!(read(dir.path(), "args").lines().count(), 2);
    }

    #[test]
    fn no_password_connects_as_a_guest_where_no_user_is_named() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let script = "case $2 in\n\
             --anonymous) mkdir -p 'gvfs/smb-share:server=nas,share=open';;\n\
             *) printf 'Password: '; read -r password; exit 2;;\n\
             esac";
        let empty = || vec![Some(ShareAnswer::Password(String::new()))];
        let (result, _) = connect_to(dir.path(), "smb://nas/open", script, empty());
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            read(dir.path(), "args"),
            "mount\nsmb://nas/open\nmount\n--anonymous\nsmb://nas/open\n"
        );
        // A named user with no password has an empty one.
        let (result, questions) = connect_to(dir.path(), "smb://ann@nas/open", script, empty());
        assert!(result.is_err(), "{result:?}");
        assert!(matches!(
            questions[..],
            [ShareQuestion::Password { guest: false, .. }]
        ));
    }

    #[test]
    fn a_dismissed_question_and_a_failure_end_the_attempt() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let asks = "printf 'Password: '; read -r password; echo went on > went";
        let (result, _) = connect_to(dir.path(), "smb://nas/x", asks, vec![None]);
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        // A line break in a password would answer the question after it.
        let two = vec![Some(ShareAnswer::Password("a\n1".into()))];
        let (result, _) = connect_to(dir.path(), "smb://nas/x", asks, two);
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert_eq!(read(dir.path(), "went"), "");
        let (result, _) = connect_to(
            dir.path(),
            "smb://nas/x",
            "echo 'gio: smb://nas/x: No route to host' >&2; exit 2",
            vec![],
        );
        assert_eq!(
            result.err().map(|e| e.to_string()).as_deref(),
            Some("I/O error: No route to host")
        );
        // Nobody to sign in as: said, not tried with an empty name.
        let user = "printf 'User: '; read -r user; echo went on > went";
        let (result, questions) = connect_to(dir.path(), "davs://nas/x", user, vec![]);
        assert!(
            result.is_err_and(|e| e.to_string().contains("asks for a user name")),
            "{questions:?}"
        );
        assert_eq!(read(dir.path(), "went"), "");
        let choice = "printf 'Trust it?\\n[1] Yes\\n[2] No\\nChoice: '; read -r n; echo $n > n\n\
             mkdir -p 'gvfs/dav:host=nas,ssl=true'";
        let (result, questions) = connect_to(
            dir.path(),
            "davs://nas/",
            choice,
            vec![Some(ShareAnswer::Choice(1))],
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(read(dir.path(), "n"), "2\n");
        assert_eq!(questions.len(), 1);
    }

    #[test]
    fn a_silent_host_and_a_cancel_end_gio() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let program = gio(dir.path(), "echo $$ > pid; exec sleep 60");
        let gone = || {
            let pid = read(dir.path(), "pid");
            !Path::new("/proc").join(pid.trim()).exists() && !pid.trim().is_empty()
        };
        let started = Instant::now();
        let silent = run(
            program.as_os_str(),
            &["mount"],
            false,
            &|_| None,
            &CancelToken::new(),
            Duration::from_millis(300),
        );
        assert!(silent.is_err_and(|error| error.is_unreachable()));
        assert!(gone());
        let cancel = CancelToken::new();
        let later = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            later.cancel();
        });
        let cancelled = run(
            program.as_os_str(),
            &["mount"],
            false,
            &|_| None,
            &cancel,
            SILENCE,
        );
        assert!(matches!(cancelled, Err(Error::Cancelled)), "{cancelled:?}");
        assert!(gone());
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_system_without_gio_says_what_is_missing() {
        let error = run(
            OsStr::new("/nonexistent/gio"),
            &["mount"],
            false,
            &|_| None,
            &CancelToken::new(),
            SILENCE,
        );
        assert!(
            matches!(&error, Err(Error::Unsupported(text)) if text.contains("gio")),
            "{error:?}"
        );
    }

    #[test]
    fn only_a_share_of_the_desktop_s_is_disconnected() {
        let mut volume = Volume {
            name: "projects".into(),
            mount_point: "/mnt/projects".into(),
            kind: VolumeKind::Network,
            fs_type: "cifs".into(),
            device: None,
            total: None,
            free: None,
            read_only: false,
            system: false,
        };
        assert!(!volume.can_disconnect());
        assert!(matches!(disconnect(&volume), Err(Error::Unsupported(_))));
        volume.mount_point = "/run/user/1000/gvfs/smb-share:server=nas,share=projects".into();
        assert!(volume.can_disconnect());
        volume.kind = VolumeKind::Removable;
        assert!(!volume.can_disconnect());
    }
}
