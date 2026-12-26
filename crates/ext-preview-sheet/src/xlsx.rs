//! XLSX and XLSM: Office Open XML workbooks (ECMA-376, part 1, 18).
//!
//! A workbook is a zip of XML parts that name each other: the list of the
//! sheets, the number formats, the texts all sheets share, and a part for
//! each sheet. Opening one reads the first three; the cells of a sheet are
//! read as a stream when it is shown, and no more of them than [`Builder`]
//! has room for. Of the lists only what the cells need is kept, within
//! limits, because a file of a few KiB can be made that unpacks to
//! gigabytes.

use ext::t;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Cursor, Read as _};
use std::ops::Range;

use types::CancelToken;
use zip::read::ZipFile;

use crate::error::SheetError;
use crate::table::{Builder, MAX_COLUMNS, Table};
use crate::value::Kind;
use crate::xml::{Piece, Tag, Xml, append};
use crate::{Facts, MAX_NAMES, MAX_SHEETS, SheetName, value};

/// The largest document properties that are read.
const MAX_FACTS: u64 = 4 * 1024 * 1024;

/// How many cell formats a workbook has at most: Excel allows 65,490, other
/// programs may write more.
const MAX_FORMATS: usize = 1_000_000;

/// How much memory the table of texts takes at most.
const MAX_TEXTS: usize = 512 * 1024 * 1024;

type Archive = zip::ZipArchive<Cursor<Vec<u8>>>;
type Part<'a> = BufReader<ZipFile<'a, Cursor<Vec<u8>>>>;

/// An opened workbook.
pub(crate) struct Workbook {
    archive: Archive,
    /// The sheets with cells, in the file's order.
    pub names: Vec<SheetName>,
    /// The part of each of them.
    parts: Vec<String>,
    /// The table of texts, one after the other.
    text: String,
    /// Where each of them is.
    texts: Vec<Range<usize>>,
    /// What each cell format makes of a number.
    kinds: Vec<Kind>,
    is_1904: bool,
    pub facts: Facts,
}

impl Workbook {
    pub fn open(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Self, SheetError> {
        let archive = Archive::new(Cursor::new(bytes)).map_err(SheetError::damaged)?;
        let mut book = Self {
            archive,
            names: Vec::new(),
            parts: Vec::new(),
            text: String::new(),
            texts: Vec::new(),
            kinds: Vec::new(),
            is_1904: false,
            facts: Facts::default(),
        };
        // The one part with a fixed name says which the others are.
        let root = links(&mut book.archive, "", |_| false, cancel)?;
        let main = root
            .of_kind("officeDocument")
            .unwrap_or("xl/workbook.xml")
            .to_owned();
        let listed = book.list(&main, cancel)?;
        let ids: HashSet<&str> = listed.iter().map(|(id, _)| id.as_str()).collect();
        let links = links(&mut book.archive, &main, |id| ids.contains(id), cancel)?;
        for (id, name) in listed {
            // A chart is one picture, and a dialogue has no cells.
            if let Some((kind, part)) = links.by_id.get(&id)
                && matches!(
                    kind.as_str(),
                    "worksheet" | "xlMacrosheet" | "xlIntlMacrosheet"
                )
            {
                book.names.push(name);
                book.parts.push(part.clone());
            }
        }
        if book.names.is_empty() {
            return Err(SheetError::NoSheets);
        }
        // Without a link they may still be where every program has them.
        let folder = main.rsplit_once('/').map_or("", |(folder, _)| folder);
        let part = |kind, name| match links.of_kind(kind) {
            Some(part) => part.to_owned(),
            None => resolve(folder, name),
        };
        book.kinds = formats(&mut book.archive, &part("styles", "styles.xml"), cancel)?;
        book.shared_texts(&part("sharedStrings", "sharedStrings.xml"), cancel)?;
        for kind in ["core-properties", "extended-properties"] {
            if let Some(part) = root.of_kind(kind) {
                book.read_facts(part, cancel);
            }
        }
        if cancel.is_cancelled() {
            return Err(SheetError::Cancelled);
        }
        Ok(book)
    }

    /// Reads the list of the sheets: the link to each and its name.
    fn list(
        &mut self,
        main: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<(String, SheetName)>, SheetError> {
        let mut xml = Xml::new(part(&mut self.archive, main)?, cancel);
        let mut listed: Vec<(String, SheetName)> = Vec::new();
        let mut size = 0usize;
        loop {
            match xml.next()? {
                Piece::Start(tag) => match tag.local_name() {
                    // Excel adds a second one, of an extension, without it.
                    "workbookPr" => {
                        if let Some(value) = tag.attribute("date1904") {
                            self.is_1904 = is_true(value);
                        }
                    }
                    "sheet" => {
                        // The link is in a namespace whose prefix is up to
                        // the program.
                        let id = tag
                            .attributes()
                            .find(|(key, _)| key.ends_with(":id"))
                            .map_or("", |(_, id)| id)
                            .to_owned();
                        let name = tag.attribute("name").unwrap_or_default().to_owned();
                        size += id.len() + name.len();
                        if listed.len() >= MAX_SHEETS {
                            return Err(SheetError::TooLarge(t!(
                                "preview-sheet-reason-too-many-sheets"
                            )));
                        }
                        if size > MAX_NAMES {
                            return Err(SheetError::TooLarge(t!(
                                "preview-sheet-reason-endless-names"
                            )));
                        }
                        let state = tag.attribute("state").unwrap_or("visible");
                        let hidden = state != "visible";
                        listed.push((id, SheetName { name, hidden }));
                    }
                    _ => {}
                },
                Piece::Eof => return Ok(listed),
                Piece::End | Piece::Text(_) => {}
            }
        }
    }

    /// Reads the table of texts.
    fn shared_texts(&mut self, name: &str, cancel: &CancelToken) -> Result<(), SheetError> {
        // Some programs name the part and leave it out where it is empty.
        let Some(index) = find(&self.archive, name) else {
            return Ok(());
        };
        let mut xml = Xml::new(by_index(&mut self.archive, index)?, cancel);
        loop {
            match xml.next()? {
                Piece::Start(tag) if tag.local_name() == "si" => {
                    let text = xml.rich()?;
                    let start = self.text.len();
                    self.text.push_str(&text);
                    self.texts.push(start..self.text.len());
                    let size = self.text.len() + self.texts.len() * size_of::<Range<usize>>();
                    if size > MAX_TEXTS {
                        return Err(SheetError::TooLarge(t!(
                            "preview-sheet-reason-too-much-text"
                        )));
                    }
                }
                Piece::Eof => return Ok(()),
                Piece::Start(_) | Piece::End | Piece::Text(_) => {}
            }
        }
    }

    /// Reads what a part with document properties says; one that cannot be
    /// read says nothing.
    fn read_facts(&mut self, name: &str, cancel: &CancelToken) {
        let Ok(part) = part(&mut self.archive, name) else {
            return;
        };
        let mut xml = Xml::new(part.take(MAX_FACTS), cancel);
        while let Ok(piece) = xml.next() {
            let tag = match piece {
                Piece::Start(tag) => tag,
                Piece::Eof => break,
                Piece::End | Piece::Text(_) => continue,
            };
            let field = match tag.local_name() {
                "title" => &mut self.facts.title,
                "subject" => &mut self.facts.subject,
                "creator" => &mut self.facts.author,
                "lastModifiedBy" => &mut self.facts.last_author,
                "created" => &mut self.facts.created,
                "modified" => &mut self.facts.modified,
                "Application" => &mut self.facts.application,
                _ => continue,
            };
            let Ok(text) = xml.text() else { break };
            *field = Some(text);
        }
    }

    /// Reads the cells of the sheet at `index`.
    pub fn sheet(&mut self, index: usize, cancel: &CancelToken) -> Result<Table, SheetError> {
        let name = self.parts.get(index).ok_or(SheetError::NoSheets)?;
        let mut xml = Xml::new(part(&mut self.archive, name)?, cancel);
        let mut builder = Builder::default();
        // What stands before the cells is not nested in anything else.
        loop {
            match xml.next()? {
                Piece::Start(tag) if tag.local_name() == "sheetData" => break,
                Piece::Eof => return Ok(builder.finish()),
                Piece::Start(_) | Piece::End | Piece::Text(_) => {}
            }
        }
        let context = Context {
            text: &self.text,
            texts: &self.texts,
            kinds: &self.kinds,
            is_1904: self.is_1904,
        };
        let mut row = 0u32;
        loop {
            match xml.inside()? {
                Piece::Start(tag) if tag.local_name() == "row" => {
                    // Rows and cells may leave out where they are, which is
                    // after the one before.
                    let named = tag.attribute("r").and_then(|row| row.trim().parse().ok());
                    row = named.map_or(row, |row: u32| row.saturating_sub(1));
                    if !xml.take_row(&mut row, &context, &mut builder)? {
                        break;
                    }
                    row = row.saturating_add(1);
                }
                Piece::Start(_) => xml.skip()?,
                Piece::End => break,
                Piece::Text(_) | Piece::Eof => {}
            }
        }
        Ok(builder.finish())
    }
}

/// What the cells of all sheets refer to.
struct Context<'a> {
    text: &'a str,
    texts: &'a [Range<usize>],
    kinds: &'a [Kind],
    is_1904: bool,
}

/// Reading the cells of a sheet.
impl<R: BufRead> Xml<'_, R> {
    /// Takes the cells of the row whose tag opened last; `false` once the
    /// table is full. A cell can name another row than its row does.
    fn take_row(
        &mut self,
        row: &mut u32,
        context: &Context<'_>,
        builder: &mut Builder,
    ) -> Result<bool, SheetError> {
        let mut column = 0u32;
        loop {
            match self.inside()? {
                Piece::Start(tag) if tag.local_name() == "c" => {
                    if let Some(place) = tag.attribute("r").and_then(place) {
                        (*row, column) = place;
                    }
                    if !self.take_cell(&tag, (*row, column), context, builder)? {
                        return Ok(false);
                    }
                    column = column.saturating_add(1);
                }
                Piece::Start(_) => self.skip()?,
                Piece::End => return Ok(true),
                Piece::Text(_) | Piece::Eof => {}
            }
        }
    }

    /// Takes the value of the cell whose tag opened last.
    fn take_cell(
        &mut self,
        tag: &Tag,
        (row, column): (u32, u32),
        context: &Context<'_>,
        builder: &mut Builder,
    ) -> Result<bool, SheetError> {
        let mut value = String::new();
        loop {
            match self.inside()? {
                Piece::Start(tag) => match tag.local_name() {
                    "v" => value = self.text()?,
                    "is" => value = self.rich()?,
                    // The formula, and what later versions added.
                    _ => self.skip()?,
                },
                Piece::End => break,
                Piece::Text(_) | Piece::Eof => {}
            }
        }
        if value.is_empty() {
            return Ok(true);
        }
        let text = match tag.attribute("t").unwrap_or("n") {
            "s" => {
                let index = value.trim().parse::<usize>().ok();
                let text = index.and_then(|index| context.texts.get(index));
                let Some(text) = text else {
                    return Err(SheetError::damaged(t!("preview-sheet-reason-text-missing")));
                };
                return Ok(builder.push(row, column, &context.text[text.clone()]));
            }
            "n" => match value.trim().parse::<f64>() {
                Ok(number) => {
                    let style = tag.attribute("s").and_then(|s| s.trim().parse().ok());
                    let kind = context.kinds.get(style.unwrap_or(0usize));
                    kind.copied()
                        .unwrap_or_default()
                        .text(number, context.is_1904)
                }
                Err(_) => value,
            },
            "b" => value::boolean(is_true(&value)).to_owned(),
            "d" => value::iso_date(value.trim()),
            // The result of a formula.
            "str" => unescape(&value),
            // A text in the cell itself, or the name of an error.
            _ => value,
        };
        Ok(builder.push(row, column, &text))
    }

    /// The text up to the end of the tag that opened last, which has it in
    /// one piece or in several with a font each. How its characters are
    /// read, in Japanese, is not part of it.
    fn rich(&mut self) -> Result<String, SheetError> {
        let mut text = String::new();
        let mut depth = 1usize;
        while depth > 0 {
            match self.inside()? {
                Piece::Start(tag) => match tag.local_name() {
                    "t" => {
                        let more = self.text()?;
                        // As Excel does: the blanks around a text are part
                        // of it only where the file says so.
                        let more = if tag.attribute("xml:space") == Some("preserve") {
                            more.as_str()
                        } else {
                            more.trim_matches([' ', '\t', '\r', '\n'])
                        };
                        append(&mut text, &unescape(more));
                    }
                    "r" => depth += 1,
                    _ => self.skip()?,
                },
                Piece::End => depth -= 1,
                Piece::Text(_) | Piece::Eof => {}
            }
        }
        Ok(text)
    }
}

/// The row and the column of a cell from its name, `B7`, counted from 0.
fn place(name: &str) -> Option<(u32, u32)> {
    let name = name.trim();
    let digits = name.find(|c: char| c.is_ascii_digit())?;
    let (letters, row) = name.split_at(digits);
    let row: u32 = row.parse().ok()?;
    let mut column = 0u32;
    for letter in letters.bytes() {
        let letter = letter.to_ascii_uppercase();
        if !letter.is_ascii_uppercase() || column > MAX_COLUMNS {
            return None;
        }
        column = column * 26 + u32::from(letter - b'A') + 1;
    }
    Some((row.checked_sub(1)?, column.checked_sub(1)?))
}

fn is_true(text: &str) -> bool {
    matches!(text.trim(), "1" | "true")
}

/// A text with the characters XML does not allow, which stand in it as
/// `_x000D_`, by their number in UTF-16.
fn unescape(text: &str) -> String {
    let unit = |text: &str| {
        let digits = text.strip_prefix("_x")?.get(..5)?.strip_suffix('_')?;
        let is_hex = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
        is_hex.then(|| u16::from_str_radix(digits, 16).ok())?
    };
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        plain.push_str(&rest[..at]);
        rest = &rest[at..];
        let mut units = Vec::new();
        // Two of them for one character may follow each other.
        while let Some(next) = unit(rest) {
            units.push(next);
            rest = &rest[7..];
        }
        if units.is_empty() {
            plain.push_str("_x");
            rest = &rest[2..];
        } else {
            plain.push_str(&String::from_utf16_lossy(&units));
        }
    }
    plain.push_str(rest);
    plain
}

/// The links of a part to others.
#[derive(Default)]
struct Links {
    /// The first of each kind that is looked for.
    kinds: HashMap<&'static str, String>,
    /// The wanted ones by their name: the kind, and the part.
    by_id: HashMap<String, (String, String)>,
}

impl Links {
    fn of_kind(&self, kind: &str) -> Option<&str> {
        self.kinds.get(kind).map(String::as_str)
    }
}

/// Reads the links of the part `name`, or of the whole file for no name:
/// those to the parts a workbook has once, and those `wanted` by name.
fn links(
    archive: &mut Archive,
    name: &str,
    wanted: impl Fn(&str) -> bool,
    cancel: &CancelToken,
) -> Result<Links, SheetError> {
    const ONCE: [&str; 5] = [
        "officeDocument",
        "core-properties",
        "extended-properties",
        "styles",
        "sharedStrings",
    ];
    let mut links = Links::default();
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
    let Some(index) = find(archive, &format!("{folder}/_rels/{file}.rels")) else {
        return Ok(links);
    };
    let mut xml = Xml::new(by_index(archive, index)?, cancel);
    let mut size = 0usize;
    loop {
        match xml.next()? {
            Piece::Start(tag) if tag.local_name() == "Relationship" => {
                let attribute = |name| tag.attribute(name).unwrap_or_default();
                // The kind is the end of an address, of which there are two
                // variants.
                let kind = attribute("Type").rsplit('/').next().unwrap_or_default();
                let id = attribute("Id");
                let once = ONCE.into_iter().find(|once| *once == kind);
                let is_wanted = wanted(id) && !links.by_id.contains_key(id);
                if once.is_none() && !is_wanted {
                    continue;
                }
                let target = resolve(folder, attribute("Target"));
                if is_wanted {
                    size += id.len() + kind.len() + target.len();
                    if size > MAX_NAMES {
                        return Err(SheetError::TooLarge(t!(
                            "preview-sheet-reason-endless-parts"
                        )));
                    }
                    let link = (kind.to_owned(), target.clone());
                    links.by_id.insert(id.to_owned(), link);
                }
                if let Some(once) = once {
                    links.kinds.entry(once).or_insert(target);
                }
            }
            Piece::Eof => return Ok(links),
            Piece::Start(_) | Piece::End | Piece::Text(_) => {}
        }
    }
}

/// The name of the part that `target` is in a part of `folder`.
fn resolve(folder: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let from = if target.starts_with('/') { "" } else { folder };
    let mut path: Vec<&str> = Vec::new();
    for step in from.split('/').chain(target.split('/')) {
        match step {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            step => path.push(step),
        }
    }
    path.join("/")
}

/// Reads the number formats: what each cell format makes of a number.
fn formats(
    archive: &mut Archive,
    name: &str,
    cancel: &CancelToken,
) -> Result<Vec<Kind>, SheetError> {
    let mut kinds = Vec::new();
    let Some(index) = find(archive, name) else {
        return Ok(kinds);
    };
    let mut xml = Xml::new(by_index(archive, index)?, cancel);
    let mut formats: HashMap<u32, Kind> = HashMap::new();
    loop {
        match xml.next()? {
            Piece::Start(tag) => {
                let id = || -> Option<u32> { tag.attribute("numFmtId")?.trim().parse().ok() };
                match tag.local_name() {
                    "numFmt" => {
                        if let (Some(id), Some(code)) = (id(), tag.attribute("formatCode")) {
                            formats.insert(id, Kind::of(code));
                        }
                    }
                    "xf" => {
                        let id = id().unwrap_or(0);
                        let kind = formats.get(&id).copied();
                        kinds.push(kind.unwrap_or_else(|| Kind::built_in(id)));
                    }
                    // Formats that no cell names.
                    "cellStyleXfs" | "dxfs" | "extLst" => xml.skip()?,
                    _ => {}
                }
                if kinds.len() > MAX_FORMATS || formats.len() > MAX_FORMATS {
                    return Err(SheetError::TooLarge(t!(
                        "preview-sheet-reason-too-many-formats"
                    )));
                }
            }
            Piece::Eof => return Ok(kinds),
            Piece::End | Piece::Text(_) => {}
        }
    }
}

/// The position of the part `name`, whose spelling may differ: in capitals
/// or not, with either slash.
fn find(archive: &Archive, name: &str) -> Option<usize> {
    let name = name.trim_start_matches('/');
    archive.index_for_name(name).or_else(|| {
        archive.file_names_raw().position(|other| {
            let other = other.strip_prefix(b"/").unwrap_or(other);
            other.len() == name.len()
                && other.iter().zip(name.bytes()).all(|(a, b)| {
                    let a = if *a == b'\\' { b'/' } else { *a };
                    a.eq_ignore_ascii_case(&b)
                })
        })
    })
}

fn part<'a>(archive: &'a mut Archive, name: &str) -> Result<Part<'a>, SheetError> {
    let index = find(archive, name)
        .ok_or_else(|| SheetError::damaged(t!("preview-sheet-reason-no-part", name = name)))?;
    by_index(archive, index)
}

fn by_index(archive: &mut Archive, index: usize) -> Result<Part<'_>, SheetError> {
    let part = archive.by_index(index).map_err(SheetError::damaged)?;
    Ok(BufReader::new(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_is_found_by_its_name() {
        for (name, at) in [
            ("A1", Some((0, 0))),
            ("b7", Some((6, 1))),
            ("XFD1048576", Some((1_048_575, 16_383))),
            ("A0", None),
            ("7", None),
            ("B", None),
            ("$B$7", None),
            ("ZZZZZZZZZZ1", None),
        ] {
            assert_eq!(place(name), at, "{name}");
        }
    }

    #[test]
    fn a_link_is_followed_from_the_folder_it_stands_in() {
        for (folder, target, part) in [
            ("xl", "worksheets/sheet1.xml", "xl/worksheets/sheet1.xml"),
            ("xl", "/xl/styles.xml", "xl/styles.xml"),
            ("xl", "./a.xml", "xl/a.xml"),
            ("xl/x", "..\\styles.xml", "xl/styles.xml"),
            ("", "xl\\workbook.xml", "xl/workbook.xml"),
            ("", "../../a.xml", "a.xml"),
        ] {
            assert_eq!(resolve(folder, target), part);
        }
    }

    #[test]
    fn characters_by_their_number_are_read() {
        for (text, plain) in [
            ("a_x000D_b", "a\rb"),
            ("_x005F_x000D_", "_x000D_"),
            ("_xD83D__xDE00_!", "😀!"),
            ("_xD83D_", "\u{FFFD}"),
            ("_x00", "_x00"),
            ("a_x+00D_", "a_x+00D_"),
            ("_x東東_", "_x東東_"),
            ("plain_", "plain_"),
        ] {
            assert_eq!(unescape(text), plain);
        }
    }
}
