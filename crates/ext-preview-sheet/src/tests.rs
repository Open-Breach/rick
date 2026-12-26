//! The workbooks here are of two kinds: `tests/fixtures/budget.*`, one
//! workbook saved by LibreOffice in the three formats, and files the tests
//! make, for what no program saves.

use std::io::{Cursor, Write as _};

use types::{Attrs, EntryId, ProviderId};
use zip::write::SimpleFileOptions;

use super::*;

const XLSX: &[u8] = include_bytes!("../tests/fixtures/budget.xlsx");
const XLS: &[u8] = include_bytes!("../tests/fixtures/budget.xls");
const ODS: &[u8] = include_bytes!("../tests/fixtures/budget.ods");

/// Opens the workbook with the English messages: without them a lookup
/// answers with the key.
fn open(bytes: &[u8]) -> Result<SheetDoc, String> {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    SheetDoc::open(bytes.to_vec(), &CancelToken::new()).map_err(|e| e.to_string())
}

fn opened(bytes: &[u8]) -> SheetDoc {
    open(bytes).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(bytes: &[u8]) -> String {
    match open(bytes) {
        Ok(doc) => panic!("it opened: {doc:?}"),
        Err(error) => error,
    }
}

fn choose(doc: &mut SheetDoc, index: usize) {
    let cancel = CancelToken::new();
    doc.set_control(SHEET, ControlValue::Choice { index, cancel })
        .unwrap_or_else(|e| panic!("sheet {index}: {e}"));
}

fn cells(doc: &SheetDoc) -> Vec<Vec<String>> {
    doc.table().cells(0..usize::MAX)
}

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind,
        size: Some(1),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

/// A zip of `parts`; the first is stored as it is, the others packed.
fn zipped(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (index, (name, data)) in parts.iter().enumerate() {
        let method = if index == 0 {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default().compression_method(method);
        zip.start_file(*name, options)
            .unwrap_or_else(|e| panic!("{e}"));
        zip.write_all(data).unwrap_or_else(|e| panic!("{e}"));
    }
    zip.finish().unwrap_or_else(|e| panic!("{e}")).into_inner()
}

/// An ODS with this `office:spreadsheet`.
fn ods(sheets: &str) -> Vec<u8> {
    ods_with(sheets, "<manifest:manifest/>")
}

fn ods_with(sheets: &str, manifest: &str) -> Vec<u8> {
    let content = format!(
        "<office:document-content><office:automatic-styles>\
         <style:style style:name=\"off\" style:family=\"table\">\
         <style:table-properties table:display=\"false\"/></style:style>\
         </office:automatic-styles><office:body><office:spreadsheet>{sheets}\
         </office:spreadsheet></office:body></office:document-content>"
    );
    zipped(&[
        ("mimetype", ods::MIME.as_bytes()),
        ("META-INF/manifest.xml", manifest.as_bytes()),
        ("content.xml", content.as_bytes()),
    ])
}

/// An XLSX with a sheet of these rows, or with several of them.
fn xlsx(sheets: &[&str]) -> Vec<u8> {
    xlsx_with(sheets, &[])
}

/// The same with more parts, which take the place of those of their name.
fn xlsx_with(sheets: &[&str], more: &[(&str, &str)]) -> Vec<u8> {
    use std::fmt::Write as _;
    let (mut list, mut links) = (String::new(), String::new());
    let mut parts: Vec<(String, String)> = Vec::new();
    for (index, rows) in sheets.iter().enumerate() {
        let n = index + 1;
        let _ = write!(list, "<sheet name=\"S{n}\" sheetId=\"{n}\" r:id=\"r{n}\"/>");
        let _ = write!(
            links,
            "<Relationship Id=\"r{n}\" Type=\"http://x/relationships/worksheet\" \
             Target=\"worksheets/sheet{n}.xml\"/>"
        );
        parts.push((
            format!("xl/worksheets/sheet{n}.xml"),
            format!("<worksheet><sheetData>{rows}</sheetData></worksheet>"),
        ));
    }
    for (name, data) in [
        (
            "xl/workbook.xml",
            format!("<workbook><sheets>{list}</sheets></workbook>"),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!("<Relationships>{links}</Relationships>"),
        ),
        (
            "_rels/.rels",
            "<Relationships><Relationship Id=\"r\" \
             Type=\"http://x/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
             </Relationships>"
                .to_owned(),
        ),
    ] {
        parts.push((name.to_owned(), data));
    }
    parts.retain(|(name, _)| more.iter().all(|(other, _)| name != other));
    let mut all: Vec<(&str, &[u8])> = vec![("[Content_Types].xml", b"<Types/>")];
    all.extend(
        parts
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_bytes())),
    );
    all.extend(more.iter().map(|(name, data)| (*name, data.as_bytes())));
    zipped(&all)
}

/// A compound file with these streams.
fn compound(streams: &[(&str, &[u8])]) -> Vec<u8> {
    let mut file =
        cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap_or_else(|e| panic!("{e}"));
    for (name, data) in streams {
        file.create_stream(name)
            .and_then(|mut stream| stream.write_all(data))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    file.flush().unwrap_or_else(|e| panic!("{e}"));
    file.into_inner().into_inner()
}

fn record(number: u16, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len()).unwrap_or_else(|e| panic!("{e}"));
    let mut bytes = number.to_le_bytes().to_vec();
    bytes.extend(length.to_le_bytes());
    bytes.extend(body);
    bytes
}

/// What begins a part of a workbook of Excel 97, and of one of Excel 5.
const BOF: &[u8] = &[0, 6, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const BOF_5: &[u8] = &[0, 5, 5, 0, 0, 0, 0, 0];

/// An XLS of one sheet with the records `shared` before it and `cells` in
/// it.
fn xls(shared: &[Vec<u8>], cells: &[Vec<u8>]) -> Vec<u8> {
    let mut data = record(0x0809, BOF);
    let shared = shared.concat();
    let start = data.len() + shared.len() + 4 + 6 + 2 + 5 + 4;
    let mut sheet = u32::try_from(start)
        .unwrap_or_else(|e| panic!("{e}"))
        .to_le_bytes()
        .to_vec();
    sheet.extend([0, 0, 5, 0]);
    sheet.extend(b"Sheet");
    data.extend(record(0x0085, &sheet));
    data.extend(shared);
    data.extend(record(0x000A, &[]));
    assert_eq!(data.len(), start);
    data.extend(record(0x0809, BOF));
    data.extend(cells.concat());
    data.extend(record(0x000A, &[]));
    compound(&[("Workbook", &data)])
}

/// A table of texts, each in one byte per character.
fn text_table(texts: &[&str]) -> Vec<u8> {
    let mut table = [0u8; 8].to_vec();
    for text in texts {
        let length = u16::try_from(text.len()).unwrap_or_else(|e| panic!("{e}"));
        table.extend(length.to_le_bytes());
        table.push(0);
        table.extend(text.bytes());
    }
    record(0x00FC, &table)
}

/// The beginning of a cell: its row, its column and its format.
fn cell_at(row: u16, column: u16, format: u16) -> Vec<u8> {
    [row, column, format]
        .iter()
        .flat_map(|n| n.to_le_bytes())
        .collect()
}

/// A cell with a number.
fn number_cell(row: u16, column: u16, format: u16, number: f64) -> Vec<u8> {
    let mut body = cell_at(row, column, format);
    body.extend(number.to_le_bytes());
    record(0x0203, &body)
}

/// A cell with the text at `text` of the table of texts.
fn text_cell(row: u16, column: u16, text: u32) -> Vec<u8> {
    let mut body = cell_at(row, column, 0);
    body.extend(text.to_le_bytes());
    record(0x00FD, &body)
}

#[test]
fn the_three_formats_show_the_same_tables() {
    let budget = vec![
        vec![
            "Item", "Amount", "Share", "Date", "Start", "At", "Hours", "Paid", "Total", "Broken",
        ],
        vec![
            "Rent & heat",
            "1200.5",
            "0.25",
            "2026-12-25",
            "14:30:00",
            "2026-12-25 08:05:30",
            "30:15:00",
            "TRUE",
            "2401",
            "#DIV/0!",
        ],
        vec![
            "Zürich 東京 😀",
            "-3",
            "1E-9",
            "1900-03-01",
            "00:00:01",
            "1999-12-31 23:59:59",
            "00:05:00",
            "FALSE",
            "Rent & heat!",
            "#N/A",
        ],
        vec![],
        vec!["two\nlines", "12345678901", "", "2000-02-29"],
    ];
    for (format, bytes) in [("XLSX", XLSX), ("XLS", XLS), ("ODS", ODS)] {
        let mut doc = opened(bytes);
        assert_eq!(
            doc.names(),
            ["Budget", "Notes", "Secret (hidden)", "Empty"],
            "{format}"
        );
        assert_eq!(doc.current(), 0, "{format}");
        assert_eq!(cells(&doc), budget, "{format}");
        assert_eq!(
            doc.table().header(),
            ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"],
            "{format}"
        );
        let size = format_size(bytes.len());
        assert_eq!(doc.status(), [format, "4 sheets", "5 × 10", &size]);

        choose(&mut doc, 1);
        let mut far = vec![Vec::new(); 5];
        far[2] = vec!["", "", "far from the corner"];
        far[4] = vec!["", "", "7"];
        assert_eq!(cells(&doc), far, "{format}");
        choose(&mut doc, 2);
        assert_eq!(cells(&doc), vec![vec!["hidden value"]], "{format}");
        choose(&mut doc, 3);
        assert_eq!(doc.table().rows(), 0, "{format}");
        assert_eq!(doc.status()[2], "empty sheet", "{format}");
        choose(&mut doc, 0);
        assert_eq!(cells(&doc), budget, "{format}");
    }
}

#[test]
fn file_info_names_the_author_and_the_dates() {
    for (format, bytes) in [("XLSX", XLSX), ("XLS", XLS), ("ODS", ODS)] {
        let sections = opened(bytes).sections();
        assert_eq!(sections.len(), 1);
        let row = |key: &str| {
            sections[0]
                .rows
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(row("Kind"), Some(&*format!("{format} workbook")));
        assert_eq!(row("Author"), Some("Ada Lovelace"), "{format}");
        assert_eq!(row("Title"), Some("Quarterly budget"), "{format}");
        assert_eq!(row("Created"), Some("2026-03-01 09:30"), "{format}");
        assert_eq!(
            row("Sheets"),
            Some("Budget, Notes, Secret (hidden), Empty"),
            "{format}"
        );
    }
}

/// A time no program meant, as the beginning of 1601 in the time zone of the
/// computer, is no date to show.
#[test]
fn file_info_leaves_out_a_time_that_was_never_set() {
    const HOUR: u64 = 36_000_000_000;
    let time = |ticks: u64| [&0x40u32.to_le_bytes()[..], &ticks.to_le_bytes()].concat();
    let mut facts = vec![0; 44];
    facts.extend(48u32.to_le_bytes());
    // The section: its length, and where its two properties are.
    for number in [48u32, 2, 12, 24, 13, 36] {
        facts.extend(number.to_le_bytes());
    }
    facts.extend(time(424 * 365 * 24 * HOUR));
    facts.extend(time(5 * HOUR));
    let sheet = xls(&[], &[number_cell(0, 0, 0, 1.0)]);
    let mut file = cfb::CompoundFile::open(Cursor::new(sheet)).unwrap_or_else(|e| panic!("{e}"));
    file.create_stream("\u{5}SummaryInformation")
        .and_then(|mut stream| stream.write_all(&facts))
        .unwrap_or_else(|e| panic!("{e}"));
    let sections = opened(&file.into_inner().into_inner()).sections();
    let has = |key: &str| sections[0].rows.iter().any(|(name, _)| name == key);
    assert!(has("Created"));
    assert!(!has("Modified"));
}

#[test]
fn a_workbook_is_claimed_by_content_and_name() {
    let score = |name: &str, bytes: &[u8]| {
        SheetPreviewer.score(
            &entry(name, EntryKind::File),
            &bytes[..bytes.len().min(4096)],
        )
    };
    assert_eq!(score("a.xlsx", XLSX), SCORE);
    assert_eq!(score("a.XLSM", XLSX), SCORE);
    assert_eq!(score("a.xls", XLS), SCORE);
    assert_eq!(score("a.ods", ODS), SCORE);
    // Saved under the wrong name of the two, and without one.
    assert_eq!(score("a.xls", XLSX), SCORE);
    assert_eq!(score("download", ODS), SCORE);
    assert_eq!(score("a.xlsx", b""), SCORE);
    // Neither every zip nor every compound file is a workbook, and what
    // programs export as `.xls` is often no workbook at all.
    assert_eq!(score("a.zip", XLSX), 0);
    assert_eq!(score("a.doc", XLS), 0);
    assert_eq!(score("a.xls", b"<html><table>"), 0);
    assert_eq!(score("a.xls", b"name\tage\n"), 0);
    let folder = entry("a.xlsx", EntryKind::Dir);
    assert_eq!(SheetPreviewer.score(&folder, b""), 0);
}

#[test]
fn an_xlsx_saved_as_xls_opens_by_its_content() {
    assert_eq!(
        opened(&xlsx(&["<row><c><v>1</v></c></row>"])).status()[0],
        "XLSX"
    );
}

#[test]
fn a_workbook_of_one_sheet_has_nothing_to_pick() {
    let mut doc = opened(&xlsx(&["<row><c><v>1</v></c></row>"]));
    assert_eq!(doc.controls().len(), 0);
    assert_eq!(doc.status()[1], "1 sheet");
    for index in [1, usize::MAX] {
        let cancel = CancelToken::new();
        let answer = doc.set_control(SHEET, ControlValue::Choice { index, cancel });
        assert!(matches!(answer, Err(Error::Unsupported(_))));
    }
    assert_eq!(cells(&doc), vec![vec!["1"]]);
}

#[test]
fn a_sheet_that_is_given_up_or_damaged_leaves_the_document_where_it_was() {
    let row = "<row><c><v>1</v></c></row>";
    let mut doc = opened(&xlsx(&[row, row, "<row><c t=\"s\"><v>9</v></c></row>"]));
    let cancel = CancelToken::new();
    cancel.cancel();
    let answer = doc.set_control(SHEET, ControlValue::Choice { index: 1, cancel });
    assert!(matches!(answer, Err(Error::Cancelled)), "{answer:?}");
    let cancel = CancelToken::new();
    let answer = doc.set_control(SHEET, ControlValue::Choice { index: 2, cancel });
    let message = answer.map_or_else(|e| e.to_string(), |()| "no error".to_owned());
    assert!(message.contains("damaged"), "{message}");
    assert_eq!(doc.current(), 0);
    assert_eq!(cells(&doc), vec![vec!["1"]]);
}

#[test]
fn opening_can_be_cancelled() {
    for bytes in [XLSX, XLS, ODS] {
        let cancel = CancelToken::new();
        cancel.cancel();
        let answer = SheetDoc::open(bytes.to_vec(), &cancel);
        assert!(matches!(answer, Err(Error::Cancelled)), "{answer:?}");
    }
}

#[test]
fn a_workbook_opens_on_the_first_sheet_that_is_not_hidden() {
    let sheet = |name: &str, style: &str| {
        format!(
            "<table:table table:name=\"{name}\" table:style-name=\"{style}\"><table:table-row>\
             <table:table-cell><text:p>in {name}</text:p></table:table-cell>\
             </table:table-row></table:table>"
        )
    };
    let doc = opened(&ods(&[sheet("a", "off"), sheet("b", "on")].concat()));
    assert_eq!(
        (doc.current(), cells(&doc)),
        (1, vec![vec!["in b".to_owned()]])
    );
    assert_eq!(doc.names(), ["a (hidden)", "b"]);
    let doc = opened(&ods(&[sheet("a", "off"), sheet("b", "off")].concat()));
    assert_eq!(
        (doc.current(), cells(&doc)),
        (0, vec![vec!["in a".to_owned()]])
    );
}

#[test]
fn an_encrypted_workbook_says_so() {
    let manifest = "<manifest:manifest><manifest:file-entry><manifest:encryption-data/>\
                    </manifest:file-entry></manifest:manifest>";
    let pass = [record(0x0809, BOF), record(0x002F, &[1, 0, 1, 0, 1, 0])].concat();
    for bytes in [
        compound(&[("EncryptedPackage", b"?"), ("EncryptionInfo", b"?")]),
        compound(&[("Workbook", &pass)]),
        ods_with("", manifest),
    ] {
        let message = refused(&bytes);
        assert!(message.contains("encrypted"), "{message}");
    }
}

/// A file cut short says that it is damaged, unless nothing of the workbook
/// is missing, and one with bytes changed either opens or says so too; none
/// of them panics.
#[test]
fn a_damaged_workbook_says_so_and_nothing_panics() {
    // A panic that the reader's guard caught would read like this.
    let calm = |message: &str| !message.contains("reading it failed");
    for bytes in [XLSX, XLS, ODS] {
        for part in 1..32 {
            match open(&bytes[..bytes.len() * part / 32]) {
                Err(message) => {
                    assert!(calm(&message) && message.contains("damaged"), "{message}");
                }
                // Cut behind the workbook, in what an XLS holds besides it.
                Ok(doc) => {
                    assert!(bytes == XLS && part > 16, "{part}");
                    assert_eq!(cells(&doc), cells(&opened(bytes)));
                }
            }
        }
        let mut state = 7u32;
        for _ in 0..300 {
            let mut damaged = bytes.to_vec();
            for _ in 0..4 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (state >> 8) as usize % damaged.len();
                damaged[at] = damaged[at].wrapping_add(state.to_le_bytes()[3] | 1);
            }
            if let Err(message) = open(&damaged) {
                assert!(calm(&message), "{message}");
            }
        }
    }
    assert!(refused(b"PK\x03\x04").contains("damaged"));
    assert!(refused(&compound(&[("Other", b"?")])).contains("damaged"));
    assert!(refused(b"").contains("damaged"));
}

/// 200,000 rows open whole, and any of them is at hand at once.
#[test]
fn a_sheet_of_200_000_rows_opens_whole() {
    use std::fmt::Write as _;
    let (mut excel, mut open_document) = (String::new(), String::new());
    for row in 1..=200_000 {
        let _ = write!(
            excel,
            "<row r=\"{row}\"><c r=\"A{row}\"><v>{row}</v></c>\
             <c r=\"B{row}\" t=\"inlineStr\"><is><t>row {row}</t></is></c></row>"
        );
        let _ = write!(
            open_document,
            "<table:table-row><table:table-cell office:value=\"{row}\"/>\
             <table:table-cell><text:p>row {row}</text:p></table:table-cell></table:table-row>"
        );
    }
    let open_document = format!("<table:table table:name=\"S\">{open_document}</table:table>");
    for bytes in [xlsx(&[&excel]), ods(&open_document)] {
        let doc = opened(&bytes);
        assert_eq!(doc.status()[2], "200,000 × 2");
        assert!(!doc.table().is_cut());
        assert!(doc.table().memory() < 32 * 1024 * 1024);
        assert_eq!(
            doc.table().cells(199_999..200_000),
            [["200000", "row 200000"]]
        );
        assert_eq!(
            doc.table().cells(99_999..100_000),
            [["100000", "row 100000"]]
        );
    }
}

/// A few hundred bytes of ODS stand for a million rows of sixteen thousand
/// cells: the sheet shows the rows that fit and says that there are more.
#[test]
fn a_sheet_beyond_the_limit_is_cut_and_says_so() {
    let bytes = ods("<table:table table:name=\"big\">\
         <table:table-row table:number-rows-repeated=\"1048576\">\
         <table:table-cell table:number-columns-repeated=\"16384\"><text:p>x</text:p>\
         </table:table-cell></table:table-row></table:table>\
         <table:table table:name=\"next\"><table:table-row><table:table-cell>\
         <text:p>after it</text:p></table:table-cell></table:table-row></table:table>");
    assert!(bytes.len() < 1500);
    let mut doc = opened(&bytes);
    assert!(doc.table().is_cut());
    assert!(doc.table().memory() <= table::MAX_MEMORY);
    assert!(doc.table().rows() > 900);
    assert!(doc.status()[3].contains("larger"), "{:?}", doc.status());
    choose(&mut doc, 1);
    assert_eq!(cells(&doc), vec![vec!["after it"]]);
    assert!(!doc.table().is_cut());
}

#[test]
fn the_empty_rows_and_cells_below_and_beside_an_ods_take_nothing() {
    let doc = opened(&ods("<table:table table:name=\"S\">\
         <table:table-row table:number-rows-repeated=\"2\"><table:table-cell/></table:table-row>\
         <table:table-row table:number-rows-repeated=\"2\">\
         <table:table-cell table:number-columns-repeated=\"3\"/>\
         <table:table-cell table:number-columns-repeated=\"2\" office:value=\"4\"/>\
         <table:table-cell table:number-columns-repeated=\"16379\"/></table:table-row>\
         <table:table-row table:number-rows-repeated=\"1048572\"><table:table-cell/>\
         </table:table-row></table:table>"));
    let row = vec!["", "", "", "4", "4"];
    assert_eq!(cells(&doc), vec![vec![], vec![], row.clone(), row]);
    assert!(!doc.table().is_cut());
}

#[test]
fn a_cell_of_an_ods_shows_its_own_text_only() {
    let doc = opened(&ods(
        "<table:tracked-changes><table:table-cell><text:p>was</text:p></table:table-cell>\
         </table:tracked-changes><table:table table:name=\"S\"><table:shapes><draw:frame>\
         <text:p>a shape</text:p></draw:frame></table:shapes><table:table-header-rows>\
         <table:table-row><table:table-cell><office:annotation><text:p>a comment</text:p>\
         </office:annotation><text:p>one<text:s text:c=\"3\"/>two &amp; <text:span>thr&#101;e\
         </text:span></text:p><draw:frame><text:p>no</text:p></draw:frame>\
         <text:p>four<text:tab/>five<text:line-break/>six</text:p></table:table-cell>\
         </table:table-row></table:table-header-rows></table:table>",
    ));
    assert_eq!(
        cells(&doc),
        vec![vec!["one   two & three\nfour\tfive\nsix"]]
    );
}

#[test]
fn an_ods_made_to_fill_the_memory_or_never_to_end_is_read_within_the_limits() {
    let table = |rows: &str| {
        ods(&format!(
            "<table:table table:name=\"S\">{rows}</table:table>"
        ))
    };
    // One XML tag without an end, which packs a thousand to one.
    let endless = " ".repeat(17 * 1024 * 1024);
    let message = refused(&ods(&format!("<table:table {endless}/>")));
    assert!(message.contains("far too long"), "{message}");
    // A tag in a tag in a tag.
    let message = refused(&table(&"<table:table-row-group>".repeat(2000)));
    assert!(message.contains("too deep"), "{message}");
    let message = refused(&ods(&format!("<table:table {}/>", "a='' ".repeat(2000))));
    assert!(message.contains("too many attributes"), "{message}");
    // The names of nested tags, which are kept as long as these are open.
    let message = refused(&table(&format!("<{}>", "a".repeat(2000)).repeat(3)));
    assert!(message.contains("too deep"), "{message}");
    // The names of the sheets alone, and those of the hidden styles.
    let styles = "<style:style style:name=\"s\"><style:table-properties \
                  table:display=\"false\"/></style:style>";
    let message = refused(&ods(&styles.repeat(10_001)));
    assert!(message.contains("hidden"), "{message}");
    let long = "n".repeat(3 * 1024 * 1024);
    let message = refused(&ods(
        &format!("<table:table table:name=\"{long}\"/>").repeat(2)
    ));
    assert!(message.contains("too large"), "{message}");
    // A million rows of cells to the right of the last column, or of cells
    // that say they are none.
    let doc = opened(&table(
        "<table:table-row table:number-rows-repeated=\"1048576\">\
         <table:table-cell table:number-columns-repeated=\"16384\"/>\
         <table:table-cell office:value=\"1\" table:number-columns-repeated=\"16384\"/>\
         </table:table-row>",
    ));
    assert!(doc.table().is_cut());
    let none = "<table:table-cell office:value=\"1\" table:number-columns-repeated=\"0\"/>";
    let doc = opened(&table(&format!(
        "<table:table-row table:number-rows-repeated=\"3\">{}</table:table-row>",
        none.repeat(4)
    )));
    assert_eq!(cells(&doc), vec![vec!["1"; 4]; 3]);
}

#[test]
fn an_xlsx_made_to_fill_the_memory_is_refused_or_read_within_the_limits() {
    let row = "<row><c s=\"7\"><v>1</v></c></row>";
    let sheets = format!(
        "<workbook><sheets>{}</sheets></workbook>",
        "<sheet name=\"S\" sheetId=\"1\" r:id=\"r1\"/>".repeat(10_001)
    );
    let names = format!(
        "<workbook><sheets>{}</sheets></workbook>",
        format!("<sheet name=\"{}\" r:id=\"r1\"/>", "n".repeat(3 << 20)).repeat(2)
    );
    let formats = format!(
        "<styleSheet><cellXfs>{}</cellXfs></styleSheet>",
        "<xf/>".repeat(1_000_001)
    );
    let deep = "<a>".repeat(2000);
    let long_names = format!("<{}>", "a".repeat(2000));
    let endless = format!("<a b=\"{}\"/>", "a&lt;".repeat(5 << 20));
    for (name, data, says) in [
        ("xl/workbook.xml", &sheets, "10,000 sheets"),
        ("xl/workbook.xml", &names, "names of its sheets"),
        ("xl/styles.xml", &formats, "cell formats"),
        ("xl/worksheets/sheet1.xml", &deep, "too deep"),
        ("xl/worksheets/sheet1.xml", &long_names, "too deep"),
        ("xl/worksheets/sheet1.xml", &endless, "far too long"),
    ] {
        let message = refused(&xlsx_with(&[row], &[(name, data)]));
        assert!(message.contains(says), "{name}: {message}");
    }
    // A long format is shared by the cells that have it, and links that no
    // sheet needs are not kept.
    let styles = format!(
        "<styleSheet><numFmts><numFmt numFmtId=\"200\" formatCode=\"{}yyyy\"/></numFmts>\
         <cellXfs>{}</cellXfs></styleSheet>",
        "0".repeat(1 << 20),
        "<xf numFmtId=\"200\"/>".repeat(50_000)
    );
    let links = format!(
        "<Relationships>{}<Relationship Id=\"r1\" Type=\"/worksheet\" \
         Target=\"worksheets/sheet1.xml\"/>\
         <Relationship Id=\"r2\" Type=\"/styles\" Target=\"styles.xml\"/></Relationships>",
        "<Relationship Id=\"x\" Type=\"/image\" Target=\"y\"/>".repeat(100_000)
    );
    let doc = opened(&xlsx_with(
        &[row],
        &[
            ("xl/styles.xml", &styles),
            ("xl/_rels/workbook.xml.rels", &links),
        ],
    ));
    assert_eq!(cells(&doc), vec![vec!["1900-01-01"]]);
}

/// What programs may write in other ways than Excel: prefixes, capitals and
/// back slashes, another order, rows and cells without their place, and a
/// picture larger than any sheet.
#[test]
fn an_xlsx_may_be_written_in_many_ways() {
    let root = "<Relationships><Relationship Id=\"a\" \
                Type=\"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument\" \
                Target=\"xl\\Main.xml\"/></Relationships>";
    let main = "<x:workbook><x:workbookPr date1904=\"1\"/><x:sheets>\
                <x:sheet name=\"Chart\" y:id=\"c\"/>\
                <x:sheet name=\"A &amp; B\" state=\"veryHidden\" y:id=\"a\"/>\
                <x:sheet name=\"Lost\" y:id=\"none\"/><x:sheet name=\"C\" y:id=\"b\"/>\
                </x:sheets><x:extLst><x:ext><x15:workbookPr chartTrackingRefBase=\"1\"/>\
                </x:ext></x:extLst></x:workbook>";
    let links = "<Relationships>\
                 <Relationship Id=\"c\" Type=\"/chartsheet\" Target=\"chart.xml\"/>\
                 <Relationship Id=\"b\" Type=\"/worksheet\" Target=\"/xl/Data/B.xml\"/>\
                 <Relationship Id=\"a\" Type=\"/worksheet\" Target=\"../xl/a.xml\"/>\
                 <Relationship Id=\"s\" Type=\"/sharedStrings\" Target=\"texts.xml\"/>\
                 <Relationship Id=\"f\" Type=\"/styles\" Target=\"formats.xml\"/>\
                 </Relationships>";
    let texts = "<x:sst><x:si><x:t> trimmed </x:t></x:si>\
                 <x:si><x:r><x:rPr/><x:t xml:space=\"preserve\">one </x:t></x:r>\
                 <x:r><x:t>two_x000D_</x:t></x:r><x:rPh><x:t>no</x:t></x:rPh></x:si>\
                 <x:si/><x:si><x:t>last</x:t></x:si></x:sst>";
    let formats = "<x:styleSheet><x:cellStyleXfs><x:xf numFmtId=\"14\"/></x:cellStyleXfs>\
                   <x:cellXfs><x:xf/><x:xf numFmtId=\"14\"/><x:xf numFmtId=\"46\"/></x:cellXfs>\
                   <x:dxfs><x:dxf><x:numFmt numFmtId=\"14\" formatCode=\"0\"/></x:dxf></x:dxfs>\
                   </x:styleSheet>";
    let sheet = "<x:worksheet><x:cols><x:col/></x:cols><x:sheetData>\
                 <x:row><x:c t=\"s\"><x:v>0</x:v></x:c><x:c t=\"s\"><x:v> 1 </x:v></x:c>\
                 <x:c t=\"s\"><x:v>2</x:v></x:c><x:c t=\"s\"><x:v>3</x:v></x:c></x:row>\
                 <x:row><x:c s=\"1\"><x:f>1+1</x:f><x:v>1</x:v></x:c><x:c s=\"2\"><x:v>12000</x:v>\
                 </x:c><x:c/><x:c t=\"b\"><x:v>1</x:v></x:c><x:c t=\"e\"><x:v>#N/A</x:v></x:c>\
                 <x:c t=\"str\"><x:v> as it is </x:v></x:c>\
                 <x:c t=\"d\"><x:v>2026-12-25T00:00:00</x:v></x:c>\
                 <x:c t=\"d\"><x:v>4294967295-12-31T23:59:59.9999</x:v></x:c></x:row>\
                 <x:row r=\"5\"><x:c r=\"C5\"><x:v>-0.5</x:v></x:c>\
                 <x:c><x:is><x:t>beside</x:t></x:is></x:c></x:row>\
                 <x:row><x:c><x:v>1e3</x:v></x:c></x:row></x:sheetData>\
                 <x:row><x:c><x:v>9</x:v></x:c></x:row></x:worksheet>";
    let picture = "\0".repeat(20 << 20);
    let doc = opened(&zipped(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/media/a.bmp", picture.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("XL/main.xml", main.as_bytes()),
        ("xl\\_rels\\Main.xml.rels", links.as_bytes()),
        ("xl/texts.xml", texts.as_bytes()),
        ("xl/formats.xml", formats.as_bytes()),
        ("xl/a.xml", b"<worksheet/>"),
        ("/xl/data/b.xml", sheet.as_bytes()),
    ]));
    assert_eq!(doc.names(), ["A & B (hidden)", "C"]);
    assert_eq!(doc.current(), 1);
    assert_eq!(
        cells(&doc),
        vec![
            vec!["trimmed", "one two\r", "", "last"],
            vec![
                "1904-01-02",
                "288000:00:00",
                "",
                "TRUE",
                "#N/A",
                " as it is ",
                "2026-12-25",
                "4294967295-12-31T23:59:59.9999"
            ],
            vec![],
            vec![],
            vec!["", "", "-0.5", "beside"],
            vec!["1000"],
        ]
    );
}

/// An ODS that was unpacked and packed again does not begin with its type.
#[test]
fn an_ods_packed_again_is_known_by_its_parts() {
    let content = "<office:document-content><office:body><office:spreadsheet><table:table \
                   table:name=\"S\"><table:table-row><table:table-cell office:value=\"1\"/>\
                   </table:table-row></table:table></office:spreadsheet></office:body>\
                   </office:document-content>";
    let manifest = format!(
        "<manifest:manifest><manifest:file-entry manifest:full-path=\"/\" \
         manifest:media-type=\"{}\"/></manifest:manifest>",
        ods::MIME
    );
    for (name, data) in [
        ("META-INF/manifest.xml", manifest.as_str()),
        ("mimetype", ods::MIME),
    ] {
        let doc = opened(&zipped(&[
            ("content.xml", content.as_bytes()),
            (name, data.as_bytes()),
        ]));
        assert_eq!(doc.status()[0], "ODS");
        assert_eq!(cells(&doc), vec![vec!["1"]]);
    }
}

/// A text of 20 MiB in a file of 20 KiB, as a sheet would never have it, and
/// one of 2 MiB or of many pieces, of which the cell shows the beginning.
#[test]
fn an_endless_text_in_a_cell_is_refused_or_cut() {
    let cell = |length: usize| {
        let text = "x".repeat(length);
        xlsx(&[&format!(
            "<row><c t=\"inlineStr\"><is><t>{text}</t></is></c></row>"
        )])
    };
    let message = refused(&cell(20 * 1024 * 1024));
    assert!(message.contains("far too long"), "{message}");
    let piece = format!("{}<!---->", "x".repeat(1024 * 1024));
    for bytes in [
        cell(2 * 1024 * 1024),
        xlsx(&[&format!(
            "<row><c t=\"inlineStr\"><is><t>{}</t></is></c></row>",
            piece.repeat(20)
        )]),
    ] {
        let doc = opened(&bytes);
        assert!(doc.table().is_cut());
        assert_eq!(cells(&doc)[0][0].len(), table::MAX_CELL);
    }
}

/// A read that finds no cell still sees that it is cancelled.
#[test]
fn an_xlsx_without_a_cell_can_be_cancelled() {
    let cancel = CancelToken::new();
    let row = "<row><c><v>1</v></c></row>";
    let mut doc = opened(&xlsx(&[row, &"<row/>".repeat(2_000_000)]));
    let other = cancel.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        other.cancel();
    });
    let answer = doc.set_control(SHEET, ControlValue::Choice { index: 1, cancel });
    assert!(matches!(answer, Err(Error::Cancelled)), "{answer:?}");
    thread.join().unwrap_or_else(|_| panic!("the thread"));
    // The next read has a token of its own.
    choose(&mut doc, 0);
    assert_eq!(cells(&doc), vec![vec!["1"]]);
}

/// A cell that shows the time only has a sum of hours in every format, not a
/// date of the year 1900, and the time of a real date with its date.
#[test]
fn hours_over_a_day_are_hours_in_the_three_formats() {
    let values = [0.5, 1.0, 30.25 / 24.0, 46_381.5];
    let shown = vec![vec![
        "12:00:00",
        "24:00:00",
        "30:15:00",
        "2026-12-25 12:00:00",
        "1900-01-01",
    ]];
    let styles = "<styleSheet><numFmts><numFmt numFmtId=\"164\" formatCode=\"hh:mm\"/>\
                  <numFmt numFmtId=\"165\" formatCode=\"yyyy\\-mm\\-dd\"/></numFmts><cellXfs>\
                  <xf numFmtId=\"0\"/><xf numFmtId=\"164\"/><xf numFmtId=\"165\"/>\
                  </cellXfs></styleSheet>";
    let row = values.map(|value| format!("<c s=\"1\"><v>{value}</v></c>"));
    let row = row.concat();
    let row = format!("<row>{row}<c s=\"2\"><v>1</v></c></row>");
    let doc = opened(&xlsx_with(&[&row], &[("xl/styles.xml", styles)]));
    assert_eq!(cells(&doc), shown);

    let format = |id: u16, code: &str| {
        let mut body = id.to_le_bytes().to_vec();
        body.extend([u8::try_from(code.len()).unwrap_or(0), 0, 0]);
        body.extend(code.bytes());
        record(0x041E, &body)
    };
    let style = |id: u16| record(0x00E0, &[[0, 0], id.to_le_bytes(), [0, 0]].concat());
    let shared = [
        format(164, "hh:mm"),
        format(165, "yyyy\\-mm\\-dd"),
        style(0),
        style(164),
        style(165),
    ];
    let mut row: Vec<_> = (0..)
        .zip(values)
        .map(|(column, value)| number_cell(0, column, 1, value))
        .collect();
    row.push(number_cell(0, 4, 2, 1.0));
    assert_eq!(cells(&opened(&xls(&shared, &row))), shown);

    let row = [
        "PT12H00M00S",
        "PT24H00M00S",
        "PT30H15M00S",
        "PT1113156H00M00S",
    ]
    .map(|time| format!("<table:table-cell office:time-value=\"{time}\"/>"))
    .concat();
    let doc = opened(&ods(&format!(
        "<table:table><table:table-row>{row}<table:table-cell office:date-value=\"1900-01-01\"/>\
         </table:table-row></table:table>"
    )));
    assert_eq!(cells(&doc), shown);
}

/// The cells of another file that formulas refer to are kept in an ODS as
/// one more table. A sheet that shows another file is a sheet.
#[test]
fn an_ods_does_not_list_the_kept_cells_of_other_files() {
    let row = "<table:table-row><table:table-cell office:value=\"1\"/></table:table-row>";
    let doc = opened(&ods(&format!(
        "<table:table table:name=\"'file:///home/a.ods'#Prices\">{row}</table:table>\
         <table:table table:name=\"Linked\"><table:table-source/>{row}</table:table>\
         <table:table table:name=\"It's #1\">{row}</table:table>"
    )));
    assert_eq!(doc.names(), ["Linked", "It's #1"]);
}

/// Texts of an XLS that go on in another record: whole characters there or
/// not, a pair of units split in two, a formula's result.
#[test]
fn a_text_of_an_xls_goes_on_in_the_next_record() {
    // "a" and half of U+1F600, the other half and "b", then "cd" in single
    // bytes; and after it a second text.
    let mut table = vec![0u8; 8];
    table.extend([6, 0, 1]);
    table.extend([0x61, 0, 0x3D, 0xD8]);
    let more = [&[1u8][..], &[0x00, 0xDE, 0x62, 0]].concat();
    let last = [&[0u8][..], b"cd", &[2, 0, 0], b"ok"].concat();
    let shared = [
        record(0x00FC, &table),
        record(0x003C, &more),
        record(0x003C, &[]),
        record(0x003C, &last),
    ];
    let mut formula = cell_at(0, 2, 0);
    formula.extend([0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut result = 9000u16.to_le_bytes().to_vec();
    result.push(0);
    result.extend([b'x'; 8000]);
    let sheet = [
        text_cell(0, 0, 0),
        text_cell(0, 1, 1),
        record(0x0006, &formula),
        record(0x04BC, &[0; 12]),
        record(0x0207, &result),
        record(0x003C, &[&[0u8][..], &[b'x'; 1000]].concat()),
        number_cell(0, 3, 0, 1.5),
    ];
    let doc = opened(&xls(&shared, &sheet));
    let row = cells(&doc).remove(0);
    assert_eq!(row[0], "a\u{1F600}bcd");
    assert_eq!(row[1], "ok");
    assert_eq!(row[2], "x".repeat(9000));
    assert_eq!(row[3], "1.5");
}

/// The values an XLS has in ways of their own: numbers in four bytes, alone
/// and in rows, results of formulas, truth values and errors.
#[test]
fn an_xls_has_its_values_in_many_ways() {
    let whole = |number: i32| (number << 2 | 2).to_le_bytes();
    let hundredth = |number: i32| (number << 2 | 3).to_le_bytes();
    let mut row = cell_at(0, 0, 0);
    row.extend(whole(-7));
    row.extend([0, 0]);
    row.extend(hundredth(12_345));
    row.extend([1, 0]);
    let mut single = cell_at(0, 2, 0);
    let upper = u32::try_from(0.5f64.to_bits() >> 32).unwrap_or_else(|e| panic!("{e}"));
    single.extend(upper.to_le_bytes());
    // Some programs number it as the versions before did.
    let formula = |number: u16, column: u16, result: [u8; 8]| {
        let mut body = cell_at(0, column, 0);
        body.extend(result);
        body.extend([0; 8]);
        record(number, &body)
    };
    let truth = |column: u16, value: u8, is_error: u8| {
        let mut body = cell_at(0, column, 0);
        body.extend([value, is_error]);
        record(0x0205, &body)
    };
    let sheet = [
        record(0x00BD, &row),
        record(0x027E, &single),
        formula(0x0406, 3, 2401f64.to_le_bytes()),
        formula(0x0206, 4, [1, 0, 1, 0, 0, 0, 0xFF, 0xFF]),
        formula(0x0006, 5, [2, 0, 0x07, 0, 0, 0, 0xFF, 0xFF]),
        formula(0x0006, 6, [3, 0, 0, 0, 0, 0, 0xFF, 0xFF]),
        truth(7, 0, 0),
        truth(8, 0x2A, 1),
        // A chart in the sheet has cells of its own.
        record(0x0809, BOF),
        number_cell(9, 9, 0, 9.0),
        record(0x000A, &[]),
        number_cell(1, 0, 0, 2.0),
    ];
    assert_eq!(
        cells(&opened(&xls(&[], &sheet))),
        vec![
            vec![
                "-7", "123.45", "0.5", "2401", "TRUE", "#DIV/0!", "", "FALSE", "#N/A"
            ],
            vec!["2"]
        ]
    );
}

/// `JExcelApi` does not sort the names of the streams, and other programs leave
/// something where nothing should be. A workbook inside the workbook has
/// streams of the same names, which are not the ones to show.
#[test]
fn an_xls_in_an_untidy_container_opens() {
    let good = xls(&[text_table(&["x"])], &[text_cell(0, 0, 0)]);
    let mut file = cfb::CompoundFile::open(Cursor::new(good)).unwrap_or_else(|e| panic!("{e}"));
    file.create_storage("Inner")
        .unwrap_or_else(|e| panic!("{e}"));
    for name in ["Inner/Workbook", "A", "Another", "Zebra"] {
        file.create_stream(name)
            .and_then(|mut stream| stream.write_all(b"?"))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    // One long enough for sectors of its own.
    file.create_stream("Long")
        .and_then(|mut stream| stream.write_all(&[0; 9000]))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut bytes = file.into_inner().into_inner();
    for name in ["Workbook", "Inner", "A", "Another", "Zebra", "Long"] {
        let name: Vec<u8> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut from = 0;
        while let Some(at) = bytes[from..]
            .windows(name.len())
            .position(|part| part == name)
        {
            let entry = from + at;
            // Entries stand at every 128 bytes.
            if entry.is_multiple_of(128) {
                let (left, right) = bytes[entry + 68..entry + 76].split_at_mut(4);
                left.swap_with_slice(right);
            }
            from = entry + 1;
        }
    }
    assert!(cfb::CompoundFile::open(Cursor::new(&bytes)).is_err());
    assert_eq!(cells(&opened(&bytes)), vec![vec!["x"]]);
}

/// Before Excel 97 texts were in the character set of the computer.
#[test]
fn an_xls_of_excel_5_has_its_own_characters() {
    let mut data = record(0x0809, BOF_5);
    data.extend(record(0x0042, &1251u16.to_le_bytes()));
    let start = data.len() + 4 + 11 + 4;
    let mut sheet = u32::try_from(start)
        .unwrap_or_else(|e| panic!("{e}"))
        .to_le_bytes()
        .to_vec();
    sheet.extend([0, 0, 4, 0xCB, 0xE8, 0xF1, 0xF2]);
    data.extend(record(0x0085, &sheet));
    data.extend(record(0x000A, &[]));
    assert_eq!(data.len(), start);
    data.extend(record(0x0809, BOF_5));
    let mut text = cell_at(0, 0, 0);
    text.extend([2, 0, 0xC4, 0xE0]);
    data.extend(record(0x0204, &text));
    data.extend(record(0x000A, &[]));
    let doc = opened(&compound(&[("Book", &data)]));
    assert_eq!(doc.names(), ["Лист"]);
    assert_eq!(cells(&doc), vec![vec!["Да"]]);
}

/// A few KiB of XLS whose cells need far more: they are read as far as there
/// is room, and the empty cells between them take none.
#[test]
fn an_xls_that_would_fill_the_memory_is_cut_and_a_far_cell_is_shown() {
    let long = "x".repeat(8000);
    let sheet: Vec<_> = (0..60_000).map(|row| text_cell(row, 0, 0)).collect();
    let doc = opened(&xls(&[text_table(&[&long])], &sheet));
    assert!(doc.table().is_cut());
    assert!(doc.table().memory() <= table::MAX_MEMORY);
    assert!(doc.table().rows() > 30_000);

    let corners = [text_cell(0, 0, 0), text_cell(u16::MAX, 255, 0)];
    let doc = opened(&xls(&[text_table(&["x"])], &corners));
    assert_eq!(doc.status()[2], "65,536 × 256");
    assert!(!doc.table().is_cut());

    // A text that the table does not have.
    let message = refused(&xls(&[text_table(&["x"])], &[text_cell(0, 0, 1)]));
    assert!(message.contains("damaged"), "{message}");
}

/// The name says what the content does not: that the workbook may have
/// macros.
#[test]
fn a_workbook_with_macros_is_named_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = platform::Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(Arc::new(fake)));
    for (name, format) in [("a.XLSM", "XLSM"), ("a.xlsx", "XLSX")] {
        let path = dir.path().join(name);
        std::fs::write(&path, XLSX).unwrap_or_else(|e| panic!("{e}"));
        let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&path));
        let doc =
            runtime::block_on(SheetPreviewer.open(&loc, Arc::clone(&provider), CancelToken::new()))
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(doc.status()[0], format);
    }
}

#[test]
fn the_fallback_is_the_table_as_text() {
    let mut doc = opened(&xlsx(&[
        "<row><c><v>1</v></c><c><v>2</v></c></row><row/><row><c><v>3</v></c></row>",
    ]));
    let request = RenderRequest {
        width: 100,
        height: 100,
        scale: 1.0,
        dark: false,
    };
    let Ok(Frame::Text(block)) = doc.render(0, request) else {
        panic!("no text");
    };
    assert_eq!(block.text, "1\t2\n\n3");
    assert!(doc.text_layer().is_none());
    assert!(matches!(doc.render(1, request), Err(Error::NotFound)));
}

#[test]
fn counts_and_dates_are_written_for_people() {
    assert_eq!(grouped(0), "0");
    assert_eq!(grouped(999), "999");
    assert_eq!(grouped(1204), "1,204");
    assert_eq!(grouped(1_048_576), "1,048,576");
    assert_eq!(short_date("2026-11-07T18:09:12Z"), "2026-11-07 18:09");
    assert_eq!(short_date("7. März 2026, früh"), "7. März 2026, früh");
}
