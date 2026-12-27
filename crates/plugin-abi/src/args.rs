//! Arguments: put together on one side, taken apart on the other.
//!
//! [`Pack`] builds the arguments of a call, an answer or an event from the
//! keys the contract gives it, and [`Args`] reads them back, already
//! checked: every key that is needed is there, and each has its type. Who
//! uses them handles no pointer.
//!
//! A handle or a buffer in the arguments belongs to the receiver from the
//! moment it is handed them. [`Pack`] holds both until then and gives them
//! back when the arguments never leave; [`Args`] takes hold of all of them
//! before it looks at anything else, those under keys nobody here knows
//! too, and gives back what is not taken out of it.

use std::any::Any;
use std::borrow::Cow;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use ext::Buffer;
use types::{Error, Location, ProviderId, VPath};

use crate::contract::{ARG, Enumeration, Key, Type, Unknown, arg, error, marks};
use crate::link::{Link, Object, Remote};
use crate::raw::{
    RickArg, RickArray, RickBuffer, RickBytes, RickError, RickLocation, RickValue, Shape,
    Structure, alone, size_field,
};

/// Why a call has no answer.
#[derive(Debug)]
pub enum Fault {
    /// It failed.
    Failed(Error),
    /// The other side does not know the call, or is too old to; the caller
    /// does what it would without an answer.
    UnknownCall,
    /// The other side panicked, with this message.
    Panicked(String),
    /// What was handed over is not what the contract says.
    Bad(String),
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Self {
        let other = |text: String| Self::Io(std::io::Error::other(text));
        match fault {
            Fault::Failed(error) => error,
            Fault::UnknownCall => Self::Unsupported("the other side does not know the call"),
            Fault::Panicked(message) => other(format!("the plugin panicked: {message}")),
            Fault::Bad(what) => other(format!("broken contract: {what}")),
        }
    }
}

impl Fault {
    /// What it says to the user, in the language in use:
    /// [`ext::said`](fn@ext::said) for a failure, and the words of the log
    /// for the rest, which only the plugin's author can do something about.
    #[must_use]
    pub fn said(&self) -> String {
        match self {
            Self::Failed(error) => ext::said(error),
            other => other.to_string(),
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(error) => error.fmt(f),
            Self::UnknownCall => f.write_str("unknown call"),
            Self::Panicked(message) => write!(f, "panicked: {message}"),
            Self::Bad(what) => write!(f, "broken contract: {what}"),
        }
    }
}

/// The fault of a side that does not keep to the contract.
pub fn bad(what: impl Into<String>) -> Fault {
    Fault::Bad(what.into())
}

/// Memory that holds what the arguments point to. The vectors and boxes in
/// it are moved, but what they point to stays where it is.
struct Kept(#[allow(dead_code)] Box<dyn Any>);

/// Something handed over with the arguments, given back unless they leave.
enum Given {
    Handle(Arc<Link>, u64),
    Buffer(RickBuffer),
}

impl Given {
    fn take_back(self) {
        match self {
            Self::Handle(link, number) => link.forget(number),
            Self::Buffer(raw) => drop(Owned(raw)),
        }
    }
}

/// Arguments being put together from borrowed and owned values.
pub struct Pack<'a> {
    link: Arc<Link>,
    keys: &'static [Key],
    args: Vec<RickArg>,
    kept: Vec<Kept>,
    given: Vec<Given>,
    fault: Option<Fault>,
    lent: PhantomData<&'a ()>,
}

impl<'a> Pack<'a> {
    /// Nothing yet, for the other side of `link`, of the arguments `keys`.
    #[must_use]
    pub fn new(link: &Arc<Link>, keys: &'static [Key]) -> Self {
        Self {
            link: Arc::clone(link),
            keys,
            args: Vec::with_capacity(keys.len()),
            kept: Vec::new(),
            given: Vec::new(),
            fault: None,
            lent: PhantomData,
        }
    }

    /// The key `name`, when the other side has it. One it is too old for is
    /// left out, unless it would have to be understood.
    fn key(&mut self, name: &str) -> Option<&'static Key> {
        let Some(key) = self.keys.iter().find(|k| k.name == name) else {
            self.fail(bad(format!("no argument `{name}` here")));
            return None;
        };
        if key.since <= self.link.protocol() {
            return Some(key);
        }
        if key.marks & marks::MUST_BE_UNDERSTOOD != 0 {
            self.fail(Fault::UnknownCall);
        }
        None
    }

    pub(crate) fn fail(&mut self, fault: Fault) {
        self.fault.get_or_insert(fault);
    }

    fn put(&mut self, key: &'static Key, kind: u32, value: RickValue) {
        self.args.push(RickArg {
            key: RickBytes::of(key.name.as_bytes()),
            kind,
            marks: key.marks,
            value,
        });
    }

    /// Keeps `what` for as long as the arguments are needed.
    pub(crate) fn keep<T: 'static>(&mut self, what: Vec<T>) -> *const T {
        let ptr = what.as_ptr();
        self.kept.push(Kept(Box::new(what)));
        ptr
    }

    fn bytes(&mut self, bytes: Cow<'a, [u8]>) -> RickBytes {
        match bytes {
            Cow::Borrowed(bytes) => RickBytes::of(bytes),
            Cow::Owned(bytes) => {
                let len = bytes.len() as u64;
                RickBytes {
                    ptr: self.keep(bytes),
                    len,
                }
            }
        }
    }

    pub(crate) fn text_bytes(&mut self, text: impl Into<Cow<'a, str>>) -> RickBytes {
        self.bytes(match text.into() {
            Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
            Cow::Owned(text) => Cow::Owned(text.into_bytes()),
        })
    }

    pub(crate) fn path_bytes(&mut self, path: VPath) -> RickBytes {
        self.bytes(Cow::Owned(path.into_bytes()))
    }

    /// Says that there is none.
    pub fn nothing(&mut self, name: &str) {
        if let Some(key) = self.key(name) {
            self.put(key, arg::NOTHING, zeroed());
        }
    }

    /// Yes or no.
    pub fn bool(&mut self, name: &str, yes: bool) {
        if let Some(key) = self.key(name) {
            self.put(key, arg::BOOL, uint(yes.into()));
        }
    }

    /// A whole number, or flags.
    pub fn uint(&mut self, name: &str, number: u64) {
        if let Some(key) = self.key(name) {
            self.put(key, arg::UINT, uint(number));
        }
    }

    /// A whole number with a sign.
    pub fn int(&mut self, name: &str, number: i64) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.int = number;
            self.put(key, arg::INT, value);
        }
    }

    /// A floating point number.
    pub fn float(&mut self, name: &str, number: f64) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.float = number;
            self.put(key, arg::FLOAT, value);
        }
    }

    /// Text.
    pub fn text(&mut self, name: &str, text: impl Into<Cow<'a, str>>) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.bytes = self.text_bytes(text);
            self.put(key, arg::TEXT, value);
        }
    }

    /// Bytes.
    pub fn raw_bytes(&mut self, name: &str, bytes: impl Into<Cow<'a, [u8]>>) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.bytes = self.bytes(bytes.into());
            self.put(key, arg::BYTES, value);
        }
    }

    /// A path of this machine.
    pub fn path(&mut self, name: &str, path: VPath) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.bytes = self.path_bytes(path);
            self.put(key, arg::PATH, value);
        }
    }

    /// A location, owned by the arguments.
    pub fn own_location(&mut self, name: &str, at: Location) {
        if let Some(key) = self.key(name) {
            let at = self.keep(vec![at]);
            let mut value = zeroed();
            // SAFETY: kept, where it stays, for as long as these arguments.
            value.location = raw_location(unsafe { &*at });
            self.put(key, arg::LOCATION, value);
        }
    }

    /// A point in time.
    pub fn time(&mut self, name: &str, time: SystemTime) {
        if let Some(key) = self.key(name) {
            let (secs, nanos) = time_parts(time);
            let mut value = zeroed();
            value.time = [secs, nanos.into()];
            self.put(key, arg::TIME, value);
        }
    }

    /// A location.
    pub fn location(&mut self, name: &str, at: &'a Location) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.location = raw_location(at);
            self.put(key, arg::LOCATION, value);
        }
    }

    /// A variant of an enumeration, or what an older other side takes it
    /// for.
    pub fn name(&mut self, name: &str, variant: &str) {
        let Some(key) = self.key(name) else { return };
        let Type::Name(of) = key.ty else {
            return self.fail(bad(format!("`{name}` is no enumeration")));
        };
        match of.for_protocol(variant, self.link.protocol()) {
            Some(variant) => {
                let mut value = zeroed();
                value.bytes = RickBytes::of(variant.name.as_bytes());
                self.put(key, arg::TEXT, value);
            }
            // As if it had not been given; one that is needed is missed.
            None if of.unknown == Unknown::PassedOver => {}
            None => self.fail(Fault::Failed(Error::Unsupported(
                "the other side is too old for this",
            ))),
        }
    }

    /// Variants of an enumeration, less those an older other side passes
    /// over.
    pub fn names(&mut self, name: &str, variants: impl IntoIterator<Item = &'static str>) {
        let Some(key) = self.key(name) else { return };
        let Type::List(Type::Name(of)) = key.ty else {
            return self.fail(bad(format!("`{name}` is no list of an enumeration")));
        };
        let protocol = self.link.protocol();
        let known = variants
            .into_iter()
            .filter_map(|variant| of.for_protocol(variant, protocol));
        self.texts(name, known.map(|variant| variant.name));
    }

    /// An object the other side may call, which it gives back.
    pub fn object(&mut self, name: &str, object: Arc<dyn Object>) {
        self.object_with(name, |_| object);
    }

    /// An object that is told its handle, for one that says when it
    /// changed.
    pub fn object_with(&mut self, name: &str, object: impl FnOnce(u64) -> Arc<dyn Object>) {
        if let Some(key) = self.key(name) {
            let link = Arc::clone(&self.link);
            let number = link.enter(object);
            self.given.push(Given::Handle(link, number));
            self.put(key, arg::HANDLE, uint(number));
        }
    }

    /// The handle of an object that is only lent for this call
    /// ([`Link::lend`]).
    pub fn lent(&mut self, name: &str, handle: u64) {
        if let Some(key) = self.key(name) {
            self.put(key, arg::HANDLE, uint(handle));
        }
    }

    /// Bytes the other side may keep, without copying them.
    pub fn buffer(&mut self, name: &str, buffer: Buffer) {
        if let Some(key) = self.key(name) {
            let mut value = zeroed();
            value.buffer = self.raw_buffer(buffer);
            self.put(key, arg::BUFFER, value);
        }
    }

    /// A list of buffers.
    pub fn buffers(&mut self, name: &str, buffers: Vec<Buffer>) {
        let Some(key) = self.key(name) else { return };
        let list = buffers
            .into_iter()
            .map(|buffer| {
                let mut value = zeroed();
                value.buffer = self.raw_buffer(buffer);
                element(arg::BUFFER, value)
            })
            .collect();
        self.list(key, list);
    }

    pub(crate) fn raw_buffer(&mut self, buffer: Buffer) -> RickBuffer {
        let raw = lend_buffer(buffer);
        self.given.push(Given::Buffer(raw));
        raw
    }

    /// A list of texts.
    pub fn texts<T: Into<Cow<'a, str>>>(&mut self, name: &str, texts: impl IntoIterator<Item = T>) {
        let Some(key) = self.key(name) else { return };
        let list = texts
            .into_iter()
            .map(|text| {
                let mut value = zeroed();
                value.bytes = self.text_bytes(text);
                element(arg::TEXT, value)
            })
            .collect();
        self.list(key, list);
    }

    /// A list of paths, or of what else the system takes as it takes them,
    /// such as the arguments of a program.
    pub fn paths(&mut self, name: &str, paths: impl IntoIterator<Item = VPath>) {
        let Some(key) = self.key(name) else { return };
        let list = paths
            .into_iter()
            .map(|path| {
                let mut value = zeroed();
                value.bytes = self.path_bytes(path);
                element(arg::PATH, value)
            })
            .collect();
        self.list(key, list);
    }

    /// A list of locations.
    pub fn locations(&mut self, name: &str, locations: Vec<Location>) {
        let Some(key) = self.key(name) else { return };
        let list = locations
            .iter()
            .map(|at| {
                let mut value = zeroed();
                value.location = raw_location(at);
                element(arg::LOCATION, value)
            })
            .collect();
        self.keep(locations);
        self.list(key, list);
    }

    fn list(&mut self, key: &'static Key, list: Vec<RickArg>) {
        let mut value = zeroed();
        value.array = self.array(list);
        self.put(key, arg::LIST, value);
    }

    /// An array the arguments keep.
    pub(crate) fn array<T: Structure>(&mut self, elements: Vec<T>) -> RickArray {
        let len = elements.len() as u64;
        RickArray {
            ptr: self.keep(elements).cast(),
            len,
            stride: size_of::<T>() as u64,
        }
    }

    /// The arguments of `fill` as an array, kept here.
    fn inner(&mut self, keys: &'static [Key], fill: impl FnOnce(&mut Self)) -> RickArray {
        let keys = std::mem::replace(&mut self.keys, keys);
        let args = std::mem::take(&mut self.args);
        fill(self);
        self.keys = keys;
        let inner = std::mem::replace(&mut self.args, args);
        self.array(inner)
    }

    /// A record.
    pub fn record(&mut self, name: &str, fill: impl FnOnce(&mut Self)) {
        let Some(key) = self.key(name) else { return };
        let Type::Record(record) = key.ty else {
            return self.fail(bad(format!("`{name}` is no record")));
        };
        let mut value = zeroed();
        value.array = self.inner(record.keys, fill);
        self.put(key, arg::RECORD, value);
    }

    /// A list of records, one for each of `items`.
    pub fn records<T>(
        &mut self,
        name: &str,
        items: impl IntoIterator<Item = T>,
        mut fill: impl FnMut(&mut Self, T),
    ) {
        let Some(key) = self.key(name) else { return };
        let Type::List(Type::Record(record)) = key.ty else {
            return self.fail(bad(format!("`{name}` is no list of records")));
        };
        let list = items
            .into_iter()
            .map(|item| {
                let mut value = zeroed();
                value.array = self.inner(record.keys, |inner| fill(inner, item));
                element(arg::RECORD, value)
            })
            .collect();
        self.list(key, list);
    }

    /// Structures, each made of one of `items`.
    pub(crate) fn structures<T, S: Structure>(
        &mut self,
        name: &str,
        items: impl IntoIterator<Item = T>,
        mut make: impl FnMut(&mut Self, T) -> S,
    ) {
        if let Some(key) = self.key(name) {
            if !matches!(key.ty, Type::Structures(shape) if shape.name == S::SHAPE.name) {
                return self.fail(bad(format!("`{name}` takes no {}", S::SHAPE.name)));
            }
            let elements = items.into_iter().map(|item| make(self, item)).collect();
            let mut value = zeroed();
            value.array = self.array::<S>(elements);
            self.put(key, arg::STRUCTURES, value);
        }
    }

    /// One structure that begins with its size.
    pub(crate) fn structure<S: Structure>(
        &mut self,
        name: &str,
        make: impl FnOnce(&mut Self) -> S,
    ) {
        if let Some(key) = self.key(name) {
            if !matches!(key.ty, Type::Structure(shape) if shape.name == S::SHAPE.name) {
                return self.fail(bad(format!("`{name}` takes no {}", S::SHAPE.name)));
            }
            let structure = make(self);
            let mut value = zeroed();
            value.structure = self.keep(vec![structure]).cast();
            self.put(key, arg::STRUCTURE, value);
        }
    }

    /// Everything, ready to leave.
    ///
    /// # Errors
    ///
    /// What went wrong while it was put together.
    pub fn finish(mut self) -> Result<Packed<'a>, Fault> {
        match self.fault.take() {
            Some(fault) => Err(fault),
            None => Ok(Packed(self)),
        }
    }
}

impl Drop for Pack<'_> {
    fn drop(&mut self) {
        // Not empty only when the arguments did not leave.
        for given in self.given.drain(..) {
            given.take_back();
        }
    }
}

/// Arguments that are complete.
pub struct Packed<'a>(Pack<'a>);

impl Packed<'_> {
    /// Hands the arguments to `to`; what is given with them is the other
    /// side's from here on.
    pub(crate) fn leave<R>(mut self, to: impl FnOnce(RickArray) -> R) -> R {
        let array = RickArray::of(&self.0.args);
        self.0.given.clear();
        to(array)
    }

    /// The same for an answer, which is freed later.
    pub(crate) fn left(mut self) -> (RickArray, Self) {
        self.0.given.clear();
        (RickArray::of(&self.0.args), self)
    }
}

/// An error as a structure, with its texts.
pub(crate) struct RawError {
    pub(crate) raw: RickError,
    _texts: [String; 2],
}

impl RawError {
    pub(crate) fn of(fault: &Fault) -> Self {
        let (kind, io, message, extension) = match fault {
            Fault::UnknownCall => (error::UNKNOWN_CALL, 0, String::new(), String::new()),
            Fault::Panicked(m) => (error::PANICKED, 0, m.clone(), String::new()),
            Fault::Bad(m) => (error::BAD_CALL, 0, m.clone(), String::new()),
            Fault::Failed(e) => crate::convert::error_parts(e),
        };
        let texts = [message, extension];
        Self {
            raw: RickError {
                size: size_field::<RickError>(),
                kind,
                io,
                reserved: 0,
                message: RickBytes::of(texts[0].as_bytes()),
                extension: RickBytes::of(texts[1].as_bytes()),
            },
            _texts: texts,
        }
    }
}

pub(crate) fn zeroed() -> RickValue {
    // SAFETY: a union of numbers, pointers and structures of those: zero is
    // a value of each.
    unsafe { std::mem::zeroed() }
}

fn uint(number: u64) -> RickValue {
    let mut value = zeroed();
    value.uint = number;
    value
}

fn element(kind: u32, value: RickValue) -> RickArg {
    RickArg {
        key: RickBytes::zero(),
        kind,
        marks: 0,
        value,
    }
}

pub(crate) fn raw_location(at: &Location) -> RickLocation {
    RickLocation {
        provider: RickBytes::of(at.provider.0.as_bytes()),
        path: RickBytes::of(at.path.as_bytes()),
    }
}

/// A buffer of this side as the other is handed it.
fn lend_buffer(buffer: Buffer) -> RickBuffer {
    unsafe extern "C" fn give_back(owner: *mut c_void) {
        crate::link::guard((), || {
            // SAFETY: made by `Box::into_raw` below; given back once.
            drop(unsafe { Box::from_raw(owner.cast::<Buffer>()) });
        });
    }
    let buffer = Box::new(buffer);
    // Asked for once: the owner's own code answers, and a pointer and a
    // length of two answers might not belong together.
    let bytes = RickBytes::of(&buffer);
    RickBuffer {
        ptr: bytes.ptr,
        len: bytes.len,
        owner: Box::into_raw(buffer).cast(),
        give_back: Some(give_back),
    }
}

/// A buffer of the other side, given back when it is dropped.
pub(crate) struct Owned(pub(crate) RickBuffer);

// SAFETY: the interface says that a buffer does not change and may be given
// back from any thread.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

impl AsRef<[u8]> for Owned {
    fn as_ref(&self) -> &[u8] {
        let RickBuffer { ptr, len, .. } = self.0;
        // SAFETY: the memory stays until it is given back, which is when
        // this is dropped. A pointer that cannot be right reads as empty.
        unsafe { RickBytes { ptr, len }.get() }.unwrap_or(&[])
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some(give_back) = self.0.give_back {
            // SAFETY: the function that came with the buffer, called once.
            unsafe { give_back(self.0.owner) };
        }
    }
}

/// A structure that lies with the other side for as long as `'a`.
pub(crate) struct Loan<'a> {
    ptr: *const c_void,
    shape: &'static Shape,
    lent: PhantomData<&'a ()>,
}

impl Drop for Loan<'_> {
    fn drop(&mut self) {
        if let Some(give_back) = self.shape.give_back
            && !self.ptr.is_null()
        {
            // SAFETY: a structure of this shape, whose content was not
            // taken: `Args::structure` forgets the loan it reads.
            unsafe { give_back(self.ptr) };
        }
    }
}

/// A value taken apart.
pub(crate) enum Value<'a> {
    Nothing,
    Uint(u64),
    Int(i64),
    Float(f64),
    Text(&'a str),
    Bytes(&'a [u8]),
    /// None for one no clock here can show.
    Time(Option<SystemTime>),
    Location(Location),
    Handle(Remote),
    Buffer(Buffer),
    Structure(Loan<'a>),
    Structures(RickArray),
    List(Vec<Value<'a>>),
    Record(Args<'a>),
}

/// Arguments that were checked against their keys.
pub struct Args<'a> {
    link: Arc<Link>,
    values: Vec<(&'static Key, Value<'a>)>,
}

impl<'a> Args<'a> {
    /// Takes the arguments apart.
    ///
    /// Handles and buffers are taken hold of first, all of them; so an error
    /// here gives them back.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when a needed one is missing or one has another type,
    /// and *unsupported* for one that must be understood and is not known.
    ///
    /// # Safety
    ///
    /// `array` is one of [`RickArg`]s the other side of `link` handed over,
    /// lent for `'a`.
    pub(crate) unsafe fn take(
        link: &Arc<Link>,
        array: RickArray,
        keys: &'static [Key],
    ) -> Result<Self, Fault> {
        // SAFETY: the caller's word.
        let args = unsafe { raw_args(array)? };
        let mut values: Vec<(&'static Key, Value<'a>)> = Vec::with_capacity(args.len());
        let mut fault = None;
        for raw in args {
            // SAFETY: lent for `'a` with the array.
            let name = unsafe { raw.key.get() }.unwrap_or(b"?");
            let key = keys.iter().find(|k| k.name.as_bytes() == name);
            // SAFETY: as above.
            let value = unsafe { value(link, &raw, key.map(|k| &k.ty)) };
            match (key, value) {
                (Some(key), Ok(Value::Nothing)) if key.needed => {
                    fault.get_or_insert(bad(format!("nothing in `{}`", key.name)));
                }
                (Some(key), Ok(value)) => values.push((key, value)),
                (Some(key), Err(what)) => {
                    fault.get_or_insert(bad(format!("`{}`: {what}", key.name)));
                }
                (None, _) if raw.marks & marks::MUST_BE_UNDERSTOOD != 0 => {
                    fault.get_or_insert(Fault::Failed(Error::Unsupported(
                        "a newer side asks for something this one does not know",
                    )));
                }
                // Known or not, a handle or a buffer in it is given back.
                (None, _) => {}
            }
        }
        for key in keys {
            if key.needed && !values.iter().any(|(k, _)| k.name == key.name) {
                fault.get_or_insert(bad(format!("`{}` is missing", key.name)));
            }
        }
        match fault {
            Some(fault) => Err(fault),
            None => Ok(Self {
                link: Arc::clone(link),
                values,
            }),
        }
    }

    /// The link the arguments came over.
    #[must_use]
    pub fn link(&self) -> &Arc<Link> {
        &self.link
    }

    fn find(&self, name: &str) -> Option<&Value<'a>> {
        let found = self.values.iter().find(|(key, _)| key.name == name);
        found.map(|(_, value)| value)
    }

    fn pull(&mut self, name: &str) -> Option<Value<'a>> {
        let at = self.values.iter().position(|(key, _)| key.name == name)?;
        Some(self.values.swap_remove(at).1)
    }

    /// Whether the sender mentioned it, if only to say that there is none.
    #[must_use]
    pub fn mentions(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// Whether there is a value.
    #[must_use]
    pub fn given(&self, name: &str) -> bool {
        self.find(name)
            .is_some_and(|value| !matches!(value, Value::Nothing))
    }

    /// The key that is there, of a record that holds one of many.
    #[must_use]
    pub fn first(&self) -> Option<&'static str> {
        self.values.first().map(|(key, _)| key.name)
    }

    /// Yes or no; *no* when it is not there.
    #[must_use]
    pub fn bool(&self, name: &str) -> bool {
        self.uint(name) == Some(1)
    }

    /// A whole number, or flags.
    #[must_use]
    pub fn uint(&self, name: &str) -> Option<u64> {
        match self.find(name) {
            Some(Value::Uint(number)) => Some(*number),
            _ => None,
        }
    }

    /// A whole number with a sign.
    #[must_use]
    pub fn int(&self, name: &str) -> Option<i64> {
        match self.find(name) {
            Some(Value::Int(number)) => Some(*number),
            _ => None,
        }
    }

    /// A floating point number.
    #[must_use]
    pub fn float(&self, name: &str) -> Option<f64> {
        match self.find(name) {
            Some(Value::Float(number)) => Some(*number),
            _ => None,
        }
    }

    /// Text.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<&'a str> {
        match self.find(name) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// Text that has to be there.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not.
    pub fn some_text(&self, name: &str) -> Result<&'a str, Fault> {
        self.text(name).ok_or_else(|| missing(name))
    }

    /// Bytes.
    #[must_use]
    pub fn bytes(&self, name: &str) -> &'a [u8] {
        match self.find(name) {
            Some(Value::Bytes(bytes)) => bytes,
            _ => &[],
        }
    }

    /// A path.
    #[must_use]
    pub fn path(&self, name: &str) -> Option<VPath> {
        match self.find(name) {
            Some(Value::Bytes(path)) => Some(VPath::from_bytes(*path)),
            _ => None,
        }
    }

    /// A path as the system's own functions take one; `None` also for one
    /// that cannot be a path here.
    #[must_use]
    pub fn system_path(&self, name: &str) -> Option<PathBuf> {
        sys::paths::to_path(&self.path(name)?).ok()
    }

    /// A point in time.
    #[must_use]
    pub fn time(&self, name: &str) -> Option<SystemTime> {
        match self.find(name) {
            Some(Value::Time(time)) => *time,
            _ => None,
        }
    }

    /// A location.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there.
    pub fn location(&self, name: &str) -> Result<&Location, Fault> {
        match self.find(name) {
            Some(Value::Location(at)) => Ok(at),
            _ => Err(missing(name)),
        }
    }

    /// An object of the other side.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there, or was taken before.
    pub fn object(&mut self, name: &str) -> Result<Remote, Fault> {
        match self.pull(name) {
            Some(Value::Handle(remote)) => Ok(remote),
            _ => Err(missing(name)),
        }
    }

    /// A buffer.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there, or was taken before.
    pub fn buffer(&mut self, name: &str) -> Result<Buffer, Fault> {
        match self.pull(name) {
            Some(Value::Buffer(buffer)) => Ok(buffer),
            _ => Err(missing(name)),
        }
    }

    /// A list of buffers; empty when it is not there.
    #[must_use]
    pub fn buffers(&mut self, name: &str) -> Vec<Buffer> {
        let buffer = |value| match value {
            Value::Buffer(buffer) => Some(buffer),
            _ => None,
        };
        match self.pull(name) {
            Some(Value::List(list)) => list.into_iter().filter_map(buffer).collect(),
            _ => Vec::new(),
        }
    }

    /// A list of texts; empty when it is not there.
    #[must_use]
    pub fn texts(&self, name: &str) -> Vec<&'a str> {
        let text = |value: &Value<'a>| match value {
            Value::Text(text) => Some(*text),
            _ => None,
        };
        match self.find(name) {
            Some(Value::List(list)) => list.iter().filter_map(text).collect(),
            _ => Vec::new(),
        }
    }

    /// A list of paths as the system's own functions take them.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there, or one of them cannot be a path
    /// here: none is left out.
    pub fn system_paths(&self, name: &str) -> Result<Vec<PathBuf>, Fault> {
        let path = |value: &Value<'_>| match value {
            Value::Bytes(path) => sys::paths::to_path(&VPath::from_bytes(*path)).ok(),
            _ => None,
        };
        match self.find(name) {
            Some(Value::List(list)) => list.iter().map(path).collect::<Option<_>>(),
            _ => None,
        }
        .ok_or_else(|| missing(name))
    }

    /// A list of locations; empty when it is not there.
    #[must_use]
    pub fn locations(&mut self, name: &str) -> Vec<Location> {
        let location = |value| match value {
            Value::Location(at) => Some(at),
            _ => None,
        };
        match self.pull(name) {
            Some(Value::List(list)) => list.into_iter().filter_map(location).collect(),
            _ => Vec::new(),
        }
    }

    /// A record.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there, or was taken before.
    pub fn record(&mut self, name: &str) -> Result<Self, Fault> {
        match self.pull(name) {
            Some(Value::Record(record)) => Ok(record),
            _ => Err(missing(name)),
        }
    }

    /// A list of records; empty when it is not there.
    #[must_use]
    pub fn records(&mut self, name: &str) -> Vec<Self> {
        let record = |value| match value {
            Value::Record(record) => Some(record),
            _ => None,
        };
        match self.pull(name) {
            Some(Value::List(list)) => list.into_iter().filter_map(record).collect(),
            _ => Vec::new(),
        }
    }

    /// An array of the structures of this shape, which is what the contract
    /// says of the key: another one would be read as what it is not.
    pub(crate) fn raw_array(&self, name: &str, shape: &Shape) -> Option<RickArray> {
        let (key, value) = self.values.iter().find(|(key, _)| key.name == name)?;
        match (&key.ty, value) {
            (Type::Structures(of), Value::Structures(array)) if of.name == shape.name => {
                Some(*array)
            }
            _ => None,
        }
    }

    /// One structure; what it holds is the reader's from here on.
    pub(crate) fn structure<T: Structure>(&mut self, name: &str) -> Result<T, Fault> {
        let Some(Value::Structure(loan)) = self.pull(name) else {
            return Err(missing(name));
        };
        if loan.shape.name != T::SHAPE.name {
            return Err(bad(format!("`{name}` is no {}", T::SHAPE.name)));
        }
        // SAFETY: the other side handed over a structure of this shape,
        // which is lent like the arguments.
        let structure = unsafe { alone::<T>(loan.ptr) };
        if structure.is_some() {
            std::mem::forget(loan);
        }
        structure.ok_or_else(|| bad(format!("`{name}` is no {}", T::SHAPE.name)))
    }
}

/// What a needed argument that is not there is refused with.
#[must_use]
pub fn missing(name: &str) -> Fault {
    bad(format!("`{name}` is missing"))
}

/// The arguments of an array, as many bytes of each as both sides know.
///
/// # Safety
///
/// The array is one of [`RickArg`]s, lent while the result is used.
unsafe fn raw_args(array: RickArray) -> Result<Vec<RickArg>, Fault> {
    if !array.fits(&RickArg::SHAPE) {
        return Err(bad("no array of arguments"));
    }
    // SAFETY: it fits, and the index is inside.
    Ok((0..array.len)
        .map(|at| unsafe { array.element(at) })
        .collect())
}

/// Takes one value apart, as the type `ty` when the key is known. What it
/// hands over is taken hold of whatever comes out.
///
/// # Safety
///
/// `raw` is an argument the other side handed over, lent for `'a`.
unsafe fn value<'a>(
    link: &Arc<Link>,
    raw: &RickArg,
    ty: Option<&Type>,
) -> Result<Value<'a>, String> {
    let value = raw.value;
    // SAFETY: `kind` says which field of the union was written, the rest is
    // zero, and every field is plain data. What they point to is lent for
    // `'a`, by the caller's word.
    let taken = unsafe {
        match raw.kind {
            arg::NOTHING => Value::Nothing,
            arg::BOOL | arg::UINT => Value::Uint(value.uint),
            arg::INT => Value::Int(value.int),
            arg::FLOAT => Value::Float(value.float),
            arg::TEXT => {
                let bytes = value.bytes.get().ok_or("a null pointer")?;
                Value::Text(std::str::from_utf8(bytes).map_err(|_| "not UTF-8")?)
            }
            arg::BYTES | arg::PATH => Value::Bytes(value.bytes.get().ok_or("a null pointer")?),
            arg::TIME => {
                let [secs, nanos] = value.time;
                Value::Time(u32::try_from(nanos).ok().and_then(|n| time_of(secs, n)))
            }
            arg::LOCATION => Value::Location(location(link, value.location)?.ok_or("no provider")?),
            arg::HANDLE => Value::Handle(Remote::new(link, value.uint).ok_or("no handle")?),
            arg::BUFFER => Value::Buffer(Buffer::new(Owned(value.buffer))),
            arg::STRUCTURE => match ty {
                Some(Type::Structure(shape)) => Value::Structure(Loan {
                    ptr: value.structure,
                    shape,
                    lent: PhantomData,
                }),
                _ => return Err("an unknown structure".to_owned()),
            },
            arg::STRUCTURES => Value::Structures(value.array),
            arg::LIST => {
                let of = match ty {
                    Some(Type::List(of)) => Some(*of),
                    _ => None,
                };
                let args = raw_args(value.array).map_err(|e| e.to_string())?;
                // All of them are taken before the first error is looked at.
                let list: Vec<_> = args.iter().map(|raw| self::value(link, raw, of)).collect();
                Value::List(list.into_iter().collect::<Result<_, _>>()?)
            }
            arg::RECORD => {
                let keys = match ty {
                    Some(Type::Record(record)) => record.keys,
                    _ => &[],
                };
                Value::Record(Args::take(link, value.array, keys).map_err(|e| e.to_string())?)
            }
            // Newer than this side: known to nobody here, whatever the key.
            _ => return Err("an unknown type".to_owned()),
        }
    };
    match ty {
        Some(ty) if !is(&taken, ty, raw.kind) => Err(format!(
            "a {} where another type belongs",
            ARG.variants
                .iter()
                .find(|v| v.number == raw.kind)
                .map_or("value", |v| v.name)
        )),
        _ => Ok(taken),
    }
}

/// Whether a value of the wire type `kind` is what `ty` says.
fn is(value: &Value<'_>, ty: &Type, kind: u32) -> bool {
    match (ty, value) {
        (_, Value::Nothing) => true,
        (Type::Bool, _) => kind == arg::BOOL,
        (Type::Uint | Type::Flags(_), _) => kind == arg::UINT,
        (Type::Int, _) => kind == arg::INT,
        (Type::Float, _) => kind == arg::FLOAT,
        (Type::Text | Type::Name(_), _) => kind == arg::TEXT,
        (Type::Bytes, _) => kind == arg::BYTES,
        (Type::Path, _) => kind == arg::PATH,
        (Type::Time, _) => kind == arg::TIME,
        (Type::Location, _) => kind == arg::LOCATION,
        (Type::Handle, _) => kind == arg::HANDLE,
        (Type::Buffer, _) => kind == arg::BUFFER,
        (Type::Structure(_), _) => kind == arg::STRUCTURE,
        (Type::Structures(_), _) => kind == arg::STRUCTURES,
        (Type::List(_), _) => kind == arg::LIST,
        (Type::Record(_), _) => kind == arg::RECORD,
    }
}

/// A location the other side lent; `None` for one that was not given.
///
/// # Safety
///
/// Its bytes are there.
pub(crate) unsafe fn location(
    link: &Link,
    raw: RickLocation,
) -> Result<Option<Location>, &'static str> {
    // SAFETY: the caller's word.
    let (provider, path) = unsafe { (raw.provider.get(), raw.path.get()) };
    let (Some(provider), Some(path)) = (provider, path) else {
        return Err("a null pointer");
    };
    if provider.is_empty() {
        return Ok(None);
    }
    let provider = std::str::from_utf8(provider).map_err(|_| "not UTF-8")?;
    let provider = link.name(provider).ok_or("too many names")?;
    Ok(Some(Location::new(
        ProviderId(provider),
        VPath::from_bytes(path),
    )))
}

impl Args<'_> {
    /// The variant an argument names; an unknown one as the enumeration
    /// says.
    ///
    /// # Errors
    ///
    /// *Unsupported* for one that is refused when it is unknown.
    pub fn name(&self, name: &str, of: &Enumeration) -> Result<&'static str, Fault> {
        let known = of.named(self.some_text(name)?);
        known
            .map(|v| v.name)
            .ok_or(Fault::Failed(Error::Unsupported(
                "a newer side asks for something this one does not know",
            )))
    }
}

/// Seconds since 1970, rounded down, and the nanoseconds on top.
pub(crate) fn time_parts(time: SystemTime) -> (i64, u32) {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => (
            i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
            after.subsec_nanos(),
        ),
        Err(before) => {
            let before = before.duration();
            let secs = i64::try_from(before.as_secs()).map_or(i64::MIN, |s| -s);
            match before.subsec_nanos() {
                0 => (secs, 0),
                nanos => (secs.saturating_sub(1), 1_000_000_000 - nanos),
            }
        }
    }
}

/// The time of such parts; `None` for one this system cannot hold.
pub(crate) fn time_of(secs: i64, nanos: u32) -> Option<SystemTime> {
    if nanos >= 1_000_000_000 {
        return None;
    }
    let whole = std::time::Duration::from_secs(secs.unsigned_abs());
    let time = if secs < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(whole)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(whole)
    };
    time?.checked_add(std::time::Duration::from_nanos(nanos.into()))
}
