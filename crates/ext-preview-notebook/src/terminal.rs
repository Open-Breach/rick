//! What a program printed, as a terminal would show it at the end.

/// `text` without its colour codes, and with what a progress bar wrote over
/// itself in its last state.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut line: Vec<char> = Vec::new();
    // Where in the line the next character goes, at most at its end.
    let mut column = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                out.extend(line.drain(..));
                out.push('\n');
                column = 0;
            }
            '\r' => column = 0,
            '\u{8}' => column = column.saturating_sub(1),
            '\u{1b}' => match chars.next_if(|c| !c.is_control()) {
                Some('[') => {
                    let mut code = String::new();
                    while let Some(c) = chars.next_if(|c| matches!(c, ' '..='?')) {
                        code.push(c);
                    }
                    // The one code that changes the text: a line is cleared,
                    // from here to its end or as a whole.
                    if chars.next_if(|c| matches!(c, '@'..='~')) == Some('K') {
                        match code.as_str() {
                            "" | "0" => line.truncate(column),
                            "2" => {
                                line.clear();
                                column = 0;
                            }
                            _ => {}
                        }
                    }
                }
                // The title of the window or an address, up to its end.
                Some(']') => {
                    while chars.next_if(|c| !c.is_control()).is_some() {}
                    chars.next_if_eq(&'\u{7}');
                }
                Some(' '..='/') => {
                    while chars.next_if(|c| matches!(c, ' '..='/')).is_some() {}
                    chars.next_if(|c| !c.is_control());
                }
                _ => {}
            },
            c if c.is_control() && c != '\t' => {}
            c => {
                match line.get_mut(column) {
                    Some(old) => *old = c,
                    None => line.push(c),
                }
                column += 1;
            }
        }
    }
    out.extend(line);
    out
}

/// The first `bytes` bytes and `lines` lines of `text`.
pub fn cut(text: &str, bytes: usize, lines: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].match_indices('\n').nth(lines.saturating_sub(1)) {
        Some((at, _)) => &text[..at],
        None => &text[..end],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_as_a_terminal_leaves_it() {
        for (text, shown) in [
            ("a\r\nb\n", "a\nb\n"),
            ("\x1b[1;31mred\x1b[0m \x1b[38;5;9mx\x1b[m", "red x"),
            (" 10%|#  |\r 50%|## |\r100%|###|\n", "100%|###|\n"),
            ("long line\rshort", "shortline"),
            ("long line\r\x1b[Kshort", "short"),
            ("long\x1b[2K\rx", "x"),
            ("ab\x1b[2Kc", "c"),
            ("1/9\u{8}\u{8}\u{8}2/9\u{8}", "2/9"),
            ("\u{8}\u{8}a", "a"),
            (
                "\x1b]0;title\x07a\x1b]8;;http://x\x1b\\b\x1b]8;;\x1b\\",
                "ab",
            ),
            ("\x1b(Bx\x1b=y\x1b", "xy"),
            ("\x1b[31", ""),
            ("a\x1b\nb\x1b[\nc\x1b]\nd", "a\nb\nc\nd"),
            ("tab\tand\0 bell\x07", "tab\tand bell"),
            ("é漢\ré", "é漢"),
            ("", ""),
        ] {
            assert_eq!(clean(text), shown, "{text:?}");
        }
    }

    #[test]
    fn a_text_is_cut_at_a_character_and_a_line() {
        assert_eq!(cut("a\nb\nc", 100, 2), "a\nb");
        assert_eq!(cut("a\nb\nc", 100, 3), "a\nb\nc");
        assert_eq!(cut("aé", 2, 9), "a");
        assert_eq!(cut("", 2, 9), "");
    }
}
