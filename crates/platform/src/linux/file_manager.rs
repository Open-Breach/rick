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
    let no_flags = RequestNameFlags::empty();
    let reply = connection
        .request_name_with_flags(BUS_NAME, no_flags)
        .await
        .map_err(|e| bus_error(&e))?;
    tracing::debug!(?reply, "asked for org.freedesktop.FileManager1");
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    /// A call of `show_folders` for `uri` as it goes over the wire, with
    /// `flags` set beside its own.
    fn call(serial: u32, uri: &str, flags: u8) -> Vec<u8> {
        let message = zbus::Message::method_call(OBJECT_PATH, "ShowFolders")
            .destination(BUS_NAME)
            .interface(BUS_NAME)
            .build(&(vec![uri], ""))
            .unwrap_or_else(|e| panic!("{e}"));
        wire(&message, serial, flags)
    }

    /// The bytes of `message`, whose third is the flags and whose ninth to
    /// twelfth are the serial.
    fn wire(message: &zbus::Message, serial: u32, flags: u8) -> Vec<u8> {
        let mut bytes = message.data().to_vec();
        bytes[2] |= flags;
        bytes[8..12].copy_from_slice(&serial.to_ne_bytes());
        bytes
    }

    /// RUSTSEC-2026-0724: a message with a flag nobody knows, which the bus
    /// passes on, ended the connection, and Rick kept the name without
    /// answering to it.
    #[test]
    fn a_message_with_an_unknown_flag_does_not_end_the_service() {
        let Some(bus) = crate::appearance::portal_tests::bus() else {
            return;
        };
        let (tx, calls) = channel();
        let on_call: OnCall = Arc::new(move |call| {
            let _ = tx.send(call.uris);
        });
        let _service =
            runtime::block_on(serve(Some(&bus.address), on_call)).unwrap_or_else(|e| panic!("{e}"));

        let path = bus.address.trim_start_matches("unix:path=");
        let path = path.split(',').next().unwrap_or_default();
        let mut socket = UnixStream::connect(path).unwrap_or_else(|e| panic!("{e}"));
        let mut answers = BufReader::new(socket.try_clone().unwrap_or_else(|e| panic!("{e}")));
        let mut send = |bytes: &[u8]| socket.write_all(bytes).unwrap_or_else(|e| panic!("{e}"));
        // The user's id, each digit as the hexadecimal of its character.
        let id = rustix::process::getuid().as_raw().to_string();
        let id: String = id.chars().flat_map(|digit| ['3', digit]).collect();
        send(format!("\0AUTH EXTERNAL {id}\r\n").as_bytes());
        let mut line = String::new();
        answers
            .read_line(&mut line)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(line.starts_with("OK "), "{line}");
        send(b"BEGIN\r\n");
        let hello = zbus::Message::method_call("/org/freedesktop/DBus", "Hello")
            .destination("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .build(&())
            .unwrap_or_else(|e| panic!("{e}"));
        send(&wire(&hello, 1, 0));

        send(&call(2, "file:///strange", 0x80));
        send(&call(3, "file:///plain", 0));
        let next = || {
            calls
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|e| panic!("{e}"))
        };
        // Each call is a task of its own, so either may be the first.
        let mut both = [next(), next()].concat();
        both.sort();
        assert_eq!(both, ["file:///plain", "file:///strange"]);
    }
}
