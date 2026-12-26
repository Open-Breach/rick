//! An EPUB file: its parts out of the zip within limits, and its cover and
//! chapters as documents.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read as _};
use std::sync::Arc;

use ext::{Block, Document, Inline, Style};
use ext_preview_markup::{IMAGE_LIMIT, IMAGES_LIMIT, WINDOW, document, html};
use types::CancelToken;
use zip::result::ZipError;

use crate::chapters::{self, Chapter, File};
use crate::error::BookError;
use crate::package::{self, Facts, Package};

/// How much of a package file or a table of contents is read: one of ten
/// thousand chapters stays below it.
const MAX_XML: usize = 8 * 1024 * 1024;

/// How much of `container.xml` and `encryption.xml` is read.
const MAX_SMALL: usize = 2 * 1024 * 1024;

/// How many different pictures of a chapter are read.
const MAX_PICTURES: usize = 200;

/// How much of one file of the book is read to find a chapter in it. What
/// is shown of the chapter is at most [`WINDOW`].
const MAX_FILE: usize = 16 * 1024 * 1024;

/// A part of the book as it is shown.
pub(crate) struct Page {
    pub document: Document,
    /// Whether the chapter goes on after what is shown.
    pub cut: bool,
}

/// The pictures of a chapter read so far.
#[derive(Default)]
struct Pictures {
    /// By their files, so that one shown often is read once.
    read: HashMap<String, Option<Arc<[u8]>>>,
    bytes: usize,
}

/// An opened book.
pub(crate) struct Book {
    archive: zip::ZipArchive<Cursor<Vec<u8>>>,
    /// The files that are encrypted.
    encrypted: HashSet<String>,
    pub facts: Facts,
    /// The files of the text in reading order.
    files: Vec<File>,
    pub chapters: Vec<Chapter>,
    /// The picture of the cover, as the book holds it.
    pub cover: Option<Arc<[u8]>>,
    /// Whether the text, or some of it, is encrypted.
    pub protected: bool,
}

impl Book {
    /// Opens the book in `bytes`.
    pub fn open(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Self, BookError> {
        let archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(BookError::damaged)?;
        let mut book = Self {
            archive,
            encrypted: HashSet::new(),
            facts: Facts::default(),
            files: Vec::new(),
            chapters: Vec::new(),
            cover: None,
            protected: false,
        };
        if let Ok(text) = book.text("META-INF/encryption.xml", MAX_SMALL) {
            book.encrypted = package::encrypted(&text);
        }
        let path = book.package_path()?;
        let mut package = Package::read(&book.text(&path, MAX_XML)?, &path);
        book.facts = std::mem::take(&mut package.facts);
        check(cancel)?;

        let mut paths: Vec<String> = package.chapters().map(|item| item.path.clone()).collect();
        let Some(first) = paths.first().cloned() else {
            return Err(BookError::damaged("it names no chapters"));
        };
        if let Some(cover) = book.find_cover(&package, &first)
            // The page that is nothing but the cover is what the book opens
            // on.
            && book.first_picture(&first, true) == Some(cover)
        {
            paths.remove(0);
        }
        check(cancel)?;
        let encrypted = |path: &String| book.encrypted.contains(path);
        book.protected = paths.iter().any(encrypted);
        let locked = paths.iter().all(encrypted);
        // Where no text can be read there is nothing to pick.
        if !locked {
            let entries = book.contents(&package);
            (book.files, book.chapters) = chapters::list(&paths, entries, |path| book.size(path));
        }
        Ok(book)
    }

    /// The entries of the table of contents; none where the book has none
    /// that can be read.
    fn contents(&mut self, package: &Package) -> Vec<package::Entry> {
        for path in package.contents() {
            if let Ok(text) = self.text(path, MAX_XML) {
                let entries = package::contents(&text, path);
                if !entries.is_empty() {
                    return entries;
                }
            }
        }
        Vec::new()
    }

    /// What the file at `path` unpacks to, as the zip says.
    fn size(&mut self, path: &str) -> u64 {
        let index = self.archive.index_for_name(path);
        index
            .and_then(|index| self.archive.by_index_raw(index).ok())
            .map_or(0, |file| file.size())
    }

    /// Where the package file is; a book that does not say so has one that
    /// can be told by its name.
    fn package_path(&mut self) -> Result<String, BookError> {
        let named = self
            .text("META-INF/container.xml", MAX_SMALL)
            .ok()
            .and_then(|text| package::package_path(&text))
            .filter(|path| self.archive.index_for_name(path).is_some());
        named
            .or_else(|| {
                self.archive
                    .file_names()
                    .filter_map(Result::ok)
                    .find(|name| name.to_ascii_lowercase().ends_with(".opf"))
                    .map(std::borrow::Cow::into_owned)
            })
            .ok_or_else(|| BookError::damaged("it has no package file"))
    }

    /// Finds the cover and reads it: what the package names, else the
    /// picture on the page the guide names, else that of a first page that
    /// has nothing else.
    fn find_cover(&mut self, package: &Package, first: &str) -> Option<String> {
        for path in package.covers() {
            if self.take_cover(path) {
                return Some(path.to_owned());
            }
        }
        let page = package.cover_page.as_deref();
        for (page, alone) in page
            .map(|page| (page, false))
            .into_iter()
            .chain([(first, true)])
        {
            if let Some(path) = self.first_picture(page, alone)
                && self.take_cover(&path)
            {
                return Some(path);
            }
        }
        None
    }

    /// Takes the picture at `path` as the cover, if it is one.
    fn take_cover(&mut self, path: &str) -> bool {
        let Ok((bytes, false)) = self.part(path, IMAGE_LIMIT) else {
            return false;
        };
        if picture(&bytes).is_none_or(|reader| reader.into_dimensions().is_err()) {
            return false;
        }
        self.cover = Some(bytes.into());
        true
    }

    /// The picture that stands first on the page at `path`; `alone` when it
    /// has to be all there is.
    fn first_picture(&mut self, path: &str, alone: bool) -> Option<String> {
        let (bytes, _) = self.part(path, WINDOW).ok()?;
        let mut document = html::render(&decoded(&bytes, false));
        if alone && !matches!(document.blocks[..], [Block::Image(_)]) {
            return None;
        }
        let pictures = document::images_mut(&mut document);
        package::resolve(path, &pictures.first()?.source)
    }

    /// The first view: the title, the authors and the cover, and that the
    /// text is protected where it is.
    pub fn front(&self, title: &str) -> Page {
        let text = |text: &str, style| Inline::Text {
            text: text.to_owned(),
            style,
        };
        let title = self.facts.title.as_deref().unwrap_or(title);
        let mut blocks = vec![Block::Heading {
            level: 1,
            text: vec![text(title, Style::empty())],
        }];
        if !self.facts.authors.is_empty() {
            let authors = text(&self.facts.authors.join(", "), Style::empty());
            blocks.push(Block::Paragraph(vec![authors]));
        }
        if self.protected {
            let notice = text(&ext::t!("preview-ebook-protected"), Style::ITALIC);
            blocks.push(Block::Paragraph(vec![notice]));
        }
        if let Some(cover) = &self.cover {
            blocks.push(Block::Image(ext::Image {
                alt: String::new(),
                source: String::new(),
                data: Some(Arc::clone(cover)),
            }));
        }
        Page {
            document: Document { blocks },
            cut: false,
        }
    }

    /// The chapter at `index` with its pictures.
    pub fn chapter(&mut self, index: usize, cancel: &CancelToken) -> Result<Page, BookError> {
        let chapter = self
            .chapters
            .get(index)
            .cloned()
            .ok_or_else(|| BookError::damaged("it has no such chapter"))?;
        let mut page = Page {
            document: Document::default(),
            cut: false,
        };
        let mut left = WINDOW;
        let mut pictures = Pictures::default();
        for at in chapter.file..=chapter.until {
            check(cancel)?;
            let file = self.files[at].clone();
            let (bytes, cut) = match self.part(&file.path, MAX_FILE) {
                Ok(read) => read,
                Err(error) if at == chapter.file => return Err(error),
                // What there is of the chapter shows.
                Err(error) => {
                    tracing::debug!(path = %file.path, %error, "ebook: the rest of a chapter");
                    break;
                }
            };
            let text = decoded(&bytes, cut);
            let range = if at == chapter.file {
                chapter.range(&file, &text)
            } else {
                file.before_first(&text)
            };
            page.cut = cut && range.end == text.len();
            let mut text = &text[range];
            if text.len() > left {
                text = chapters::cut(text, left);
                page.cut = true;
            }
            left -= text.len();
            let mut document = html::render(text);
            self.load_pictures(&mut document, &file.path, &mut pictures, cancel)?;
            page.document.blocks.append(&mut document.blocks);
            if page.cut {
                break;
            }
        }
        Ok(page)
    }

    /// Reads the pictures `document`, from the page at `page`, shows. One
    /// that is not in the book, or beyond the limits, keeps its alt text.
    fn load_pictures(
        &mut self,
        document: &mut Document,
        page: &str,
        pictures: &mut Pictures,
        cancel: &CancelToken,
    ) -> Result<(), BookError> {
        for image in document::images_mut(document) {
            let Some(path) = package::resolve(page, &image.source) else {
                continue;
            };
            if let Some(data) = pictures.read.get(&path) {
                image.data.clone_from(data);
                continue;
            }
            let left = IMAGES_LIMIT.saturating_sub(pictures.bytes);
            if pictures.read.len() >= MAX_PICTURES || left == 0 {
                tracing::debug!(%path, "ebook: too many pictures in a chapter");
                continue;
            }
            check(cancel)?;
            image.data = match self.part(&path, IMAGE_LIMIT.min(left)) {
                Ok((bytes, cut)) => {
                    pictures.bytes += bytes.len();
                    (!cut).then(|| bytes.into())
                }
                Err(error) => {
                    tracing::debug!(%path, %error, "ebook: picture not read");
                    None
                }
            };
            pictures.read.insert(path, image.data.clone());
        }
        Ok(())
    }

    /// The file at `path` in the book, at most `limit` bytes of it, and
    /// whether that is not all.
    fn part(&mut self, path: &str, limit: usize) -> Result<(Vec<u8>, bool), BookError> {
        if self.encrypted.contains(path) {
            return Err(BookError::Protected);
        }
        let file = self.archive.by_name(path).map_err(|error| match error {
            ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => BookError::Protected,
            ZipError::FileNotFound => BookError::Damaged(format!("{path} is missing")),
            other => BookError::damaged(other),
        })?;
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(BookError::damaged)?;
        let cut = bytes.len() > limit;
        bytes.truncate(limit);
        Ok((bytes, cut))
    }

    /// The file at `path` as text; one above `limit` is refused.
    fn text(&mut self, path: &str, limit: usize) -> Result<String, BookError> {
        match self.part(path, limit)? {
            (_, true) => Err(BookError::TooLarge("its table of contents is over 8 MiB")),
            (bytes, false) => Ok(decoded(&bytes, false)),
        }
    }
}

/// Bytes as text: by their byte-order mark, as UTF-8, or as what old files
/// are in.
fn decoded(bytes: &[u8], cut: bool) -> String {
    ext_preview_code::decode(bytes, cut).0
}

/// A reader for a picture's bytes, whatever its format.
pub(crate) fn picture(bytes: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
}

fn check(cancel: &CancelToken) -> Result<(), BookError> {
    if cancel.is_cancelled() {
        return Err(BookError::Cancelled);
    }
    Ok(())
}
