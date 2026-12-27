//! What a font says about itself: its names, its maker, its licence.

use ext::t;
use skrifa::raw::TableProvider as _;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider as _, Tag};

/// The most characters shown of one of the font's texts; a licence can be
/// as long as a book.
const MAX_TEXT: usize = 300;

/// The most axes of a variable font that are named.
const MAX_AXES: usize = 16;

/// The kind of outlines a font has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curves {
    /// Quadratic ones, as in most `.ttf` files.
    TrueType,
    /// Cubic ones, as in most `.otf` files.
    PostScript,
}

/// What a font says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The family, *Inter*.
    pub family: Option<String>,
    /// The style within the family, *Medium Italic*.
    pub style: Option<String>,
    /// The version, without the word.
    pub version: Option<String>,
    /// How many glyphs it has.
    pub glyphs: u16,
    /// The kind of its outlines; `None` for a font of pictures.
    pub outlines: Option<Curves>,
    /// What can be varied, *Weight 100 to 900*.
    pub axes: Vec<String>,
    /// Who drew it.
    pub designer: Option<String>,
    /// The licence, or where it can be read.
    pub licence: Option<String>,
    /// Whether a document may carry the font inside.
    pub embedding: Option<String>,
}

impl Facts {
    /// What `font` says about itself.
    #[must_use]
    pub fn of(font: &FontRef<'_>) -> Self {
        let has = |tag: &[u8; 4]| font.table_data(Tag::new(tag)).is_some();
        let version =
            text(font, StringId::VERSION_STRING).map(|version| match version.split_at_checked(8) {
                Some((word, number)) if word.eq_ignore_ascii_case("version ") => {
                    number.trim_start().to_owned()
                }
                _ => version,
            });
        Self {
            family: text(font, StringId::TYPOGRAPHIC_FAMILY_NAME)
                .or_else(|| text(font, StringId::FAMILY_NAME)),
            style: text(font, StringId::TYPOGRAPHIC_SUBFAMILY_NAME)
                .or_else(|| text(font, StringId::SUBFAMILY_NAME)),
            version,
            glyphs: font.maxp().map_or(0, |maxp| maxp.num_glyphs()),
            outlines: if has(b"glyf") {
                Some(Curves::TrueType)
            } else if has(b"CFF ") || has(b"CFF2") {
                Some(Curves::PostScript)
            } else {
                None
            },
            axes: axes(font),
            designer: text(font, StringId::DESIGNER),
            licence: text(font, StringId::LICENSE_DESCRIPTION)
                .or_else(|| text(font, StringId::LICENSE_URL)),
            embedding: font.os2().ok().map(|os2| embedding(os2.fs_type())),
        }
    }

    /// The family and the style, *Inter Medium*.
    #[must_use]
    pub fn name(&self) -> String {
        match (&self.family, &self.style) {
            (Some(family), Some(style)) => format!("{family} {style}"),
            (Some(name), None) | (None, Some(name)) => name.clone(),
            (None, None) => t!("preview-font-unnamed"),
        }
    }
}

/// The names `font` goes by, the English one first and then those in other
/// languages, for a font that cannot write its English one.
pub(crate) fn names(font: &FontRef<'_>) -> Vec<String> {
    let mut names = Vec::new();
    let facts = Facts::of(font);
    if facts.family.is_some() {
        names.push(facts.name());
    }
    for id in [StringId::FULL_NAME, StringId::FAMILY_NAME] {
        for name in font.localized_strings(id).take(64) {
            if let Some(name) = tidy(name.chars())
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
    }
    names
}

/// The text `id` of `font`, in English where it has it.
fn text(font: &FontRef<'_>, id: StringId) -> Option<String> {
    tidy(font.localized_strings(id).english_or_first()?.chars())
}

/// A text on one line, cut to [`MAX_TEXT`]; `None` when nothing is left.
fn tidy(chars: impl Iterator<Item = char>) -> Option<String> {
    let mut text = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in chars {
        if c.is_whitespace() || c.is_control() {
            gap = true;
            continue;
        }
        if count == MAX_TEXT {
            text.push('…');
            break;
        }
        if std::mem::take(&mut gap) && !text.is_empty() {
            text.push(' ');
        }
        text.push(c);
        count += 1;
    }
    (!text.is_empty()).then_some(text)
}

/// The axes of a variable font that are not hidden: *Weight 100 to 900*.
fn axes(font: &FontRef<'_>) -> Vec<String> {
    let axes = font.axes();
    let mut shown: Vec<String> = Vec::new();
    let mut more = 0;
    for axis in axes.iter().filter(|axis| !axis.is_hidden()) {
        if shown.len() == MAX_AXES {
            more += 1;
            continue;
        }
        let name = text(font, axis.name_id()).unwrap_or_else(|| axis.tag().to_string());
        shown.push(t!(
            "preview-font-axis",
            name = name,
            from = rounded(axis.min_value()).to_string(),
            to = rounded(axis.max_value()).to_string()
        ));
    }
    if more > 0 {
        shown.push(t!("preview-font-more", count = more));
    }
    shown
}

/// `value` with two decimals at most: a font keeps it as a binary fraction,
/// where 0.48 is 0.47999573.
fn rounded(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

/// What the bits of `fsType` allow. A font that sets several means the
/// one that allows most; one bit takes the outlines out of it.
fn embedding(bits: u16) -> String {
    match bits & 0xf {
        2 => t!("preview-font-embedding-ask"),
        _ if bits & 0x200 != 0 => t!("preview-font-embedding-bitmaps"),
        0 => t!("preview-font-embedding-all"),
        bits if bits & 8 != 0 => t!("preview-font-embedding-edit"),
        bits if bits & 4 != 0 => t!("preview-font-embedding-view"),
        _ => t!("preview-font-embedding-ask"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_one_line_and_not_longer_than_the_card_can_show() {
        assert_eq!(
            tidy("  A\r\n licence\u{0} text ".chars()).as_deref(),
            Some("A licence text")
        );
        assert_eq!(tidy(" \n\u{0}".chars()), None);
        let long = tidy(std::iter::repeat_n('x', 5000)).unwrap_or_default();
        assert_eq!(long.chars().count(), MAX_TEXT + 1);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn the_embedding_bit_that_allows_most_counts() {
        ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
        assert_eq!(embedding(0), "Allowed");
        assert_eq!(embedding(2), "Not allowed without permission");
        assert_eq!(embedding(4), "Allowed for viewing and printing");
        assert_eq!(embedding(2 | 8), "Allowed, the document may be edited");
        // No subsets: says nothing about embedding as such.
        assert_eq!(embedding(0x100), "Allowed");
        assert_eq!(embedding(0x200), "Allowed for its bitmaps only");
        assert_eq!(embedding(0x208), "Allowed for its bitmaps only");
    }

    #[test]
    fn the_ends_of_an_axis_are_round_numbers() {
        assert_eq!(rounded(31_457.0 / 65_536.0).to_string(), "0.48");
        assert_eq!(rounded(209_715.0 / 65_536.0).to_string(), "3.2");
        assert_eq!(rounded(900.0).to_string(), "900");
    }
}
