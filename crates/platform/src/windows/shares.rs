//! Network shares by their UNC path, through the network providers of
//! Windows (`WNet…`), as Explorer and `net use` reach them. Windows signs
//! in as the user who is signed in, looks into its Credential Manager, and
//! asks in its own dialogue where neither will do. A connection has no
//! drive letter: the share is opened at its UNC path and listed for as
//! long as Windows is connected.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use types::{CancelToken, Error};
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, NO_ERROR, WIN32_ERROR};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NET_CONNECT_FLAGS, NETRESOURCEW, RESOURCE_CONNECTED,
    RESOURCETYPE_DISK, WNET_OPEN_ENUM_USAGE, WNetAddConnection3W, WNetCancelConnection2W,
    WNetCloseEnum, WNetEnumResourceW, WNetOpenEnumW,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{PCWSTR, PWSTR};

use crate::fs::windows::{io_error, wide};
use crate::shares::{ShareAddress, ShareScheme, unc_label};
use crate::traits::{Volume, VolumeKind};

/// How long an attempt may take, the user's answer to the system's
/// dialogue included.
const LIMIT: Duration = Duration::from_secs(300);

/// What a `WNet` function answered, as a result.
fn check(code: WIN32_ERROR) -> Result<(), Error> {
    if code == NO_ERROR {
        Ok(())
    } else if code == ERROR_CANCELLED {
        Err(Error::Cancelled)
    } else {
        Err(Error::Io(io_error(windows::core::Error::from_hresult(
            code.to_hresult(),
        ))))
    }
}

/// The part of `folder`, the UNC path of `address`, that is connected to:
/// an SMB share without the folders below it, a `WebDAV` address whole,
/// since its root may be out of the user's reach.
fn remote_name(address: &ShareAddress, folder: &str) -> String {
    match (address.scheme, address.path.first()) {
        (ShareScheme::Smb, Some(share)) => format!(r"\\{}\{share}", address.host),
        _ => folder.to_owned(),
    }
}

/// The user as Windows spells it, `DOMAIN\user`.
fn user_name(address: &ShareAddress) -> Option<String> {
    let user = address.user.as_deref()?;
    Some(match &address.domain {
        Some(domain) => format!(r"{domain}\{user}"),
        None => user.to_owned(),
    })
}

/// Connects to `address` and returns its UNC path. The call cannot be
/// taken back, so it has a thread of its own, which is left to end by
/// itself when `cancel` is cancelled or the time is over.
pub(super) fn connect(address: &ShareAddress, cancel: &CancelToken) -> Result<PathBuf, Error> {
    let folder = address.unc().ok_or(Error::Unsupported(
        "Windows reaches this address through no network client of its own; \
         it takes smb:// on the usual port, dav:// and davs://",
    ))?;
    let remote = remote_name(address, &folder);
    let user = user_name(address);
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("rick-share".to_owned())
        .spawn(move || {
            let _ = tx.send(add_connection(&remote, user.as_deref()));
        })
        .map_err(Error::from_io)?;
    let started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return result.map(|()| PathBuf::from(folder)),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::Io(std::io::Error::other(
                    "Windows gave no answer about the share",
                )));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if started.elapsed() > LIMIT {
            return Err(Error::unreachable("the host did not answer in time"));
        }
    }
}

/// `WNetAddConnection3W` without a drive letter. No password goes along:
/// Windows has it, or asks for it.
fn add_connection(remote: &str, user: Option<&str>) -> Result<(), Error> {
    let mut remote = wide(Path::new(remote));
    let user = user.map(|user| wide(Path::new(user)));
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpRemoteName: PWSTR(remote.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: the strings end in a NUL and, with the structure that points
    // at one of them, outlive the call, which writes to none; the window is
    // the owner of the dialogue and may be null; a null password and user
    // mean Windows' own.
    let code = unsafe {
        WNetAddConnection3W(
            Some(GetForegroundWindow()),
            &raw const resource,
            PCWSTR::null(),
            user.as_ref()
                .map_or(PCWSTR::null(), |user| PCWSTR(user.as_ptr())),
            CONNECT_INTERACTIVE | CONNECT_TEMPORARY,
        )
    };
    check(code)
}

/// The connections without a drive letter, as volumes of the Network
/// section; those with one are drives. Nothing is asked of a host, so one
/// that is gone does not hold up the list.
pub(super) fn connected() -> Vec<Volume> {
    remote_names()
        .into_iter()
        .filter_map(|remote| {
            let (name, kind) = unc_label(&remote)?;
            Some(Volume {
                name,
                mount_point: PathBuf::from(remote),
                kind: VolumeKind::Network,
                fs_type: kind.to_owned(),
                device: None,
                total: None,
                free: None,
                read_only: false,
                system: false,
            })
        })
        .collect()
}

/// The remote names of the connections without a drive letter.
fn remote_names() -> Vec<String> {
    let mut handle = HANDLE::default();
    // SAFETY: the out-pointer is a local of the right type; the call opens
    // a list that is closed below.
    let opened = unsafe {
        WNetOpenEnumW(
            RESOURCE_CONNECTED,
            RESOURCETYPE_DISK,
            WNET_OPEN_ENUM_USAGE(0),
            None,
            &raw mut handle,
        )
    };
    if opened != NO_ERROR {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    // 16 KB, the size the documentation names, aligned for the structures
    // the call puts there.
    let mut buffer = vec![0u64; 2048];
    loop {
        // As many as there is room for.
        let mut count = u32::MAX;
        let mut size = u32::try_from(std::mem::size_of_val(buffer.as_slice())).unwrap_or(0);
        // SAFETY: the handle is open; the buffer is `size` bytes long, and
        // the count and the size are locals of the right type.
        let code = unsafe {
            WNetEnumResourceW(
                handle,
                &raw mut count,
                buffer.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        // At the end, or on an error, there is nothing in the buffer.
        if code != NO_ERROR || count == 0 {
            break;
        }
        let count = usize::try_from(count).unwrap_or(0);
        // SAFETY: the call put `count` structures at the start of the
        // buffer, which is aligned for them and is not touched while the
        // slice lives.
        let resources =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count) };
        for resource in resources {
            if !resource.lpLocalName.is_null() || resource.lpRemoteName.is_null() {
                continue;
            }
            // SAFETY: a name that is not null is a string that ends in a
            // NUL, in the same buffer.
            let Ok(name) = (unsafe { resource.lpRemoteName.to_string() }) else {
                continue;
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    // SAFETY: balances the successful `WNetOpenEnumW` above.
    let _ = unsafe { WNetCloseEnum(handle) };
    names
}

/// Ends the connection, by its drive letter or its UNC path. Files that
/// are open on it keep it; a drive the user has Windows connect at every
/// sign-in is connected again at the next one.
pub(super) fn disconnect(volume: &Volume) -> Result<(), Error> {
    if !volume.can_disconnect() {
        return Err(Error::Unsupported("the volume is no network share"));
    }
    let name = volume.mount_point.to_string_lossy();
    let name = wide(Path::new(name.trim_end_matches('\\')));
    // SAFETY: the name ends in a NUL and outlives the call.
    check(unsafe { WNetCancelConnection2W(PCWSTR(name.as_ptr()), NET_CONNECT_FLAGS(0), false) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> ShareAddress {
        ShareAddress::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn the_share_is_connected_to_and_not_the_folder_on_it() {
        let remote = |text: &str| {
            let address = address(text);
            remote_name(&address, &address.unc().unwrap_or_default())
        };
        assert_eq!(remote(r"\\nas\projects\a\b"), r"\\nas\projects");
        assert_eq!(
            remote("davs://cloud.example.org/files/ann"),
            r"\\cloud.example.org@SSL\DavWWWRoot\files\ann"
        );
        assert_eq!(
            user_name(&address("smb://WORK;ann@nas/x")).as_deref(),
            Some(r"WORK\ann")
        );
    }

    #[test]
    fn what_windows_has_no_client_for_is_refused_before_anything_is_asked() {
        for text in ["nfs://nas/export", "smb://nas:4455/x"] {
            assert!(matches!(
                connect(&address(text), &CancelToken::new()),
                Err(Error::Unsupported(_))
            ));
        }
    }

    /// The list is Windows' own; reading it never fails the volumes.
    #[test]
    fn the_connections_are_listed_without_an_error() {
        assert!(connected().iter().all(|v| v.kind == VolumeKind::Network));
    }
}
