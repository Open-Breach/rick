//! Files on the X11 clipboard: an owner of the `CLIPBOARD` selection that
//! serves every format of a file list at once, and a reader with a deadline
//! and a bound.
//!
//! On X11 the data stays with the program that copied it: Rick's owner is a
//! hidden window on a connection of its own, with one thread that answers
//! the requests of other programs for as long as Rick runs and sleeps in
//! between. It is made by the first copy. `arboard`, which owns the
//! selection for texts, has a window of its own; the two take the
//! selection from each other like any two programs.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use types::Error;
use x11rb::connection::Connection as _;
use x11rb::errors::{ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
    GetPropertyReply, PropMode, Property, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::clipboard::{lock, readable, silent};
use crate::clipboard::formats;

/// The most bytes handed over in one property; more goes in pieces (`INCR`).
const PIECE: usize = 128 * 1024;
/// The most transfers in pieces at a time; the oldest gives way.
const TRANSFERS: usize = 16;
/// The most types of an offer Rick looks at.
const TYPES: usize = 256;
/// The longest a whole read may take.
const TRANSFER: Duration = Duration::from_secs(15);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        INCR,
        RICK_CLIPBOARD,
    }
}

/// An error of the connection, whichever of `x11rb`'s it is.
fn failed(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::Io(std::io::Error::other(error))
}

/// A connection with a hidden window that hears of its properties.
fn connect() -> Result<(RustConnection, Window, Atoms), Error> {
    let (conn, screen) = RustConnection::connect(None).map_err(|error| {
        tracing::debug!(%error, "no X11 connection; no clipboard");
        Error::Unsupported("no clipboard is reachable from this session")
    })?;
    let made = || -> Result<(Window, Atoms), ReplyOrIdError> {
        let atoms = Atoms::new(&conn)?.reply()?;
        let window = conn.generate_id()?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            conn.setup()
                .roots
                .get(screen)
                .map_or(x11rb::NONE, |s| s.root),
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .event_mask(EventMask::PROPERTY_CHANGE),
        )?
        .check()?;
        Ok((window, atoms))
    };
    let (window, atoms) = made().map_err(failed)?;
    Ok((conn, window, atoms))
}

/// The formats Rick offers, by the atom of their name.
type Contents = Vec<(Atom, Arc<Vec<u8>>)>;

/// The owner of the selection.
struct Owner {
    conn: RustConnection,
    window: Window,
    atoms: Atoms,
    /// Locked while the selection changes hands, so the thread never
    /// serves the old contents under the new ownership or drops the new
    /// ones for a loss that is over.
    contents: Mutex<Contents>,
}

/// The one owner of the process, gone again when its connection is.
static OWNER: Mutex<Option<Arc<Owner>>> = Mutex::new(None);

/// A transfer in pieces: the next piece goes out when the requestor has
/// taken (deleted) the last.
struct Transfer {
    requestor: Window,
    property: Atom,
    target: Atom,
    bytes: Arc<Vec<u8>>,
    sent: usize,
}

/// Takes the selection and offers `contents` on it.
pub(super) fn set(contents: Vec<(&'static str, Vec<u8>)>) -> Result<(), Error> {
    let owner = owner()?;
    let taken = || -> Result<bool, ReplyError> {
        let cookies = contents
            .iter()
            .map(|(name, _)| owner.conn.intern_atom(false, name.as_bytes()))
            .collect::<Result<Vec<_>, ConnectionError>>()?;
        let mut offered = Contents::new();
        for (cookie, (_, bytes)) in cookies.into_iter().zip(contents) {
            offered.push((cookie.reply()?.atom, Arc::new(bytes)));
        }
        let mut held = lock(&owner.contents);
        *held = offered;
        owner
            .conn
            .set_selection_owner(owner.window, owner.atoms.CLIPBOARD, x11rb::CURRENT_TIME)?;
        owner.owns()
    };
    if taken().map_err(failed)? {
        Ok(())
    } else {
        Err(Error::Unsupported("another program keeps the clipboard"))
    }
}

/// Gives the selection up if it is still Rick's.
pub(super) fn clear() -> Result<(), Error> {
    let Some(owner) = lock(&OWNER).clone() else {
        return Ok(());
    };
    let given_up = || -> Result<(), ReplyError> {
        let mut held = lock(&owner.contents);
        // Nobody else can take the selection between the look and the
        // giving up, which would take it from them.
        owner.conn.grab_server()?;
        let owns = owner.owns();
        if matches!(owns, Ok(true)) {
            owner.conn.set_selection_owner(
                x11rb::NONE,
                owner.atoms.CLIPBOARD,
                x11rb::CURRENT_TIME,
            )?;
        }
        owner.conn.ungrab_server()?;
        owner.conn.flush()?;
        held.clear();
        owns.map(|_| ())
    };
    given_up().map_err(failed)
}

/// The owner, made with its thread when there is none.
fn owner() -> Result<Arc<Owner>, Error> {
    let mut slot = lock(&OWNER);
    if let Some(owner) = &*slot {
        return Ok(Arc::clone(owner));
    }
    let (conn, window, atoms) = connect()?;
    let owner = Arc::new(Owner {
        conn,
        window,
        atoms,
        contents: Mutex::new(Contents::new()),
    });
    let served = Arc::clone(&owner);
    std::thread::Builder::new()
        .name("clipboard".to_owned())
        .spawn(move || {
            let error = served.serve();
            tracing::debug!(%error, "the clipboard's connection ended");
            lock(&OWNER).take_if(|held| Arc::ptr_eq(held, &served));
        })
        .map_err(Error::Io)?;
    *slot = Some(Arc::clone(&owner));
    Ok(owner)
}

impl Owner {
    /// Whether the selection is this window's.
    fn owns(&self) -> Result<bool, ReplyError> {
        let reply = self
            .conn
            .get_selection_owner(self.atoms.CLIPBOARD)?
            .reply()?;
        Ok(reply.owner == self.window)
    }

    /// Answers requests until the connection ends.
    fn serve(&self) -> ConnectionError {
        let mut transfers = Vec::new();
        loop {
            let done = match self.conn.wait_for_event() {
                Ok(Event::SelectionRequest(request)) => self.answer(&request, &mut transfers),
                Ok(Event::SelectionClear(_)) => {
                    // Somebody else copied something. The event may be from
                    // before Rick took the selection back.
                    let mut held = lock(&self.contents);
                    if matches!(self.owns(), Ok(false)) {
                        held.clear();
                    }
                    Ok(())
                }
                Ok(Event::PropertyNotify(event)) if event.state == Property::DELETE => {
                    self.go_on(event.window, event.atom, &mut transfers)
                }
                // An error is about a requestor that went away.
                Ok(_) => Ok(()),
                Err(error) => return error,
            };
            if let Err(error) = done.and_then(|()| self.conn.flush()) {
                return error;
            }
        }
    }

    /// Answers one request: the list of types, or the bytes of one.
    fn answer(
        &self,
        request: &SelectionRequestEvent,
        transfers: &mut Vec<Transfer>,
    ) -> Result<(), ConnectionError> {
        // An obsolete client names no property and means the target's.
        let property = if request.property == x11rb::NONE {
            request.target
        } else {
            request.property
        };
        let contents = lock(&self.contents);
        let written = if request.target == self.atoms.TARGETS {
            let mut targets = vec![self.atoms.TARGETS];
            targets.extend(contents.iter().map(|(target, _)| *target));
            self.conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                property,
                AtomEnum::ATOM,
                &targets,
            )?;
            true
        } else if let Some((target, bytes)) = contents
            .iter()
            .find(|(target, _)| *target == request.target)
        {
            if bytes.len() <= PIECE {
                self.conn.change_property8(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    *target,
                    bytes,
                )?;
            } else {
                // The deletion of each piece is what asks for the next.
                self.conn.change_window_attributes(
                    request.requestor,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                )?;
                let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                self.conn.change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    self.atoms.INCR,
                    &[size],
                )?;
                if transfers.len() >= TRANSFERS {
                    transfers.remove(0);
                }
                transfers.push(Transfer {
                    requestor: request.requestor,
                    property,
                    target: *target,
                    bytes: Arc::clone(bytes),
                    sent: 0,
                });
            }
            true
        } else {
            false
        };
        drop(contents);
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if written { property } else { x11rb::NONE },
        };
        self.conn
            .send_event(false, request.requestor, EventMask::NO_EVENT, notify)?;
        Ok(())
    }

    /// Sends the next piece of a transfer; the empty one ends it.
    fn go_on(
        &self,
        requestor: Window,
        property: Atom,
        transfers: &mut Vec<Transfer>,
    ) -> Result<(), ConnectionError> {
        let Some(index) = transfers
            .iter()
            .position(|t| t.requestor == requestor && t.property == property)
        else {
            return Ok(());
        };
        let transfer = &mut transfers[index];
        let end = transfer.bytes.len().min(transfer.sent + PIECE);
        let piece = &transfer.bytes[transfer.sent..end];
        self.conn.change_property8(
            PropMode::REPLACE,
            requestor,
            property,
            transfer.target,
            piece,
        )?;
        if piece.is_empty() {
            transfers.remove(index);
        } else {
            transfer.sent = end;
        }
        Ok(())
    }
}

/// One look at the selection, from a connection of its own: a program that
/// is slow to answer holds up nothing else.
pub(super) struct Reader {
    conn: RustConnection,
    window: Window,
    atoms: Atoms,
    deadline: Instant,
}

impl Reader {
    pub(super) fn connect() -> Result<Self, Error> {
        let (conn, window, atoms) = connect()?;
        Ok(Self {
            conn,
            window,
            atoms,
            deadline: Instant::now() + TRANSFER,
        })
    }

    /// The types the owner offers; none when nobody owns the selection.
    pub(super) fn types(&mut self) -> Result<Vec<String>, Error> {
        let owner = self
            .conn
            .get_selection_owner(self.atoms.CLIPBOARD)
            .map_err(failed)?
            .reply()
            .map_err(failed)?
            .owner;
        if owner == x11rb::NONE {
            return Ok(Vec::new());
        }
        let Some(list) = self.convert(self.atoms.TARGETS)? else {
            return Ok(Vec::new());
        };
        let names = || -> Result<Vec<String>, ReplyError> {
            let cookies = list
                .as_chunks::<4>()
                .0
                .iter()
                .take(TYPES)
                .map(|atom| self.conn.get_atom_name(Atom::from_ne_bytes(*atom)))
                .collect::<Result<Vec<_>, ConnectionError>>()?;
            Ok(cookies
                .into_iter()
                // An owner may list a number that is no atom.
                .filter_map(|cookie| cookie.reply().ok())
                .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                .collect())
        };
        names().map_err(failed)
    }

    /// The bytes of one type, `None` when the owner refuses it.
    pub(super) fn fetch(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let target = self
            .conn
            .intern_atom(false, name.as_bytes())
            .map_err(failed)?
            .reply()
            .map_err(failed)?
            .atom;
        self.convert(target)
    }

    /// Has the owner write `target` to Rick's window and takes it there.
    fn convert(&mut self, target: Atom) -> Result<Option<Vec<u8>>, Error> {
        let property = self.atoms.RICK_CLIPBOARD;
        let ask = || -> Result<(), ConnectionError> {
            self.conn.delete_property(self.window, property)?;
            self.conn.convert_selection(
                self.window,
                self.atoms.CLIPBOARD,
                target,
                property,
                x11rb::CURRENT_TIME,
            )?;
            self.conn.flush()
        };
        ask().map_err(failed)?;
        loop {
            if let Event::SelectionNotify(event) = self.next_event()?
                && event.requestor == self.window
                && event.target == target
            {
                if event.property == x11rb::NONE {
                    return Ok(None);
                }
                break;
            }
        }
        let first = self.take_property()?;
        if first.type_ != self.atoms.INCR {
            return Ok(Some(first.value));
        }
        // In pieces: taking the size away asked for the first one, and the
        // empty piece is the last.
        let mut out = Vec::new();
        loop {
            let Event::PropertyNotify(event) = self.next_event()? else {
                continue;
            };
            if event.atom != property || event.state != Property::NEW_VALUE {
                continue;
            }
            let piece = self.take_property()?;
            // News of a value that was taken already.
            if piece.type_ == x11rb::NONE {
                continue;
            }
            if piece.value.is_empty() {
                return Ok(Some(out));
            }
            out.extend_from_slice(&piece.value);
            if out.len() > formats::LIMIT {
                return Err(formats::too_large());
            }
        }
    }

    /// Reads and deletes the property the owner writes to.
    fn take_property(&self) -> Result<GetPropertyReply, Error> {
        // Counted in units of four bytes.
        #[allow(clippy::cast_possible_truncation)]
        const LENGTH: u32 = (formats::LIMIT / 4) as u32;
        let reply = self
            .conn
            .get_property(
                true,
                self.window,
                self.atoms.RICK_CLIPBOARD,
                AtomEnum::ANY,
                0,
                LENGTH,
            )
            .map_err(failed)?
            .reply()
            .map_err(failed)?;
        // Deleted only when it was read to its end.
        if reply.bytes_after > 0 {
            return Err(formats::too_large());
        }
        Ok(reply)
    }

    /// The next event, waited for as long as the owner may be silent.
    fn next_event(&self) -> Result<Event, Error> {
        loop {
            if let Some(event) = self.conn.poll_for_event().map_err(failed)? {
                return Ok(event);
            }
            if !readable(self.conn.stream(), self.deadline)? {
                return Err(silent());
            }
        }
    }
}
