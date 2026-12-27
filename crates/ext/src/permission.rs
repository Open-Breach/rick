//! What a plugin says it uses ([`Manifest::permissions`]). A declaration
//! for the user to read, before a plugin of others is loaded for the first
//! time and in the Extensions dialogue; nothing holds a native plugin to it
//! (specs/system-integration.md §9). The list is open: Rick shows a name it
//! does not know as it stands.
//!
//! ```
//! use ext::permission::{CREDENTIALS, NETWORK};
//!
//! // A provider that signs in to a service.
//! let permissions: &[&str] = &[NETWORK, CREDENTIALS];
//! # assert_eq!(permissions, ["network", "credentials"]);
//! ```
//!
//! [`Manifest::permissions`]: crate::Manifest::permissions

/// It connects to other machines, by itself or through a program it runs.
pub const NETWORK: &str = "network";
/// It reads or writes files on this machine by itself, beyond reading the
/// one Rick hands to it.
pub const FILESYSTEM: &str = "filesystem";
/// It uses passwords, keys or tokens, from the keychain or from files.
pub const CREDENTIALS: &str = "credentials";
/// It runs other programs.
pub const PROGRAMS: &str = "programs";
