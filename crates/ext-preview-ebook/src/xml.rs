//! The XML files of a book as a stream of pieces. Books are made by all
//! kinds of tools, so the reader is lenient: a name counts without its
//! namespace, an end tag that fits nothing is passed over, and a file that
//! breaks off gives what stands before that.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// How many characters of one text are kept: a title or the name of a
/// chapter is far shorter.
const MAX_TEXT: usize = 1000;

/// A piece of an XML file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    /// A tag opens; every one that opens also closes.
    Start(Tag),
    /// The tag of this name closes.
    End(String),
    /// Text, as it is written.
    Text(String),
}

/// A tag that opens, its name and those of its attributes in lower case and
/// without a namespace.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Tag {
    pub name: String,
    attributes: Vec<(String, String)>,
}

impl Tag {
    /// The value of the attribute `name`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Whether the attribute `name` has `word` among its words.
    pub fn has(&self, name: &str, word: &str) -> bool {
        self.attribute(name)
            .is_some_and(|value| value.split_whitespace().any(|one| one == word))
    }

    fn read(tag: &BytesStart<'_>) -> Self {
        let attributes = tag
            .attributes()
            .with_checks(false)
            .map_while(Result::ok)
            .map(|attribute| {
                let value = String::from_utf8_lossy(&attribute.value).into_owned();
                (local(attribute.key.as_ref()), decoded(&value))
            })
            .collect();
        Self {
            name: local(tag.name().as_ref()),
            attributes,
        }
    }
}

/// A name without its namespace, in lower case.
fn local(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    let local = name.rsplit_once(':').map_or(&*name, |(_, local)| local);
    local.to_ascii_lowercase()
}

/// Text with its entities put in, those of HTML too.
fn decoded(text: &str) -> String {
    html_escape::decode_html_entities(text).into_owned()
}

/// The pieces of `text`, up to its end or to where it is no XML any more.
pub(crate) fn pieces(text: &str) -> impl Iterator<Item = Piece> {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.expand_empty_elements = true;
    config.check_end_names = false;
    config.allow_unmatched_ends = true;
    config.allow_dangling_amp = true;
    std::iter::from_fn(move || {
        loop {
            return Some(match reader.read_event().ok()? {
                Event::Start(tag) => Piece::Start(Tag::read(&tag)),
                Event::End(tag) => Piece::End(local(tag.name().as_ref())),
                Event::Text(text) => Piece::Text(String::from_utf8_lossy(&text).into_owned()),
                Event::CData(text) => Piece::Text(String::from_utf8_lossy(&text).into_owned()),
                Event::GeneralRef(name) => {
                    Piece::Text(decoded(&format!("&{};", String::from_utf8_lossy(&name))))
                }
                Event::Eof => return None,
                Event::Empty(_)
                | Event::Comment(_)
                | Event::Decl(_)
                | Event::PI(_)
                | Event::DocType(_) => continue,
            });
        }
    })
}

/// The text of a title or a name, collected piece by piece.
#[derive(Debug, Default)]
pub(crate) struct Words(String);

impl Words {
    pub fn push(&mut self, more: &str) {
        if self.0.len() < 4 * MAX_TEXT {
            self.0.push_str(more);
        }
    }

    /// The words on one line; `None` when there are none.
    pub fn take(&mut self) -> Option<String> {
        let text = std::mem::take(&mut self.0);
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!line.is_empty()).then(|| line.chars().take(MAX_TEXT).collect())
    }
}
