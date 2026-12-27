//! Reading the JSON of a notebook.
//!
//! What the document shows is picked out while the file is read, and all
//! else is passed over, so the memory it takes does not depend on what the
//! file is made of. A value of another kind than the format has is left out;
//! only broken JSON is an error.

use std::cell::Cell as Shared;
use std::fmt;
use std::marker::PhantomData;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use types::CancelToken;

use crate::error::NotebookError;

/// At most this many cells are kept; the others are counted.
pub const MAX_CELLS: usize = 1000;

/// At most this many results of a cell are kept; the others are counted.
/// What a cell prints is one, however many pieces it is stored in.
const MAX_OUTPUTS: usize = 100;

/// At most this many pictures attached to a cell are kept.
const MAX_ATTACHMENTS: usize = 50;

/// How much of a cell's text, or of a result in Markdown or HTML, is kept.
const MARKUP: usize = 256 * 1024;

/// How much of what a cell printed is kept. More than is shown of it: colour
/// codes and the states of a progress bar go.
const PRINTED: usize = 1024 * 1024;

/// How long a name may be: of a kernel, a language, an error.
const NAME: usize = 200;

/// How long the base64 of a picture may be, with its line breaks.
const PICTURE: usize = ext_preview_markup::IMAGE_LIMIT / 2 * 3;

/// How long the base64 of all pictures together may be.
const PICTURES: usize = ext_preview_markup::IMAGES_LIMIT / 2 * 3;

/// What stands in the address of an embedded picture for its base64, before
/// its place among the pictures that were put aside.
pub const ASIDE: char = '…';

/// Text that is a string or a list of strings in the file, up to a limit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    /// Whether it goes on in the file.
    pub cut: bool,
}

impl Text {
    fn push(&mut self, more: &str, limit: usize) {
        if self.cut {
            return;
        }
        let mut end = more.len().min(limit.saturating_sub(self.text.len()));
        self.cut = end < more.len();
        while !more.is_char_boundary(end) {
            end -= 1;
        }
        self.text.push_str(&more[..end]);
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// A notebook as far as it is shown.
#[derive(Debug, Default)]
pub struct Notebook {
    /// The major and minor version of the format.
    pub format: Option<u64>,
    pub minor: Option<u64>,
    pub about: About,
    pub cells: Vec<Cell>,
    /// How many cells there are, the ones not kept included.
    pub count: usize,
    has_cells: bool,
    worksheets: bool,
}

/// What a notebook says about itself.
#[derive(Debug, Default)]
pub struct About {
    pub title: Text,
    pub kernel: Kernel,
    pub language: Kernel,
}

/// The `kernelspec` or the `language_info` of a notebook.
#[derive(Debug, Default)]
pub struct Kernel {
    pub display_name: Text,
    pub name: Text,
    pub language: Text,
    pub version: Text,
}

/// What a cell holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Code,
    /// Text for another program, or a kind that is not known.
    #[default]
    Raw,
}

#[derive(Debug, Default)]
pub struct Cell {
    pub kind: Kind,
    pub source: Text,
    /// Its place in the order the cells ran in.
    pub number: Option<u64>,
    pub outputs: Vec<Output>,
    /// How many outputs there are, the ones not kept included.
    pub count: usize,
    pub attachments: Attachments,
    /// The pictures that were in the text itself, see [`ASIDE`].
    pub embedded: Vec<Text>,
}

/// A result of a cell. Which kind it is shows in what it has.
#[derive(Debug, Default)]
pub struct Output {
    /// The stream the text was printed to.
    stream: Text,
    /// What was printed.
    pub text: Text,
    pub error: Text,
    pub message: Text,
    pub traceback: Text,
    pub data: Data,
}

/// The same result in several types, of which one is shown.
#[derive(Debug, Default)]
pub struct Data {
    pub pictures: Vec<Text>,
    pub html: Text,
    pub markdown: Text,
    /// The pictures that were in these two, see [`ASIDE`].
    pub embedded: Vec<Text>,
    pub latex: Text,
    pub plain: Text,
    pub svg: bool,
    /// It has a type that only a script can show.
    pub interactive: bool,
    /// Another type, which is not shown.
    pub other: Option<String>,
}

/// The pictures in the text of a cell, by their names.
#[derive(Debug, Default)]
pub struct Attachments(Vec<(String, Data)>);

impl Attachments {
    pub fn get(&self, name: &str) -> Option<&Text> {
        let (_, data) = self.0.iter().rfind(|(known, _)| known == name)?;
        data.pictures.first()
    }
}

/// Types beside the shown ones that only say more about the value.
const COMPANIONS: &[&str] = &[
    "application/vnd.google.colaboratory.",
    "application/vnd.microsoft.",
    "application/vnd.dataresource+json",
];

/// What holds for the whole of a file.
struct Limits<'c> {
    cancel: &'c CancelToken,
    /// How much base64 may still be kept.
    pictures: Shared<usize>,
}

impl Limits<'_> {
    fn check<E: serde::de::Error>(&self) -> Result<(), E> {
        if self.cancel.is_cancelled() {
            return Err(E::custom("cancelled"));
        }
        Ok(())
    }

    /// How long the base64 of the next picture may be.
    fn picture(&self) -> usize {
        PICTURE.min(self.pictures.get())
    }

    /// Takes a picture in; none of one that is too large.
    fn keep(&self, mut picture: Text) -> Text {
        if picture.cut {
            picture.text = String::new();
        }
        self.pictures.set(self.pictures.get() - picture.text.len());
        picture
    }
}

/// Reads the notebook in `bytes`.
pub fn notebook(bytes: &mut [u8], cancel: &CancelToken) -> Result<Notebook, NotebookError> {
    let start = if bytes.starts_with(b"\xEF\xBB\xBF") {
        3
    } else {
        0
    };
    let bytes = &mut bytes[start..];
    let notebook = match parse(bytes, cancel) {
        // Python writes numbers JSON does not have.
        Err(_) if !cancel.is_cancelled() && mend(bytes) => parse(bytes, cancel),
        read => read,
    };
    if cancel.is_cancelled() {
        return Err(NotebookError::Cancelled);
    }
    let notebook = notebook?;
    match notebook.format {
        Some(version) if version < 4 => Err(NotebookError::Old(version)),
        None if notebook.worksheets => Err(NotebookError::Old(3)),
        _ if !notebook.has_cells => Err(NotebookError::Damaged(ext::t!(
            "preview-notebook-reason-no-cells"
        ))),
        _ => Ok(notebook),
    }
}

fn parse(bytes: &[u8], cancel: &CancelToken) -> Result<Notebook, serde_json::Error> {
    let limits = Limits {
        cancel,
        pictures: Shared::new(PICTURES),
    };
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let notebook = Object::new(&limits).deserialize(&mut json)?;
    json.end()?;
    Ok(notebook)
}

/// Replaces what other programs write and JSON does not have, in place: the
/// numbers `NaN` and `Infinity` by 0, and halves of characters. Whether there
/// was any.
fn mend(bytes: &mut [u8]) -> bool {
    let (mut mended, mut string, mut at) = (false, false, 0);
    while at < bytes.len() {
        let rest = &mut bytes[at..];
        at += match rest[0] {
            b'"' => {
                string = !string;
                1
            }
            b'\\' if string => match (surrogate(rest), rest.get(6..).and_then(surrogate)) {
                (Some(true), Some(false)) => 12,
                (Some(_), _) => {
                    rest[2..6].copy_from_slice(b"FFFD");
                    mended = true;
                    6
                }
                (None, _) => 2,
            },
            b'N' | b'I' if !string => {
                let number: &[u8] = if rest[0] == b'N' { b"NaN" } else { b"Infinity" };
                if rest.starts_with(number) {
                    rest[..number.len()].fill(b' ');
                    rest[0] = b'0';
                    mended = true;
                    number.len()
                } else {
                    1
                }
            }
            _ => 1,
        };
    }
    mended
}

/// Whether the escape `bytes` start with is the first half of a character,
/// or the second; `None` for any other.
fn surrogate(bytes: &[u8]) -> Option<bool> {
    let [b'\\', b'u', b'd' | b'D', half, ..] = bytes else {
        return None;
    };
    // The rest of a whole escape: four digits, as its length is relied on.
    if !bytes.get(4..6)?.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    match half.to_ascii_lowercase() {
        b'8'..=b'b' => Some(true),
        b'c'..=b'f' => Some(false),
        _ => None,
    }
}

/// An object, read field by field.
trait Fields: Default {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error>;

    /// Takes in the one that follows it in a list; gives it back when it is
    /// one of its own.
    fn join(&mut self, next: Self) -> Option<Self> {
        Some(next)
    }
}

/// Passes over a value.
fn skip<'de, A: MapAccess<'de>>(map: &mut A) -> Result<(), A::Error> {
    map.next_value::<IgnoredAny>().map(|_| ())
}

/// The methods of a visitor for the kinds of value it leaves out.
macro_rules! left_out {
    ($($kind:ident)*) => {
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a value")
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        $(left_out!(@$kind);)*
    };
    (@number) => {
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
    };
    (@string) => {
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok(Self::Value::default())
        }
    };
    (@list) => {
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(Self::Value::default())
        }
    };
    (@object) => {
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(Self::Value::default())
        }
    };
}

/// Reads an object into a `T`.
struct Object<'c, T>(&'c Limits<'c>, PhantomData<T>);

impl<'c, T> Object<'c, T> {
    fn new(limits: &'c Limits<'c>) -> Self {
        Self(limits, PhantomData)
    }
}

impl<'de, T: Fields> DeserializeSeed<'de> for Object<'_, T> {
    type Value = T;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<T, D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de, T: Fields> Visitor<'de> for Object<'_, T> {
    type Value = T;

    left_out!(number string list);

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
        let mut object = T::default();
        while let Some(key) = map.next_key::<String>()? {
            self.0.check()?;
            object.field(&key, &mut map, self.0)?;
        }
        Ok(object)
    }
}

/// Reads a list of objects: the first ones, and how many there are.
struct List<'c, T>(&'c Limits<'c>, usize, PhantomData<T>);

impl<'de, T: Fields> DeserializeSeed<'de> for List<'_, T> {
    type Value = (Vec<T>, usize);

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de, T: Fields> Visitor<'de> for List<'_, T> {
    type Value = (Vec<T>, usize);

    left_out!(number string object);

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let Self(limits, most, _) = self;
        let mut items: Vec<T> = Vec::new();
        while items.len() < most {
            let Some(next) = seq.next_element_seed(Object::<T>::new(limits))? else {
                let count = items.len();
                return Ok((items, count));
            };
            let next = match items.last_mut() {
                Some(last) => last.join(next),
                None => Some(next),
            };
            items.extend(next);
        }
        let mut count = items.len();
        while seq.next_element::<IgnoredAny>()?.is_some() {
            count += 1;
        }
        Ok((items, count))
    }
}

/// Reads a string or a list of strings.
struct Strings<'t> {
    into: &'t mut Text,
    limit: usize,
    /// What stands between the strings of a list.
    between: &'static str,
}

impl<'de> DeserializeSeed<'de> for Strings<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strings<'_> {
    type Value = ();

    left_out!(number object);

    fn visit_str<E>(self, text: &str) -> Result<(), E> {
        self.into.push(text, self.limit);
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let Self {
            into,
            limit,
            between,
        } = self;
        while seq
            .next_element_seed(Strings {
                into: &mut *into,
                limit,
                between,
            })?
            .is_some()
        {
            into.push(between, limit);
        }
        Ok(())
    }
}

/// Reads a whole number.
struct Number;

impl<'de> DeserializeSeed<'de> for Number {
    type Value = Option<u64>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Option<u64>, D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Number {
    type Value = Option<u64>;

    left_out!(string list object);

    fn visit_u64<E>(self, number: u64) -> Result<Option<u64>, E> {
        Ok(Some(number))
    }

    fn visit_i64<E>(self, _: i64) -> Result<Option<u64>, E> {
        Ok(None)
    }
}

/// The next value, as text of at most `limit` bytes.
fn text<'de, A: MapAccess<'de>>(map: &mut A, limit: usize) -> Result<Text, A::Error> {
    lines(map, limit, "")
}

fn lines<'de, A: MapAccess<'de>>(
    map: &mut A,
    limit: usize,
    between: &'static str,
) -> Result<Text, A::Error> {
    let mut text = Text::default();
    map.next_value_seed(Strings {
        into: &mut text,
        limit,
        between,
    })?;
    Ok(text)
}

/// Where the base64 of the first embedded picture in `text` starts and ends,
/// and whether its address is in quotes, as that of an HTML tag.
fn base64(text: &str) -> Option<(usize, usize, bool)> {
    const SIGN: &str = "data:image/";
    text.match_indices(SIGN).find_map(|(at, _)| {
        let address = &text.as_bytes()[at..];
        // `data:image/png;base64,`; a type is short.
        let comma = address.iter().take(64).position(|b| *b == b',')?;
        if !address[..comma].ends_with(b";base64") {
            return None;
        }
        let quoted = text[..at].ends_with(['"', '\'']);
        let start = at + comma + 1;
        let length = text.as_bytes()[start..].iter().position(|b| {
            let line_end = quoted && matches!(b, b'\r' | b'\n');
            !(b.is_ascii_alphanumeric() || b"+/=%-_".contains(b) || line_end)
        });
        Some((start, length.map_or(text.len(), |l| start + l), quoted))
    })
}

/// The next value, as Markdown or HTML of at most [`MARKUP`] bytes. Pictures
/// embedded in it go to `embedded`, as they are longer than any text, but not
/// from HTML in Markdown: that is shown as it is written. Until they are found
/// the text is held as a whole.
fn markup<'de, A: MapAccess<'de>>(
    map: &mut A,
    limits: &Limits,
    embedded: &mut Vec<Text>,
    markdown: bool,
) -> Result<Text, A::Error> {
    let whole = text(map, usize::MAX)?.text;
    let mut kept = Text::default();
    let mut rest = whole.as_str();
    while !kept.cut
        && let Some((start, end, quoted)) = base64(rest)
    {
        kept.push(&rest[..start], MARKUP);
        if markdown && quoted {
            kept.push(&ASIDE.to_string(), MARKUP);
        } else {
            let mut picture = Text::default();
            picture.push(&rest[start..end], limits.picture());
            kept.push(&format!("{ASIDE}{}", embedded.len()), MARKUP);
            embedded.push(limits.keep(picture));
        }
        rest = &rest[end..];
    }
    kept.push(rest, MARKUP);
    Ok(kept)
}

impl Fields for Notebook {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "nbformat" => self.format = map.next_value_seed(Number)?,
            "nbformat_minor" => self.minor = map.next_value_seed(Number)?,
            "metadata" => self.about = map.next_value_seed(Object::new(limits))?,
            "cells" => {
                self.has_cells = true;
                (self.cells, self.count) =
                    map.next_value_seed(List(limits, MAX_CELLS, PhantomData))?;
            }
            _ => {
                self.worksheets |= key == "worksheets";
                skip(map)?;
            }
        }
        Ok(())
    }
}

impl Fields for About {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "title" => self.title = text(map, NAME)?,
            "kernelspec" => self.kernel = map.next_value_seed(Object::new(limits))?,
            "language_info" => self.language = map.next_value_seed(Object::new(limits))?,
            _ => skip(map)?,
        }
        Ok(())
    }
}

impl Fields for Kernel {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        _: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "display_name" => self.display_name = text(map, NAME)?,
            "name" => self.name = text(map, NAME)?,
            "language" => self.language = text(map, NAME)?,
            "version" => self.version = text(map, NAME)?,
            _ => skip(map)?,
        }
        Ok(())
    }
}

impl Fields for Cell {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "cell_type" => {
                self.kind = match text(map, NAME)?.text.as_str() {
                    "markdown" => Kind::Markdown,
                    "code" => Kind::Code,
                    _ => Kind::Raw,
                }
            }
            // Programs write the type of a cell first.
            "source" if self.kind == Kind::Markdown => {
                self.source = markup(map, limits, &mut self.embedded, true)?;
            }
            "source" => self.source = text(map, MARKUP)?,
            "execution_count" => self.number = map.next_value_seed(Number)?,
            "outputs" => {
                (self.outputs, self.count) =
                    map.next_value_seed(List(limits, MAX_OUTPUTS, PhantomData))?;
            }
            "attachments" => self.attachments = map.next_value_seed(Object::new(limits))?,
            _ => skip(map)?,
        }
        Ok(())
    }
}

impl Fields for Attachments {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        if self.0.len() < MAX_ATTACHMENTS {
            let data = map.next_value_seed(Object::new(limits))?;
            self.0.push((key.to_owned(), data));
        } else {
            skip(map)?;
        }
        Ok(())
    }
}

impl Fields for Output {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "name" => self.stream = text(map, NAME)?,
            "text" => self.text = text(map, PRINTED)?,
            "ename" => self.error = text(map, NAME)?,
            "evalue" => self.message = text(map, MARKUP)?,
            // A list of parts, each a few lines.
            "traceback" => self.traceback = lines(map, PRINTED, "\n")?,
            "data" => self.data = map.next_value_seed(Object::new(limits))?,
            _ => skip(map)?,
        }
        Ok(())
    }

    /// What was printed to the same stream piece by piece is one text.
    fn join(&mut self, next: Self) -> Option<Self> {
        if self.stream.text.is_empty() || self.stream != next.stream {
            return Some(next);
        }
        self.text.push(&next.text.text, PRINTED);
        self.text.cut |= next.text.cut;
        None
    }
}

impl Fields for Data {
    fn field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
        limits: &Limits,
    ) -> Result<(), A::Error> {
        match key {
            "image/png" | "image/jpeg" => {
                let picture = limits.keep(text(map, limits.picture())?);
                // The type may be there more than once in a damaged file.
                self.pictures.truncate(1);
                self.pictures.push(picture);
            }
            "text/html" => self.html = markup(map, limits, &mut self.embedded, false)?,
            "text/markdown" => self.markdown = markup(map, limits, &mut self.embedded, true)?,
            "text/latex" => self.latex = text(map, MARKUP)?,
            "text/plain" => self.plain = text(map, PRINTED)?,
            _ => {
                if key == "image/svg+xml" {
                    self.svg = true;
                } else if COMPANIONS.iter().any(|known| key.starts_with(known)) {
                    // Nothing to show.
                } else if key == "application/javascript" || key.starts_with("application/vnd.") {
                    self.interactive = true;
                } else if self.other.is_none() {
                    self.other = Some(key.chars().take(NAME).collect());
                }
                skip(map)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_half_characters_are_mended_outside_and_inside_strings() {
        let mended = |text: &str| {
            let mut bytes = text.as_bytes().to_vec();
            mend(&mut bytes).then(|| String::from_utf8(bytes).unwrap_or_default())
        };
        assert_eq!(
            mended(r#"[NaN, -Infinity, "NaN \" Infinity"]"#).as_deref(),
            Some(r#"[0  , -0       , "NaN \" Infinity"]"#)
        );
        assert_eq!(
            mended(r#"["\ud83d\ude00 \ud83d \ude00x \\ud83d"]"#).as_deref(),
            Some(r#"["\ud83d\ude00 \uFFFD \uFFFDx \\ud83d"]"#)
        );
        for whole in [
            r#"["a\u00e9b"]"#,
            r#"{"a": null}"#,
            r#""\ud8"#,
            "\"\\",
            "N",
            "",
        ] {
            assert_eq!(mended(whole), None, "{whole}");
        }
    }
}
