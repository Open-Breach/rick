use std::io::{Cursor, Write as _};
use std::time::{Duration, Instant};

use ext::{Block, Inline};
use image::ImageFormat;
use types::{Attrs, EntryId, ProviderId};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use super::*;

const CONTAINER: &str = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

/// A picture of one colour.
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(width, height, image::Rgb([180, 40, 60]));
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// A zip of the files, the type of an EPUB first and unpacked.
fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let first = [("mimetype", MIME)];
    for (name, bytes) in first.iter().chain(files) {
        let options = if *name == "mimetype" { stored } else { packed };
        zip.start_file(*name, options)
            .and_then(|()| Ok(zip.write_all(bytes)?))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    zip.finish().unwrap_or_else(|e| panic!("{e}")).into_inner()
}

fn page(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title></head><body>{body}</body></html>"#
    )
}

/// The page of a cover, a picture inside a drawing as books have it.
const COVER_PAGE: &str = r#"<div><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 60 80"><image width="60" height="80" xlink:href="../Images/cover.png"/></svg></div>"#;

/// The files of a book of version 2: an NCX, the cover named by `meta`.
struct Two {
    opf: String,
    ncx: String,
    one: String,
    encryption: Option<String>,
}

impl Default for Two {
    fn default() -> Self {
        Self {
            opf: r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
<dc:title>The Tide &amp; the Stone</dc:title>
<dc:creator opf:role="aut">Mara Lind</dc:creator><dc:creator opf:role="ill">Someone Else</dc:creator>
<dc:creator opf:role="aut">Jon Vale</dc:creator>
<dc:publisher>Harbour Press</dc:publisher><dc:language>en-GB</dc:language>
<dc:date opf:event="modification">2020-05-05</dc:date><dc:date opf:event="publication">2009-02-28T00:00:00+00:00</dc:date>
<dc:identifier id="id" opf:scheme="uuid">d7a3b0c1</dc:identifier><dc:identifier opf:scheme="ISBN">978-3-16-148410-0</dc:identifier>
<meta name="cover" content="pic"/></metadata>
<manifest>
<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
<item id="cov" href="Text/cover.xhtml" media-type="application/xhtml+xml"/>
<item id="one" href="Text/one%20.xhtml" media-type="application/xhtml+xml"/>
<item id="two" href="Text/two.xhtml" media-type="application/xhtml+xml"/>
<item id="notes" href="Text/notes.xhtml" media-type="application/xhtml+xml"/>
<item id="pic" href="Images/cover.png" media-type="image/png"/></manifest>
<spine toc="ncx"><itemref idref="cov"/><itemref idref="one"/><itemref idref="two"/><itemref idref="gone"/><itemref idref="notes" linear="no"/></spine>
</package>"#
                .to_owned(),
            ncx: r#"<?xml version="1.0"?><!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><docTitle><text>The Tide</text></docTitle><navMap>
<navPoint id="a"><navLabel><text>One:
 the &quot;tide&quot;</text></navLabel><content src="Text/one%20.xhtml"/>
<navPoint id="b"><navLabel><text>A section</text></navLabel><content src="Text/one%20.xhtml#s"/></navPoint></navPoint>
<navPoint id="c"><navLabel><text>Two</text></navLabel><content src="Text/two.xhtml#start"/></navPoint>
</navMap><pageList><pageTarget><navLabel><text>1</text></navLabel><content src="Text/notes.xhtml"/></pageTarget></pageList></ncx>"#
                .to_owned(),
            one: page(
                r#"<h1>One</h1><p>In&nbsp;the <b>beginning</b>.</p><p><img src="../Images/map.png" alt="A map"/></p><img src="https://example.org/spy.png" alt="spy"/><script>alert(1)</script>"#,
            ),
            encryption: None,
        }
    }
}

impl Two {
    fn pack(&self) -> Vec<u8> {
        let (cover, map) = (png(60, 80), png(30, 20));
        let (cover_page, two, notes) = (
            page(COVER_PAGE),
            page("<h2>Two</h2><ul><li>a</li><li>b</li></ul>"),
            page("<p>A note.</p>"),
        );
        let mut files: Vec<(&str, &[u8])> = vec![
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("OEBPS/book.opf", self.opf.as_bytes()),
            ("OEBPS/toc.ncx", self.ncx.as_bytes()),
            ("OEBPS/Text/cover.xhtml", cover_page.as_bytes()),
            ("OEBPS/Text/one .xhtml", self.one.as_bytes()),
            ("OEBPS/Text/two.xhtml", two.as_bytes()),
            ("OEBPS/Text/notes.xhtml", notes.as_bytes()),
            ("OEBPS/Images/cover.png", &cover),
            ("OEBPS/Images/map.png", &map),
        ];
        if let Some(encryption) = &self.encryption {
            files.push(("META-INF/encryption.xml", encryption.as_bytes()));
        }
        pack(&files)
    }
}

/// Puts the plugin's own texts in, as loading it does.
fn texts() {
    Registry::new()
        .load(&EbookPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
}

fn open(bytes: Vec<u8>) -> EbookDoc {
    texts();
    EbookDoc::open(bytes, "file", &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(bytes: Vec<u8>) -> String {
    texts();
    match EbookDoc::open(bytes, "file", &CancelToken::new()) {
        Err(Error::Extension { source, .. }) => source.to_string(),
        other => panic!("{other:?}"),
    }
}

fn choose(doc: &mut EbookDoc, index: usize) -> Result<(), Error> {
    let cancel = CancelToken::new();
    doc.set_control(CHAPTER, ControlValue::Choice { index, cancel })
}

fn row(doc: &EbookDoc, key: &str) -> Option<String> {
    let rows = doc.sections().remove(0).rows;
    rows.into_iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

/// The pictures of a document: alt text, source, and whether the bytes are
/// there.
fn pictures(doc: &EbookDoc) -> Vec<(String, String, bool)> {
    let mut document = (**doc.document()).clone();
    ext_preview_markup::document::images_mut(&mut document)
        .iter()
        .map(|image| {
            (
                image.alt.clone(),
                image.source.clone(),
                image.data.is_some(),
            )
        })
        .collect()
}

#[test]
fn a_book_of_version_2_has_its_cover_facts_and_chapters() {
    let mut doc = open(Two::default().pack());
    // The page that only shows the cover is not there twice, and a section is
    // no chapter of its own.
    assert_eq!(doc.names(), ["Cover", "One: the \"tide\"", "Two"]);
    assert_eq!(
        doc.document().text(),
        "The Tide & the Stone\n\nMara Lind, Jon Vale"
    );
    assert_eq!(pictures(&doc), [(String::new(), String::new(), true)]);
    for (key, value) in [
        ("Format", "EPUB 2"),
        ("Title", "The Tide & the Stone"),
        ("Authors", "Mara Lind, Jon Vale"),
        ("Publisher", "Harbour Press"),
        ("Published", "2009-02-28"),
        ("Language", "en-GB"),
        ("ISBN", "978-3-16-148410-0"),
    ] {
        assert_eq!(row(&doc, key).as_deref(), Some(value), "{key}");
    }
    assert_eq!(row(&doc, "Protection"), None);
    assert_eq!(doc.status()[..2], ["EPUB 2", "2 chapters"]);
    assert!(doc.text_layer().is_none());

    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        doc.document().text(),
        "One\n\nIn the beginning.\n\nA map\n\nspy"
    );
    // The one in the book is read, the one on the web is not.
    assert_eq!(
        pictures(&doc),
        [
            ("A map".to_owned(), "../Images/map.png".to_owned(), true),
            (
                "spy".to_owned(),
                "https://example.org/spy.png".to_owned(),
                false
            ),
        ]
    );
    choose(&mut doc, 2).unwrap_or_else(|e| panic!("{e}"));
    // The file no entry leads to goes on where the one before it ends.
    assert_eq!(doc.document().text(), "Two\n\n• a\n• b\n\nA note.");
    assert!(
        matches!(&doc.controls()[..], [PreviewControl::Choice { current: 2, names, .. }] if names.len() == 3)
    );
    assert!(matches!(choose(&mut doc, 3), Err(Error::NotFound)));
    choose(&mut doc, 0).unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.document().text().starts_with("The Tide"));
}

/// A book of version 3 with several lists in its contents, a main title and
/// roles said apart.
fn three() -> Vec<u8> {
    let opf = r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title id="s">Volume 1</dc:title><meta refines="#s" property="title-type">collection</meta>
<dc:title id="t">Wind</dc:title><meta refines="#t" property="title-type">main</meta>
<dc:creator id="c">Ana Reis</dc:creator><meta refines="#c" property="role" scheme="marc:relators">aut</meta>
<dc:creator id="d">A Translator</dc:creator><meta refines="#d" property="role">trl</meta>
<dc:identifier>urn:isbn:9783161484100</dc:identifier><dc:date>2024</dc:date><dc:language>pt</dc:language></metadata>
<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
<item id="p" href="front.jpg" media-type="image/jpeg" properties="cover-image"/></manifest>
<spine><itemref idref="c2"/><itemref idref="c1"/></spine></package>"##;
    let nav = page(
        r#"<nav epub:type="landmarks"><ol><li><a href="c1.xhtml">Start of Content</a></li></ol></nav><nav epub:type="toc"><h2>Contents</h2><ol><li><a href="c1.xhtml"><span>The</span> first</a></li><li><span>Part</span><ol><li><a href="./c2.xhtml#x">The second</a></li></ol></li></ol></nav>"#,
    );
    let mut cover = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(300, 400, image::Rgb([10, 90, 160]))
        .write_to(&mut cover, ImageFormat::Jpeg)
        .unwrap_or_else(|e| panic!("{e}"));
    let (one, two) = (page("<p>first</p>"), page("<p>second</p>"));
    pack(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/book.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav.as_bytes()),
        ("OEBPS/c1.xhtml", one.as_bytes()),
        ("OEBPS/c2.xhtml", two.as_bytes()),
        ("OEBPS/front.jpg", cover.get_ref()),
    ])
}

#[test]
fn a_book_of_version_3_follows_its_reading_order() {
    let mut doc = open(three());
    assert_eq!(doc.names(), ["Cover", "The second", "The first"]);
    assert_eq!(doc.document().text(), "Wind\n\nAna Reis");
    assert_eq!(row(&doc, "Format").as_deref(), Some("EPUB 3"));
    assert_eq!(row(&doc, "Author").as_deref(), Some("Ana Reis"));
    assert_eq!(row(&doc, "Published").as_deref(), Some("2024"));
    assert_eq!(row(&doc, "ISBN").as_deref(), Some("9783161484100"));
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "second");

    // The thumbnail is the cover, whatever chapter is shown.
    let asked = RenderRequest {
        width: 100,
        height: 100,
        scale: 1.0,
        dark: false,
    };
    let Ok(Frame::Rgba {
        width,
        height,
        data,
    }) = doc.thumbnail(asked)
    else {
        panic!("no thumbnail");
    };
    assert_eq!((width, height), (75, 100));
    assert!(
        data[2] > 120 && data[0] < 60 && data[3] == 255,
        "{:?}",
        &data[..4]
    );
}

#[test]
fn a_book_without_a_title_a_cover_or_contents_opens() {
    let opf = r#"<package><manifest><item id="a" href="a_1.xhtml"/><item id="b" href="b.xhtml"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
    let text = page("<p>text</p>");
    let mut doc = open(pack(&[
        ("x/content.OPF", opf.as_bytes()),
        ("x/a_1.xhtml", text.as_bytes()),
    ]));
    assert_eq!(doc.names(), ["Cover", "a_1", "b"]);
    assert_eq!(doc.document().text(), "file");
    assert_eq!(doc.status()[0], "EPUB");
    let asked = RenderRequest {
        width: 100,
        height: 100,
        scale: 1.0,
        dark: false,
    };
    assert!(doc.thumbnail(asked).is_err());
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "text");
    // The other is in the list and not in the file; the shown one stays.
    let error = choose(&mut doc, 2).err().map(|e| e.to_string());
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("x/b.xhtml is missing")),
        "{error:?}"
    );
    assert_eq!(doc.document().text(), "text");
}

/// `encryption.xml` for `files`, encrypted by `algorithm`.
fn encryption(algorithm: &str, files: &[&str]) -> String {
    let data = files
        .iter()
        .map(|file| {
            format!(r#"<enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/><enc:CipherData><enc:CipherReference URI="{file}"/></enc:CipherData></enc:EncryptedData>"#)
        })
        .collect::<Vec<_>>().concat();
    format!(
        r#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">{data}</encryption>"#
    )
}

#[test]
fn a_protected_book_shows_its_cover_and_says_so() {
    const AES: &str = "http://www.w3.org/2001/04/xmlenc#aes128-cbc";
    let text = [
        "OEBPS/Text/one%20.xhtml",
        "OEBPS/Text/two.xhtml",
        "OEBPS/Text/notes.xhtml",
    ];
    let mut all = Two {
        encryption: Some(encryption(AES, &text)),
        ..Two::default()
    };
    let doc = open(all.pack());
    // Nothing to pick, so there is no switcher.
    assert_eq!(doc.controls().len(), 0);
    assert_eq!(
        doc.document().text(),
        "The Tide & the Stone\n\nMara Lind, Jon Vale\n\nThe text of this book is protected (DRM), so it cannot be shown."
    );
    assert_eq!(pictures(&doc).len(), 1);
    assert_eq!(row(&doc, "Protection").as_deref(), Some("DRM"));
    assert_eq!(doc.status()[..2], ["EPUB 2", "protected (DRM)"]);

    // A sample with its first chapter readable; the cover is encrypted.
    all.encryption = Some(encryption(
        AES,
        &[
            "OEBPS/Text/two.xhtml",
            "OEBPS/Images/cover.png",
            "OEBPS/Text/cover.xhtml",
        ],
    ));
    let mut doc = open(all.pack());
    assert_eq!(pictures(&doc), []);
    let notice = "Some of this book is protected (DRM) and cannot be shown.";
    assert!(doc.document().text().ends_with(notice));
    assert_eq!(doc.names()[1..], ["cover", "One: the \"tide\"", "Two"]);
    assert!(choose(&mut doc, 2).is_ok());
    let error = choose(&mut doc, 3).err().map(|e| e.to_string());
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("protected (DRM)")),
        "{error:?}"
    );

    // One whose pictures are encrypted and whose text is not.
    all.encryption = Some(encryption(AES, &["OEBPS/Images/cover.png"]));
    assert!(open(all.pack()).document().text().ends_with(notice));

    // Scrambled fonts are no protection.
    all.encryption = Some(encryption(
        "http://www.idpf.org/2008/embedding",
        &["OEBPS/Text/two.xhtml"],
    ));
    let doc = open(all.pack());
    assert_eq!(row(&doc, "Protection"), None);
    assert_eq!(doc.names().len(), 3);
}

/// Opens a book and all its chapters: each opens or has an error, and none
/// is that of a panic.
fn survives(bytes: Vec<u8>) {
    texts();
    let check = |error: Option<Error>| {
        let error = error.map(|error| match error {
            Error::Extension { source, .. } => source.to_string(),
            other => other.to_string(),
        });
        let error = error.unwrap_or_default();
        assert!(!error.contains("reading it failed"), "{error}");
    };
    match EbookDoc::open(bytes, "file", &CancelToken::new()) {
        Ok(mut doc) => {
            for index in 0..doc.names().len() {
                check(choose(&mut doc, index).err());
            }
        }
        Err(error) => check(Some(error)),
    }
}

#[test]
fn a_damaged_book_says_so() {
    let whole = Two::default().pack();
    assert!(refused(whole[..whole.len() / 2].to_vec()).contains("damaged or incomplete"));
    assert!(refused(Vec::new()).contains("damaged or incomplete"));
    assert!(refused(pack(&[])).contains("no package file"));
    let empty = pack(&[("a.opf", b"<package><spine></spine>")]);
    assert!(refused(empty).contains("names no chapters"));

    // Any byte wrong, or any part gone: an answer, and no panic.
    for at in (0..whole.len()).step_by(7) {
        let mut damaged = whole.clone();
        damaged[at] ^= 0x55;
        survives(damaged);
        survives(whole[..at].to_vec());
    }
    // The same inside its files, where the zip itself is whole.
    let book = Two::default();
    let wrong = |text: &str, at: usize| {
        let mut text = text.as_bytes().to_vec();
        text[at] ^= 0x15;
        String::from_utf8(text).unwrap_or_default()
    };
    for at in (0..book.opf.len()).step_by(11) {
        let opf = wrong(&book.opf, at);
        let ncx = wrong(&book.ncx, at % book.ncx.len());
        let one = wrong(&book.one, at % book.one.len());
        survives(
            Two {
                opf,
                ..Two::default()
            }
            .pack(),
        );
        survives(
            Two {
                ncx,
                one,
                ..Two::default()
            }
            .pack(),
        );
    }
}

#[test]
fn what_a_book_unpacks_to_is_bounded() {
    let start = Instant::now();
    // A chapter of 200 MiB in 200 KiB: the start shows and the footer says so.
    let mut book = Two {
        one: format!("<p>{}", "word ".repeat(40 * 1024 * 1024)),
        ..Two::default()
    };
    let mut doc = open(book.pack());
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.document().text().len() <= ext_preview_markup::WINDOW);
    assert_eq!(
        doc.status().last().map(String::as_str),
        Some("first 1 MiB of the chapter shown")
    );

    // A package file of 9 MiB is refused.
    book.opf = format!("<package>{}", " ".repeat(9 * 1024 * 1024));
    assert!(refused(book.pack()).contains("too large"));

    // Three hundred pictures of 10 MiB each: some are read, one file once.
    let zeros = vec![0u8; 10 * 1024 * 1024];
    let names: Vec<String> = (0..12).map(|index| format!("{index}.png")).collect();
    let body = (0..300)
        .map(|index| format!(r#"<p><img src="{}.png"/></p>"#, index % 12))
        .collect::<Vec<_>>()
        .concat();
    let body = page(&body);
    let mut files: Vec<(&str, &[u8])> = vec![
        (
            "a.opf",
            br#"<package><manifest><item id="a" href="a.xhtml"/></manifest><spine><itemref idref="a"/></spine></package>"#,
        ),
        ("a.xhtml", body.as_bytes()),
    ];
    files.extend(names.iter().map(|name| (name.as_str(), &zeros[..])));
    let mut doc = open(pack(&files));
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    let shown = pictures(&doc);
    assert_eq!(shown.len(), 300);
    // 64 MiB together: six whole ones, each shown 25 times.
    assert_eq!(shown.iter().filter(|(_, _, read)| *read).count(), 150);
    let status = doc.status();
    let left_out = status.last().map(String::as_str);
    assert_eq!(left_out, Some("6 pictures not shown"));
    // An unoptimised build on a busy machine; the limits, not the time, are
    // what the test is for.
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_cancelled_book_stops() {
    let cancel = CancelToken::new();
    let mut doc = open(Two::default().pack());
    cancel.cancel();
    assert!(matches!(
        EbookDoc::open(Two::default().pack(), "file", &cancel),
        Err(Error::Cancelled)
    ));
    let choice = ControlValue::Choice { index: 1, cancel };
    assert!(matches!(
        doc.set_control(CHAPTER, choice),
        Err(Error::Cancelled)
    ));
}

#[test]
fn a_picture_in_a_line_and_a_link_is_there() {
    let book = Two {
        one: page(
            r#"<p>See <a href="../Images/map.png"><img src="../Images/map.png"/></a> here</p><table><tr><td><img src="../Images/map.png"/></td></tr></table>"#,
        ),
        ..Two::default()
    };
    let mut doc = open(book.pack());
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    let shown = pictures(&doc);
    assert!(
        shown.len() == 2 && shown.iter().all(|(_, _, read)| *read),
        "{shown:?}"
    );
    assert!(
        matches!(&doc.document().blocks[0], Block::Paragraph(text) if matches!(text[..], [Inline::Text { .. }, Inline::Image(_), Inline::Text { .. }])),
        "{:?}",
        doc.document().blocks[0]
    );
}

#[test]
fn a_book_is_known_by_its_content() {
    let entry = |name: &str, kind| Entry {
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
    };
    let score =
        |name: &str, sniff: &[u8]| EbookPreviewer.score(&entry(name, EntryKind::File), sniff);
    let book = Two::default().pack();
    assert_eq!(score("a.epub", &book[..4096.min(book.len())]), SCORE);
    assert_eq!(score("a.zip", &book), SCORE);
    assert_eq!(score("a.EPUB", b"PK\x03\x04 packed again"), SCORE);
    assert_eq!(score("a.epub", b""), SCORE);
    assert_eq!(score("a.zip", b"PK\x03\x04 any other"), 0);
    assert_eq!(score("a.epub", b"no zip"), 0);
    assert_eq!(
        EbookPreviewer.score(&entry("a.epub", EntryKind::Dir), b""),
        0
    );
}

/// The entries of an NCX, and the files of the text in reading order.
fn split(entries: &[(&str, &str)], files: &[(&str, String)]) -> EbookDoc {
    let points = entries
        .iter()
        .map(|(name, src)| {
            format!(
                r#"<navPoint><navLabel><text>{name}</text></navLabel><content src="{src}"/></navPoint>"#
            )
        })
        .collect::<Vec<_>>().concat();
    let ncx = format!("<ncx><navMap>{points}</navMap></ncx>");
    let items = files
        .iter()
        .map(|(name, _)| format!(r#"<item id="{name}" href="{name}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let refs = files
        .iter()
        .map(|(name, _)| format!(r#"<itemref idref="{name}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    let opf = format!(
        r#"<package><manifest><item id="ncx" href="toc.ncx"/>{items}</manifest><spine toc="ncx">{refs}</spine></package>"#
    );
    let mut parts: Vec<(&str, &[u8])> =
        vec![("a.opf", opf.as_bytes()), ("toc.ncx", ncx.as_bytes())];
    parts.extend(files.iter().map(|(name, text)| (*name, text.as_bytes())));
    open(pack(&parts))
}

/// The chapters with the text of each.
fn texts_of(doc: &mut EbookDoc) -> Vec<(String, String)> {
    let names = doc.names().to_vec();
    (1..names.len())
        .map(|index| {
            choose(doc, index).unwrap_or_else(|e| panic!("{e}"));
            (names[index].clone(), doc.document().text())
        })
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
        .collect()
}

#[test]
fn several_chapters_in_a_file_and_one_over_several_files() {
    // The first file holds a page before chapter one; chapter two ends in the
    // second file, ahead of the third; the last file is in no list.
    let still = "still 2 ".repeat(20);
    let still = still.trim();
    let files = [
        (
            "a.html",
            page(
                r#"<p>Imprint</p><div class="c"><h2><a id="one"></a>One</h2></div><p>1</p><h2 id='two'>Two</h2><p>2</p>"#,
            ),
        ),
        (
            "b.html",
            page(&format!(
                r#"<p>{still}</p><h2 id="three">Three</h2><p>3</p>"#
            )),
        ),
        ("c.html", page("<p>still 3</p>")),
    ];
    let entries = [
        ("One", "a.html#one"),
        ("Two", "a.html#two"),
        ("Three", "b.html#three"),
    ];
    let mut doc = split(&entries, &files);
    assert_eq!(
        texts_of(&mut doc),
        pairs(&[
            ("One", "Imprint\n\nOne\n\n1"),
            ("Two", &format!("Two\n\n2\n\n{still}")),
            ("Three", "Three\n\n3\n\nstill 3"),
        ])
    );
}

#[test]
fn a_chapter_whose_place_is_not_there_shows_what_is_before_it() {
    let files = [
        ("a.html", page(r#"<h2 id="one">One</h2><p>1</p>"#)),
        ("b.html", page("<p>2</p>")),
    ];
    let entries = [
        ("One", "./a.html#one"),
        ("Lost", "a.html#lost"),
        ("Two", "b.html#lost"),
        ("Nowhere", "gone.html"),
    ];
    let mut doc = split(&entries, &files);
    assert_eq!(
        texts_of(&mut doc),
        pairs(&[("One", "One\n\n1"), ("Lost", "One\n\n1"), ("Two", "2")])
    );
}

#[test]
fn what_no_entry_leads_to_is_cut_into_parts() {
    let long = |word: &str| page(&format!("<p>{}</p>", word.repeat(200 * 1024)));
    let files = [
        ("a.html", page("<p>before</p>")),
        ("b.html", page("<p>start</p>")),
        ("c.html", long("cc ")),
        ("d.html", long("dd ")),
        ("e.html", long("ee ")),
    ];
    let mut doc = split(&[("One", "b.html")], &files);
    let texts = texts_of(&mut doc);
    let names: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["a", "One", "One (2)", "One (3)"]);
    assert!(texts[1].1.starts_with("start\n\ncc cc"));
    assert!(texts[2].1.starts_with("dd dd") && texts[3].1.starts_with("ee ee"));
    assert!(doc.status().iter().all(|part| !part.contains("shown")));
}

#[test]
fn what_stands_above_a_heading_is_the_chapter_s() {
    let files = [
        ("a.html", page(r#"<p>I</p><h1 id="t">Storm</h1><p>1</p>"#)),
        (
            "b.html",
            page(r#"<p>CHAPTER TWO</p><h1 id="t">Calm</h1><p>2</p>"#),
        ),
    ];
    let mut doc = split(&[("Storm", "a.html#t"), ("Calm", "b.html#t")], &files);
    assert_eq!(
        texts_of(&mut doc),
        pairs(&[
            ("Storm", "I\n\nStorm\n\n1"),
            ("Calm", "CHAPTER TWO\n\nCalm\n\n2"),
        ])
    );
}

#[test]
fn an_entry_never_leads_to_an_empty_page() {
    let files = [(
        "a.html",
        page(r#"<div><h1 id="c1">1</h1><p>x</p><h1 id="c2">2</h1><p>y</p></div>"#),
    )];
    let entries = [
        ("Part I", "a.html"),
        ("One", "a.html#c1"),
        ("Two", "a.html#c2"),
    ];
    let mut doc = split(&entries, &files);
    assert_eq!(
        texts_of(&mut doc),
        pairs(&[("Part I", "1\n\nx"), ("One", "1\n\nx"), ("Two", "2\n\ny")])
    );
}

#[test]
fn contents_in_another_order_than_the_text() {
    let files = [
        (
            "a.html",
            page(r#"<h1 id="x">X</h1><p>x</p><h1 id="y">Y</h1><p>y</p>"#),
        ),
        ("b.html", page("<p>rest of y</p>")),
        ("c.html", page("<p>z</p>")),
    ];
    let entries = [("Y", "a.html#y"), ("X", "a.html#x"), ("Z", "c.html")];
    let mut doc = split(&entries, &files);
    assert_eq!(
        texts_of(&mut doc),
        pairs(&[("Y", "Y\n\ny\n\nrest of y"), ("X", "X\n\nx"), ("Z", "z")])
    );
}

#[test]
fn every_page_of_a_comic_can_be_reached() {
    let names: Vec<String> = (0..60).map(|index| format!("{index}.html")).collect();
    let files: Vec<(&str, String)> = names
        .iter()
        .map(|name| (name.as_str(), page(&format!("<p>{name}</p>"))))
        .collect();
    let mut doc = split(&[("Comic", "0.html")], &files);
    let texts = texts_of(&mut doc);
    let parts: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(parts, ["Comic", "Comic (2)", "Comic (3)"]);
    let all: Vec<&str> = texts
        .iter()
        .flat_map(|(_, text)| text.split("\n\n"))
        .collect();
    assert_eq!(all, names);
}

/// The names in the table of contents `text`.
fn names_in(text: &str) -> Vec<String> {
    let entries = package::contents(text, "O/toc");
    entries.into_iter().map(|entry| entry.name).collect()
}

#[test]
fn contents_as_careless_tools_write_them() {
    // An `&` that is no entity, and the place before the name.
    let ncx = r#"<ncx><docTitle><text>Book</text></docTitle><navMap>
<navPoint><content src="a"/><navLabel><text>Q & A</text></navLabel></navPoint>
<navPoint><navLabel><text>Part</text></navLabel><content src="b"/><navPoint><navLabel><text>In it</text></navLabel><content src="c"/></navPoint></navPoint>
<navPoint><navLabel><text>To nowhere</text></navLabel></navPoint></navMap></ncx>"#;
    assert_eq!(names_in(ncx), ["Q & A", "Part", "In it"]);
    // A picture as the name, and a place in the file itself.
    let nav = r##"<nav epub:type="toc"><ol><li><a href="a"><img alt="One"/></a></li><li><a href="#two">Two</a></li></ol></nav>"##;
    let entries = package::contents(nav, "O/toc");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "One");
    assert_eq!(
        (entries[1].path.as_str(), entries[1].anchor.as_deref()),
        ("O/toc", Some("two"))
    );
    // An ornament beside the name, a list of the other kind and no list.
    let nav = r#"<nav epub:type="toc"><p><a href="p"><img alt="leaf"/>Preface</a></p><ul><li><a href="a">One</a><ul><li><a href="b">In it</a></li></ul></li></ul></nav>"#;
    let entries: Vec<_> = package::contents(nav, "O/toc")
        .into_iter()
        .map(|entry| (entry.name, entry.level))
        .collect();
    let expected = [("Preface", 1), ("One", 2), ("In it", 3)];
    assert_eq!(
        entries,
        expected.map(|(name, level)| (name.to_owned(), level))
    );
}

#[test]
fn pages_in_other_encodings_and_pages_that_are_none() {
    let russian = "<?xml version=\"1.0\" encoding=\"windows-1251\"?><p>Привет</p>";
    let (russian, _, _) = encoding_rs::WINDOWS_1251.encode(russian);
    // One wrong byte in a page of UTF-8.
    let mut wrong = "<p>“Über”</p>".as_bytes().to_vec();
    wrong.insert(3, 0xff);
    let picture = png(4, 3);
    let opf = r#"<package><manifest><item id="a" href="Café%201.html"/><item id="b" href="b.html"/><item id="c" href="c.png" media-type="image/png"/><item id="d" href="d.html"/><item id="n" href="n.html" media-type="application/xhtml+xml"/><item id="toc" href="toc.ncx"/></manifest><spine toc="toc"><itemref idref="a"/><itemref idref="b"/><itemref idref="c"/><itemref idref="d"/></spine></package>"#;
    // The notes are in the contents and not in the reading order.
    let toc = r#"<ncx><navMap><navPoint><navLabel><text>Notes</text></navLabel><content src="n.html"/></navPoint></navMap></ncx>"#;
    let mut doc = open(pack(&[
        ("__MACOSX/._a.opf", b"no package"),
        ("a.opf", opf.as_bytes()),
        // Its name in other letters than the package has.
        ("CAFÉ 1.html", &russian),
        ("b.html", &wrong),
        ("c.png", &picture),
        ("d.html", b"\x01\x00\x02 no text"),
        ("n.html", b"<p>a note</p>"),
        ("toc.ncx", toc.as_bytes()),
    ]));
    assert_eq!(doc.names(), ["Cover", "Café 1", "b", "c", "d", "Notes"]);
    choose(&mut doc, 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "Привет");
    choose(&mut doc, 2).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "\u{fffd}“Über”");
    choose(&mut doc, 3).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(&doc.document().blocks[..], [Block::Image(image)] if image.data.is_some()));
    let error = choose(&mut doc, 4).err().map(|e| e.to_string());
    assert!(error.is_some_and(|e| e.contains("d.html is no page of text")));
    choose(&mut doc, 5).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "a note");
}

#[test]
fn a_cover_named_in_other_ways() {
    let named = |metadata: &str, guide: &str| {
        let opf = format!(
            r#"<package><metadata>{metadata}<title>R & D</title></metadata><manifest><item id="p" href="p.html" media-type="application/xhtml+xml"/><item id="i" href="i.png" media-type="image/png"/></manifest><spine><itemref idref="p"/></spine><guide>{guide}</guide></package>"#
        );
        // A page with more than the picture is no cover by itself.
        let text = page(r#"<h1>Title</h1><img src="i.png"/>"#);
        // The same book as a PDF, named first.
        let container = r#"<container><rootfile full-path="a.pdf" media-type="application/pdf"/><rootfile full-path="b.opf" media-type="application/oebps-package+xml"/></container>"#;
        let doc = open(pack(&[
            ("META-INF/container.xml", container.as_bytes()),
            ("b.opf", opf.as_bytes()),
            ("p.html", text.as_bytes()),
            ("i.png", &png(4, 3)),
        ]));
        assert_eq!(doc.facts().title.as_deref(), Some("R & D"));
        doc.book.cover.is_some()
    };
    assert!(!named("", ""));
    assert!(named("", r#"<reference type="cover" href="i.png"/>"#));
    assert!(named("", r#"<reference type="cover" href="p.html"/>"#));
    assert!(named(r#"<meta name="cover" content="p"/>"#, ""));
}

#[test]
fn the_drm_of_kobo_is_told() {
    let opf = r#"<package><manifest><item id="a" href="a.html"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    let doc = open(pack(&[
        ("a.opf", opf.as_bytes()),
        ("a.html", b"\x01\x02\x03"),
        ("rights.xml", b"<kdrm version=\"1\"/>"),
    ]));
    assert_eq!(row(&doc, "Protection").as_deref(), Some("DRM"));
    assert_eq!(doc.controls().len(), 0);
    // The file is still there in a copy that can be read.
    let doc = open(pack(&[
        ("a.opf", opf.as_bytes()),
        ("a.html", b"\n<html><p>x</p></html>"),
        ("rights.xml", b"<kdrm version=\"1\"/>"),
    ]));
    assert_eq!(row(&doc, "Protection"), None);
    assert_eq!(doc.names(), ["Cover", "a"]);
}

#[test]
fn what_a_small_file_multiplies_is_bounded() {
    let start = Instant::now();
    // A folder with a name of 60,000 letters, in every path of the book.
    let folder = "d".repeat(60_000);
    let container = format!(r#"<container><rootfile full-path="{folder}/a.opf"/></container>"#);
    let items = r#"<item id="b" href="b" properties="cover-image" media-type="image/png"/>"#;
    let opf = format!(
        "<package><manifest>{}</manifest></package>",
        items.repeat(80_000)
    );
    let error = refused(pack(&[
        ("META-INF/container.xml", container.as_bytes()),
        (&format!("{folder}/a.opf"), opf.as_bytes()),
    ]));
    assert!(error.contains("no package file"), "{error}");

    // The same picture of 16 MiB as the cover, 80,000 times.
    let opf = format!(
        r#"<package><metadata>{}</metadata><manifest><item id="a" href="a"/>{}</manifest><spine><itemref idref="a"/></spine></package>"#,
        "<creator>Somebody</creator>".repeat(2000),
        items.repeat(80_000)
    );
    // Two hundred places in one tag behind 15 MiB of spaces.
    let ids: String = ["<p "]
        .into_iter()
        .map(str::to_owned)
        .chain((0..200).map(|at| format!(r#"id="i{at}""#)))
        .collect();
    let text = format!("<p>x</p>{}{ids}>y</p>", " ".repeat(15 * 1024 * 1024));
    let doc = open(pack(&[
        ("a.opf", opf.as_bytes()),
        ("a", b"<p>x</p>"),
        ("b", &vec![0; 16 * 1024 * 1024]),
    ]));
    assert_eq!(doc.facts().authors.len(), 50);
    let entries: Vec<(String, String)> = (0..200)
        .map(|at| (format!("{at}"), format!("a.html#i{at}")))
        .collect();
    let entries: Vec<(&str, &str)> = entries
        .iter()
        .map(|(name, src)| (name.as_str(), src.as_str()))
        .collect();
    let mut doc = split(&entries, &[("0.html", page("<p>0</p>")), ("a.html", text)]);
    choose(&mut doc, 100).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.document().text(), "y");
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn the_page_of_the_cover_is_not_a_chapter_again() {
    let opf = r#"<package><metadata><meta name="cover" content="i"/></metadata><manifest><item id="c" href="c.html" media-type="application/xhtml+xml"/><item id="a" href="a.html" media-type="application/xhtml+xml"/><item id="i" href="i.png" media-type="image/png"/><item id="toc" href="toc.ncx"/></manifest><spine toc="toc"><itemref idref="c"/><itemref idref="a"/></spine></package>"#;
    let toc = r#"<ncx><navMap><navPoint><navLabel><text>Cover</text></navLabel><content src="c.html"/></navPoint><navPoint><navLabel><text>One</text></navLabel><content src="a.html"/></navPoint></navMap></ncx>"#;
    let doc = open(pack(&[
        ("a.opf", opf.as_bytes()),
        ("c.html", page(r#"<img src="i.png"/>"#).as_bytes()),
        ("a.html", page("<p>1</p>").as_bytes()),
        ("i.png", &png(4, 3)),
        ("toc.ncx", toc.as_bytes()),
    ]));
    assert_eq!(doc.names(), ["Cover", "One"]);
}

#[test]
fn text_that_does_not_say_its_encoding() {
    let french = "<p>Café – l’été déjà</p>";
    let (latin, _, _) = encoding_rs::WINDOWS_1252.encode(french);
    let mut said = b"<?xml version=\"1.0\" encoding=\"utf-8\"?>".to_vec();
    said.extend_from_slice(&latin);
    for bytes in [&latin[..], &said] {
        assert!(crate::book::decoded(bytes, false).ends_with(french));
    }
    // UTF-8 that says it is something else and has a wrong byte.
    let mut utf8 = format!("<meta charset=\"iso-8859-1\">{french}").into_bytes();
    utf8.push(0xff);
    assert!(crate::book::decoded(&utf8, false).contains(french));
    // One that is cut inside a character.
    let text = "abc é".as_bytes();
    assert!(crate::book::decoded(&text[..text.len() - 1], true).starts_with("abc "));
    assert!(!crate::book::decoded(&text[..text.len() - 1], true).contains('Ã'));
}
