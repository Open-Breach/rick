use std::fmt::Write as _;
use std::io::Cursor;
use std::time::{Duration, Instant};

use ext::{Block, Image};
use types::{Attrs, EntryId, ProviderId};

use super::*;

/// A picture of one colour.
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(width, height, image::Rgb([180, 40, 60]));
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// Bytes as base64, in lines as a message has it.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for (index, chunk) in bytes.chunks(3).enumerate() {
        if index > 0 && index % 19 == 0 {
            out.push_str("\r\n");
        }
        let bits = chunk
            .iter()
            .fold(0_u32, |bits, b| bits << 8 | u32::from(*b))
            << (8 * (3 - chunk.len()));
        for place in 0..4 {
            if place <= chunk.len() {
                out.push(char::from(
                    LETTERS[(bits >> (18 - 6 * place) & 63) as usize],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Puts the plugin's own texts in, as loading it does.
fn texts() {
    Registry::new()
        .load(&MailPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
}

fn open(bytes: impl AsRef<[u8]>) -> MailDoc {
    texts();
    MailDoc::open(bytes.as_ref(), &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

fn refused(bytes: &[u8]) -> String {
    texts();
    match MailDoc::open(bytes, &CancelToken::new()) {
        Err(Error::Extension { source, .. }) => source.to_string(),
        other => panic!("{other:?}"),
    }
}

/// The message as its text.
fn text(bytes: impl AsRef<[u8]>) -> String {
    open(bytes).document.text()
}

/// A row of the file info by its English name.
fn row(doc: &MailDoc, name: &str) -> Option<String> {
    let rows = doc.sections().remove(0).rows;
    rows.into_iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value)
}

/// Every picture of a message, those in quotations, lists and tables too.
fn pictures(doc: &MailDoc) -> Vec<Image> {
    let mut document = Document::clone(&doc.document);
    ext_preview_markup::document::images_mut(&mut document)
        .into_iter()
        .map(|image| image.clone())
        .collect()
}

/// The rows of the last table: the attachments.
fn attachments(doc: &MailDoc) -> Vec<Vec<String>> {
    let table = doc
        .document
        .blocks
        .iter()
        .rev()
        .find_map(|block| match block {
            Block::Table { header, rows } if !header.is_empty() => Some(rows),
            _ => None,
        });
    let cell = |inlines: &Vec<ext::Inline>| {
        Document {
            blocks: vec![Block::Paragraph(inlines.clone())],
        }
        .text()
    };
    table
        .into_iter()
        .flatten()
        .map(|row| row.iter().map(cell).collect())
        .collect()
}

/// The message of the issue: text, HTML with a picture inside and one of
/// the web, and two attachments.
fn full() -> String {
    format!(
        "Received: from a.example by b.example; Sat, 20 Nov 2021 14:22:05 -0800\r\n\
From: =?utf-8?Q?J=C3=BCrgen_M=C3=BCller?= <juergen@example.org>\r\n\
To: Ann Lee <ann@example.org>,\r\n\tfriends: bo@example.org, \"Cy, Jr.\" <cy@example.org>;\r\n\
Cc: dan@example.org\r\n\
Date: Sat, 20 Nov 2021 14:22:01 -0800\r\n\
Subject: =?ISO-8859-1?Q?Gr=FC=DFe?= =?ISO-8859-1?B?IGF1cyBL9mxu?=\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=m\r\n\r\nFor old programs.\r\n\
--m\r\nContent-Type: multipart/alternative; boundary=\"a b\"\r\n\r\n\
--a b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nplain version\r\n\
--a b\r\nContent-Type: multipart/related; boundary=r\r\n\r\n\
--r\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n\
<html><head><style>p{{color:red}}</style></head><body><h1>Sch=C3=B6n</h1><p>The =\r\n<b>HTML</b> version.</p>\
<a href=3D\"https://shop.example/\"><img src=3D\"cid:pic@x\" alt=3D\"A map\"></a>\
<img src=3D\"https://spy.example/open.gif?id=3D42\" width=3D1 height=3D1>\
<img src=3D\"http://web.example/logo.png\" alt=3D\"Logo\"><script>alert(1)</script></body></html>\r\n\
--r\r\nContent-Type: image/png\r\nContent-ID: <pic@x>\r\nContent-Disposition: inline; filename=map.png\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--r--\r\n\
--a b--\r\n\
--m\r\nContent-Type: application/pdf; name=\"=?utf-8?Q?=C3=9Cbersicht.pdf?=\"\r\nContent-Disposition: attachment\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n\
--m\r\nContent-Type: text/csv\r\nContent-Disposition: attachment; filename*=utf-8''%E2%82%AC%20rates.csv\r\n\r\na,b\r\n1,2\r\n--m--\r\n",
        base64(&png(30, 20)),
        base64(&[7; 3000]),
    )
}

#[test]
fn a_message_shows_its_headers_text_pictures_and_attachments() {
    let doc = open(full());
    assert_eq!(
        doc.document.text(),
        "Grüße aus Köln\n\n\
From\tJürgen Müller <juergen@example.org>\n\
To\tAnn Lee <ann@example.org>, bo@example.org, \"Cy, Jr.\" <cy@example.org>\n\
Cc\tdan@example.org\n\
Date\t2021-11-20 14:22:01 -08:00\n\n\
Schön\n\nThe HTML version.\n\nA mapLogo\n\n\
Attachments\n\nName\tType\tSize\n\
Übersicht.pdf\tapplication/pdf\t2.9 KiB\n\
€ rates.csv\ttext/csv\t8 B"
    );
    assert_eq!(
        doc.status(),
        [
            "E-mail",
            "2 attachments",
            &format_size(full().len()),
            "2 pictures from the web not loaded"
        ]
    );
    assert_eq!(row(&doc, "Subject").as_deref(), Some("Grüße aus Köln"));
    assert_eq!(row(&doc, "Attachments").as_deref(), Some("2"));
    assert_eq!(row(&doc, "Protection"), None);
}

#[test]
fn a_picture_of_the_web_is_never_asked_for() {
    let doc = open(full());
    let pictures = pictures(&doc);
    // The one inside shows, in a link too. Of the two of the web one stands
    // for its words, and neither has data, which is all a pane can draw.
    let shown: Vec<_> = pictures.iter().filter(|p| p.data.is_some()).collect();
    assert_eq!(shown.len(), 1, "{pictures:?}");
    assert_eq!(shown[0].alt, "A map");
    assert_eq!(shown[0].data.as_deref(), Some(&png(30, 20)[..]));
    let rest: Vec<_> = pictures.iter().filter(|p| p.data.is_none()).collect();
    assert_eq!(rest.len(), 1, "{pictures:?}");
    assert_eq!(rest[0].alt, "Logo");
    assert!(!format!("{:?}", doc.document).contains("spy.example"));
}

#[test]
fn the_source_is_a_toggle_away_and_the_text_layer() {
    let bytes = full();
    let mut doc = open(&bytes);
    assert!(matches!(doc.content(), Some(Content::Document(_))));
    let layer = doc.text_layer().map(|layer| layer.pages.concat());
    assert!(layer.is_some_and(|text| text.starts_with("Received: from a.example")));
    let controls = doc.controls();
    let [PreviewControl::Toggle { id, on: true, .. }] = &controls[..] else {
        panic!("{controls:?}");
    };
    doc.set_control(*id, ControlValue::Bool(false))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.content().is_none());
    assert!(
        doc.set_control(ControlId("x"), ControlValue::Bool(true))
            .is_err()
    );
    assert!(doc.pages().is_none() && doc.transport().is_none());
}

#[test]
fn subject_and_sender_in_every_way_they_are_written() {
    let of = |headers: &[u8]| {
        let doc = open([headers, b"\r\n\r\nx"].concat());
        (doc.mail.subject.clone(), doc.mail.from.clone())
    };
    let is = |subject: &str, from: &str| (subject.to_owned(), from.to_owned());
    let umlauts = is("Grüße", "Jörg <j@x.de>");
    assert_eq!(
        of("Subject: Grüße\r\nFrom: Jörg <j@x.de>".as_bytes()),
        umlauts
    );
    assert_eq!(of(b"Subject: Gr\xfc\xdfe\nFrom: J\xf6rg <j@x.de>"), umlauts);
    assert_eq!(
        of(b"Subject: =?iso-8859-1?Q?Gr=FC=DFe?=\r\nFrom: =?iso-8859-1?B?SvZyZw==?= <j@x.de>"),
        umlauts
    );
    // A character in two encoded words.
    assert_eq!(
        of(b"Subject: =?utf-8?Q?Gr=C3?=\r\n =?utf-8?Q?=BC=C3=9Fe?=\r\nFrom: =?utf-8?B?SsM=?= =?utf-8?B?tnJn?= <j@x.de>"),
        umlauts
    );
    assert_eq!(
        of(b"Subject: =?koi8-r?B?8NLJ18XU?=\r\nFrom: =?gb18030?B?xOO6ww==?= <a@x.cn>"),
        is("Привет", "你好 <a@x.cn>")
    );
    // Neither a name nor a subject passes for something else.
    assert_eq!(
        of(
            "Subject: a\u{202e}b\u{200b}\r\n\tc\r\nFrom: \"boss@bank.example\" <evil@x.example>"
                .as_bytes()
        ),
        is("ab c", "\"boss@bank.example\" <evil@x.example>")
    );
    assert_eq!(
        of(b"Subject: =?utf-8?Q?a=0D=0AFrom:_b=00?=\r\nFrom: a@x.de\r\nFrom: b@x.de"),
        is("a From: b", "a@x.de, b@x.de")
    );
    // Nor does a long one push the address away.
    let (_, from) = of(format!("From: {} <a@x.de>", "Ann ".repeat(5000)).as_bytes());
    assert!(from.ends_with("… <a@x.de>") && from.len() < 300, "{from}");
    assert_eq!(of(b"To: undisclosed-recipients:;"), is("", ""));
    assert!(text("To: undisclosed-recipients:;\n\nx").contains("To\tundisclosed-recipients"));
}

#[test]
fn dates_have_their_offset_and_what_is_none_shows_as_it_is() {
    let of = |date: &str| open(format!("Date: {date}\n\nx")).mail.date.clone();
    assert_eq!(
        of("Fri, 5 Jan 2024 09:08:07 +0530"),
        "2024-01-05 09:08:07 +05:30"
    );
    assert_eq!(of("5 Jan 2024 09:08:00 GMT"), "2024-01-05 09:08:00 +00:00");
    assert_eq!(of("yester\u{202e}day"), "yesterday");
    assert_eq!(
        of("99 Jan 99999 99:99:99 +9999"),
        "99 Jan 99999 99:99:99 +9999"
    );
    assert_eq!(of(""), "");
}

#[test]
fn texts_in_every_encoding() {
    let of = |headers: &str, body: &[u8]| {
        let bytes = [b"Subject: s\r\n", headers.as_bytes(), b"\r\n\r\n", body].concat();
        let text = text(bytes);
        text.strip_prefix("s\n\n").unwrap_or(&text).to_owned()
    };
    let qp = "Content-Transfer-Encoding: quoted-printable";
    let b64 = "Content-Transfer-Encoding: base64";
    assert_eq!(of("X: y", "äß".as_bytes()), "äß");
    // Nothing says it is not UTF-8.
    assert_eq!(of("X: y", b"\xe4\xdf \x80"), "äß €");
    assert_eq!(
        of(
            "Content-Type: text/plain; charset=iso-8859-1",
            b"\x93\xe4\x94"
        ),
        "“ä”"
    );
    assert_eq!(
        of(
            &format!("Content-Type: text/plain; charset=\"iso-8859-15\"\r\n{qp}"),
            b"=A4 5=\r\n0 =ZZ=\r\n"
        ),
        "€ 50 =ZZ"
    );
    assert_eq!(of(b64, b"aGVs!!!\r\nbG8g\r\n*d29ybGQ"), "hello world");
    assert_eq!(
        of("Content-Type: text/plain; charset=shift_jis", b"\x82\xa0"),
        "あ"
    );
    assert_eq!(
        of(
            "Content-Type: text/html",
            b"<meta charset=koi8-r><p>\xc4\xc1"
        ),
        "да"
    );
    assert_eq!(
        of(
            "Content-Type: text/html; charset=utf-8",
            "<p>ä &amp; &lt;b&gt;".as_bytes()
        ),
        "ä & <b>"
    );
    assert_eq!(
        of(
            "Content-Type: text/plain; format=flowed; delsp=no",
            b"a \r\nb\r\n> c \r\n> d"
        ),
        "a b\n\nc d"
    );
    // Without a type it is text, and text it stays.
    assert_eq!(of("X: y", b"<p>a</p>"), "<p>a</p>");
}

#[test]
fn a_message_without_a_text_says_so() {
    for bytes in [
        "Subject: s",
        "Subject: s\r\n\r\n",
        "Subject: s\r\nContent-Type: text/html\r\n\r\n<html><body> </body></html>",
        "Subject: s\r\nContent-Type: text/plain\r\n\r\n \r\n\r\n",
    ] {
        assert!(
            text(bytes).ends_with("This message has no text."),
            "{bytes}"
        );
    }
    assert!(text("From: a@b.c\n\nx").starts_with("No subject\n"));
    // HTML that says nothing, and the text beside it does.
    let both = "Subject: s\nContent-Type: multipart/alternative; boundary=b\n\n--b\n\nthe text\n--b\nContent-Type: text/html\n\n<div></div>\n--b--\n";
    assert_eq!(text(both), "s\n\nthe text");
}

/// The text of a message whose HTML is `html`, without its headers.
fn html(html: &str) -> String {
    let text = text(format!(
        "Subject: s\nContent-Type: text/html; charset=utf-8\n\n{html}"
    ));
    text.strip_prefix("s\n\n").unwrap_or(&text).to_owned()
}

#[test]
fn a_head_ends_at_the_body_too() {
    for page in [
        "<HTML><HEAD><META content=\"x\"><title>t</title><style>p{}</style><BODY>Hello</BODY></HTML>",
        "<head><title>t</title></head><body>Hello</body>",
        "<head><title>t</title><p>Hello</p>",
        "<head><title>t</title><div>Hello</div><blockquote><body></body></blockquote>",
        "<head><title>t</title></head><body><head><body bgcolor=red>Hello",
        "<!-- <head> --><head lang=en><body>Hello",
    ] {
        assert_eq!(html(page), "Hello", "{page}");
    }
    assert_eq!(html("<header>Hello</header><head>a</head><body>"), "Hello");
}

#[test]
fn the_address_of_a_link_is_no_text() {
    const LINK: &str = "<a href=\"https://track.example/ls?u=AAAA&amp;v=1\">";
    for (page, expected) in [
        (
            "<p>a</p>{}<img src='https://x.example/a.png'></a><p>b</p>",
            "a\n\nb",
        ),
        (
            "<p>a</p>{}<div>Shop now</div></a><p>b</p>",
            "a\n\nShop now\n\nb",
        ),
        (
            "{}<table><tr><td>Shop now</td></tr></table></a>",
            "Shop now",
        ),
        (
            "<table><tr><td>{}<div>Shop now</div></a></td></tr></table>",
            "Shop now",
        ),
        (
            "<table><tr><td>a<div>{}<p>b</p></a></div></td></tr></table>",
            "a b",
        ),
        ("<ul><li>{}<img></a> {}<img></a> a</li></ul>", "• a"),
        ("<blockquote><h1>{}<br></a>a</h1>b</blockquote>", "a\n\nb"),
        ("<p>a {}<img></a> b</p>", "a  b"),
        (
            "<p>a</p><ul><li>{}<img></a></li><li>{}<img></a></li></ul>",
            "a",
        ),
        (
            "<ul><li>{}<img src='https://x.example/a.png'></a></li></ul>",
            "This message has no text.",
        ),
        ("a<br>{}<img></a><br>{}<img></a><br>b", "a\nb"),
        // Those with a text of their own stay, whatever it is.
        ("{}Shop</a>", "Shop"),
        (
            "{}https://track.example/ls?u=AAAA&amp;v=1</a>",
            "https://track.example/ls?u=AAAA&v=1",
        ),
        (
            "<table><tr><td>{}<img src='https://x.example/a.png'></a></td></tr></table>",
            "This message has no text.",
        ),
    ] {
        assert_eq!(html(&page.replace("{}", LINK)), expected, "{page}");
    }
    // Neither do they change.
    let doc = open(format!(
        "Subject: s\nContent-Type: text/html\n\n{LINK}a</a><a href=b/>b</a><a href=' c '>c</a><a href=''>d</a><a href='javascript:x'>e</a>"
    ));
    let Some(Block::Paragraph(inlines)) = doc.document.blocks.last() else {
        panic!("{:?}", doc.document);
    };
    let links: Vec<_> = inlines
        .iter()
        .filter_map(|inline| match inline {
            ext::Inline::Link { text, href } => Some((text.as_str(), href.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            ("a", "https://track.example/ls?u=AAAA&v=1"),
            ("b", "b/"),
            ("c", "c")
        ]
    );
    // One with a picture of the message still shows that.
    let linked = format!(
        "Subject: s\nContent-Type: text/html\n\n{LINK}<img src='data:image/png;base64,{}'></a>",
        base64(&png(4, 4)).replace("\r\n", "")
    );
    let doc = open(linked);
    assert_eq!(pictures(&doc).len(), 1);
    assert!(!doc.document.text().contains("no text"));
}

#[test]
fn what_a_message_is_wrapped_in_is_told_and_not_checked() {
    let signed = "Subject: s\nContent-Type: multipart/signed; boundary=b; protocol=\"application/pgp-signature\"\n\n--b\n\nHello\n--b\nContent-Type: application/pgp-signature; name=signature.asc\n\nxx\n--b--\n";
    let doc = open(signed);
    let shown = doc.document.text();
    assert!(
        shown.contains("This message is signed. The signature is not checked.\n\nHello"),
        "{shown}"
    );
    assert_eq!(attachments(&doc)[0][0], "signature.asc");
    assert_eq!(doc.status()[2], "signed, not checked");
    assert_eq!(
        row(&doc, "Protection").as_deref(),
        Some("signed, not checked")
    );

    let encrypted = "Subject: s\nContent-Type: multipart/encrypted; boundary=b; protocol=\"application/pgp-encrypted\"\n\n--b\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--b\nContent-Type: application/octet-stream; name=encrypted.asc\n\nxx\n--b--\n";
    let doc = open(encrypted);
    let shown = doc.document.text();
    assert!(
        shown.contains("encrypted, so its text cannot be shown"),
        "{shown}"
    );
    assert!(!shown.contains("has no text"), "{shown}");
    assert_eq!(attachments(&doc).len(), 2);

    let smime = |kind: &str| {
        open(format!(
            "Subject: s\nContent-Type: application/pkcs7-mime; smime-type={kind}; name=smime.p7m\nContent-Transfer-Encoding: base64\n\nMIIB\n"
        ))
    };
    for (kind, notice) in [
        ("enveloped-data", "This message is encrypted"),
        ("signed-data", "packed into its signature"),
    ] {
        let doc = smime(kind);
        let shown = doc.document.text();
        assert!(shown.contains(notice), "{shown}");
        assert_eq!(
            attachments(&doc),
            [["smime.p7m", "application/pkcs7-mime", "3 B"]]
        );
    }
    // Types are written in any letters.
    let loud =
        open("subject: s\nCONTENT-TYPE: Application/PKCS7-MIME; SMIME-Type=\"Signed-Data\"\n\nx");
    assert!(loud.mail.protection.packed);
    let loud = text("Subject: s\nContent-Type: MULTIPART/Mixed\n\nsome text");
    assert!(
        loud.contains("damaged") && loud.ends_with("some text"),
        "{loud}"
    );
    let armoured = "Subject: s\n\n-----BEGIN PGP MESSAGE-----\n\nxx\n-----END PGP MESSAGE-----\n";
    assert!(open(armoured).mail.protection.encrypted);
    // Neither a cut one nor blank lines make it less so.
    assert!(
        open(armoured.replace("-----END PGP MESSAGE-----", "\n"))
            .mail
            .protection
            .encrypted
    );
    let clear = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nhi\n";
    assert!(
        open(format!("Subject: s\n\n{clear}"))
            .mail
            .protection
            .signed
    );
    // One in a text that can be read is not the message.
    let block = armoured.trim_start_matches("Subject: s\n\n");
    for quoted in [
        format!("It looks like this:\n{block}See you tomorrow."),
        format!("It looks like this:\n{block}"),
        format!("{block}See you tomorrow."),
        format!("It looks like this:\n{clear}"),
    ] {
        let doc = open(format!("Subject: s\n\n{quoted}"));
        assert_eq!(doc.mail.protection, message::Protection::default());
    }
}

#[test]
fn attachments_of_every_kind_are_listed_once() {
    let inner = "From: b@x.de\nSubject: =?utf-8?Q?=C3=84lter?=\nContent-Type: multipart/mixed; boundary=i\n\n--i\n\ninner text\n--i\nContent-Type: image/png; name=inner.png\n\nx\n--i--\n";
    let doc = open(format!(
        "Subject: s\nContent-Type: multipart/mixed; boundary=b\n\n--b\n\nouter\n\
--b\nContent-Type: message/rfc822\n\n{inner}\n\
--b\nContent-Type: application/ms-tnef; name=winmail.dat\n\nxx\n\
--b\nContent-Type: application/octet-stream; name=\"..\\\\a/invoice\u{202e}fdp.exe\"\n\nxx\n\
--b\nContent-Type: application/octet-stream\n\n\n\
--b\nContent-Type: image/png\nContent-Transfer-Encoding: base64\n\n{}\n\
--b\nContent-Type: image/png; name=broken.png\n\nno picture\n--b--\n",
        base64(&png(4, 4))
    ));
    let rows = attachments(&doc);
    let names: Vec<_> = rows
        .iter()
        .map(|row| (row[0].as_str(), row[1].as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Älter", "message/rfc822"),
            ("winmail.dat", "application/ms-tnef"),
            ("..\\a/invoicefdp.exe", "application/octet-stream"),
            ("Unnamed", "application/octet-stream"),
            ("broken.png", "image/png"),
        ]
    );
    // Nor is a version of the text that is not shown, unless it is a file.
    let versions = |headers: &str| {
        attachments(&open(format!(
            "Subject: s\nContent-Type: multipart/alternative; boundary=b\n\n--b\n\nplain\n--b\n{headers}\n\nx\n--b\nContent-Type: text/html\n\n<b>html</b>\n--b--\n"
        )))
        .len()
    };
    assert_eq!(versions("Content-Type: text/x-amp-html"), 0);
    assert_eq!(versions("Content-Type: text/watch-html"), 0);
    assert_eq!(versions("Content-Type: text/calendar"), 1);
    assert_eq!(versions("Content-Type: text/csv; name=a.csv"), 1);
    assert_eq!(
        versions("Content-Type: text/csv\nContent-Disposition: attachment"),
        1
    );
    // Without a version that is shown there is no text it could repeat.
    let alone = "Subject: s\nContent-Type: multipart/alternative; boundary=b\n\n--b\nContent-Type: text/x-amp-html\n\nx\n--b\nContent-Type: text/html\n\n<div></div>\n--b--\n";
    assert_eq!(attachments(&open(alone)).len(), 1);
    // The picture shows under the text, so it is not listed as well.
    assert_eq!(
        pictures(&doc).iter().filter(|p| p.data.is_some()).count(),
        1
    );
    assert!(!doc.document.text().contains("inner text"));
}

#[test]
fn pictures_written_into_the_html_or_named_by_their_place() {
    let picture = base64(&png(4, 4));
    let one_line = picture.replace("\r\n", "");
    let doc = open(format!(
        "Subject: s\nContent-Type: multipart/related; boundary=b\n\n--b\nContent-Type: text/html\n\n\
<img src=\"data:image/png;base64,{one_line}\"><img src=\"pics/a.png\"><img src='cid:a%40b'><img src='cid:none' alt=gone><img src='file:///etc/passwd'><img src='data:text/html,x'>\n\
--b\nContent-Type: image/png\nContent-Location: pics/a.png\nContent-Transfer-Encoding: base64\n\n{picture}\n\
--b\nContent-Type: image/png\nContent-ID: <a@b>\nContent-Transfer-Encoding: base64\n\n{picture}\n--b--\n"
    ));
    let pictures = pictures(&doc);
    assert_eq!(
        pictures.iter().filter(|p| p.data.is_some()).count(),
        3,
        "{pictures:?}"
    );
    assert!(
        pictures.iter().all(|p| p.data.is_some() || p.alt == "gone"),
        "{pictures:?}"
    );
    assert_eq!(attachments(&doc).len(), 0);
    assert_eq!(doc.mail.web, 0);
}

#[test]
fn a_picture_that_is_named_but_not_shown_is_listed() {
    let doc = open(format!(
        "Subject: s\nContent-Type: multipart/related; boundary=b\n\n--b\nContent-Type: text/html\n\n\
<p>x</p><form><img src='cid:a'></form>{}<img src='cid:c'>\n\
--b\nContent-Type: image/png; name=a.png\nContent-ID: <a>\nContent-Transfer-Encoding: base64\n\n{picture}\n\
--b\nContent-Type: image/png; name=c.png\nContent-ID: <c>\nContent-Transfer-Encoding: base64\n\n{picture}\n--b--\n",
        " ".repeat(WINDOW),
        picture = base64(&png(4, 4)),
    ));
    let names: Vec<_> = attachments(&doc)
        .into_iter()
        .map(|mut row| row.remove(0))
        .collect();
    assert_eq!(names, ["a.png", "c.png"]);
}

#[test]
fn a_picture_too_large_for_the_pane_is_listed() {
    // The size of a picture stands in its first bytes.
    let sized = |side: u32| {
        let mut bytes = png(4, 4);
        bytes[16..20].copy_from_slice(&side.to_be_bytes());
        bytes[20..24].copy_from_slice(&side.to_be_bytes());
        let mut crc = !0_u32;
        for byte in &bytes[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = crc >> 1 ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        open(format!(
            "Subject: s\nContent-Type: multipart/related; boundary=b\n\n--b\nContent-Type: text/html\n\n<p>x</p><img src='cid:p'>\n\
--b\nContent-Type: image/png; name=p.png\nContent-ID: <p>\nContent-Transfer-Encoding: base64\n\n{}\n--b--\n",
            base64(&bytes)
        ))
    };
    let doc = sized(8000);
    assert_eq!((attachments(&doc).len(), pictures(&doc).len()), (0, 1));
    let doc = sized(20_000);
    assert_eq!(attachments(&doc)[0][0], "p.png");
    assert_eq!(pictures(&doc).len(), 0);
}

#[test]
fn a_mailbox_line_or_a_mark_before_the_headers() {
    for start in [
        "\u{feff}",
        "From a@b.c Sat Jan  3 01:05:34 1996\n",
        "\u{feff}\r\n",
    ] {
        assert_eq!(text(format!("{start}Subject: s\n\nx")), "s\n\nx");
    }
}

#[test]
fn a_file_that_is_no_message_says_so() {
    for bytes in [
        &b""[..],
        b"Hello\n",
        b"\x89PNG\r\n\x1a\n",
        b"<html>",
        b"\n\nSubject",
    ] {
        assert!(refused(bytes).contains("no e-mail message"));
    }
    let large = vec![b' '; MAX_BYTES + 1];
    assert!(refused(&large).contains("128 MiB"));
    let cancel = CancelToken::new();
    cancel.cancel();
    let cancelled = MailDoc::open(full().as_bytes(), &cancel);
    assert!(matches!(cancelled, Err(Error::Cancelled)));
    assert!(matches!(
        guarded::<()>(|| panic!("x")),
        Err(Error::Extension { .. })
    ));
}

#[test]
fn a_damaged_message_says_so_and_shows_what_there_is() {
    const NOTICE: &str = "This message is damaged or incomplete";
    let full = full();
    let cut = &full[..full.find("--m\r\nContent-Type: application").unwrap_or(0) + 200];
    let shown = text(cut);
    assert!(
        shown.contains(NOTICE) && shown.contains("The HTML version."),
        "{shown}"
    );
    let shown = text("Subject: s\nContent-Type: multipart/mixed\n\nsome text\n");
    assert!(
        shown.contains(NOTICE) && shown.contains("some text"),
        "{shown}"
    );
    for whole in [
        full.as_str(),
        "Subject: s\n\nx",
        "Subject: s\nContent-Type: text/html\n\n<p>x",
    ] {
        assert!(!text(whole).contains(NOTICE), "{whole}");
    }
}

/// Random numbers that are the same in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 16).unwrap_or(0) % end.max(1)
    }
}

#[test]
fn no_damage_makes_it_panic() {
    texts();
    let nested = format!(
        "Subject: =?utf-8?Q?=C3=84?=\nContent-Type: multipart/mixed; boundary=o\n\n--o\nContent-Type: message/rfc822\n\n{}\n--o--\n",
        full()
    );
    let mut random = Random(0x5eed_1234_abcd);
    for seed in [full(), nested] {
        for round in 0..400 {
            let mut bytes = seed.clone().into_bytes();
            for _ in 0..=random.below(12) {
                let at = random.below(bytes.len());
                match random.below(6) {
                    0 => bytes.truncate(at),
                    1 => drop(bytes.drain(at..(at + random.below(60)).min(bytes.len()))),
                    2 => bytes.insert(at, b"\r\n=?;\"<>-:&"[random.below(11)]),
                    3 => {
                        let end = (at + random.below(300)).min(bytes.len());
                        let copy = bytes[at..end].to_vec();
                        let to = random.below(bytes.len());
                        bytes.splice(to..to, copy);
                    }
                    _ => {
                        if let Some(byte) = bytes.get_mut(at) {
                            *byte = u8::try_from(random.below(256)).unwrap_or(0);
                        }
                    }
                }
            }
            // Not through `open`, which would catch a panic.
            match message::read(&bytes, &CancelToken::new()) {
                Ok(mail) => drop(mail.document.text()),
                Err(MailError::NoMail) => {}
                Err(error) => panic!("{round}: {error}"),
            }
        }
    }
}

/// Opens a message made to be slow; the time is generous, as the tests are
/// not optimised and share the machine.
fn quick(what: &str, bytes: &[u8]) -> MailDoc {
    let start = Instant::now();
    let doc = open(bytes);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(20), "{what}: {took:?}");
    doc
}

#[test]
fn what_a_message_makes_of_itself_is_bounded() {
    let head = "Subject: s\nContent-Type: multipart/mixed; boundary=b\n\n";
    // More attachments than anybody reads.
    let many = format!("{head}{}", "--b\nContent-Type: a/b\n\nx\n".repeat(20_000));
    let doc = quick("parts", many.as_bytes());
    assert_eq!(attachments(&doc).len(), 200);
    assert!(doc.document.text().contains("more"));
    // Multiparts in each other.
    let mut deep = String::from("Subject: s\n");
    for level in 0..5000 {
        let _ = write!(
            deep,
            "Content-Type: multipart/mixed; boundary=b{level}\n\n--b{level}\n"
        );
    }
    let doc = quick("multiparts", deep.as_bytes());
    assert!(doc.document.text().contains("damaged or incomplete"));
    // Messages in each other.
    let deep = format!(
        "Subject: s\n{}",
        "Content-Type: message/rfc822\n\nSubject: s\n".repeat(20_000)
    );
    quick("messages", deep.as_bytes());
    // Tags that never end, and pictures that are not there.
    let html = "Subject: s\nContent-Type: text/html\n\n";
    quick(
        "tags",
        format!("{html}{}", "<img ".repeat(400_000)).as_bytes(),
    );
    quick(
        "comments",
        format!("{html}{}", "<!-- ".repeat(400_000)).as_bytes(),
    );
    quick(
        "quotes",
        format!("{html}{}", "<img alt='".repeat(200_001)).as_bytes(),
    );
    // Tags in a tag are its attributes.
    for tag in ["<img ", "<img src=x ", "<a href=x ", "<img <a "] {
        let within = format!("{html}{}>", tag.repeat(3_000_000 / tag.len()));
        quick("tags in a tag", within.as_bytes());
    }
    quick(
        "heads",
        format!("{html}{}", "<head>".repeat(400_000)).as_bytes(),
    );
    let pictures = format!(
        "{html}{}",
        "<img src='https://x.example/a.png'>".repeat(100_000)
    );
    assert_eq!(quick("pictures", pictures.as_bytes()).mail.web, 100_000);
    // One picture shown many times is held once.
    let picture = base64(&png(8, 8)).replace("\r\n", "");
    let data = format!("<img src='data:image/png;base64,{picture}'>").repeat(5000);
    let doc = quick("data", format!("{html}{data}").as_bytes());
    let shown = self::pictures(&doc);
    assert!(shown.iter().filter(|p| p.data.is_some()).count() <= 200);
    // Headers without end.
    let people = format!("Subject: s\nTo: {}\n\nx", "a@b.c, ".repeat(100_000));
    assert!(text(people).contains("and 99800 more"));
    quick(
        "words",
        format!("Subject: {}\n\nx", "=?utf-8?Q?a?= ".repeat(200_000)).as_bytes(),
    );
    quick(
        "headers",
        format!("Subject: s\n{}\nx", "From: a@b.c\n".repeat(200_000)).as_bytes(),
    );
}

#[test]
fn a_long_text_shows_its_start() {
    let line = "0123456789 0123456789 0123456789 0123456789\n";
    let doc = quick(
        "text",
        format!("Subject: s\n\n{}", line.repeat(600_000)).as_bytes(),
    );
    assert!(doc.document.text().len() < 2 * WINDOW);
    assert!(
        doc.status()
            .contains(&"only the start of the text shown".to_owned())
    );
    // The end of the window is not in a tag.
    let html = format!(
        "Subject: s\nContent-Type: text/html\n\n{}",
        "<p title=x>ä</p>".repeat(200_000)
    );
    let doc = quick("html", html.as_bytes());
    assert!(doc.mail.cut && !doc.document.text().contains("<p"));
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

#[test]
fn a_message_is_known_by_its_name_and_its_headers() {
    let score =
        |name: &str, sniff: &[u8]| MailPreviewer.score(&entry(name, EntryKind::File), sniff);
    let full = full();
    assert_eq!(score("a.eml", full.as_bytes()), SCORE);
    assert_eq!(score("a.EML", &full.as_bytes()[..30]), SCORE);
    assert_eq!(score("a.eml", b""), SCORE);
    assert_eq!(score("a.txt", full.as_bytes()), 0);
    assert_eq!(score("eml", full.as_bytes()), 0);
    assert_eq!(score("a.eml", b"Dear Ann,\n"), 0);
    // One that is empty, and one too large to be read, are text.
    let sized = |size: usize, sniff: &[u8]| {
        let mut entry = entry("a.eml", EntryKind::File);
        entry.size = Some(size as u64);
        MailPreviewer.score(&entry, sniff)
    };
    assert_eq!(sized(0, b""), 0);
    assert_eq!(sized(MAX_BYTES, full.as_bytes()), SCORE);
    assert_eq!(sized(MAX_BYTES + 1, full.as_bytes()), 0);
    assert_eq!(sized(MAX_BYTES + 1, b""), 0);
    let folder = MailPreviewer.score(&entry("a.eml", EntryKind::Dir), b"");
    assert_eq!(folder, 0);
}

#[test]
fn both_languages_have_the_same_texts() {
    /// The names of the messages with the arguments each takes.
    fn messages(source: &str) -> Vec<(String, Vec<String>)> {
        let mut messages: Vec<(String, Vec<String>)> = Vec::new();
        for line in source.lines().filter(|line| !line.starts_with('#')) {
            if let Some((key, _)) = line.split_once(" = ").filter(|_| !line.starts_with(' ')) {
                messages.push((key.to_owned(), Vec::new()));
            }
            if let Some((_, arguments)) = messages.last_mut() {
                arguments.extend(line.split('$').skip(1).map(|rest| {
                    rest.chars()
                        .take_while(|c| c.is_alphanumeric())
                        .collect::<String>()
                }));
                arguments.sort();
                arguments.dedup();
            }
        }
        messages
    }
    let english = include_str!("../locales/en.ftl");
    let german = include_str!("../locales/de.ftl");
    assert_eq!(messages(english), messages(german));
    // Every text the code asks for is there.
    let code = [
        include_str!("lib.rs"),
        include_str!("message.rs"),
        include_str!("error.rs"),
    ]
    .concat();
    let used: Vec<_> = code
        .split("\"preview-mail-")
        .skip(1)
        .filter_map(|rest| Some(format!("preview-mail-{}", rest.split_once('"')?.0)))
        .collect();
    let known: Vec<_> = messages(english).into_iter().map(|(key, _)| key).collect();
    for key in &used {
        assert!(known.contains(key), "{key}");
    }
    for key in known.iter().filter(|key| !key.starts_with("plugin-")) {
        assert!(used.contains(key), "{key} is not used");
    }
    let plugin = MailPreview::new();
    let manifest = plugin.manifest();
    assert!(english.contains(&format!("plugin-preview-mail-name = {}\n", manifest.name)));
    assert!(english.contains(&format!(
        "plugin-preview-mail-description = {}\n",
        manifest.description
    )));
}

#[test]
fn a_file_opens_through_the_provider_and_nothing_is_written() {
    texts();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = dir.path().join("a.eml");
    std::fs::write(&file, full()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&file));
    let doc = runtime::block_on(MailPreviewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(doc.content(), Some(Content::Document(_))));
    let files = std::fs::read_dir(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(files.count(), 1);
}
