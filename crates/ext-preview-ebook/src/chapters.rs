//! The chapters of a book: which there are, and where in its files each
//! begins and ends.
//!
//! The table of contents names them, and the files are what holds them; the
//! two are cut differently. A file may hold a dozen chapters, or a chapter
//! be spread over several files. A chapter goes from where its entry leads
//! to where the next one does, so that nothing of the text is left out.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ext_preview_markup::{WINDOW, html};

use crate::package::Entry;

/// A chapter that goes on in more files than this is cut into parts: the
/// pages of a comic hold little text, and a picture each.
const MAX_FILES: usize = 25;

/// How much markup may stand above the first chapter of a file, and how many
/// characters of text it may hold, to be a part of that chapter: its number,
/// or an ornament. More is the end of the chapter before.
const HEAD_MARKUP: usize = 8 * 1024;
const HEAD_TEXT: usize = 100;

/// How far back from an anchor the tags around it are looked for, in tags
/// and in bytes.
const TAGS_BACK: usize = 8;
const BYTES_BACK: usize = 4096;

/// A file of the text and the places in it that chapters begin at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    pub path: String,
    /// In the order of the contents; `None` is the start of the file.
    anchors: Vec<Option<String>>,
}

/// A chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chapter {
    pub name: String,
    /// The file it begins in, by its position.
    pub file: usize,
    /// Which of the anchors of that file it begins at; `None` for a file the
    /// contents do not name.
    anchor: Option<usize>,
    /// The last file it goes on in, up to the first anchor of that.
    pub until: usize,
}

/// Lists the chapters of a book whose text is in the files `paths`, in
/// reading order, by the `entries` of its contents. `size` is how long a
/// file is.
pub(crate) fn list(
    paths: &[String],
    entries: Vec<Entry>,
    mut size: impl FnMut(&str) -> u64,
) -> (Vec<File>, Vec<Chapter>) {
    let known: HashSet<&String> = paths.iter().collect();
    let mut by_file: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in entries {
        if known.contains(&entry.path) {
            by_file.entry(entry.path.clone()).or_default().push(entry);
        }
    }
    // The contents may go into sections and further. What begins a file
    // somewhere in the book is a chapter, and all below that is part of one.
    let deepest = by_file
        .values()
        .filter_map(|entries| entries.first())
        .map(|entry| entry.level)
        .max()
        .unwrap_or(0);

    let mut files = Vec::with_capacity(paths.len());
    let mut chapters: Vec<Chapter> = Vec::new();
    // Whether the last chapter is one of the contents, how long the files it
    // goes on in are, and how many parts it was cut into.
    let (mut named, mut length, mut part) = (false, 0u64, 1usize);
    for (at, path) in paths.iter().enumerate() {
        // A file that is in the reading order twice is named the first time.
        let mut entries = by_file.remove(path).unwrap_or_default();
        entries.retain(|entry| entry.level <= deepest);
        if entries.is_empty() {
            length = length.saturating_add(size(path));
            let last = chapters.last_mut().filter(|_| named);
            let name = match last {
                Some(last) if length <= WINDOW as u64 && at - last.file < MAX_FILES => {
                    extend(&mut chapters, at);
                    None
                }
                Some(last) => {
                    let name = last.name.clone();
                    let name = match part {
                        1 => name,
                        _ => name
                            .rsplit_once(" (")
                            .map_or(name.clone(), |(name, _)| name.into()),
                    };
                    part += 1;
                    length = size(path);
                    Some(format!("{name} ({part})"))
                }
                None => Some(stem(path).to_owned()),
            };
            chapters.extend(name.map(|name| Chapter {
                name,
                file: at,
                anchor: None,
                until: at,
            }));
        } else {
            if entries.iter().all(|entry| entry.anchor.is_some()) {
                extend(&mut chapters, at);
            }
            chapters.extend(entries.iter().enumerate().map(|(index, entry)| Chapter {
                name: entry.name.clone(),
                file: at,
                anchor: Some(index),
                until: at,
            }));
            (named, length, part) = (true, size(path), 1);
        }
        files.push(File {
            path: path.clone(),
            anchors: entries.into_iter().map(|entry| entry.anchor).collect(),
        });
    }
    (files, chapters)
}

/// Lets the last chapter go on in the file `at`. Which of those that begin
/// in the same file is the last in it is not known before it is read, so each
/// of them has it; [`Chapter::range`] tells.
fn extend(chapters: &mut [Chapter], at: usize) {
    let Some(file) = chapters.last().map(|last| last.file) else {
        return;
    };
    for chapter in chapters.iter_mut().rev() {
        if chapter.file != file {
            break;
        }
        chapter.until = at;
    }
}

impl Chapter {
    /// What of `text`, the file it begins in, is the chapter's. It goes on in
    /// the next file only when that is all of the rest.
    pub fn range(&self, file: &File, text: &str) -> Range<usize> {
        let Some(anchor) = self.anchor else {
            return 0..text.len();
        };
        let found = file.find(text);
        let mut places: Vec<usize> = found.iter().flatten().copied().collect();
        places.sort_unstable();
        // One that leads nowhere shows what the one before it does.
        let begins = found[..=anchor].iter().rev().find_map(|at| *at);
        let begins = begins.unwrap_or(0);
        // What stands above the first chapter of all is its own, since there
        // is none before that it could be the end of.
        let first = places.first() == Some(&begins);
        let start = if first && (self.file == 0 || is_head(&text[..begins])) {
            0
        } else {
            begins
        };
        // An entry for a part and one for the chapter that begins it may lead
        // to the same words.
        let end = places
            .into_iter()
            .find(|at| *at > begins && !is_empty(&text[start..*at]));
        start..end.unwrap_or(text.len())
    }
}

/// Whether some markup is no more than what stands above a heading.
fn is_head(markup: &str) -> bool {
    markup.len() <= HEAD_MARKUP
        && html::render(markup)
            .text()
            .chars()
            .take(HEAD_TEXT + 1)
            .count()
            <= HEAD_TEXT
}

/// Whether some markup shows nothing.
fn is_empty(markup: &str) -> bool {
    markup.len() <= HEAD_MARKUP && html::render(markup).blocks.is_empty()
}

impl File {
    /// What stands in `text`, the file, before the first of its chapters:
    /// the end of the one before.
    pub fn before_first(&self, text: &str) -> Range<usize> {
        if self.anchors.is_empty() {
            return 0..text.len();
        }
        let found = self.find(text);
        let end = found[0].and_then(|_| found.iter().flatten().min().copied());
        0..end.filter(|end| !is_head(&text[..*end])).unwrap_or(0)
    }

    /// Where in `text` each of the anchors is.
    fn find(&self, text: &str) -> Vec<Option<usize>> {
        let wanted: HashSet<&str> = self.anchors.iter().flatten().map(String::as_str).collect();
        let mut places: HashMap<&str, usize> = HashMap::new();
        for attribute in ["id=", "name="] {
            for (at, _) in text.match_indices(attribute) {
                let value = &text[at + attribute.len()..];
                let quote = value.chars().next();
                let Some(quote) = quote.filter(|quote| matches!(quote, '"' | '\'')) else {
                    continue;
                };
                let Some(id) = value[1..].split(quote).next() else {
                    continue;
                };
                if wanted.contains(id) && !places.contains_key(id) {
                    places.insert(id, start_of_block(text, at));
                }
            }
        }
        self.anchors
            .iter()
            .map(|anchor| match anchor {
                None => Some(0),
                Some(id) => places.get(id.as_str()).copied(),
            })
            .collect()
    }
}

/// Where the block begins whose first tag has the attribute at `at`: the
/// anchor of a chapter often stands inside its heading.
fn start_of_block(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let tag_before = |end: usize| {
        let from = end.saturating_sub(BYTES_BACK);
        bytes[from..end]
            .iter()
            .rposition(|byte| *byte == b'<')
            .map(|at| from + at)
    };
    let Some(mut start) = tag_before(at) else {
        return at;
    };
    for _ in 0..TAGS_BACK {
        let from = start.saturating_sub(BYTES_BACK);
        let end = from + bytes[from..start].trim_ascii_end().len();
        let Some(tag) = tag_before(end).map(|at| &text[at..end]) else {
            break;
        };
        let name = tag[1..].split(|c: char| !c.is_ascii_alphanumeric()).next();
        let opens = tag.find('>') == Some(tag.len() - 1)
            && !tag.ends_with("/>")
            && !matches!(
                name,
                None | Some("" | "body" | "html" | "br" | "hr" | "img")
            );
        if !opens {
            break;
        }
        start = end - tag.len();
    }
    start
}

/// At most `most` bytes of a page, up to the end of a tag or a word.
pub(crate) fn cut(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = &text[..end];
    match (text.rfind('<'), text.rfind('>')) {
        // Inside a tag.
        (Some(open), close) if close.is_none_or(|close| close < open) => &text[..open],
        _ => text,
    }
}

/// The name of a file without its folder and extension.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem })
}
