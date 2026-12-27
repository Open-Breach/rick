//! The platform keychain behind [`Secrets`](crate::Secrets): one store per
//! operating system, Secret Service on Linux (over D-Bus through zbus), and
//! the `keyring` crate's Keychain Services on macOS and Credential Manager
//! on Windows. Every secret is an entry of the service `rick` whose user
//! name is the caller's key.
//!
//! The calls block on the keychain; callers run them on the blocking pool.

#[cfg(not(target_os = "linux"))]
use keyring::{Entry, Error as KeyringError};
#[cfg(target_os = "linux")]
use keyring_core::{Entry, Error as KeyringError};
use types::Error;

/// The service every entry is filed under.
pub const SERVICE: &str = "rick";

/// The keychain entry for `key`.
fn entry(key: &str) -> Result<Entry, Error> {
    #[cfg(target_os = "linux")]
    secret_service()?;
    Entry::new(SERVICE, key).map_err(map)
}

/// Connects `keyring_core` to the Secret Service, at the first call: what
/// the `keyring` crate does by itself on the other systems.
#[cfg(target_os = "linux")]
fn secret_service() -> Result<(), Error> {
    static CONNECTED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| match zbus_secret_service_keyring_store::Store::new() {
            Ok(store) => {
                keyring_core::set_default_store(store);
                true
            }
            Err(error) => {
                tracing::debug!(%error, "no Secret Service");
                false
            }
        });
    if *CONNECTED {
        Ok(())
    } else {
        Err(map(KeyringError::NoDefaultStore))
    }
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
        Err(KeyringError::NoEntry) => Ok(None),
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
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(error) => Err(map(error)),
    }
}

/// The kernel error for a keyring error: an unreachable or absent store is
/// `Unsupported`, the rest I/O errors with the store's own message.
fn map(error: KeyringError) -> Error {
    match error {
        KeyringError::NoDefaultStore | KeyringError::NoStorageAccess(_) => {
            Error::Unsupported("no keychain is reachable on this system")
        }
        KeyringError::NoEntry => Error::NotFound,
        other => Error::Io(std::io::Error::other(other.to_string())),
    }
}
