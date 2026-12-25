//! Network shares through the system's own *mount volume*, which is what
//! Finder's *Connect to Server* does: the system asks for the user and the
//! password in its own dialogue, keeps what it is told to in the user's
//! keychain, and mounts the share under `/Volumes`.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use types::{CancelToken, Error};

use crate::shares::{ShareAddress, ShareScheme};
use crate::traits::Volume;

/// The script `osascript` runs. The address is its argument and not a part
/// of it, so nothing in an address is ever a command.
/// It prints the mount point, or nothing where the system does not say it.
const SCRIPT: [&str; 7] = [
    "on run argv",
    "set mounted to missing value",
    "set mounted to mount volume (item 1 of argv)",
    "try",
    "return POSIX path of (mounted as alias)",
    "end try",
    "end run",
];

/// How long an attempt may take, the user's answer to the system's
/// dialogue included.
const LIMIT: Duration = Duration::from_secs(300);

/// The address as macOS spells it: `WebDAV` is `http` there.
fn uri(address: &ShareAddress) -> String {
    address.uri_as(match address.scheme {
        ShareScheme::Dav => "http",
        ShareScheme::Davs => "https",
        scheme => scheme.name(),
    })
}

/// The folder of `address` below the mount point: an SMB share is mounted
/// at itself and the folders under it lie in there; an NFS export and a
/// `WebDAV` address are mounted as they stand.
fn folder(address: &ShareAddress, mount_point: &Path) -> PathBuf {
    let below = match address.scheme {
        ShareScheme::Smb => address.path.get(1..).unwrap_or_default(),
        _ => &[],
    };
    let folder = below
        .iter()
        .fold(mount_point.to_path_buf(), |path, name| path.join(name));
    // Where the system mounted the folder itself, it is there already.
    if folder.is_dir() {
        folder
    } else {
        mount_point.to_path_buf()
    }
}

/// Connects to `address` and returns the folder. The system answers for a
/// host that is not there, after its own time; `cancel` ends the attempt.
/// `shares` lists the mount points of the network volumes there are.
pub(super) fn connect(
    address: &ShareAddress,
    cancel: &CancelToken,
    shares: &dyn Fn() -> Vec<PathBuf>,
) -> Result<PathBuf, Error> {
    let before = shares();
    let mut command = Command::new("/usr/bin/osascript");
    for line in SCRIPT {
        command.args(["-e", line]);
    }
    let mut child = command
        .arg(uri(address))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(Error::from_io)?;
    let started = Instant::now();
    let status = loop {
        let late = started.elapsed() > LIMIT;
        if late || cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if late {
                Error::unreachable("the host did not answer in time")
            } else {
                Error::Cancelled
            });
        }
        match child.try_wait().map_err(Error::from_io)? {
            Some(status) => break status,
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let (mut said, mut errors) = (String::new(), String::new());
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut said);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut errors);
    }
    if !status.success() {
        return Err(failure(&errors));
    }
    let named = PathBuf::from(said.trim_end_matches('\n'));
    let mount_point = if named.is_absolute() {
        named
    } else {
        // The one that is new.
        shares()
            .into_iter()
            .find(|mount_point| !before.contains(mount_point))
            .ok_or_else(|| {
                Error::Io(std::io::Error::other(
                    "the system connected to the share and named no folder for it",
                ))
            })?
    };
    Ok(folder(address, &mount_point))
}

/// The error of an `osascript` that failed: `60:98: execution error: The
/// words. (-5000)`, down to the words; -128 is the user's *Cancel*.
fn failure(errors: &str) -> Error {
    let said = errors.trim();
    if said.ends_with("(-128)") {
        return Error::Cancelled;
    }
    let words = said
        .split_once("execution error: ")
        .map_or(said, |(_, words)| words);
    Error::Io(std::io::Error::other(if words.is_empty() {
        "the system could not connect to the share".to_owned()
    } else {
        words.to_owned()
    }))
}

/// Unmounts the share.
pub(super) fn disconnect(volume: &Volume) -> Result<(), Error> {
    if !volume.can_disconnect() {
        return Err(Error::Unsupported("the volume is no network share"));
    }
    // The mount point is absolute, so it is no option.
    super::diskutil("unmount", &volume.mount_point)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> ShareAddress {
        ShareAddress::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn the_address_is_the_one_macos_knows() {
        for (text, expected) in [
            (r"\\nas\pro jects", "smb://nas/pro%20jects"),
            ("nfs://nas/export", "nfs://nas/export"),
            ("dav://nas:8080/x", "http://nas:8080/x"),
            (
                "davs://ann@cloud.example.org/files",
                "https://ann@cloud.example.org/files",
            ),
        ] {
            assert_eq!(uri(&address(text)), expected);
        }
        // The address is an argument, never a part of the script.
        assert!(SCRIPT.iter().all(|line| !line.contains("://")));
    }

    #[test]
    fn the_folder_below_a_share_is_opened() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap_or_else(|e| panic!("{e}"));
        let of = |text: &str| folder(&address(text), dir.path());
        assert_eq!(of("smb://nas/projects/a/b"), dir.path().join("a/b"));
        assert_eq!(of("smb://nas/projects"), dir.path());
        assert_eq!(of("smb://nas/projects/missing"), dir.path());
        assert_eq!(of("nfs://nas/a/b"), dir.path());
    }

    #[test]
    fn a_failure_is_told_in_the_system_s_words() {
        assert!(matches!(
            failure("40:52: execution error: User canceled. (-128)\n"),
            Error::Cancelled
        ));
        assert_eq!(
            failure("40:52: execution error: An error of type -5000 has occurred. (-5000)\n")
                .to_string(),
            "I/O error: An error of type -5000 has occurred. (-5000)"
        );
    }
}
