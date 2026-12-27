//! Formulas in Markdown stay as they are written. Markdown would take the
//! `_`, `*` and `\` in them for its own, so each formula is put aside before
//! the text is read, and back into its place in the document.

use std::fmt::Write as _;

use ext::{Block, Document, Inline};

/// What stands around the number of a formula that was put aside: two
/// characters for private use, which Markdown takes for letters.
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

/// The longest name of a LaTeX environment that is looked for.
const NAME: usize = 32;

/// Renders Markdown `source` with its formulas as written.
pub fn render(source: &str) -> Document {
    let clean;
    let source = if source.contains([OPEN, CLOSE]) {
        clean = source.replace([OPEN, CLOSE], "");
        &clean
    } else {
        source
    };
    let (text, mut formulas) = aside(source);
    let mut document = ext_preview_markup::markdown::render(&text);
    if !formulas.is_empty() {
        back(&mut document.blocks, &mut formulas);
    }
    document
}

/// `source` with a number for every formula, and the formulas.
fn aside(source: &str) -> (String, Vec<String>) {
    let mut scan = Scan {
        source,
        paragraph: 0,
        without: Vec::new(),
        open: [0; 2],
    };
    let mut out = String::with_capacity(source.len());
    let mut formulas = Vec::new();
    let mut at = 0;
    while let Some(found) = source[at..].find(['\\', '`', '$']) {
        out.push_str(&source[at..at + found]);
        at += found;
        let (end, formula) = scan.next(at);
        if formula {
            let _ = write!(out, "{OPEN}{}{CLOSE}", formulas.len());
            formulas.push(source[at..end].to_owned());
        } else {
            out.push_str(&source[at..end]);
        }
        at = end;
    }
    out.push_str(&source[at..]);
    (out, formulas)
}

/// Finds the formulas of a text, from its start to its end.
struct Scan<'s> {
    source: &'s str,
    /// Where the paragraph ends that was looked at last.
    paragraph: usize,
    /// Which ends of a formula there are no more of in that paragraph, so
    /// that a text full of beginnings is not searched for each of them.
    without: Vec<&'static str>,
    /// Up to where no dollar sign ends a formula, for the two ways to write
    /// one.
    open: [usize; 2],
}

impl Scan<'_> {
    /// Where that ends which begins at `at` with a backslash, a backtick or
    /// a dollar sign, and whether it is a formula.
    fn next(&mut self, at: usize) -> (usize, bool) {
        let rest = &self.source[at..];
        if at >= self.paragraph {
            self.paragraph = at + paragraph(rest);
            self.without.clear();
        }
        let formula = if rest.starts_with('`') {
            return (at + code(rest, self.paragraph - at), false);
        } else if rest.starts_with("$$") {
            self.closed(at, 2, "$$")
        } else if rest.starts_with('$') {
            self.dollar(at)
        } else if rest.starts_with(r"\\(") {
            self.closed(at, 3, r"\\)")
        } else if rest.starts_with(r"\\[") {
            self.closed(at, 3, r"\\]")
        } else {
            self.environment(at)
        };
        match formula {
            Some(end) => (end, true),
            None if rest.starts_with("$$") => (at + 2, false),
            None if rest.starts_with('$') => (at + 1, false),
            // The backslash and what it escapes.
            None => (
                at + rest.chars().take(2).map(char::len_utf8).sum::<usize>(),
                false,
            ),
        }
    }

    /// The end of the formula at `at`, whose sign is `skip` long, by its
    /// closing sign in the same paragraph.
    fn closed(&mut self, at: usize, skip: usize, sign: &'static str) -> Option<usize> {
        if self.without.contains(&sign) {
            return None;
        }
        let from = at + skip;
        let found = self
            .source
            .get(from..self.paragraph)
            .and_then(|text| text.find(sign));
        if found.is_none() {
            self.without.push(sign);
        }
        Some(from + found? + sign.len())
    }

    /// The end of `\begin{name}` … `\end{name}`.
    fn environment(&mut self, at: usize) -> Option<usize> {
        const SIGN: &str = r"\end";
        if self.without.contains(&SIGN) {
            return None;
        }
        let name = self.source[at..].strip_prefix(r"\begin{")?;
        let name = &name[..name.bytes().take(NAME).position(|b| b == b'}')?];
        let text = &self.source[at..self.paragraph];
        let end = format!("{SIGN}{{{name}}}");
        let found = text.find(&end);
        if found.is_none() {
            self.without.push(SIGN);
        }
        Some(at + found? + end.len())
    }

    /// The end of `$x$` or `$ x $`. A sign before a digit is a price and
    /// ends nothing, and code is no formula.
    fn dollar(&mut self, at: usize) -> Option<usize> {
        let bytes = self.source.as_bytes();
        let space = |at: usize| bytes.get(at).is_none_or(u8::is_ascii_whitespace);
        let spaced = space(at + 1);
        if at < self.open[usize::from(spaced)] {
            return None;
        }
        for end in at + 2..self.paragraph {
            match bytes[end] {
                b'`' => {
                    self.open[usize::from(spaced)] = end;
                    return None;
                }
                b'$' if space(end - 1) == spaced
                    && bytes[end - 1] != b'\\'
                    && !bytes.get(end + 1).is_some_and(u8::is_ascii_digit) =>
                {
                    return Some(end + 1);
                }
                _ => {}
            }
        }
        self.open[usize::from(spaced)] = self.paragraph;
        None
    }
}

/// How long the paragraph is that `text` starts in: up to the next line
/// without text.
fn paragraph(text: &str) -> usize {
    let mut at = 0;
    while let Some(line) = text[at..].find('\n') {
        at += line + 1;
        let next = text[at..].trim_start_matches([' ', '\t', '\r']);
        if next.starts_with('\n') {
            return at;
        }
    }
    text.len()
}

/// How long the code is that `text` starts with: from its backticks to as
/// many again, which are in the paragraph unless they are fences. Only the
/// backticks where there are none.
fn code(text: &str, paragraph: usize) -> usize {
    let run = |text: &str| text.bytes().take_while(|b| *b == b'`').count();
    let ticks = run(text);
    let end = if ticks < 3 { paragraph } else { text.len() };
    let mut at = ticks;
    while let Some(next) = text.get(at..end).and_then(|text| text.find('`')) {
        at += next;
        let found = run(&text[at..]);
        at += found;
        if found == ticks || ticks >= 3 && found > ticks {
            return at;
        }
    }
    ticks
}

/// Puts the formulas back into the texts of the document. Each has one
/// place; an address that is used twice does not get it twice.
fn back(blocks: &mut [Block], formulas: &mut [String]) {
    for block in blocks {
        match block {
            Block::Heading { text, .. } | Block::Paragraph(text) => inlines(text, formulas),
            Block::List { items, .. } => {
                for item in items {
                    back(item, formulas);
                }
            }
            Block::Quote(blocks) => back(blocks, formulas),
            Block::Table { header, rows } => {
                for cell in header.iter_mut().chain(rows.iter_mut().flatten()) {
                    inlines(cell, formulas);
                }
            }
            Block::Code { text, .. } => restore(text, formulas),
            Block::Image(image) => {
                restore(&mut image.alt, formulas);
                restore(&mut image.source, formulas);
            }
            Block::Rule => {}
        }
    }
}

fn inlines(inlines: &mut [Inline], formulas: &mut [String]) {
    for inline in inlines {
        match inline {
            Inline::Text { text, .. } => restore(text, formulas),
            Inline::Link { text, href } => {
                restore(text, formulas);
                restore(href, formulas);
            }
            Inline::Image(image) => {
                restore(&mut image.alt, formulas);
                restore(&mut image.source, formulas);
            }
            Inline::Break => {}
        }
    }
}

fn restore(text: &mut String, formulas: &mut [String]) {
    if !text.contains(OPEN) {
        return;
    }
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split(OPEN);
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let (number, after) = part.split_once(CLOSE).unwrap_or(("", part));
        let formula = number
            .parse()
            .ok()
            .and_then(|at: usize| formulas.get_mut(at));
        out.push_str(&formula.map(std::mem::take).unwrap_or_default());
        out.push_str(after);
    }
    *text = out;
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// The formulas found in a text.
    fn found(source: &str) -> Vec<String> {
        aside(source).1
    }

    #[test]
    fn formulas_stay_as_written() {
        for text in [
            r"$x^2$",
            r"So $a_1 b_1$ and $\mathbf{x}_i * \mathbf{y}_i * z$ here",
            r"$ x_1 * y_1 * z $",
            r"$\{a\} \\ \,$",
            r"$$\sum_{i=0}^n *x*_i \\ y$$",
            "$$\na_1 *b* \\\\\n- c\n+ d\n$$",
            r"\begin{align*} a &= *b* \\ c &= _d_ \end{align*}",
            r"\\(a*b*c\\) and \\[a_1*b_1*c\\]",
        ] {
            assert_eq!(render(text).text(), text);
        }
        // In a table, whose cells a bar ends; in a heading and a list.
        assert_eq!(render("|a|b|\n|-|-|\n|$|x|$|2|").text(), "a\tb\n$|x|$\t2");
        assert_eq!(
            render("# On $x_1$ and *$x_2$*").text(),
            "On $x_1$ and $x_2$"
        );
        assert_eq!(render("- [$a_b_c$](x)").text(), "• $a_b_c$");
    }

    #[test]
    fn what_is_no_formula_is_markdown() {
        for (text, shown) in [
            ("It costs $5 and *not* $10", "It costs $5 and not $10"),
            (r"\$5 and *x* \$", "$5 and x $"),
            ("in `$x` and *`$y`*", "in $x and $y"),
            ("``a ` $`` *b* $", "a ` $ b $"),
            ("$5 is `*a*$`", "$5 is *a*$"),
            ("a $x\n\n*b* y$", "a $x\n\nb y$"),
            ("```\n$a\n\n$b\n```\n*c* $", "$a\n\n$b\n\nc $"),
            ("~~~\n$x_1$\n~~~", "$x_1$"),
            ("a\u{E000}0\u{E001}$x$", "a0$x$"),
            (r"\begin{a} *b*", r"\begin{a} b"),
            ("$", "$"),
            ("$$", "$$"),
            ("\\", "\\"),
            ("é$é*é*$é\\é", "é$é*é*$é\\é"),
        ] {
            assert_eq!(render(text).text(), shown, "{text}");
        }
        assert_eq!(found("$a$$b$").len(), 2);
    }

    #[test]
    fn a_text_of_beginnings_is_read_in_time() {
        let start = Instant::now();
        for part in [
            "$a ",
            "$ a",
            "$$ a",
            r"\begin{a}",
            r"\\( ",
            "`$a",
            "``$ a` ",
            "$\n",
        ] {
            let mut text = part.repeat(256 * 1024 / part.len());
            assert!(found(&text).len() <= text.len());
            text.push_str(" ` b$");
            found(&text);
        }
        // Milliseconds; an unoptimised build on a busy machine takes longer.
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{:?}",
            start.elapsed()
        );
    }
}
