//! ODS: the sheets of an OpenDocument workbook.
//!
//! All sheets stand in one part, `content.xml`, which is read as a stream:
//! only the cells of the wanted sheet are kept, and no more of them than
//! [`Builder`] has room for. An OpenDocument file writes equal rows and
//! cells once with a count, so a few bytes may stand for a million rows of
//! sixteen thousand cells; the counts are only followed as far as there is
//! room.

use ext::t;
use std::io::{BufRead, BufReader, Cursor, Read};

use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::{Builder, MAX_COLUMNS, MAX_MEMORY, MAX_ROWS, Table};
use crate::xml::{Piece, Tag, Xml, append};
use crate::{Facts, MAX_NAMES, MAX_SHEETS, SheetName, value};

/// What the stored `mimetype` entry of the zip starts with.
pub(crate) const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";

/// The largest `META-INF/manifest.xml` and `meta.xml` that are read.
const MAX_PART: u64 = 4 * 1024 * 1024;

/// Which sheet to read.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Wanted {
    /// The first one that is not hidden, and the names of all.
    First,
    /// The one at this position.
    At(usize),
}

/// What a pass over the workbook found.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// The sheets passed, in the file's order.
    pub names: Vec<SheetName>,
    /// The sheet that was read, and its position.
    pub table: Option<(usize, Table)>,
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn archive(bytes: &[u8]) -> Result<Archive<'_>, SheetError> {
    zip::ZipArchive::new(Cursor::new(bytes)).map_err(SheetError::damaged)
}

/// A small part of the archive as text; `None` when it is not there.
fn part(archive: &mut Archive<'_>, name: &str) -> Option<String> {
    let mut text = Vec::new();
    let file = archive.by_name(name).ok()?;
    file.take(MAX_PART).read_to_end(&mut text).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// Whether the zip is an OpenDocument spreadsheet though its first entry
/// does not say so, as after it was unpacked and packed again.
pub(crate) fn is_ods(bytes: &[u8]) -> bool {
    let Ok(mut archive) = archive(bytes) else {
        return false;
    };
    ["mimetype", "META-INF/manifest.xml"]
        .iter()
        .any(|name| part(&mut archive, name).is_some_and(|text| text.contains(MIME)))
}

/// Reads the names of the sheets and the first one that is not hidden, or
/// the first where all are.
pub(crate) fn open(bytes: &[u8], cancel: &CancelToken) -> Result<Found, SheetError> {
    // An encrypted document says so in its manifest, whether its parts are
    // encrypted one by one or the whole package is.
    let manifest = part(&mut archive(bytes)?, "META-INF/manifest.xml");
    if manifest.is_some_and(|text| text.contains("encryption-data")) {
        return Err(SheetError::Encrypted);
    }
    let mut found = read(bytes, Wanted::First, cancel)?;
    if found.names.is_empty() {
        return Err(SheetError::NoSheets);
    }
    if found.table.is_none() {
        found.table = read(bytes, Wanted::At(0), cancel)?.table;
    }
    Ok(found)
}

/// Reads one sheet, and the names of those passed on the way.
pub(crate) fn read(
    bytes: &[u8],
    wanted: Wanted,
    cancel: &CancelToken,
) -> Result<Found, SheetError> {
    let mut archive = archive(bytes)?;
    let content = archive
        .by_name("content.xml")
        .map_err(SheetError::damaged)?;
    let mut xml = Xml::new(BufReader::new(content), cancel);
    let mut found = Found::default();
    // The styles of hidden sheets, which come before the sheets.
    let mut hidden: Vec<String> = Vec::new();
    let mut style = None;
    let mut names = 0usize;
    loop {
        match xml.next()? {
            Piece::Start(tag) => match tag.name() {
                "style:style" => style = tag.attribute("style:name").map(str::to_owned),
                // The cells of another file that formulas refer to, kept
                // for when it is not there. LibreOffice names such a table
                // after the file, `'file:///a.ods'#Sheet`.
                "table:table" if tag.attribute("table:name").is_some_and(is_link) => {
                    xml.skip()?;
                }
                "style:table-properties" if tag.attribute("table:display") == Some("false") => {
                    let style = style.take().unwrap_or_default();
                    names += style.len();
                    hidden.push(style);
                    if hidden.len() > MAX_SHEETS || names > MAX_NAMES {
                        return Err(SheetError::TooLarge(t!(
                            "preview-sheet-reason-too-many-hidden"
                        )));
                    }
                }
                "table:table" => {
                    let index = found.names.len();
                    let name = tag.attribute("table:name").unwrap_or_default().to_owned();
                    names += name.len();
                    if index >= MAX_SHEETS || names > MAX_NAMES {
                        return Err(SheetError::TooLarge(t!(
                            "preview-sheet-reason-too-many-sheets"
                        )));
                    }
                    let is_hidden = tag
                        .attribute("table:style-name")
                        .is_some_and(|style| hidden.iter().any(|hidden| hidden == style));
                    found.names.push(SheetName {
                        name,
                        hidden: is_hidden,
                    });
                    let read = match wanted {
                        Wanted::First => found.table.is_none() && !is_hidden,
                        Wanted::At(at) => at == index,
                    };
                    let mut open = 1;
                    if read {
                        let table;
                        (table, open) = xml.table()?;
                        found.table = Some((index, table));
                        if matches!(wanted, Wanted::At(_)) {
                            return Ok(found);
                        }
                    }
                    for _ in 0..open {
                        xml.skip()?;
                    }
                }
                // Not sheets, though they hold tables: the old values of
                // changed cells, and those of links to other programs.
                "table:tracked-changes" | "table:dde-links" => xml.skip()?,
                _ => {}
            },
            Piece::Eof => return Ok(found),
            Piece::End | Piece::Text(_) => {}
        }
    }
}

/// Whether a table of this name keeps the cells of another file.
fn is_link(name: &str) -> bool {
    name.starts_with('\'') && name.contains("'#")
}

/// What `meta.xml` says: title, author, dates.
pub(crate) fn facts(bytes: &[u8]) -> Facts {
    let mut facts = Facts::default();
    let Some(text) = archive(bytes)
        .ok()
        .and_then(|mut archive| part(&mut archive, "meta.xml"))
    else {
        return facts;
    };
    let cancel = CancelToken::new();
    let mut xml = Xml::new(text.as_bytes(), &cancel);
    while let Ok(piece) = xml.next() {
        let tag = match piece {
            Piece::Start(tag) => tag,
            Piece::Eof => break,
            Piece::End | Piece::Text(_) => continue,
        };
        let field = match tag.name() {
            "dc:title" => &mut facts.title,
            "dc:subject" => &mut facts.subject,
            "meta:initial-creator" => &mut facts.author,
            "dc:creator" => &mut facts.last_author,
            "meta:creation-date" => &mut facts.created,
            "dc:date" => &mut facts.modified,
            "meta:generator" => &mut facts.application,
            _ => continue,
        };
        let Ok(text) = xml.text() else { break };
        *field = Some(text);
    }
    facts
}

/// Reading the tables of the document.
impl<R: BufRead> Xml<'_, R> {
    /// The sheet whose tag opened last, and how many of its tags are still
    /// open: none, unless the sheet is cut, whose rest is not read.
    fn table(&mut self) -> Result<(Table, usize), SheetError> {
        let mut builder = Builder::default();
        let mut row = 0u32;
        let mut depth = 1usize;
        while depth > 0 {
            match self.inside()? {
                Piece::Start(tag) => match tag.name() {
                    "table:table-row" => {
                        let count = tag.count("table:number-rows-repeated", MAX_ROWS).max(1);
                        let cells = self.row()?;
                        if !cells.is_empty() {
                            for row in row..row.saturating_add(count) {
                                if !fill(&mut builder, row, &cells, &mut self.watch)? {
                                    return Ok((builder.finish(), depth));
                                }
                            }
                        }
                        row = row.saturating_add(count);
                    }
                    // Pictures and shapes over the sheet, with text of
                    // their own.
                    "table:shapes" | "office:forms" => self.skip()?,
                    _ => depth += 1,
                },
                Piece::End => depth -= 1,
                Piece::Text(_) | Piece::Eof => {}
            }
        }
        Ok((builder.finish(), 0))
    }

    /// The cells with a value of the row whose tag opened last.
    fn row(&mut self) -> Result<Vec<Run>, SheetError> {
        let mut cells = Vec::new();
        let mut column = 0u32;
        // The first cell too many is kept, so that the sheet says it is cut;
        // the ones after it are not.
        let mut full = false;
        let mut size = 0usize;
        loop {
            match self.inside()? {
                Piece::Start(tag)
                    if matches!(tag.name(), "table:table-cell" | "table:covered-table-cell") =>
                {
                    let count = tag
                        .count("table:number-columns-repeated", MAX_COLUMNS)
                        .max(1);
                    let text = self.cell(&tag)?;
                    if !text.is_empty() && !full {
                        size += text.len();
                        full = column >= MAX_COLUMNS || size > MAX_MEMORY;
                        cells.push(Run {
                            column,
                            count,
                            text,
                        });
                    }
                    column = column.saturating_add(count);
                }
                Piece::Start(_) => self.skip()?,
                Piece::End => return Ok(cells),
                Piece::Text(_) | Piece::Eof => {}
            }
        }
    }

    /// The value of the cell whose tag opened last.
    fn cell(&mut self, tag: &Tag) -> Result<String, SheetError> {
        let shown = self.shown()?;
        // LibreOffice writes an error as a string that is empty, Excel as a
        // type of its own; the name of the error is what is shown.
        let is_error = ["office:value-type", "calcext:value-type"]
            .iter()
            .any(|key| tag.attribute(key) == Some("error"));
        if is_error {
            return Ok(shown);
        }
        for (key, value) in tag.attributes() {
            match key {
                "office:value" => {
                    let number = value.trim().parse::<f64>();
                    return Ok(number.map_or_else(|_| value.to_owned(), value::number));
                }
                "office:date-value" => return Ok(value::iso_date(value)),
                "office:time-value" => return Ok(value::iso_duration(value)),
                "office:boolean-value" => {
                    return Ok(value::boolean(value == "true").to_owned());
                }
                "office:string-value" if !value.is_empty() => return Ok(value.to_owned()),
                _ => {}
            }
        }
        Ok(shown)
    }

    /// The text the cell shows: its paragraphs, one per line. A comment and
    /// a shape have text of their own, which is not the cell's.
    fn shown(&mut self) -> Result<String, SheetError> {
        let mut text = String::new();
        let mut paragraphs = 0;
        // Inside paragraphs only: what stands between them is layout.
        let mut depth = 0usize;
        loop {
            match self.inside()? {
                Piece::Start(tag) => match tag.name() {
                    "text:p" if depth == 0 => {
                        if paragraphs > 0 {
                            append(&mut text, "\n");
                        }
                        paragraphs += 1;
                        depth = 1;
                    }
                    "text:s" => {
                        let count = tag.count("text:c", 32_767) as usize;
                        append(&mut text, &" ".repeat(count));
                        self.skip()?;
                    }
                    "text:tab" => {
                        append(&mut text, "\t");
                        self.skip()?;
                    }
                    "text:line-break" => {
                        append(&mut text, "\n");
                        self.skip()?;
                    }
                    name if depth == 0
                        || name.starts_with("draw:")
                        || name.starts_with("office:") =>
                    {
                        self.skip()?;
                    }
                    _ => depth += 1,
                },
                Piece::End if depth == 0 => return Ok(text),
                Piece::End => depth -= 1,
                Piece::Text(more) if depth > 0 => append(&mut text, &more),
                Piece::Text(_) | Piece::Eof => {}
            }
        }
    }
}

/// Equal cells beside each other.
struct Run {
    column: u32,
    count: u32,
    text: String,
}

/// Puts the cells of one row into the sheet; `false` once it is full.
fn fill(
    builder: &mut Builder,
    row: u32,
    cells: &[Run],
    watch: &mut Watch<'_>,
) -> Result<bool, SheetError> {
    for run in cells {
        for column in run.column..run.column.saturating_add(run.count) {
            watch.step()?;
            if !builder.push(row, column, &run.text) {
                return Ok(false);
            }
            if column >= MAX_COLUMNS {
                // The sheet is cut there, however far it goes on.
                break;
            }
        }
    }
    Ok(true)
}
