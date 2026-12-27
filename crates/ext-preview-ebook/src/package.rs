//! What a book says about itself: the package file with its facts, its
//! files and their reading order, the table of contents of either version,
//! and which parts are encrypted.

use std::collections::{HashMap, HashSet};

use crate::xml::{Piece, Words, pieces};

/// How many chapters of a book are listed.
pub(crate) const MAX_CHAPTERS: usize = 10_000;

/// How many files of a book are known, and how long the path of one is.
const MAX_ITEMS: usize = 50_000;
const MAX_PATH: usize = 1024;

/// How many authors are named, and how many pictures are tried as the cover.
const MAX_AUTHORS: usize = 50;
const MAX_COVERS: usize = 4;

/// What the book says about itself, for its first view and *File info*.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    /// The version of the format: `2` or `3`.
    pub version: Option<String>,
    /// The title.
    pub title: Option<String>,
    /// The authors.
    pub authors: Vec<String>,
    /// The publisher.
    pub publisher: Option<String>,
    /// The language, as the code the book has: `en-GB`.
    pub language: Option<String>,
    /// When it was published, `2026-12-24` or less of it.
    pub date: Option<String>,
    /// The ISBN, as the book writes it.
    pub isbn: Option<String>,
}

/// A file of the book.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub id: String,
    /// Where it is in the zip.
    pub path: String,
    pub media: String,
    nav: bool,
    cover: bool,
}

/// The package file.
#[derive(Debug, Default)]
pub(crate) struct Package {
    pub facts: Facts,
    items: Vec<Item>,
    /// The position in `items` by id.
    ids: HashMap<String, usize>,
    /// The ids of the files in reading order.
    spine: Vec<String>,
    /// The id of the NCX, the table of contents of version 2.
    ncx: Option<String>,
    /// What version 2 names as the cover: an id, or a path.
    cover: Option<String>,
    /// The page the guide of version 2 names as the cover.
    cover_page: Option<String>,
}

impl Package {
    /// Reads the package file `text` that is at `path`.
    pub fn read(text: &str, path: &str) -> Self {
        let mut package = Self::default();
        let mut metadata = Metadata::default();
        for piece in pieces(text) {
            match piece {
                Piece::Start(tag) => {
                    match tag.name.as_str() {
                        "package" => {
                            package.facts.version = tag
                                .attribute("version")
                                .and_then(|version| version.trim().split('.').next())
                                .filter(|major| matches!(*major, "2" | "3"))
                                .map(str::to_owned);
                        }
                        "item" => package.add_item(&tag, path),
                        "itemref" if package.spine.len() < MAX_CHAPTERS => {
                            package
                                .spine
                                .extend(tag.attribute("idref").map(str::to_owned));
                        }
                        "spine" => package.ncx = tag.attribute("toc").map(str::to_owned),
                        "reference" if tag.has("type", "cover") => {
                            package.cover_page =
                                tag.attribute("href").and_then(|href| resolve(path, href));
                        }
                        "meta" if tag.attribute("name") == Some("cover") => {
                            package.cover = tag.attribute("content").map(str::to_owned);
                        }
                        _ => {}
                    }
                    metadata.start(&tag);
                }
                Piece::Text(text) => metadata.words.push(&text),
                Piece::End(_) => metadata.end(),
            }
        }
        let version = package.facts.version.take();
        package.facts = metadata.facts();
        package.facts.version = version;
        package
    }

    fn add_item(&mut self, tag: &crate::xml::Tag, package: &str) {
        let (Some(id), Some(path)) = (
            tag.attribute("id"),
            tag.attribute("href")
                .and_then(|href| resolve(package, href)),
        ) else {
            return;
        };
        if self.items.len() >= MAX_ITEMS {
            return;
        }
        self.ids.insert(id.to_owned(), self.items.len());
        self.items.push(Item {
            id: id.to_owned(),
            path,
            media: tag.attribute("media-type").unwrap_or_default().to_owned(),
            nav: tag.has("properties", "nav"),
            cover: tag.has("properties", "cover-image"),
        });
    }

    fn item(&self, id: &str) -> Option<&Item> {
        self.ids.get(id).and_then(|at| self.items.get(*at))
    }

    /// The files of the book in reading order.
    pub fn chapters(&self) -> impl Iterator<Item = &Item> {
        self.spine.iter().filter_map(|id| self.item(id))
    }

    /// The pages of the book, in its reading order or not. The table of
    /// contents of version 3 is none.
    pub fn pages(&self) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .filter(|item| !item.nav && item.media.contains("html"))
            .map(|item| item.path.as_str())
    }

    /// Where the pictures of the book are.
    pub fn pictures(&self) -> impl Iterator<Item = &str> {
        self.items
            .iter()
            .filter(|item| item.media.starts_with("image/"))
            .map(|item| item.path.as_str())
    }

    /// The pages whose first picture may be the cover: what the guide
    /// names, and what is named as the picture and is a page.
    pub fn cover_pages(&self) -> Vec<&str> {
        let named = self.cover.as_deref().and_then(|name| self.item(name));
        self.cover_page
            .as_deref()
            .into_iter()
            .chain(named.map(|item| item.path.as_str()))
            .collect()
    }

    /// Where the table of contents may be, the one of version 3 first.
    pub fn contents(&self) -> Vec<&str> {
        let ncx = self.ncx.as_deref().and_then(|id| self.item(id));
        let by_type = || {
            self.items
                .iter()
                .find(|item| item.media == "application/x-dtbncx+xml")
        };
        self.items
            .iter()
            .find(|item| item.nav)
            .into_iter()
            .chain(ncx.or_else(by_type))
            .map(|item| item.path.as_str())
            .collect()
    }

    /// Where the picture of the cover may be, the surest first.
    pub fn covers(&self) -> Vec<&str> {
        let named = self.cover.as_deref();
        let is_picture = |item: &&Item| item.media.starts_with("image/");
        let declared = self.items.iter().filter(|item| item.cover);
        let by_name = named.and_then(|name| {
            self.item(name)
                .or_else(|| self.items.iter().find(|item| item.path.ends_with(name)))
        });
        let usual = ["cover", "cover-image", "cover-img", "coverimage"];
        let by_id = self
            .items
            .iter()
            .filter(|item| usual.contains(&item.id.to_ascii_lowercase().as_str()));
        let mut covers: Vec<&str> = Vec::new();
        for item in declared.chain(by_name).chain(by_id).filter(is_picture) {
            if !covers.contains(&item.path.as_str()) {
                covers.push(&item.path);
            }
            if covers.len() == MAX_COVERS {
                break;
            }
        }
        covers
    }
}

/// The metadata of a package as it is read: most of it can be said more
/// than once, and version 3 says what a piece is in another one.
#[derive(Debug, Default)]
struct Metadata {
    /// The element whose text is being read.
    current: Option<Said>,
    words: Words,
    said: Vec<Said>,
    /// What refines another piece: its id, the property, the value.
    refined: HashMap<(String, String), String>,
}

/// One element of the metadata.
#[derive(Debug, Default, Clone)]
struct Said {
    name: String,
    id: Option<String>,
    /// The role of a creator, the event of a date, the scheme of an
    /// identifier: attributes of version 2.
    kind: Option<String>,
    refines: Option<(String, String)>,
    text: String,
}

impl Metadata {
    fn start(&mut self, tag: &crate::xml::Tag) {
        let kind = match tag.name.as_str() {
            "title" | "publisher" | "language" => None,
            "creator" => tag.attribute("role"),
            "date" => tag.attribute("event"),
            "identifier" => tag.attribute("scheme"),
            "meta" if tag.attribute("refines").is_some() => None,
            _ => return,
        };
        let refines = tag.attribute("refines").zip(tag.attribute("property"));
        self.words = Words::default();
        self.current = Some(Said {
            name: tag.name.clone(),
            id: tag.attribute("id").map(str::to_owned),
            kind: kind.map(str::to_ascii_lowercase),
            refines: refines
                .map(|(id, property)| (id.trim_start_matches('#').to_owned(), property.to_owned())),
            text: String::new(),
        });
    }

    fn end(&mut self) {
        let Some(mut said) = self.current.take() else {
            return;
        };
        let Some(text) = self.words.take() else {
            return;
        };
        if let Some(key) = said.refines.take() {
            self.refined.insert(key, text);
        } else {
            said.text = text;
            self.said.push(said);
        }
    }

    /// The elements called `name`.
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Said> {
        self.said.iter().filter(move |said| said.name == name)
    }

    fn first(&self, name: &str) -> Option<String> {
        self.all(name).next().map(|said| said.text.clone())
    }

    /// What a piece is: its own attribute, or what refines it.
    fn kind<'a>(&'a self, said: &'a Said, property: &str) -> Option<&'a str> {
        let refined = || {
            let key = (said.id.clone()?, property.to_owned());
            self.refined.get(&key).map(String::as_str)
        };
        said.kind.as_deref().or_else(refined)
    }

    fn facts(&self) -> Facts {
        let main = self
            .all("title")
            .find(|title| self.kind(title, "title-type") == Some("main"));
        let title = main.map(|title| title.text.clone());
        // Everybody, where nobody is called the author.
        let is_author = |said: &&Said| self.kind(said, "role").is_none_or(|role| role == "aut");
        let mut authors: Vec<&Said> = self.all("creator").filter(is_author).collect();
        if authors.is_empty() {
            authors = self.all("creator").collect();
        }
        let published = self
            .all("date")
            .find(|date| date.kind.as_deref() == Some("publication"))
            .or_else(|| self.all("date").find(|date| date.kind.is_none()));
        Facts {
            version: None,
            title: title.or_else(|| self.first("title")),
            authors: authors
                .iter()
                .take(MAX_AUTHORS)
                .map(|said| said.text.clone())
                .collect(),
            publisher: self.first("publisher"),
            language: self.first("language"),
            date: published.and_then(|date| day(&date.text)),
            isbn: self.all("identifier").find_map(|said| {
                let scheme = self.kind(said, "identifier-type");
                isbn(&said.text, scheme.is_some_and(|scheme| scheme == "isbn"))
            }),
        }
    }
}

/// The day of a date, or as much of it as there is: `2009-02-28T00:00:00Z`
/// as `2009-02-28`, `2009` as it is. A year before 1000 is what some
/// programs write for none.
fn day(text: &str) -> Option<String> {
    let day = match text.split_once('T') {
        Some((day, _)) if day.chars().all(|c| c.is_ascii_digit() || c == '-') => day,
        _ => text,
    };
    let day = day.trim();
    (!day.is_empty() && !day.starts_with('0')).then(|| day.to_owned())
}

/// The ISBN in an identifier: `urn:isbn:978-3-16-148410-0` as
/// `978-3-16-148410-0`. A number of ten digits is only one when the book
/// says so, since others have that length too.
fn isbn(text: &str, said: bool) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let prefix = ["urn:isbn:", "isbn:", "isbn"]
        .iter()
        .find(|prefix| lower.starts_with(**prefix))
        .map_or(0, |prefix| prefix.len());
    let number = text[prefix..].trim();
    let said = said || prefix > 0;
    let digits: Vec<u32> = number
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| match c {
            'x' | 'X' => Some(10),
            c => c.to_digit(10),
        })
        .collect::<Option<_>>()?;
    let sum = |weight: fn(u32) -> u32| -> u32 {
        (0u32..)
            .zip(&digits)
            .map(|(at, digit)| weight(at) * digit)
            .sum()
    };
    let valid = match digits.len() {
        10 => said && sum(|at| 10 - at).is_multiple_of(11),
        13 => {
            digits[0] == 9
                && digits[1] == 7
                && sum(|at| if at % 2 == 0 { 1 } else { 3 }).is_multiple_of(10)
        }
        _ => false,
    };
    valid.then(|| number.to_owned())
}

/// Where the package file is, from `META-INF/container.xml`: that may name
/// the same book in another format too.
pub(crate) fn package_path(container: &str) -> Option<String> {
    let files = pieces(container).filter_map(|piece| match piece {
        Piece::Start(tag) if tag.name == "rootfile" => {
            let is_package = tag.attribute("media-type") == Some("application/oebps-package+xml");
            Some((is_package, resolve("", tag.attribute("full-path")?)?))
        }
        _ => None,
    });
    let files: Vec<(bool, String)> = files.collect();
    let sure = files.iter().find(|(is_package, _)| *is_package);
    sure.or_else(|| files.iter().find(|(_, path)| is_package(path)))
        .map(|(_, path)| path.clone())
}

/// Whether a file is a package file by its name. Those a Mac adds to a zip,
/// `._book.opf`, are not.
pub(crate) fn is_package(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let opf = std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("opf"));
    opf && path.len() <= MAX_PATH && !name.starts_with("._") && !path.starts_with("__MACOSX/")
}

/// An entry of the table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    /// How deep it is nested: 1 for the entries at the top.
    pub level: usize,
    /// The file it leads to, and where in that; `None` is its start.
    pub path: String,
    pub anchor: Option<String>,
}

/// The entries of the table of contents `text` that is at `path`.
pub(crate) fn contents(text: &str, path: &str) -> Vec<Entry> {
    // Version 3 has several lists in the file, of pages and landmarks too:
    // the contents are the one that says so. Version 2 has the map first.
    let is_ncx = !pieces(text).any(|piece| matches!(piece, Piece::Start(tag) if tag.name == "nav"));
    let lists: &[&str] = if is_ncx { &["navpoint"] } else { &["ol", "ul"] };
    let nests = |name: &str| lists.contains(&name);
    let mut inside = is_ncx;
    let mut words = Words::default();
    let mut pictures = Words::default();
    let mut found = Found::default();
    for piece in pieces(text) {
        match piece {
            Piece::Start(tag) => match tag.name.as_str() {
                "nav" => (inside, found.level) = (tag.has("type", "toc"), 0),
                name if nests(name) => {
                    // Its own name and address may stand in either order,
                    // before those of the points inside it.
                    found.finish();
                    found.level += 1;
                }
                "a" if inside && !is_ncx => {
                    found.target = tag.attribute("href").and_then(|href| place(path, href));
                    words = Words::default();
                    pictures = Words::default();
                }
                "img" if inside && !is_ncx => {
                    pictures.push(tag.attribute("alt").unwrap_or_default());
                }
                "text" if is_ncx => words = Words::default(),
                "content" if is_ncx => {
                    found.target = tag.attribute("src").and_then(|src| place(path, src));
                }
                _ => {}
            },
            Piece::Text(text) => words.push(&text),
            Piece::End(name) => match name.as_str() {
                "nav" => inside = false,
                "navmap" if is_ncx => break,
                name if nests(name) => {
                    found.finish();
                    found.level = found.level.saturating_sub(1);
                }
                "a" if inside && !is_ncx => {
                    // A picture is the name where there is no other.
                    found.name = words.take().or_else(|| pictures.take());
                    // A link outside a list is one at the top.
                    found.level = found.level.max(1);
                    found.finish();
                }
                "text" if is_ncx => found.name = words.take(),
                _ => {}
            },
        }
    }
    found.entries
}

/// The entries of a table of contents found so far, and the one being read.
#[derive(Default)]
struct Found {
    entries: Vec<Entry>,
    level: usize,
    name: Option<String>,
    target: Option<(String, Option<String>)>,
}

impl Found {
    /// Ends an entry; one without a name or a place is none.
    fn finish(&mut self) {
        if let Some((name, (path, anchor))) = self.name.take().zip(self.target.take())
            && self.level > 0
            && self.entries.len() < MAX_CHAPTERS
        {
            self.entries.push(Entry {
                name,
                level: self.level,
                path,
                anchor,
            });
        }
    }
}

/// The file an address leads to, and where in that.
fn place(from: &str, address: &str) -> Option<(String, Option<String>)> {
    let address = address.trim();
    let anchor = address
        .split_once('#')
        .map(|(_, anchor)| ext_preview_markup::percent_decode(anchor))
        .filter(|anchor| !anchor.is_empty());
    let path = if address.starts_with('#') {
        from.to_owned()
    } else {
        resolve(from, address)?
    };
    Some((path, anchor))
}

/// The files `META-INF/encryption.xml` names as encrypted. Fonts are often
/// only scrambled, by one of two known ways, which is no copy protection.
pub(crate) fn encrypted(text: &str) -> HashSet<String> {
    let mut files = HashSet::new();
    let mut scrambled = false;
    for piece in pieces(text) {
        let Piece::Start(tag) = piece else { continue };
        match tag.name.as_str() {
            "encrypteddata" => scrambled = false,
            "encryptionmethod" => {
                scrambled |= tag.attribute("algorithm").is_some_and(|algorithm| {
                    matches!(
                        algorithm,
                        "http://www.idpf.org/2008/embedding" | "http://ns.adobe.com/pdf/enc#RC"
                    )
                });
            }
            "cipherreference" if !scrambled => {
                files.extend(tag.attribute("uri").and_then(|uri| resolve("", uri)));
            }
            _ => {}
        }
    }
    files
}

/// Where in the zip an address leads that stands in the file at `from`:
/// `None` for one that leaves the book, as on the web.
pub(crate) fn resolve(from: &str, address: &str) -> Option<String> {
    let address = address.trim().split(['#', '?']).next().unwrap_or_default();
    let first = address.split('/').next().unwrap_or_default();
    if address.is_empty() || first.contains(':') || address.starts_with("//") {
        return None;
    }
    let decoded = ext_preview_markup::percent_decode(address);
    let mut path: Vec<&str> = Vec::new();
    if !decoded.starts_with('/') {
        path.extend(from.split('/'));
        path.pop();
    }
    for step in decoded.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            step => path.push(step),
        }
    }
    let length: usize = path.iter().map(|step| step.len() + 1).sum();
    (1..=MAX_PATH).contains(&length).then(|| path.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_a_file_of_the_book_or_nowhere() {
        let from = "OEBPS/Text/one.xhtml";
        for (address, path) in [
            ("two.xhtml#p1", Some("OEBPS/Text/two.xhtml")),
            ("../Images/a%20b.png", Some("OEBPS/Images/a b.png")),
            ("./a/../b.png", Some("OEBPS/Text/b.png")),
            ("/cover.jpg", Some("cover.jpg")),
            ("a:b/c.png", None),
            ("https://example.org/a.png", None),
            ("//example.org/a.png", None),
            ("data:image/png;base64,AA/BB", None),
            ("../../../etc/passwd", None),
            ("#top", None),
            ("", None),
        ] {
            assert_eq!(resolve(from, address).as_deref(), path, "{address}");
        }
        assert_eq!(resolve("a.opf", "b.xhtml").as_deref(), Some("b.xhtml"));
    }

    #[test]
    fn an_isbn_is_one_by_its_check_digit() {
        for (text, said, number) in [
            (
                "urn:isbn:978-3-16-148410-0",
                false,
                Some("978-3-16-148410-0"),
            ),
            ("9783161484100", false, Some("9783161484100")),
            ("9783161484101", true, None),
            ("ISBN 0-306-40615-2", false, Some("0-306-40615-2")),
            ("080442957X", true, Some("080442957X")),
            ("0306406152", false, None),
            ("urn:uuid:d7a3b0c1-0000-4000-8000-000000000000", false, None),
            ("", true, None),
        ] {
            assert_eq!(isbn(text, said).as_deref(), number, "{text}");
        }
    }

    #[test]
    fn a_date_is_a_day() {
        assert_eq!(
            day("2009-02-28T00:00:00+00:00").as_deref(),
            Some("2009-02-28")
        );
        assert_eq!(day("15 OCT 2009").as_deref(), Some("15 OCT 2009"));
        assert_eq!(day("1897").as_deref(), Some("1897"));
        assert_eq!(day("0101-01-01T00:00:00+00:00"), None);
        assert_eq!(day(" "), None);
    }
}
