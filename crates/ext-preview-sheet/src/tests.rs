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

fn open(bytes: &[u8]) -> Result<SheetDoc, String> {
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

/// An XLSX with one sheet of these rows, or with several of them.
fn xlsx(sheets: &[&str]) -> Vec<u8> {
    use std::fmt::Write as _;
    let (mut list, mut links) = (String::new(), String::new());
    let mut parts = Vec::new();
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
    parts.push((
        "xl/workbook.xml".to_owned(),
        format!("<workbook><sheets>{list}</sheets></workbook>"),
    ));
    parts.push((
        "xl/_rels/workbook.xml.rels".to_owned(),
        format!("<Relationships>{links}</Relationships>"),
    ));
    parts.push((
        "_rels/.rels".to_owned(),
        "<Relationships><Relationship Id=\"r\" \
         Type=\"http://x/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
         </Relationships>"
            .to_owned(),
    ));
    let mut all: Vec<(&str, &[u8])> = vec![("[Content_Types].xml", b"<Types/>")];
    all.extend(
        parts
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_bytes())),
    );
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

const BOF: &[u8] = &[0, 6, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// An XLS whose one table of texts is `texts`, with `count` sheets that all
/// begin at the same place and have these records.
fn xls(texts: &[&str], count: usize, sheet: &[u8]) -> Vec<u8> {
    let mut table = [0u8; 8].to_vec();
    for text in texts {
        let length = u16::try_from(text.len()).unwrap_or_else(|e| panic!("{e}"));
        table.extend(length.to_le_bytes());
        table.push(0);
        table.extend(text.bytes());
    }
    let mut globals = record(0x0809, BOF);
    let bound = 4 + 6 + 2 + 5;
    let table = record(0x00FC, &table);
    let start = globals.len() + count * bound + table.len() + 4;
    for index in 0..count {
        let mut body = u32::try_from(start)
            .unwrap_or_else(|e| panic!("{e}"))
            .to_le_bytes()
            .to_vec();
        body.extend([0, 0, 5, 0]);
        body.extend(format!("S{index:04}").bytes());
        globals.extend(record(0x0085, &body));
    }
    globals.extend(table);
    globals.extend(record(0x000A, &[]));
    assert_eq!(globals.len(), start);
    globals.extend(record(0x0809, BOF));
    globals.extend(sheet);
    globals.extend(record(0x000A, &[]));
    compound(&[("Workbook", &globals)])
}

/// A cell with the text at `text` of the table of texts.
fn text_cell(row: u16, column: u16, text: u32) -> Vec<u8> {
    let mut body = row.to_le_bytes().to_vec();
    body.extend(column.to_le_bytes());
    body.extend([0, 0]);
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

/// Every file cut short and every one with a byte changed either opens or
/// says that it is damaged; none of them panics.
#[test]
fn a_damaged_workbook_says_so_and_nothing_panics() {
    // A panic that the reader's guard caught would read like this.
    let calm = |message: &str| !message.contains("reading it failed");
    for bytes in [XLSX, XLS, ODS] {
        for part in 1..32 {
            let message = refused(&bytes[..bytes.len() * part / 32]);
            assert!(calm(&message) && message.contains("damaged"), "{message}");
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
fn a_workbook_made_to_fill_the_memory_is_refused() {
    // One XML tag without an end, which packs a thousand to one.
    let endless = " ".repeat(17 * 1024 * 1024);
    let message = refused(&ods(&format!("<table:table {endless}/>")));
    assert!(message.contains("far too long"), "{message}");

    // A text of 8,000 characters shown by 60,000 cells: 480 MB from 850 KB.
    let long = "x".repeat(8000);
    let sheet: Vec<u8> = (0..60_000).flat_map(|row| text_cell(row, 0, 0)).collect();
    let message = refused(&xls(&[&long], 1, &sheet));
    assert!(message.contains("too large"), "{message}");

    // A thousand sheets that are one and the same.
    let sheet: Vec<u8> = (0..1000).flat_map(|row| text_cell(row, 0, 0)).collect();
    let message = refused(&xls(&["x"], 1000, &sheet));
    assert!(message.contains("overlap"), "{message}");

    // Two cells in opposite corners of many sheets.
    let corners = [text_cell(0, 0, 0), text_cell(u16::MAX, 255, 0)].concat();
    let message = refused(&xls(&["x"], 1, &corners));
    assert!(message.contains("12 million"), "{message}");
}

#[test]
fn a_part_that_unpacks_beyond_reason_is_refused() {
    // 257 MiB of blanks as the table of texts, packed to 260 KB. Written in
    // pieces, so that the test does not hold them.
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("xl/sharedStrings.xml", options)
        .unwrap_or_else(|e| panic!("{e}"));
    let piece = vec![b' '; 1024 * 1024];
    for _ in 0..257 {
        zip.write_all(&piece).unwrap_or_else(|e| panic!("{e}"));
    }
    let bytes = zip.finish().unwrap_or_else(|e| panic!("{e}")).into_inner();
    let message = refused(&bytes);
    assert!(message.contains("too large"), "{message}");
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
