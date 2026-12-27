//! The HTML of a message before the reader of HTML files gets it, and after:
//! the pictures the message holds are marked for what they are, those of the
//! web are not there, and neither is the address of a link without a text.

use std::ops::Range;

use ext::{Block, Inline};
use types::CancelToken;

use crate::error::MailError;

/// What the address of a picture the message holds is replaced by, before
/// its number. No colon stands in it, so the reader takes it for a file
/// beside the document, which shows inside a link too.
const INSIDE: &str = "inside/";

/// Stands at the end of the address of every link. The reader shows the
/// address where a link has no text, and is told from the sender by it: no
/// text has this character, which stands for nothing.
const MARK: char = '\u{fdd0}';

/// The number of the picture an address was replaced by.
pub(crate) fn number(source: &str) -> Option<usize> {
    source.strip_prefix(INSIDE)?.parse().ok()
}

/// `html` with the address of every picture `find` knows, by its address,
/// replaced by the number it gives; and how many pictures are on the web.
/// One that will not show and has no words to stand for it is left without
/// an address, so that the long one of a tracking picture does not. The
/// addresses of links are marked, for [`unmark`].
///
/// The end tag of a head may be missing, and the reader leaves everything
/// out up to it, so a head that goes on to the body is made none.
pub(crate) fn rewrite(
    html: &str,
    cancel: &CancelToken,
    mut find: impl FnMut(&str) -> Result<Option<usize>, MailError>,
) -> Result<(String, usize), MailError> {
    let mut out = String::with_capacity(html.len());
    let (mut copied, mut at, mut web) = (0, 0, 0);
    // Where heads begin in `out` that did not end, the first `endless` of
    // them before a body.
    let (mut heads, mut endless) = (Vec::new(), 0);
    while let Some(open) = html[at..].find('<').map(|found| at + found) {
        let tag = &html[open..];
        if tag.starts_with("<!--") {
            let end = tag.find("-->").map_or(tag.len(), |end| end + 3);
            at = open + end;
            continue;
        }
        at = open + 1;
        if is_tag(tag, "head") {
            heads.push(out.len() + open - copied);
        } else if is_tag(tag, "/head") {
            heads.truncate(endless);
        } else if is_tag(tag, "body") {
            endless = heads.len();
        }
        let is_link = is_tag(tag, "a");
        if !is_link && !is_tag(tag, "img") {
            continue;
        }
        if cancel.is_cancelled() {
            return Err(MailError::Cancelled);
        }
        let Some((end, [href, source, alt])) = attributes(tag, ["href", "src", "alt"]) else {
            break;
        };
        // What stands in a tag is no tag, and is not read again.
        at = open + end;
        let decode = |range: Range<usize>| html_escape::decode_html_entities(&tag[range]);
        if is_link {
            let href = href.map(|href| value_of(tag, &href));
            if let Some(href) = href.filter(|href| !decode(href.clone()).trim().is_empty()) {
                out.push_str(&html[copied..open + href.end]);
                out.push(MARK);
                copied = open + href.end;
            }
            continue;
        }
        let Some(source) = source else {
            continue;
        };
        let value = decode(value_of(tag, &source));
        let value = value.trim();
        let new = find(value)?.map(|number| format!("{INSIDE}{number}"));
        if new.is_none() {
            web += usize::from(is_web(value));
            if alt.is_some_and(|alt| !decode(value_of(tag, &alt)).trim().is_empty()) {
                continue;
            }
        }
        out.push_str(&html[copied..open + source.start]);
        out.push('"');
        out.push_str(&new.unwrap_or_default());
        out.push('"');
        copied = open + source.end;
    }
    out.push_str(&html[copied..]);
    for head in heads {
        out.replace_range(head + 1..head + 5, "html");
    }
    Ok((out, web))
}

/// Takes the marks of [`rewrite`] off the links again, and the links out
/// that have only their address for a text, with the lines they leave empty.
pub(crate) fn unmark(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|block| match block {
        Block::Paragraph(line) | Block::Heading { text: line, .. } => {
            unmark_line(line);
            !line.is_empty()
        }
        Block::List { items, .. } => {
            items.retain_mut(|item| {
                let was_empty = item.is_empty();
                unmark(item);
                was_empty || !item.is_empty()
            });
            !items.is_empty()
        }
        Block::Quote(blocks) => {
            unmark(blocks);
            !blocks.is_empty()
        }
        Block::Table { header, rows } => {
            let cells = header.iter_mut().chain(rows.iter_mut().flatten());
            cells.for_each(unmark_line);
            true
        }
        Block::Image(_) | Block::Code { .. } | Block::Rule => true,
    });
}

fn unmark_line(line: &mut Vec<Inline>) {
    let is_blank = |inline: &Inline| match inline {
        Inline::Break => true,
        Inline::Text { text, .. } => text.trim().is_empty(),
        Inline::Link { .. } | Inline::Image(_) => false,
    };
    let mut kept: Vec<Inline> = Vec::with_capacity(line.len());
    let mut left_out = false;
    for mut inline in line.drain(..) {
        if let Inline::Link { text, href } = &mut inline
            && let Some(address) = href.strip_suffix(MARK)
        {
            if text == href {
                left_out = true;
                continue;
            }
            *href = address.trim_end().to_owned();
        }
        // A tag that is broken shows as the text it is.
        if let Inline::Text { text, .. } = &mut inline {
            text.retain(|c| c != MARK);
        }
        // The rest of a line that held nothing else.
        if left_out && matches!(kept.last(), None | Some(Inline::Break)) {
            if is_blank(&inline) {
                continue;
            }
            if let Inline::Text { text, .. } = &mut inline {
                *text = text.trim_start().to_owned();
            }
        }
        left_out = false;
        kept.push(inline);
    }
    while kept.last().is_some_and(is_blank) {
        kept.pop();
    }
    *line = kept;
}

/// Whether `name` is the tag at the start of `tag`.
fn is_tag(tag: &str, name: &str) -> bool {
    let bytes = &tag.as_bytes()[1..];
    let after = bytes.get(name.len());
    after.is_some_and(|after| after.is_ascii_whitespace() || b"/>".contains(after))
        && bytes[..name.len()].eq_ignore_ascii_case(name.as_bytes())
}

fn is_web(source: &str) -> bool {
    let start = source.get(..8).unwrap_or(source).to_ascii_lowercase();
    ["//", "http:", "https:"]
        .iter()
        .any(|scheme| start.starts_with(scheme))
}

/// Where a value stands in a tag, with its quotes.
type Place = Option<Range<usize>>;

/// The end of the tag at the start of `tag`, and where the values of the
/// attributes `names` stand in it; `None` when the tag does not end.
fn attributes<const N: usize>(tag: &str, names: [&str; N]) -> Option<(usize, [Place; N])> {
    let bytes = tag.as_bytes();
    let mut places = [const { None }; N];
    let skip = |mut at: usize, wanted: fn(u8) -> bool| {
        while bytes.get(at).copied().is_some_and(wanted) {
            at += 1;
        }
        at
    };
    let mut at = skip(1, |b| b.is_ascii_alphanumeric());
    loop {
        at = skip(at, |b| b.is_ascii_whitespace() || b == b'/');
        if *bytes.get(at)? == b'>' {
            return Some((at + 1, places));
        }
        let name = at;
        // An attribute may start with a stray `=`.
        at = skip(at + 1, |b| !b.is_ascii_whitespace() && !b"/>=".contains(&b));
        let name = &bytes[name..at];
        let equals = skip(at, |b| b.is_ascii_whitespace());
        if bytes.get(equals) != Some(&b'=') {
            continue;
        }
        let start = skip(equals + 1, |b| b.is_ascii_whitespace());
        at = match *bytes.get(start)? {
            quote @ (b'"' | b'\'') => {
                let rest = &bytes[start + 1..];
                start + 2 + rest.iter().position(|b| *b == quote)?
            }
            _ => skip(start, |b| !b.is_ascii_whitespace() && b != b'>'),
        };
        for (wanted, place) in names.iter().zip(&mut places) {
            if name.eq_ignore_ascii_case(wanted.as_bytes()) && place.is_none() {
                *place = Some(start..at);
            }
        }
    }
}

/// The value in `range`, without its quotes.
fn value_of(tag: &str, range: &Range<usize>) -> Range<usize> {
    let quoted = matches!(tag.as_bytes().get(range.start), Some(b'"' | b'\''));
    let quote = usize::from(quoted);
    range.start + quote..range.end - quote
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(html: &str) -> (String, usize) {
        let find = |source: &str| Ok((source == "cid:a&b").then_some(7));
        rewrite(html, &CancelToken::new(), find).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn pictures_inside_are_marked_and_those_of_the_web_counted() {
        for (html, expected, web) in [
            (
                "<p>x<IMG width=1 SRC='cid:a&amp;b' alt=y>z",
                "<p>x<IMG width=1 SRC=\"inside/7\" alt=y>z",
                0,
            ),
            (
                "<img src=cid:a&b><img/src=\" cid:a&amp;b \"/>",
                "<img src=\"inside/7\"><img/src=\"inside/7\"/>",
                0,
            ),
            // The words of a picture that does not show stand for it.
            (
                "<img alt='A cat' src=https://x.example/c.png>",
                "<img alt='A cat' src=https://x.example/c.png>",
                1,
            ),
            (
                "<img alt=' ' src=//x.example/c.png><img src=\"HTTP://x\">",
                "<img alt=' ' src=\"\"><img src=\"\">",
                2,
            ),
            ("<img src='cid:gone'>é", "<img src=\"\">é", 0),
            // Neither a picture, nor one that shows.
            (
                "<image src='http://x'><!-- <img src='http://x'> --><img><img alt=a>",
                "<image src='http://x'><!-- <img src='http://x'> --><img><img alt=a>",
                0,
            ),
            // An address is not looked for in other values.
            (
                "<img title=\"> src='http://x'\" src='http://y' src='cid:a&b'>",
                "<img title=\"> src='http://x'\" src=\"\" src='cid:a&b'>",
                1,
            ),
            // Nor is a tag in another one.
            (
                "<img <img src='http://x' <a href=x>><a <img src='http://x'>",
                "<img <img src=\"\" <a href=x>><a <img src='http://x'>",
                1,
            ),
        ] {
            assert_eq!(rewritten(html), (expected.to_owned(), web), "{html}");
        }
    }

    #[test]
    fn links_are_marked_and_heads_without_an_end_are_none() {
        for (html, expected) in [
            (
                "<A class=b HREF='x?a&amp;b '>y</A><a href=x/>",
                "<A class=b HREF='x?a&amp;b \u{fdd0}'>y</A><a href=x/\u{fdd0}>",
            ),
            (
                "<a><a name=x><a href=''><a href=\"&#32;\"><abbr href=x>",
                "<a><a name=x><a href=''><a href=\"&#32;\"><abbr href=x>",
            ),
            (
                "<img src=x><HEAD><a href=x><head/><Body>",
                "<img src=\"\"><html><a href=x\u{fdd0}><html/><Body>",
            ),
            ("<head></head><body><head>", "<head></head><body><html>"),
            ("<head></HEAD ><body>", "<head></HEAD ><body>"),
        ] {
            assert_eq!(rewritten(html).0, expected, "{html}");
        }
    }

    #[test]
    fn a_long_text_can_be_given_up() {
        let cancel = CancelToken::new();
        let mut asked = 0;
        let result = rewrite(&"<img src=x>".repeat(9), &cancel, |_| {
            asked += 1;
            cancel.cancel();
            Ok(None)
        });
        assert!(matches!(result, Err(MailError::Cancelled)));
        assert_eq!(asked, 1);
    }

    #[test]
    fn broken_tags_are_left_alone() {
        for html in [
            "",
            "<",
            "<im",
            "<img",
            "<img ",
            "<img src",
            "<img src=",
            "<img src='http://x",
            "<img src=http://x",
            "<img =",
            "<img ==>",
            "<img = = />",
            "<!-- <img src='http://x'>",
            "a < b",
            "<é",
            "<a",
            "<a href='x",
            "</head",
            "<head",
        ] {
            assert_eq!(rewritten(html), (html.to_owned(), 0), "{html}");
        }
    }

    #[test]
    fn numbers_are_read_back() {
        assert_eq!(number("inside/12"), Some(12));
        for source in ["inside/", "inside/x", "cid:1", "", "12"] {
            assert_eq!(number(source), None);
        }
    }
}
