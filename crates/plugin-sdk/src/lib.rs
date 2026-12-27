//! What a Rick plugin is built with.
//!
//! A plugin implements the traits of `ext`, like a part of Rick, and ends
//! with one line that puts its [`Extension`] behind the C
//! interface of `plugin-abi`:
//!
//! ```
//! use std::sync::Arc;
//!
//! use ext::{Extension, Manifest, Registry};
//! use types::Error;
//!
//! struct Nothing;
//!
//! impl Extension for Nothing {
//!     fn manifest(&self) -> &Manifest {
//!         unimplemented!("see `ext::Manifest`")
//!     }
//!     fn register(&self, _: &mut Registry) -> Result<(), Error> {
//!         Ok(())
//!     }
//! }
//!
//! plugin_sdk::plugin!(|| Arc::new(Nothing) as Arc<dyn Extension>);
//! # fn main() {}
//! ```
//!
//! The library then has its own copy of `ext`, `runtime` and everything
//! else, and loads in any Rick that speaks a protocol both know
//! (`specs/plugin-boundary.md`). Until phase 5 of that specification is done
//! the interface may still change, and a plugin may then have to be built
//! again. What the plugin's code takes for the process's own reaches Rick
//! through this crate:
//!
//! - what it logs through `tracing` goes to Rick's log;
//! - `t!` asks Rick, which knows the language in use;
//! - a job started with the [`JobRunner`](ext::JobRunner) an action or a
//!   decorator is given stands in Rick's job list;
//! - `runtime::blocking` and `runtime::compute` use Rick's threads. The
//!   plugin's own runtime has one, started when it is first needed;
//! - a panic in a call ends that call and is reported, no more;
//! - [`Registry::settings_store`](ext::Registry::settings_store) reads and
//!   writes Rick's settings, and [`Registry::host`](ext::Registry::host)
//!   knows Rick's folder and the user's, lists the volumes, starts a program,
//!   runs one as the administrator, reads and stores secrets, looks after
//!   the trash, opens the user's terminal and reads the text on the user's
//!   clipboard, which may take a while. The other services answer *not
//!   supported*;
//! - a question asked through [`Registry::prompts`](ext::Registry::prompts)
//!   is shown by Rick. One that cannot be asked is answered as dismissed.
//!
//! The protocol carries previewers, actions, decorators, providers, views,
//! search indexes, commands, connectors with their kinds of connection, and
//! the plugin's own settings. An extension that registers
//! anything else is refused when it loads, and the message says what it was.
//! An action asks with all of [`UiHost`](ext::UiHost), its jobs ask about
//! names that are taken, and it may lead to a job, a step that can be
//! undone, a comparison, a terminal, another location, rows to select, or a
//! form or a text that is shown later, and so may a command. A document has
//! all of its controls, and its own picture for the Icons view.

#![deny(unsafe_code)]

mod action;
mod command;
mod connector;
mod console;
mod decorator;
mod entry;
mod hooks;
mod jobs;
mod outcome;
mod plugin;
mod preview;
mod search;
mod services;

#[doc(hidden)]
pub use entry::{enter, serve};
#[doc(hidden)]
pub use ext::Extension;
#[doc(hidden)]
pub use plugin_abi::raw::RickPeer;

/// Declares the plugin's entry point.
///
/// Takes an expression that builds the extension, `|| Arc::new(…) as
/// Arc<dyn Extension>`, and captures nothing. Use it once, at the top level
/// of the plugin crate, in a library that is a plugin and nothing else: the
/// name it exports is the same for every plugin.
///
/// `protocol_min = N` after it says that the plugin does not work with a
/// Rick that speaks an older protocol than `N`; without it any will do.
#[macro_export]
macro_rules! plugin {
    ($ctor:expr) => {
        $crate::plugin!($ctor, protocol_min = 1);
    };
    ($ctor:expr, protocol_min = $min:expr) => {
        /// The plugin's entry point; Rick calls it with its own table.
        ///
        /// # Safety
        ///
        /// `host` is null or the table of a Rick, which lives as long as the
        /// process.
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn rick_plugin_entry_v1(
            host: *const $crate::RickPeer,
        ) -> *const $crate::RickPeer {
            // Outside of the block, which is not for the plugin's own code.
            let protocol_min: u32 = $min;
            let ctor: fn() -> ::std::sync::Arc<dyn $crate::Extension> = $ctor;
            // SAFETY: as the function's own.
            unsafe { $crate::enter(host, protocol_min, ctor) }
        }
    };
}
