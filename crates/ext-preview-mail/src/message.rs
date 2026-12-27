//! A message as a document: its headers, its text with the pictures in it,
//! and the list of its attachments.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use ext::{Block, Document, Image, Style, t};
use ext_preview_markup::{IMAGE_LIMIT, IMAGES_LIMIT, WINDOW, document, html, percent_decode};
use mail_parser::{
    Address, AddressList, Charset, DateTime, Encoding, HeaderForm, HeaderName, Headers, Mailbox,
    Message, MessageParser, MessagePart, PartFlags, PartId, PartKind,
};
use types::CancelToken;

use crate::error::MailError;
use crate::pictures;
use crate::text::{self, Wrap, run};

/// How many parts of a message are read. The rest is part of the last one.
const MAX_PARTS: usize = 2000;

/// How deep parts are read in each other. The reader looks for the end of
/// every one of them in every line, so this bounds the time it takes.
const MAX_DEPTH: usize = 20;

/// How much of a part is read to show its text, as it stands in the file.
/// What is shown is at most [`WINDOW`]; pictures written into the HTML come
/// off that.
const MAX_TEXT: usize = 32 * 1024 * 1024;

/// How many pixels a picture may have for the pane to show it, as the pane
/// has it (`MAX_PIXELS` in `crates/ui-egui/src/content.rs`).
const MAX_PIXELS: u64 = 64_000_000;

/// How many different pictures are shown.
const MAX_PICTURES: usize = 200;

/// How many attachments are listed, and how many people of a header.
const MAX_LISTED: usize = 200;

/// How many characters of a name, a subject or a type are shown.
const MAX_NAME: usize = 200;
const MAX_SUBJECT: usize = 1000;

/// Headers a message starts with, one of which is enough to tell it by.
const HEADERS: &[&str] = &[
    "from",
    "to",
    "cc",
    "date",
    "subject",
    "received",
    "return-path",
    "delivered-to",
    "message-id",
    "mime-version",
    "content-type",
    "reply-to",
    "sender",
    "dkim-signature",
    "arc-seal",
    "authentication-results",
    "received-spf",
    "x-received",
    "x-mozilla-status",
    "x-account-key",
];

/// Whether a message is signed or encrypted, as far as it says so itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Protection {
    /// Signed. Nobody has checked by whom.
    pub signed: bool,
    /// The text cannot be read without a key.
    pub encrypted: bool,
    /// The text is packed into the signature.
    pub packed: bool,
}

/// What a preview says of a message, without the message.
#[derive(Debug, Default)]
pub(crate) struct Mail {
    pub document: Document,
    /// The headers shown on top, made fit to be read; the empty ones are
    /// missing in the message.
    pub subject: String,
    pub from: String,
    pub date: String,
    /// How many attachments there are, listed or not.
    pub attachments: usize,
    pub protection: Protection,
    /// Whether the text goes on after what is shown.
    pub cut: bool,
    /// How many pictures are on the web, and so not shown.
    pub web: usize,
}

/// Where a message begins in a file that starts with `bytes`: after a mark
/// of its encoding, and after the line a mailbox puts before a message.
fn begin(bytes: &[u8]) -> usize {
    let rest = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut rest = after_breaks(rest);
    if rest.starts_with(b"From ") || rest.starts_with(b">From ") {
        let end = rest.iter().position(|byte| *byte == b'\n');
        rest = after_breaks(&rest[end.map_or(rest.len(), |end| end + 1)..]);
    }
    bytes.len() - rest.len()
}

fn after_breaks(bytes: &[u8]) -> &[u8] {
    let breaks = bytes.iter().take_while(|byte| b"\r\n".contains(byte));
    &bytes[breaks.count()..]
}

/// Whether a file that starts with `bytes` starts with the headers of a
/// message.
pub(crate) fn is_mail(bytes: &[u8]) -> bool {
    let lines = bytes[begin(bytes)..].split(|byte| *byte == b'\n');
    for (index, line) in lines.enumerate() {
        if index > 0 && (line.starts_with(b" ") || line.starts_with(b"\t")) {
            continue;
        }
        let colon = line.iter().position(|byte| *byte == b':');
        let name = line[..colon.unwrap_or(0)].trim_ascii_end();
        // The blank line after the headers ends here as well.
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            return false;
        }
        if HEADERS
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known.as_bytes()))
        {
            return true;
        }
    }
    false
}

/// Reads the message in `bytes`.
pub(crate) fn read(bytes: &[u8], cancel: &CancelToken) -> Result<Mail, MailError> {
    if !is_mail(&bytes[..bytes.len().min(64 * 1024)]) {
        return Err(MailError::NoMail);
    }
    check(cancel)?;
    let message = MessageParser::new()
        .max_parts(MAX_PARTS)
        .max_depth(MAX_DEPTH)
        .max_encoded_nesting(1)
        .parse(&bytes[begin(bytes)..])
        .ok_or(MailError::NoMail)?;
    check(cancel)?;

    let mut reader = Reader::new(&message, cancel);
    let mut parts: Vec<MessagePart> = message.html_body().collect();
    if parts.is_empty() {
        // Headers that contradict each other leave a message without a body.
        parts.extend(message.root().parts().find(|part| {
            is_text(*part)
                && part.attachment_name().is_none()
                && !part
                    .content_disposition()
                    .is_some_and(|disposition| disposition.is_attachment())
        }));
    }
    let mut body = reader.body(&parts)?;
    if body.is_empty() {
        // Such as HTML that holds nothing the reader knows.
        reader.left = WINDOW;
        let others = message.text_body().filter(|part| !part.in_html_body());
        body = reader.body(&others.collect::<Vec<_>>())?;
    }
    let mut mail = Mail {
        protection: reader.protection,
        cut: reader.cut,
        web: reader.web,
        ..Mail::default()
    };
    protection(&message, &mut mail.protection);
    let shown = reader.shown;

    let headers = message.headers();
    let subject = headers.all(HeaderName::Subject).next();
    mail.subject = subject.map_or_default(|header| {
        let value = repaired(header.raw_value());
        let value = HeaderForm::Text.parse(&value);
        clean(value.value().as_text().unwrap_or_default(), MAX_SUBJECT)
    });
    mail.from = people(headers, HeaderName::From);
    mail.date = date(headers);
    let mut blocks = top(&mail, headers);
    let damaged = PartFlags::UNTERMINATED
        | PartFlags::MISSING_DELIMITER
        | PartFlags::NESTING_LIMIT
        | PartFlags::LIMIT_REACHED
        | PartFlags::HEADER_LIMIT;
    let root = message.root_part();
    let mut notices = Vec::new();
    if is_broken(root)
        || root.flags().contains(PartFlags::NO_BLANK_LINE)
        || (message.root().parts()).any(|part| part.flags().intersects(damaged))
    {
        notices.push(t!("preview-mail-damaged"));
    }
    if mail.protection.encrypted {
        notices.push(t!("preview-mail-is-encrypted"));
    } else if mail.protection.packed {
        notices.push(t!("preview-mail-is-packed"));
    } else if mail.protection.signed {
        notices.push(t!("preview-mail-is-signed"));
    }
    if body.is_empty() && !mail.protection.encrypted && !mail.protection.packed {
        notices.push(t!("preview-mail-no-text"));
    }
    let has_text = !body.is_empty();
    let notices = notices.iter().map(|notice| line(notice, Style::ITALIC));
    blocks.extend(notices);
    if has_text {
        blocks.push(Block::Rule);
        blocks.append(&mut body);
    }
    check(cancel)?;
    let mut listed = Vec::new();
    for part in message.root().parts() {
        // What stands in the text is not listed, and all else is, but for
        // the other versions of the text.
        let is_other = matches!(part.kind(), PartKind::Text | PartKind::Html);
        let outside = part.is_attachment() || part.in_html_body() && !is_other;
        if !outside
            || part.is_multipart()
            || shown.contains(&part.id())
            || has_text && is_version(&part)
        {
            continue;
        }
        mail.attachments += 1;
        if listed.len() < MAX_LISTED {
            check(cancel)?;
            listed.push(attachment(&part));
        }
    }
    if mail.attachments > 0 {
        blocks.extend(attachments(listed, mail.attachments));
    }
    mail.document = Document { blocks };
    Ok(mail)
}

/// The subject and the other headers, as far as there are any.
fn top(mail: &Mail, headers: Headers) -> Vec<Block> {
    let subject = if mail.subject.is_empty() {
        run(&t!("preview-mail-no-subject"), Style::ITALIC)
    } else {
        run(&mail.subject, Style::empty())
    };
    let rows: Vec<_> = [
        (t!("preview-mail-from"), mail.from.clone()),
        (t!("preview-mail-to"), people(headers, HeaderName::To)),
        (t!("preview-mail-cc"), people(headers, HeaderName::Cc)),
        (t!("preview-mail-date"), mail.date.clone()),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(name, value)| {
        vec![
            vec![run(&name, Style::BOLD)],
            vec![run(&value, Style::empty())],
        ]
    })
    .collect();
    let mut blocks = vec![Block::Heading {
        level: 2,
        text: vec![subject],
    }];
    if !rows.is_empty() {
        blocks.push(Block::Table {
            header: Vec::new(),
            rows,
        });
    }
    blocks
}

fn line(text: &str, style: Style) -> Block {
    Block::Paragraph(vec![run(text, style)])
}

/// The heading and the table of the attachments, of which there are `count`.
fn attachments(rows: Vec<[String; 3]>, count: usize) -> Vec<Block> {
    let cells = |cells: [String; 3]| {
        cells
            .iter()
            .map(|cell| vec![run(cell, Style::empty())])
            .collect::<Vec<_>>()
    };
    let more = count - rows.len();
    let mut blocks = vec![
        Block::Rule,
        Block::Heading {
            level: 4,
            text: vec![run(&t!("preview-mail-attachments"), Style::empty())],
        },
        Block::Table {
            header: cells([
                t!("preview-mail-name"),
                t!("preview-mail-type"),
                t!("preview-mail-size"),
            ]),
            rows: rows.into_iter().map(cells).collect(),
        },
    ];
    if more > 0 {
        blocks.push(line(&t!("preview-mail-more", count = more), Style::ITALIC));
    }
    blocks
}

/// The name, the type and the size of an attachment. A message has the name
/// its subject is.
fn attachment(part: &MessagePart) -> [String; 3] {
    let subject = || clean(part.nested()?.subject()?, MAX_NAME).into();
    let name = name_of(part)
        .or_else(subject)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| t!("preview-mail-unnamed"));
    let (kind, subtype) = kind_of(*part);
    let kind = clean(&format!("{kind}/{subtype}"), MAX_NAME);
    [name, kind, crate::format_size(part.decoded_len())]
}

/// The name of the file a part is.
fn name_of(part: &MessagePart) -> Option<String> {
    [
        (HeaderName::ContentDisposition, "filename"),
        (HeaderName::ContentType, "name"),
    ]
    .into_iter()
    .find_map(|(header, key)| {
        let header = part.headers().get(header)?;
        let value = repaired(header.raw_value());
        let value = HeaderForm::ContentType.parse(&value);
        let name = clean(value.value().as_content_type()?.attribute(key)?, MAX_NAME);
        (!name.is_empty()).then_some(name)
    })
}

/// The type of a part and its subtype, in small letters; plain text where
/// it does not say.
fn kind_of(part: MessagePart<'_>) -> (&str, &str) {
    part.content_type().map_or(("text", "plain"), |kind| {
        (kind.ctype(), kind.subtype().unwrap_or("*"))
    })
}

/// Whether a part shows as text: one that is, or parts nobody can tell from
/// each other.
fn is_text(part: MessagePart) -> bool {
    part.is_text() || is_broken(part)
}

/// Whether a part should have parts, and does not say where they begin.
fn is_broken(part: MessagePart) -> bool {
    kind_of(part).0 == "multipart" && !part.is_multipart()
}

/// Whether a part is the text of the message once more, in a type that is not
/// shown, such as the one for AMP. An invitation is more than that.
fn is_version(part: &MessagePart) -> bool {
    let (kind, subtype) = kind_of(*part);
    kind == "text"
        && subtype != "calendar"
        && (part.parent()).is_some_and(|parent| kind_of(parent) == ("multipart", "alternative"))
        && part.attachment_name().is_none()
        && !(part.content_disposition()).is_some_and(|disposition| disposition.is_attachment())
}

/// Follows a message down to its text for what it is wrapped in.
fn protection(message: &Message, found: &mut Protection) {
    let mut part = message.root_part();
    loop {
        match kind_of(part) {
            ("multipart", "encrypted") => found.encrypted = true,
            ("multipart", "signed") => found.signed = true,
            ("application", "pkcs7-mime" | "x-pkcs7-mime") => {
                let kind = part
                    .content_type()
                    .and_then(|kind| kind.attribute("smime-type"));
                match kind.map(str::to_ascii_lowercase).as_deref() {
                    Some("signed-data") => (found.signed, found.packed) = (true, true),
                    Some("certs-only" | "compressed-data") => {}
                    _ => found.encrypted = true,
                }
            }
            _ => {}
        }
        match part.children().next() {
            Some(child) if !found.encrypted => part = child,
            _ => return,
        }
    }
}

/// The people a header names, each with the address as well as the name: a
/// name is what the sender likes it to be.
fn people(headers: Headers, name: HeaderName<'static>) -> String {
    let mut people = Vec::new();
    let mut count = 0;
    let mut add = |person: String| {
        if !person.is_empty() {
            count += 1;
            if people.len() < MAX_LISTED {
                people.push(person);
            }
        }
    };
    // There is to be one such header. More are a way to show one sender
    // here and another there, so all of them count.
    for header in headers.all(name) {
        let value = repaired(header.raw_value());
        let value = HeaderForm::Addresses.parse(&value);
        for address in value
            .value()
            .as_address()
            .iter()
            .flat_map(AddressList::iter)
        {
            match address {
                Address::Mailbox(mailbox) => add(person(&mailbox)),
                Address::Group(group) if group.is_empty() => {
                    add(clean(group.name().unwrap_or_default(), MAX_NAME));
                }
                Address::Group(group) => group.mailboxes().for_each(|each| add(person(&each))),
            }
        }
    }
    if count > people.len() {
        people.push(t!("preview-mail-more", count = count - people.len()));
    }
    people.join(", ")
}

/// `Ann Lee <ann@example.org>`. A name that looks like an address stands in
/// quotes, as it does in the message.
fn person(mailbox: &Mailbox) -> String {
    let name = clean(mailbox.name().unwrap_or_default(), MAX_NAME);
    let address = clean(mailbox.address().unwrap_or_default(), MAX_NAME);
    if name.is_empty() || name == address {
        return address;
    }
    let name = if name.contains(['<', '>', '@', ',', ';', '"']) {
        format!("\"{}\"", name.replace('"', "'"))
    } else {
        name
    };
    if address.is_empty() {
        return name;
    }
    format!("{name} <{address}>")
}

/// The date with its offset from UTC, as the sender's clock had it; what
/// the message says instead where that is no date.
fn date(headers: Headers) -> String {
    let Some(header) = headers.all(HeaderName::Date).next() else {
        return String::new();
    };
    let value = HeaderForm::Date.parse(header.raw_value());
    match value.value().as_datetime().filter(DateTime::is_valid) {
        Some(date) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}{:02}:{:02}",
            date.year,
            date.month,
            date.day,
            date.hour,
            date.minute,
            date.second,
            if date.tz_before_gmt { '-' } else { '+' },
            date.tz_hour,
            date.tz_minute,
        ),
        None => clean(&String::from_utf8_lossy(header.raw_value()), MAX_NAME),
    }
}

/// A line of a header as it may be shown: no breaks or other control
/// characters, none that turn the direction of the text or show nothing,
/// and at most `most` characters.
fn clean(text: &str, most: usize) -> String {
    let mut out = String::new();
    let (mut length, mut space) = (0, false);
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0001}'
        ) {
            continue;
        }
        if length + usize::from(space) >= most {
            out.push('…');
            break;
        }
        if std::mem::take(&mut space) {
            out.push(' ');
            length += 1;
        }
        out.push(c);
        length += 1;
    }
    out
}

/// A header as UTF-8: programs that knew no better wrote it as it was, and
/// what is not UTF-8 is taken for Windows-1252, as in the text.
fn repaired(value: &[u8]) -> Cow<'_, [u8]> {
    if std::str::from_utf8(value).is_ok() {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    for chunk in value.utf8_chunks() {
        out.push_str(chunk.valid());
        out.push_str(&Charset::Windows1252.decode(chunk.invalid()));
    }
    Cow::Owned(out.into_bytes())
}

/// Text of a message in the character set it says it is in. Without one, or
/// where it says ASCII and is not, it is UTF-8 or else Windows-1252.
fn decoded(bytes: &[u8], label: Option<&str>) -> String {
    let is_ascii = |label: &&str| {
        let label = label.to_ascii_lowercase();
        label == "ascii" || label == "us-ascii"
    };
    let charset = label
        .filter(|label| !is_ascii(label))
        .and_then(|label| Charset::from_label(label.as_bytes()))
        .filter(|charset| *charset != Charset::Utf8);
    let text = match (charset, std::str::from_utf8(bytes)) {
        (Some(charset), _) => charset.decode(bytes),
        (None, Ok(text)) => Cow::Borrowed(text),
        (None, Err(_)) => {
            let (mut right, mut wrong) = (0, 0);
            for chunk in bytes.utf8_chunks() {
                right += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
                wrong += usize::from(!chunk.invalid().is_empty());
            }
            if right > wrong {
                String::from_utf8_lossy(bytes)
            } else {
                Charset::Windows1252.decode(bytes)
            }
        }
    };
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
}

/// The character set a page of HTML names in its head.
fn named_in_html(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let (_, value) = head.split_once("charset=")?;
    let value = value.trim_start_matches(['"', '\'', ' ']);
    let end = value.find(|c: char| !c.is_ascii_alphanumeric() && !"-_:.".contains(c));
    let value = &value[..end.unwrap_or(value.len())];
    // Its name could be read here, so the page is in neither of these.
    (!value.starts_with("utf-16") && !value.starts_with("utf-7")).then(|| value.to_owned())
}

/// The bytes of a picture, if it is one the pane can show.
fn picture(bytes: Vec<u8>) -> Option<Arc<[u8]>> {
    let size = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions();
    let (width, height) = size.ok()?;
    let pixels = u64::from(width) * u64::from(height);
    (1..=MAX_PIXELS).contains(&pixels).then(|| bytes.into())
}

/// Reads the text of a message and the pictures in it.
struct Reader<'m> {
    message: &'m Message<'m>,
    cancel: &'m CancelToken,
    /// The parts HTML can name, by their id and by their address.
    named: HashMap<&'m str, PartId>,
    /// The pictures read, and which part each of them is.
    pictures: Vec<Arc<[u8]>>,
    read: HashMap<PartId, Option<usize>>,
    bytes: usize,
    /// How much more text is shown.
    left: usize,
    /// The parts that show where the text is.
    shown: HashSet<PartId>,
    protection: Protection,
    cut: bool,
    web: usize,
}

impl<'m> Reader<'m> {
    fn new(message: &'m Message<'m>, cancel: &'m CancelToken) -> Self {
        let mut named = HashMap::new();
        for part in message.root().parts() {
            for name in [part.content_id(), part.content_location()] {
                if let Some(name) = name.filter(|name| !name.is_empty()) {
                    named.entry(name).or_insert(part.id());
                }
            }
        }
        Self {
            message,
            cancel,
            named,
            pictures: Vec::new(),
            read: HashMap::new(),
            bytes: 0,
            left: WINDOW,
            shown: HashSet::new(),
            protection: Protection::default(),
            cut: false,
            web: 0,
        }
    }

    /// The parts as blocks, one below the other. A picture that is a part
    /// of its own shows there, unless the HTML has it.
    fn body(&mut self, parts: &[MessagePart]) -> Result<Vec<Block>, MailError> {
        let mut texts = HashMap::new();
        for part in parts.iter().filter(|part| is_text(**part)) {
            check(self.cancel)?;
            if self.left == 0 {
                self.cut = true;
                break;
            }
            let blocks = self.text(part)?;
            if !blocks.is_empty() {
                self.shown.insert(part.id());
            }
            texts.insert(part.id(), blocks);
        }
        let mut blocks = Vec::new();
        for part in parts {
            if let Some(mut text) = texts.remove(&part.id()) {
                blocks.append(&mut text);
            } else if !self.shown.contains(&part.id())
                && let Some(number) = self.part_picture(part.id())?
            {
                self.shown.insert(part.id());
                blocks.push(Block::Image(Image {
                    alt: name_of(part).unwrap_or_default(),
                    source: String::new(),
                    data: self.pictures.get(number).cloned(),
                }));
            }
        }
        Ok(blocks)
    }

    fn text(&mut self, part: &MessagePart) -> Result<Vec<Block>, MailError> {
        let raw = part.raw_body();
        self.cut |= raw.len() > MAX_TEXT;
        let bytes = part.encoding().decode(&raw[..raw.len().min(MAX_TEXT)]);
        let kind = part.content_type();
        let attribute = |name| kind.and_then(|kind| kind.attribute(name));
        let is_html = matches!(part.kind(), PartKind::Html);
        let mut label = attribute("charset").map(str::to_owned);
        if is_html && label.is_none() {
            label = named_in_html(&bytes);
        }
        let text = decoded(&bytes, label.as_deref());
        drop(bytes);
        if is_html {
            return self.html(&text);
        }
        let is = |name, value: &str| {
            attribute(name).is_some_and(|is: &str| is.eq_ignore_ascii_case(value))
        };
        let wrap = if is("format", "flowed") {
            Wrap::Flowed {
                delete_space: is("delsp", "yes"),
            }
        } else {
            Wrap::Fixed
        };
        // In the middle of a text they are only quoted.
        match text.trim_start().lines().next().map(str::trim_end) {
            Some("-----BEGIN PGP MESSAGE-----") => {
                let after = text.split_once("-----END PGP MESSAGE-----");
                self.protection.encrypted |= after.is_none_or(|(_, after)| after.trim().is_empty());
            }
            Some("-----BEGIN PGP SIGNED MESSAGE-----") => self.protection.signed = true,
            _ => {}
        }
        let (blocks, cut) = text::render(self.take(&text), wrap);
        self.cut |= cut;
        Ok(blocks)
    }

    fn html(&mut self, text: &str) -> Result<Vec<Block>, MailError> {
        let cancel = self.cancel;
        let (text, web) = pictures::rewrite(text, cancel, |source| self.find(source))?;
        self.web += web;
        let mut document = html::render(self.take(&text));
        pictures::unmark(&mut document.blocks);
        let mut used = HashSet::new();
        for image in document::images_mut(&mut document) {
            if let Some(number) = pictures::number(&image.source) {
                image.data = self.pictures.get(number).cloned();
                image.source = String::new();
                used.insert(Some(number));
            }
        }
        let has_picture = !used.is_empty();
        // One the reader leaves out, or after the cut, stays in the list.
        let used = self.read.iter().filter(|(_, number)| used.contains(number));
        self.shown.extend(used.map(|(id, _)| *id));
        // Such as a table that lays out nothing but pictures of the web.
        if !has_picture && document.text().trim().is_empty() {
            return Ok(Vec::new());
        }
        Ok(document.blocks)
    }

    /// As much of `text` as may still be shown, up to the end of a tag, a
    /// line or a character.
    fn take<'t>(&mut self, text: &'t str) -> &'t str {
        let mut shown = &text[..text.floor_char_boundary(self.left)];
        if shown.len() < text.len() {
            self.cut = true;
            self.left = 0;
            // Not inside a tag, which would show as text.
            if let Some(open) = shown.rfind('<')
                && !shown[open..].contains('>')
            {
                shown = &shown[..open];
            }
        } else {
            self.left -= text.len();
        }
        shown
    }

    /// The number of the picture at `source`, if the message holds it.
    fn find(&mut self, source: &str) -> Result<Option<usize>, MailError> {
        let scheme = |scheme: &str| {
            let (start, rest) = source.split_at_checked(scheme.len())?;
            start.eq_ignore_ascii_case(scheme).then_some(rest)
        };
        if let Some(data) = scheme("data:") {
            check(self.cancel)?;
            let Some((_, data)) = data
                .split_once(',')
                .filter(|(kind, _)| kind.trim_end().to_ascii_lowercase().ends_with(";base64"))
            else {
                return Ok(None);
            };
            if data.len() / 4 * 3 > self.room() {
                return Ok(None);
            }
            let data = percent_decode(data);
            let bytes = Encoding::Base64.decode(data.as_bytes()).into_owned();
            return Ok(self.keep(bytes));
        }
        let part = if let Some(id) = scheme("cid:") {
            let named = |id: &str| self.named.get(id).copied();
            named(id).or_else(|| named(&percent_decode(id)))
        } else {
            self.named.get(source).copied()
        };
        match part {
            Some(part) => self.part_picture(part),
            None => Ok(None),
        }
    }

    /// The number of the picture a part is, if it is one; it is read once.
    fn part_picture(&mut self, id: PartId) -> Result<Option<usize>, MailError> {
        if let Some(number) = self.read.get(&id) {
            return Ok(*number);
        }
        check(self.cancel)?;
        let part = self.message.part(id).filter(|part| !part.is_multipart());
        let number = part
            .filter(|part| part.decoded_len() <= self.room())
            .and_then(|part| self.keep(part.decoded().into_owned()));
        self.read.insert(id, number);
        Ok(number)
    }

    /// How many bytes the next picture may have.
    fn room(&self) -> usize {
        if self.pictures.len() >= MAX_PICTURES {
            return 0;
        }
        IMAGE_LIMIT.min(IMAGES_LIMIT - self.bytes)
    }

    fn keep(&mut self, bytes: Vec<u8>) -> Option<usize> {
        if bytes.is_empty() || bytes.len() > self.room() {
            return None;
        }
        let data = picture(bytes)?;
        self.bytes += data.len();
        self.pictures.push(data);
        Some(self.pictures.len() - 1)
    }
}

fn check(cancel: &CancelToken) -> Result<(), MailError> {
    if cancel.is_cancelled() {
        return Err(MailError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_told_by_its_headers() {
        for text in [
            "From: a@b.c\r\n\r\nx",
            "\u{feff}Subject: x",
            "\u{feff}\r\nFrom a@b.c Sat Jan  3 01:05:34 1996\nX-One: 1\n more\nDATE : x\n",
            ">From a\nReceived: x",
            "X-Strange: 1\nX-Other:\n\tx\nto:",
        ] {
            assert!(is_mail(text.as_bytes()), "{text:?}");
        }
        for text in [
            "",
            "\u{feff}",
            "From ",
            "Subject",
            " Subject: x",
            "\tx\nSubject: x",
            "Dear Sir:\nSubject: x",
            "X-One: 1\n\nFrom: a@b.c",
            "X-One: 1\nno header\nFrom: a@b.c",
            "<p>From: a@b.c</p>",
            "note: 1\nother: 2\n",
            ": x",
        ] {
            assert!(!is_mail(text.as_bytes()), "{text:?}");
        }
    }

    #[test]
    fn a_line_of_a_header_shows_nothing_else_than_it_is() {
        assert_eq!(clean("  a\r\n\t b\u{0}\u{7}c \u{2028}", 9), "a b c");
        assert_eq!(clean("invoice\u{202e}fdp.exe", 99), "invoicefdp.exe");
        assert_eq!(clean("a\u{2066}\u{200b}\u{feff}b\u{ad}", 99), "ab");
        // A word of Persian and an emoji are held together by such marks.
        assert_eq!(
            clean("می\u{200c}خواهم 👩\u{200d}🚀", 99),
            "می\u{200c}خواهم 👩\u{200d}🚀"
        );
        assert_eq!(clean("äbcdef", 3), "äbc…");
        assert_eq!(clean("abc", 3), "abc");
        assert_eq!(clean("ab cd", 3), "ab…");
    }

    #[test]
    fn character_sets_that_are_wrong_or_missing() {
        for (bytes, label, expected) in [
            (&b"gr\xfc\xdfe"[..], None, "grüße"),
            ("grüße".as_bytes(), None, "grüße"),
            ("grüße".as_bytes(), Some("us-ascii"), "grüße"),
            (b"\xef\xbb\xbfa", Some("utf-8"), "a"),
            // Windows characters under the name everybody used.
            (b"\x93a\x94 \x80", Some("iso-8859-1"), "“a” €"),
            (b"gr\xfc\xdfe", Some("x-unknown"), "grüße"),
            (b"\xc4\xc5", Some("KOI8-R"), "де"),
            (b"\x1b$B$\"\x1b(B!", Some("iso-2022-jp"), "あ!"),
            ("äöü ß\u{0}".as_bytes(), Some("utf-8"), "äöü ß\u{0}"),
            // One wrong byte does not make it another set.
            (b"\xc3\xa4\xc3\xb6\xff", Some("utf-8"), "äö\u{fffd}"),
        ] {
            assert_eq!(decoded(bytes, label), expected, "{label:?}");
        }
        let named = |html: &str| named_in_html(html.as_bytes());
        assert_eq!(
            named(r#"<META content="text/html; charset=KOI8-R">"#).as_deref(),
            Some("koi8-r")
        );
        assert_eq!(named(r#"<meta charset="utf-16le">"#), None);
        assert_eq!(named("<p>"), None);
        assert_eq!(repaired("aé".as_bytes()), "aé".as_bytes());
        assert_eq!(repaired(b"\xfc \xc3\xa9"), "ü é".as_bytes());
    }
}
