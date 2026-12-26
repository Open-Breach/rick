//! XML from anywhere as a stream of pieces, within limits: on the length of
//! one piece, on how deep the tags are nested, and with a look at the
//! cancel token on the way.

use std::io::{BufRead, Read};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::MAX_CELL;

/// The longest piece of XML, a tag or a run of text, that is read: nothing
/// in a workbook comes near it.
pub(crate) const MAX_PIECE: usize = 16 * 1024 * 1024;

/// How deep tags may be nested; a workbook has a dozen.
const MAX_DEPTH: usize = 1000;

/// How many attributes a tag has at most, the names of the namespaces among
/// them.
const MAX_ATTRIBUTES: usize = 1000;

/// A tag that opens: its name and its attributes.
pub(crate) struct Tag {
    pub name: String,
    pub attributes: Vec<(String, String)>,
}

impl Tag {
    pub fn attribute(&self, name: &str) -> Option<String> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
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
            return Ok(match event {
                Event::Start(tag) => {
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        return Err(SheetError::TooLarge("its tags are nested too deep"));
                    }
                    Piece::Start(read_tag(&tag)?)
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    Piece::End
                }
                Event::Text(text) => Piece::Text(text.xml10_content().into_owned()),
                Event::CData(text) => Piece::Text(text.xml10_content().into_owned()),
                Event::GeneralRef(entity) => {
                    let known = quick_xml::escape::resolve_predefined_entity(&entity);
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
            Piece::Eof => Err(SheetError::damaged("it ends too early")),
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

fn read_tag(tag: &BytesStart<'_>) -> Result<Tag, SheetError> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes().with_checks(false) {
        if attributes.len() >= MAX_ATTRIBUTES {
            return Err(SheetError::TooLarge("a tag has too many attributes"));
        }
        let attribute = attribute.map_err(SheetError::damaged)?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(SheetError::damaged)?;
        attributes.push((attribute.key.as_ref().to_owned(), value.into_owned()));
    }
    Ok(Tag {
        name: tag.name().as_ref().to_owned(),
        attributes,
    })
}

/// A reader that gives no more than `left` bytes for one piece of XML, so
/// that one endless tag or text cannot fill the memory.
pub(crate) struct Metered<R> {
    reader: R,
    left: usize,
}

impl<R> Metered<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            left: MAX_PIECE,
        }
    }

    /// Allows another [`MAX_PIECE`] bytes, for the next piece.
    pub fn next_piece(&mut self) {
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
