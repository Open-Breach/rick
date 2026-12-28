//! A plugin whose entry point panics: the fixture for the host's promise
//! that a plugin panicking during registration is caught and reported, and
//! never takes the host down.

#![deny(unsafe_code)]

/// The message the fixture panics with.
pub const MESSAGE: &str = "the panic fixture refuses to register";

#[cfg(feature = "boundary")]
plugin_sdk::plugin!(|| panic!("{MESSAGE}"));
