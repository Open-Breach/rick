//! The C interface between Rick and its plugins.
//!
//! A plugin and the Rick that loads it are built apart: by other compilers,
//! from other commits, each with its own copy of the kernel crates. What
//! holds on both sides is here, and `specs/plugin-boundary.md` says why it
//! is as it is:
//!
//! - [`raw`]: the structures both sides read and write;
//! - [`contract`]: the calls by name, with their arguments and the numbers
//!   and names in them;
//! - [`args`]: arguments, put together and taken apart;
//! - [`link`]: one side of a plugin, which calls the other and answers it;
//! - [`convert`]: Rick's own types as structures, and back;
//! - [`content`]: what a preview shows besides its frame;
//! - [`form`]: a form, what was typed into it, and its preview;
//! - [`compare`]: what a comparison found;
//! - [`connection`]: the connections of a connector, and the questions one
//!   asks;
//! - [`provider`]: a provider of the other side, and this side's for it;
//! - [`search`]: what a search asks, and what it found.
//!
//! All but [`raw`] are safe to use; `plugin-sdk` and `plugins-native` are
//! written against them. The committed list `protocol.txt` holds what was
//! ever promised, and a test fails when the code says something else.
//!
//! # Worked example
//!
//! Two sides in one process, the host's and the plugin's. The plugin's
//! object 0 knows one call, and the host makes it.
//!
//! ```
//! use std::sync::Arc;
//!
//! use plugin_abi::args::{Args, Fault, Pack};
//! use plugin_abi::contract::{Call, DECORATOR_APPLIES_TO};
//! use plugin_abi::link::{Link, Object, Side};
//! use types::{Location, ProviderId};
//!
//! struct Nothing;
//! impl Side for Nothing {}
//! impl Object for Nothing {
//!     fn call(&self, _: &Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
//!         Err(Fault::UnknownCall)
//!     }
//! }
//!
//! struct Git;
//! impl Object for Git {
//!     fn call(&self, call: &Call, args: Args<'_>, answer: &mut Pack<'_>) -> Result<(), Fault> {
//!         match call.name {
//!             "decorator.applies_to" => {
//!                 let at = args.location("at")?;
//!                 answer.bool("yes", at.provider == ProviderId::LOCAL);
//!                 Ok(())
//!             }
//!             _ => Err(Fault::UnknownCall),
//!         }
//!     }
//! }
//!
//! let host = Link::new(Box::new(Nothing), |_| Arc::new(Nothing));
//! let plugin = Link::new(Box::new(Nothing), |_| Arc::new(Git));
//! # #[allow(unsafe_code)]
//! // SAFETY: the tables of two links, which are never freed.
//! unsafe {
//!     plugin.meet(host.table()).unwrap();
//!     host.meet(plugin.table()).unwrap();
//! }
//!
//! let at = Location::new(ProviderId::LOCAL, "/home/me");
//! let yes = host.other_side().call(
//!     &DECORATOR_APPLIES_TO,
//!     |args| args.location("at", &at),
//!     |answer| Ok(answer.bool("yes")),
//! );
//! assert!(yes.unwrap());
//! ```

// The one crate beside `platform`, `sys` and the loader whose job is what
// the compiler cannot check (specs/plugin-boundary.md, decision 4). Every
// block says why it holds.
#![allow(unsafe_code)]

pub mod args;
pub mod compare;
pub mod connection;
pub mod content;
pub mod contract;
pub mod convert;
pub mod decorator;
pub mod form;
pub mod link;
pub mod provider;
pub mod raw;
pub mod search;
pub mod trash;

#[cfg(test)]
mod tests;
