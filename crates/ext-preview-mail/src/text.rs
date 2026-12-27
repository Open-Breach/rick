//! The plain text of a message as paragraphs and quotations.

use ext::{Block, Inline, Style};

/// Quotations are nested this deep at most: the pane lays them out by
/// recursion.
const MAX_QUOTES: usize = 8;

/// How many lines of a text are shown.
pub(crate) const MAX_LINES: usize = 10_000;

/// How the lines of a text are wrapped (RFC 3676).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wrap {
    /// As they are written.
    Fixed,
    /// `format=flowed`: a line that ends in a space goes on in the next.
    Flowed {
        /// `delsp=yes`: that space is not part of the text.
        delete_space: bool,
    },
}

/// The paragraphs of `text`, those of a quotation in a [`Block::Quote`], and
/// whether the text goes on after [`MAX_LINES`].
pub(crate) fn render(text: &str, wrap: Wrap) -> (Vec<Block>, bool) {
    let mut paragraphs: Vec<(usize, Vec<String>)> = Vec::new();
    // Whether the next line begins a paragraph, or goes on in the last line.
    let (mut fresh, mut soft) = (true, false);
    let mut lines = text.lines();
    for line in lines.by_ref().take(MAX_LINES) {
        let (depth, line) = unquoted(line, wrap);
        fresh |= paragraphs.last().is_none_or(|(last, _)| *last != depth);
        if line.trim().is_empty() {
            (fresh, soft) = (true, false);
            continue;
        }
        // The line above a signature is `-- `, and no more is it soft.
        let ends_soft = wrap != Wrap::Fixed && line.ends_with(' ') && line != "-- ";
        let line = match wrap {
            Wrap::Flowed { delete_space } if ends_soft && !delete_space => line,
            Wrap::Flowed { .. } if ends_soft => &line[..line.len() - 1],
            _ => line.trim_end(),
        };
        match paragraphs.last_mut() {
            Some((_, lines)) if !fresh => match lines.last_mut() {
                Some(last) if soft && line != "--" => last.push_str(line),
                _ => lines.push(line.to_owned()),
            },
            _ => paragraphs.push((depth, vec![line.to_owned()])),
        }
        (fresh, soft) = (false, ends_soft);
    }
    (nested(&paragraphs, 0), lines.next().is_some())
}

/// How deep a line is quoted, and the line without the marks of that.
fn unquoted(line: &str, wrap: Wrap) -> (usize, &str) {
    let (mut depth, mut rest) = (0, line);
    loop {
        let after = match wrap {
            // `> > ` is written by programs that do not know the format.
            Wrap::Fixed if depth > 0 => rest.strip_prefix(' ').unwrap_or(rest),
            _ => rest,
        };
        let Some(inner) = after.strip_prefix('>') else {
            break;
        };
        (depth, rest) = (depth + 1, inner);
    }
    if depth > 0 || wrap != Wrap::Fixed {
        rest = rest.strip_prefix(' ').unwrap_or(rest);
    }
    (depth.min(MAX_QUOTES), rest)
}

/// Paragraphs that are at least `level` deep in quotations, as blocks.
fn nested(paragraphs: &[(usize, Vec<String>)], level: usize) -> Vec<Block> {
    paragraphs
        .chunk_by(|a, b| (a.0 > level) == (b.0 > level))
        .flat_map(|run| {
            if run[0].0 > level {
                return vec![Block::Quote(nested(run, level + 1))];
            }
            run.iter().map(|(_, lines)| paragraph(lines)).collect()
        })
        .collect()
}

fn paragraph(lines: &[String]) -> Block {
    let mut inlines = Vec::with_capacity(lines.len() * 2);
    for line in lines {
        if !inlines.is_empty() {
            inlines.push(Inline::Break);
        }
        inlines.push(run(line, Style::empty()));
    }
    Block::Paragraph(inlines)
}

/// Text in one style.
pub(crate) fn run(text: &str, style: Style) -> Inline {
    Inline::Text {
        text: text.to_owned(),
        style,
    }
}

#[cfg(test)]
mod tests {
    use ext::Document;

    use super::*;

    const FLOWED: Wrap = Wrap::Flowed {
        delete_space: false,
    };

    fn plain(text: &str, wrap: Wrap) -> String {
        Document {
            blocks: render(text, wrap).0,
        }
        .text()
    }

    #[test]
    fn lines_paragraphs_and_quotations() {
        let text = "Hi Ann,\r\nyes.\r\n\r\n> > one\r\n>> two\r\n> three\r\n\r\n  - a  \r\n";
        let (blocks, cut) = render(text, Wrap::Fixed);
        assert!(!cut);
        let [
            Block::Paragraph(first),
            Block::Quote(outer),
            Block::Paragraph(_),
        ] = &blocks[..]
        else {
            panic!("{blocks:?}");
        };
        assert_eq!(first.len(), 3);
        let [Block::Quote(inner), Block::Paragraph(_)] = &outer[..] else {
            panic!("{outer:?}");
        };
        assert_eq!(inner.len(), 1);
        assert_eq!(
            plain(text, Wrap::Fixed),
            "Hi Ann,\nyes.\n\none\ntwo\n\nthree\n\n  - a"
        );
        assert_eq!(render("", Wrap::Fixed), (Vec::new(), false));
        assert_eq!(render("\n \n", FLOWED), (Vec::new(), false));
    }

    #[test]
    fn flowed_lines_are_joined() {
        let text = "one \ntwo \nthree\nfour\n>a \n>b\n>>c \n>d\n  >x\n-- \nAnn \n\nnew";
        assert_eq!(
            plain(text, FLOWED),
            "one two three\nfour\n\na b\n\nc \n\nd\n\n >x\n--\nAnn \n\nnew"
        );
        let deleted = Wrap::Flowed { delete_space: true };
        assert_eq!(plain("日本 \n語", deleted), "日本語");
        assert_eq!(plain("one \n-- \nAnn", FLOWED), "one \n--\nAnn");
        // Not flowed: each line stands for itself.
        assert_eq!(plain("one \ntwo", Wrap::Fixed), "one\ntwo");
    }

    #[test]
    fn neither_depth_nor_length_is_the_files_to_say() {
        fn depth(blocks: &[Block]) -> usize {
            let inner = blocks.iter().map(|block| match block {
                Block::Quote(blocks) => 1 + depth(blocks),
                _ => 0,
            });
            inner.max().unwrap_or(0)
        }
        let (blocks, _) = render(&">".repeat(100_000), Wrap::Fixed);
        assert_eq!(blocks, Vec::new());
        let (blocks, _) = render(&format!("{}x", "> ".repeat(100_000)), Wrap::Fixed);
        assert_eq!(depth(&blocks), MAX_QUOTES);
        let (blocks, cut) = render(&"a\n\n".repeat(MAX_LINES), Wrap::Fixed);
        assert!(cut && blocks.len() == MAX_LINES / 2);
        assert!(!render(&"a\n".repeat(MAX_LINES), Wrap::Fixed).1);
    }
}
