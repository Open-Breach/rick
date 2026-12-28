//! `org.freedesktop.FileManager1` on the session bus, through `zbus` on
//! the one runtime: the three methods of the interface, each handed to
//! the closure the caller serves with.

use types::Error;
use zbus::fdo::RequestNameFlags;

use crate::file_manager::{BUS_NAME, Call, OBJECT_PATH, OnCall, Show};

/// The connection that owns the name; closing with its last handle.
pub(crate) type Connection = zbus::Connection;

/// The object behind the interface.
struct FileManager {
    on_call: OnCall,
}

impl FileManager {
    fn call(&self, show: Show, uris: Vec<String>, startup_id: String) {
        tracing::debug!(?show, ?uris, "a call on org.freedesktop.FileManager1");
        (self.on_call)(Call {
            show,
            uris,
            startup_id,
        });
    }
}

// The interface as freedesktop.org documents it: three methods taking the
// URIs and the caller's startup id, answering nothing.
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, startup_id: String) {
        self.call(Show::Folders, uris, startup_id);
    }

    fn show_items(&self, uris: Vec<String>, startup_id: String) {
        self.call(Show::Items, uris, startup_id);
    }

    fn show_item_properties(&self, uris: Vec<String>, startup_id: String) {
        self.call(Show::ItemProperties, uris, startup_id);
    }
}

fn bus_error(error: &zbus::Error) -> Error {
    Error::Io(std::io::Error::other(format!("the session bus: {error}")))
}

/// Connects, serves the object and asks for the name; queued behind
/// another owner rather than refused.
pub(crate) async fn serve(address: Option<&str>, on_call: OnCall) -> Result<Connection, Error> {
    let builder = match address {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::session(),
    };
    let connection = builder
        .serve_at(OBJECT_PATH, FileManager { on_call })
        .build()
        .await
        .map_err(|e| bus_error(&e))?;
    // No flag at all, which this type's default is not: Rick keeps the
    // name while it runs, and when another file manager owns it Rick
    // neither fails nor takes it away but waits in the queue and gets the
    // name when that one lets go.
    let reply = connection
        .request_name_with_flags(BUS_NAME, RequestNameFlags::empty())
        .await
        .map_err(|e| bus_error(&e))?;
    tracing::debug!(?reply, "asked for org.freedesktop.FileManager1");
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;
    use crate::appearance::portal_tests::{bus, raw, send_raw};

    /// RUSTSEC-2026-0724: a call with a flag or a header field of a later
    /// D-Bus ended the connection, and Rick kept the name without answering
    /// to it.
    #[test]
    fn a_call_of_a_later_d_bus_does_not_end_the_service() {
        let Some(bus) = bus() else { return };
        let (tx, calls) = channel();
        let on_call: OnCall = Arc::new(move |call| {
            let _ = tx.send(call.uris);
        });
        runtime::block_on(async {
            let _service = serve(Some(&bus.address), on_call)
                .await
                .unwrap_or_else(|e| panic!("{e}"));

            let call = [
                (1, 'o', OBJECT_PATH),
                (2, 's', BUS_NAME),
                (3, 's', "ShowFolders"),
                (6, 's', BUS_NAME),
            ];
            let mut field = call.to_vec();
            field.push((200, 's', "later"));
            send_raw(&bus, &[raw(1, 0x80, &call), raw(1, 0, &field)]);

            let caller = zbus::connection::Builder::address(bus.address.as_str())
                .method_timeout(Duration::from_secs(10))
                .build()
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            caller
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some(BUS_NAME),
                    "ShowFolders",
                    &(vec!["file:///tmp"], ""),
                )
                .await
                .unwrap_or_else(|e| panic!("{e}"));
        });
        assert_eq!(calls.try_recv(), Ok(vec!["file:///tmp".to_owned()]));
    }
}
