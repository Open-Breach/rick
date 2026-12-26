//! XML from anywhere as a stream of pieces, within limits: on the length of
//! one piece, on how deep the tags are nested, and with a look at the
//! cancel token on the way.

use ext::t;
use std::borrow::Cow;
use std::io::{BufRead, Read};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::MAX_CELL;

/// The longest piece of XML, a tag or a run of text, that is read: nothing
/// in a workbook comes near it.
const MAX_PIECE: usize = 16 * 1024 * 1024;

/// How deep tags may be nested; a workbook has a dozen.
const MAX_DEPTH: usize = 1000;

/// How many attributes a tag has at most, the names of the namespaces among
/// them.
const MAX_ATTRIBUTES: usize = 1000;

/// How long the name of a tag is at most, in bytes.
const MAX_NAME: usize = 1000;

/// How much one part of a workbook may unpack to. A sheet that is cut
/// because it needs more than a preview may take is read up to there only,
/// so it can be larger.
const MAX_PART: u64 = 1024 * 1024 * 1024;

/// A tag that opens: its name and its attributes.
pub(crate) struct Tag {
    /// The name, then the names and the values of the attributes, all in
    /// one: a sheet has millions of tags.
    text: String,
    name: usize,
    /// Where the name and the value of each attribute end.
    attributes: Vec<(usize, usize)>,
}

impl Tag {
    /// The name with its prefix.
    pub fn name(&self) -> &str {
        &self.text[..self.name]
    }

    /// The names and the values of the attributes, in the file's order.
    pub fn attributes(&self) -> impl Iterator<Item = (&str, &str)> {
        let starts = std::iter::once(self.name).chain(self.attributes.iter().map(|(_, end)| *end));
        starts
            .zip(&self.attributes)
            .map(|(start, (name, end))| (&self.text[start..*name], &self.text[*name..*end]))
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }

    /// The name without the prefix of its namespace.
    pub fn local_name(&self) -> &str {
        let name = self.name();
        name.rsplit_once(':').map_or(name, |(_, name)| name)
    }

    /// The count an attribute holds: 1 where it has none, at most `most`.
    pub fn count(&self, name: &str, most: u32) -> u32 {
        let Some(text) = self.attribute(name) else {
            return 1;
        };
        text.trim()
            .parse::<u64>()
            .map_or(1, |count| u32::try_from(count).unwrap_or(most).min(most))
    }
}

/// The next piece of the document.
pub(crate) enum Piece {
    /// A tag opens; every one that opens also closes.
    Start(Tag),
    /// The last tag that opened closes.
    End,
    Text(String),
    Eof,
}

/// The document as a stream of [`Piece`]s.
pub(crate) struct Xml<'a, R> {
    reader: quick_xml::Reader<Metered<R>>,
    buffer: Vec<u8>,
    depth: usize,
    pub watch: Watch<'a>,
}

impl<'a, R: BufRead> Xml<'a, R> {
    pub fn new(reader: R, cancel: &'a CancelToken) -> Self {
        let mut reader = quick_xml::Reader::from_reader(Metered::new(reader));
        reader.config_mut().expand_empty_elements = true;
        Self {
            reader,
            buffer: Vec::new(),
            depth: 0,
            watch: Watch::new(cancel),
        }
    }

    pub fn next(&mut self) -> Result<Piece, SheetError> {
        loop {
            self.watch.step()?;
            self.buffer.clear();
            self.reader.get_mut().next_piece();
            let event = self
                .reader
                .read_event_into(&mut self.buffer)
                .map_err(SheetError::damaged)?;
            if self.reader.buffer_position() > MAX_PART {
                return Err(SheetError::TooLarge(t!(
                    "preview-sheet-reason-unpacks-too-large"
                )));
            }
            return Ok(match event {
                Event::Start(tag) => {
                    self.depth += 1;
                    // The names of all open tags are kept.
                    if self.depth > MAX_DEPTH || tag.name().as_ref().len() > MAX_NAME {
                        return Err(SheetError::TooLarge(t!(
                            "preview-sheet-reason-nested-too-deep"
                        )));
                    }
                    Piece::Start(read_tag(&tag)?)
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    Piece::End
                }
                Event::Text(text) => Piece::Text(readable(text.xml10_content())?),
                Event::CData(text) => Piece::Text(readable(text.xml10_content())?),
                Event::GeneralRef(entity) => {
                    let name = readable(entity.decode())?;
                    let known = quick_xml::escape::resolve_predefined_entity(&name);
                    Piece::Text(match known {
                        Some(text) => text.to_owned(),
                        None => entity
                            .resolve_char_ref()
                            .map_err(SheetError::damaged)?
                            .map_or_else(String::new, String::from),
                    })
                }
                Event::Eof => Piece::Eof,
                Event::Empty(_)
                | Event::Comment(_)
                | Event::Decl(_)
                | Event::PI(_)
                | Event::DocType(_) => continue,
            });
        }
    }

    /// As [`next`](Self::next), inside a tag: the document may not end.
    pub fn inside(&mut self) -> Result<Piece, SheetError> {
        match self.next()? {
            Piece::Eof => Err(SheetError::damaged(t!("preview-sheet-reason-ends-early"))),
            piece => Ok(piece),
        }
    }

    /// Passes everything up to the end of the tag that opened last.
    pub fn skip(&mut self) -> Result<(), SheetError> {
        let mut depth = 1usize;
        while depth > 0 {
            match self.inside()? {
                Piece::Start(_) => depth += 1,
                Piece::End => depth -= 1,
                Piece::Text(_) | Piece::Eof => {}
            }
        }
        Ok(())
    }

    /// The text up to the end of the tag that opened last.
    pub fn text(&mut self) -> Result<String, SheetError> {
        let mut text = String::new();
        let mut depth = 1usize;
        while depth > 0 {
            match self.inside()? {
                Piece::Start(_) => depth += 1,
                Piece::End => depth -= 1,
                Piece::Text(more) => append(&mut text, &more),
                Piece::Eof => {}
            }
        }
        Ok(text)
    }
}

/// Adds to a cell's text, up to [`MAX_CELL`].
pub(crate) fn append(text: &mut String, more: &str) {
    if text.len() <= MAX_CELL {
        text.push_str(more);
    }
}

/// Text in UTF-8, or the error of a file that has something else.
fn readable<E: std::fmt::Display>(text: Result<Cow<'_, str>, E>) -> Result<String, SheetError> {
    text.map(Cow::into_owned).map_err(SheetError::damaged)
}

fn read_tag(tag: &BytesStart<'_>) -> Result<Tag, SheetError> {
    let decoder = tag.decoder();
    let mut text = readable(decoder.decode(tag.name().as_ref()))?;
    let name = text.len();
    let mut attributes = Vec::new();
    for attribute in tag.attributes().with_checks(false) {
        if attributes.len() >= MAX_ATTRIBUTES {
            return Err(SheetError::TooLarge(t!(
                "preview-sheet-reason-too-many-attributes"
            )));
        }
        let attribute = attribute.map_err(SheetError::damaged)?;
        let key = decoder.decode(attribute.key.as_ref());
        text.push_str(&key.map_err(SheetError::damaged)?);
        let key = text.len();
        let value = attribute.decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder);
        text.push_str(&value.map_err(SheetError::damaged)?);
        attributes.push((key, text.len()));
    }
    Ok(Tag {
        text,
        name,
        attributes,
    })
}

/// A reader that gives no more than `left` bytes for one piece of XML, so
/// that one endless tag or text cannot fill the memory.
struct Metered<R> {
    reader: R,
    left: usize,
}

impl<R> Metered<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            left: MAX_PIECE,
        }
    }

    /// Allows another [`MAX_PIECE`] bytes, for the next piece.
    fn next_piece(&mut self) {
        self.left = MAX_PIECE;
    }
}

impl<R: BufRead> Read for Metered<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let available = self.fill_buf()?;
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl<R: BufRead> BufRead for Metered<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.left == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "a piece of its XML is far too long",
            ));
        }
        self.reader.fill_buf()
    }

    fn consume(&mut self, count: usize) {
        self.left = self.left.saturating_sub(count);
        self.reader.consume(count);
    }
}
