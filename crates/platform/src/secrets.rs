//! The platform keychain behind [`Secrets`](crate::Secrets): one store
//! of `keyring-core` per operating system, Secret Service on Linux (over
//! D-Bus through zbus), Keychain Services on macOS and the Credential
//! Manager on Windows. Every secret is an entry of the service `rick`
//! whose user name is the caller's key.
//!
//! The calls block on the keychain; callers run them on the blocking pool.

use std::sync::{Arc, LazyLock};

use keyring_core::{CredentialStore, Entry};
use types::Error;

/// The service every entry is filed under.
pub const SERVICE: &str = "rick";

/// The keychain of this system, reached at the first use; `None`, for as
/// long as Rick runs, when there is none.
static STORE: LazyLock<Option<Arc<CredentialStore>>> = LazyLock::new(|| {
    open()
        .inspect_err(|error| tracing::debug!(%error, "no keychain"))
        .ok()
});

#[cfg(target_os = "linux")]
fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    // The connection lives on the runtime it is made in, and the first
    // caller may be on a thread that has none.
    let _runtime = runtime::handle().enter();
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

#[cfg(target_os = "macos")]
fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(windows)]
fn open() -> keyring_core::Result<Arc<CredentialStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

/// The keychain entry for `key`.
fn entry(key: &str) -> Result<Entry, Error> {
    let store = STORE
        .as_ref()
        .ok_or_else(|| map(keyring_core::Error::NoDefaultStore))?;
    store.build(SERVICE, key, None).map_err(map)
}

/// Stores `secret` under `key`.
///
/// # Errors
///
/// `Error::Unsupported` when no keychain is reachable; otherwise the
/// platform error as `Error::Io`.
pub fn store(key: &str, secret: &str) -> Result<(), Error> {
    entry(key)?.set_password(secret).map_err(map)
}

/// The secret under `key`, or `None` when there is none.
///
/// # Errors
///
/// `Error::Unsupported` when no keychain is reachable; otherwise the
/// platform error as `Error::Io`.
pub fn get(key: &str) -> Result<Option<String>, Error> {
    match entry(key)?.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(map(error)),
    }
}

/// Forgets the secret under `key`; nothing to forget is fine.
///
/// # Errors
///
/// `Error::Unsupported` when no keychain is reachable; otherwise the
/// platform error as `Error::Io`.
pub fn remove(key: &str) -> Result<(), Error> {
    match entry(key)?.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(map(error)),
    }
}

/// The kernel error for a keyring error: an unreachable or absent store is
/// `Unsupported`, the rest I/O errors with the store's own message.
fn map(error: keyring_core::Error) -> Error {
    match error {
        keyring_core::Error::NoDefaultStore | keyring_core::Error::NoStorageAccess(_) => {
            Error::Unsupported("no keychain is reachable on this system")
        }
        keyring_core::Error::NoEntry => Error::NotFound,
        other => Error::Io(std::io::Error::other(other.to_string())),
    }
}
