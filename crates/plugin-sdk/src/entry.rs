//! The entry point: the one place of a plugin where a pointer is taken for
//! what the other side says it is.
#![allow(unsafe_code)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ext::Extension;
use plugin_abi::link::{Link, Side};
use plugin_abi::raw::RickPeer;

use crate::plugin::Plugin;

/// The plugin as a side: it has no pool of its own for Rick to use.
struct Here {
    protocol_min: u32,
}

impl Side for Here {
    fn protocol_min(&self) -> u32 {
        self.protocol_min
    }
}

/// This plugin's side of a link that has not met a Rick yet.
#[must_use]
pub fn serve(protocol_min: u32, ctor: fn() -> Arc<dyn Extension>) -> Arc<Link> {
    Link::new(Box::new(Here { protocol_min }), |link| {
        Arc::new(Plugin::new(Arc::downgrade(link), ctor))
    })
}

/// What [`plugin!`](crate::plugin!) makes the entry point do: gives the
/// plugin's table for the host's. Nothing of the plugin's own code runs
/// yet; Rick looks at the protocols first and then has it register. Called
/// again, it makes another side: a process that opens a library twice gets
/// the same one from the system. Null when `host` is no table.
///
/// # Safety
///
/// `host` is null or the table of a Rick, which lives as long as the
/// process.
pub unsafe fn enter(
    host: *const RickPeer,
    protocol_min: u32,
    ctor: fn() -> Arc<dyn Extension>,
) -> *const RickPeer {
    catch_unwind(AssertUnwindSafe(|| {
        let link = serve(protocol_min, ctor);
        // SAFETY: as this function's own.
        match unsafe { link.meet(host) } {
            Ok(()) => link.table(),
            Err(_) => std::ptr::null(),
        }
    }))
    .unwrap_or(std::ptr::null())
}
