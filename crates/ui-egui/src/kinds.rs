//! The kinds of file the *File types* submenu of the view options sorts
//! the types of a folder into (specs/gui-main-area.md *File types*). They
//! are for that filter alone: *Group by* Type and the Type column keep the
//! types as they are.

use std::collections::{BTreeMap, BTreeSet};

use ext::t;

use crate::icons;

/// A kind of file, in the order of the submenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Folders,
    Images,
    Documents,
    Audio,
    Video,
    Archives,
    Programs,
    Code,
    Other,
}

const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "avif", "svg",
    // The raw formats of cameras.
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "iiq", "kdc", "mrw", "nef", "nrw",
    "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];
const DOCUMENTS: &[&str] = &[
    "pdf", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "csv", "tsv", "ppt", "pptx", "odp",
    "txt", "log", "md", "markdown", "epub",
];
const AUDIO: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "opus"];
const VIDEO: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "m4v"];
const ARCHIVES: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "bz2", "xz", "zst", "tgz", "iso", "img", "dmg",
];
const PROGRAMS: &[&str] = &[
    "appimage", "deb", "rpm", "flatpak", "run", "sh", "exe", "msi", "bat", "cmd", "ps1",
];

impl Kind {
    /// The kind of the type `type_name`, as [`model::type_of`] names it.
    pub(crate) fn of(type_name: &str) -> Self {
        if type_name == model::FOLDER_TYPE {
            return Self::Folders;
        }
        let extension = type_name.to_lowercase();
        let extension = extension.as_str();
        [
            (Self::Images, IMAGES),
            (Self::Documents, DOCUMENTS),
            (Self::Audio, AUDIO),
            (Self::Video, VIDEO),
            (Self::Archives, ARCHIVES),
            (Self::Programs, PROGRAMS),
        ]
        .into_iter()
        .find(|(_, types)| types.contains(&extension))
        .map_or_else(
            || {
                if icons::is_code(extension) {
                    Self::Code
                } else {
                    Self::Other
                }
            },
            |(kind, _)| kind,
        )
    }

    /// Its name in the submenu.
    pub(crate) fn name(self) -> String {
        match self {
            Self::Folders => t!("pane-type-folders"),
            Self::Images => t!("kind-images"),
            Self::Documents => t!("kind-documents"),
            Self::Audio => t!("kind-audio"),
            Self::Video => t!("kind-video"),
            Self::Archives => t!("kind-archives"),
            Self::Programs => t!("kind-programs"),
            Self::Code => t!("kind-code"),
            Self::Other => t!("kind-other"),
        }
    }

    /// Its icon.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Folders => icons::FOLDER,
            Self::Images => icons::KIND_IMAGE,
            Self::Documents => icons::KIND_TEXT,
            Self::Audio => icons::KIND_AUDIO,
            Self::Video => icons::KIND_VIDEO,
            Self::Archives => icons::KIND_ARCHIVE,
            Self::Programs => icons::OPEN_WITH,
            Self::Code => icons::KIND_CODE,
            Self::Other => icons::FILE,
        }
    }
}

/// How many of a kind's types the filter shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ticked {
    None,
    Some,
    All,
}

/// A kind with files in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Present {
    pub(crate) kind: Kind,
    /// Its types there with the number of entries of each, the most
    /// frequent first.
    pub(crate) types: Vec<(String, usize)>,
}

impl Present {
    /// The number of its entries.
    pub(crate) fn count(&self) -> usize {
        self.types.iter().map(|(_, count)| count).sum()
    }

    /// How many of its types are in `filter`.
    pub(crate) fn ticked(&self, filter: &BTreeSet<String>) -> Ticked {
        let on = self.types.iter().filter(|(t, _)| filter.contains(t));
        match on.count() {
            0 => Ticked::None,
            n if n == self.types.len() => Ticked::All,
            _ => Ticked::Some,
        }
    }
}

/// The kinds among the types of a folder, `counts`, in their order.
pub(crate) fn present(counts: &BTreeMap<String, usize>) -> Vec<Present> {
    let mut kinds: BTreeMap<Kind, Vec<(String, usize)>> = BTreeMap::new();
    for (name, count) in counts {
        let types = kinds.entry(Kind::of(name)).or_default();
        types.push((name.clone(), *count));
    }
    kinds
        .into_iter()
        .map(|(kind, mut types)| {
            // The map gave them by name, which stays the order of equals.
            types.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            Present { kind, types }
        })
        .collect()
}

/// What `filter` lists in words: *Images, XLSX*, a kind by its name while
/// all of its types are ticked and else the types that are.
pub(crate) fn in_words(present: &[Present], filter: &BTreeSet<String>) -> String {
    let mut words = Vec::new();
    for kind in present {
        if kind.ticked(filter) == Ticked::All {
            words.push(kind.kind.name());
            continue;
        }
        let on = kind.types.iter().filter(|(t, _)| filter.contains(t));
        words.extend(on.map(|(t, _)| crate::format::type_label(t.clone())));
    }
    // A type whose last file has gone is still filtered by.
    let gone = filter
        .iter()
        .filter(|t| !present.iter().any(|p| p.types.iter().any(|(o, _)| o == *t)));
    words.extend(gone.map(|t| crate::format::type_label(t.clone())));
    words.join(", ")
}

/// `filter` after a click on `types`, all of one kind or a single one:
/// they are ticked, or taken out where they all were. What is no longer in
/// the folder leaves the filter with it. Empty once nothing is ticked.
pub(crate) fn clicked(
    present: &[Present],
    filter: &BTreeSet<String>,
    types: &[(String, usize)],
) -> BTreeSet<String> {
    let mut filter: BTreeSet<String> = present
        .iter()
        .flat_map(|kind| &kind.types)
        .filter(|(t, _)| filter.contains(t))
        .map(|(t, _)| t.clone())
        .collect();
    let all_on = types.iter().all(|(t, _)| filter.contains(t));
    for (name, _) in types {
        if all_on {
            filter.remove(name);
        } else {
            filter.insert(name.clone());
        }
    }
    filter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(of: &[(&str, usize)]) -> BTreeMap<String, usize> {
        of.iter().map(|(t, n)| ((*t).to_owned(), *n)).collect()
    }

    fn filter(of: &[&str]) -> BTreeSet<String> {
        of.iter().map(|t| (*t).to_owned()).collect()
    }

    /// One type of every line of the table, whatever icon it is drawn
    /// with, and what no line names.
    #[test]
    fn every_type_is_of_the_kind_the_table_gives_it() {
        for (kind, types) in [
            (Kind::Folders, &["Folder"][..]),
            (Kind::Images, &["PNG", "SVG", "CR2", "DNG"]),
            (Kind::Documents, &["PDF", "CSV", "MD", "EPUB"]),
            (Kind::Audio, &["MP3", "OPUS"]),
            (Kind::Video, &["MP4", "WEBM"]),
            (Kind::Archives, &["ZIP", "TGZ", "ISO"]),
            (Kind::Programs, &["APPIMAGE", "SH", "EXE"]),
            (Kind::Code, &["RS", "JSON", "TOML", "HTML", "SQL", "CPP"]),
            (Kind::Other, &["File", "Link", "BLEND", "FOLDER"]),
        ] {
            for name in types {
                assert_eq!(Kind::of(name), kind, "{name}");
            }
        }
    }

    #[test]
    fn the_kinds_stand_in_their_order_and_their_types_by_number() {
        let kinds = present(&counts(&[
            ("RS", 1),
            ("JPG", 2),
            ("Folder", 3),
            ("PNG", 7),
            ("GIF", 2),
        ]));
        let names: Vec<Kind> = kinds.iter().map(|k| k.kind).collect();
        assert_eq!(names, [Kind::Folders, Kind::Images, Kind::Code]);
        let types: Vec<&str> = kinds[1].types.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(types, ["PNG", "GIF", "JPG"]);
        assert_eq!(kinds[1].count(), 11);
    }

    /// A click on a kind ticks what is missing of it and only takes it out
    /// when all of it was ticked; the last tick gone is no filter.
    #[test]
    fn a_click_on_a_kind_ticks_the_rest_of_it() {
        let kinds = present(&counts(&[("PNG", 2), ("JPG", 1), ("XLSX", 1), ("PDF", 4)]));
        let images = &kinds[0];
        let some = filter(&["JPG", "XLSX"]);
        assert_eq!(images.ticked(&some), Ticked::Some);
        assert_eq!(in_words(&kinds, &some), "JPG, XLSX");
        let all = clicked(&kinds, &some, &images.types);
        assert_eq!(all, filter(&["JPG", "PNG", "XLSX"]));
        assert_eq!(images.ticked(&all), Ticked::All);
        let none = clicked(&kinds, &filter(&["JPG", "PNG"]), &images.types);
        assert!(none.is_empty(), "{none:?}");
        // A type that is gone from the folder keeps no filter alive.
        let gone = filter(&["GIF", "JPG"]);
        assert_eq!(in_words(&kinds, &gone), "JPG, GIF");
        assert!(clicked(&kinds, &gone, &images.types[1..]).is_empty());
    }
}
