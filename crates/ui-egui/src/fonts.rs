//! The interface's fonts (SPEC.md *Look and feel*, Typography): the
//! system's UI font for everything that is not code and its monospace font
//! for hashes, paths and code, ahead of egui's bundled fonts, which stay as
//! the fallback for glyphs the system fonts lack and for a system that
//! names none; and the Phosphor icon fonts. The scripts none of them has get
//! their fonts when a text needs them (`fallback`).
//!
//! The medium weight of the UI font is a family of its own ([`medium`]): the
//! system's file for it, or a variable UI font set to it. Where the UI font
//! has no medium weight the family is the regular one, never another font.
//!
//! egui looks a character up font by font in a family's order and takes
//! the first font that maps it. Two things follow. A system font file is
//! parsed once before it is handed to egui, so a file egui cannot read
//! keeps the bundled font instead of stopping the application. And the
//! icon font goes *first* in every family, because a system font may map
//! the private-use area the icons live in (Inter does, the patched "Nerd"
//! monospace fonts do) and would otherwise show its own glyphs in place of
//! the icons; for that to work the icon font must map no text, so its few
//! text characters (space, the hyphen, `a` to `z`, which Phosphor keeps for
//! typing an icon's name) are moved out of reach in Rick's copy of it
//! ([`icon_font`]).

use std::sync::{Arc, Mutex, PoisonError};

use egui::epaint::text::{FontTweak, VariationCoords};
use egui::{FontData, FontDefinitions, FontFamily, FontId};
use platform::{FontFile, Fonts};

use crate::icons;

/// The name the system's UI font is registered under.
pub const SYSTEM_UI: &str = "system-ui";
/// The name the system's monospace font is registered under.
pub const SYSTEM_MONO: &str = "system-mono";
/// The name the medium weight of the UI font is registered under, as a font
/// and as a family of its own.
pub const MEDIUM: &str = "system-ui-medium";
/// The name the Phosphor regular weight is registered under, as a font and
/// as a family of its own.
pub const PHOSPHOR: &str = "phosphor";

/// Installs the fonts on a context: the icons first, the system fonts where
/// they parse, egui's bundled fonts after them. Call it once per context.
pub fn install(ctx: &egui::Context, system: Fonts) {
    ctx.set_fonts(definitions(system));
}

/// The UI font in medium weight (specs/gui-look.md *Typography*) at `size`.
#[must_use]
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

/// For a test that draws on a context of its own: whether that context has
/// the fonts of [`install`]. The first time it installs them, and they are
/// there from the next frame on.
#[cfg(test)]
pub(crate) fn installed(ctx: &egui::Context) -> bool {
    let medium = FontFamily::Name(MEDIUM.into());
    let there = ctx.fonts(|fonts| fonts.definitions().families.contains_key(&medium));
    if !there {
        install(ctx, Fonts::default());
    }
    there
}

/// The font definitions [`install`] sets.
#[must_use]
pub fn definitions(system: Fonts) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (file, name, family) in [
        (system.ui, SYSTEM_UI, FontFamily::Proportional),
        (system.mono, SYSTEM_MONO, FontFamily::Monospace),
    ] {
        let Some(file) = file else {
            continue;
        };
        let (named, index) = (file.family.clone(), file.index);
        match data_of(file) {
            Some(data) => {
                fonts.font_data.insert(name.to_owned(), Arc::new(data));
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, name.to_owned());
                tracing::debug!(family = %named, index, "system font");
            }
            None => {
                tracing::warn!(
                    family = %named,
                    "the system font did not parse; the bundled font stays"
                );
            }
        }
    }
    // The medium weight goes before the regular one, whose place it takes
    // where there is none.
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    if let Some(data) = medium_of(fonts.font_data.get(SYSTEM_UI), system.medium) {
        fonts.font_data.insert(MEDIUM.to_owned(), Arc::new(data));
        family.insert(0, MEDIUM.to_owned());
    }
    fonts
        .families
        .insert(FontFamily::Name(MEDIUM.into()), family);
    let icon = icon_font(egui_phosphor::Variant::Regular.font_bytes());
    fonts
        .font_data
        .insert(PHOSPHOR.to_owned(), Arc::new(FontData::from_owned(icon)));
    for family in [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name(MEDIUM.into()),
    ] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, PHOSPHOR.to_owned());
    }
    fonts
        .families
        .insert(FontFamily::Name(PHOSPHOR.into()), vec![PHOSPHOR.to_owned()]);
    // The fill weight is its own family so a glyph can ask for it; nothing
    // sets that family on text, so its text mappings stay.
    egui_phosphor::add_font_bytes_as_family(
        &mut fonts,
        icons::FILL_FAMILY,
        egui_phosphor::Variant::Fill.font_bytes(),
    );
    // Both weights have the same code points, and the regular one leads the
    // proportional fonts the family is made from: the fill weight has to
    // come before it.
    if let Some(keys) = fonts
        .families
        .get_mut(&FontFamily::Name(icons::FILL_FAMILY.into()))
    {
        keys.retain(|key| key != icons::FILL_FAMILY);
        keys.insert(0, icons::FILL_FAMILY.to_owned());
    }
    fonts
}

/// A font file as egui takes it, once it parses as a font.
fn data_of(file: FontFile) -> Option<FontData> {
    ab_glyph::FontRef::try_from_slice_and_index(&file.bytes, file.index).ok()?;
    Some(FontData {
        index: file.index,
        tweak: tweak_of(&file),
        ..FontData::from_static(kept(file.bytes))
    })
}

/// The bytes for as long as Rick runs, which is how long it uses them. egui
/// copies a font that is not there for good for every weight of it and once
/// more for itself, and San Francisco has eight megabytes. The same bytes
/// are kept once, however many windows or tests ask for them.
fn kept(bytes: Vec<u8>) -> &'static [u8] {
    static KEPT: Mutex<Vec<&'static [u8]>> = Mutex::new(Vec::new());
    let mut all = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = all.iter().find(|kept| **kept == bytes) {
        return kept;
    }
    let kept: &'static [u8] = bytes.leak();
    all.push(kept);
    kept
}

/// How egui draws the font: without hinting where the system has none. It
/// would not look like the system's own text there, and it is slow: for a
/// font without instructions of its own, as San Francisco is, the whole
/// file is looked through again at every change of the size, which was most
/// of a start on macOS.
pub(crate) fn tweak_of(file: &FontFile) -> FontTweak {
    FontTweak {
        hinting: (!file.hinted).then_some(false),
        ..FontTweak::default()
    }
}

/// The medium weight of the system's UI font `ui`: its own file, or the UI
/// font itself where that is a variable one. Nothing where the UI font did
/// not parse: the text beside it is then in the bundled font.
fn medium_of(ui: Option<&Arc<FontData>>, file: Option<FontFile>) -> Option<FontData> {
    let ui = ui?;
    let own = file.and_then(data_of);
    let has_own = own.is_some();
    let mut data = own.unwrap_or_else(|| FontData::clone(ui));
    let weight = weight_axis(&data);
    if let Some(range) = &weight {
        data.tweak.coords = VariationCoords::new([(b"wght", range.clamp(MEDIUM_WEIGHT))]);
    }
    (has_own || weight.is_some()).then_some(data)
}

/// The weights a variable font has.
fn weight_axis(data: &FontData) -> Option<egui::emath::Rangef> {
    data.variation_axes()
        .into_iter()
        .find(|axis| axis.tag.as_ref() == b"wght")
        .map(|axis| axis.range)
}

/// What fonts call medium.
const MEDIUM_WEIGHT: f32 = 500.0;

/// The first code point of the private-use area the icons live in.
const PRIVATE_USE: u32 = 0xE000;
/// Where the text characters go: the surrogate block, which no `char` can
/// name, so a lookup never reaches them; below the private-use area, so the
/// table stays sorted.
const UNREACHABLE: u32 = 0xD800;
/// The size of that block.
const UNREACHABLE_LEN: u32 = 0x800;

/// The icon font with every character below the private-use area moved
/// into the surrogate block, so it maps no text and can sit first in a
/// family. The glyph ids do not change. Works on the `cmap` format 4
/// subtables Phosphor has; a font this cannot patch is returned as it is,
/// with a warning, and then shows its text characters as before.
#[must_use]
pub fn icon_font(source: &[u8]) -> Vec<u8> {
    let mut bytes = source.to_vec();
    match patch_cmap(&mut bytes) {
        Ok(()) => bytes,
        Err(what) => {
            tracing::warn!(
                what,
                "the icon font could not be patched; it keeps its text"
            );
            source.to_vec()
        }
    }
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *bytes.get(at)?,
        *bytes.get(at + 1)?,
        *bytes.get(at + 2)?,
        *bytes.get(at + 3)?,
    ]))
}

fn put16(bytes: &mut [u8], at: usize, value: u16) -> Option<()> {
    bytes
        .get_mut(at..at + 2)?
        .copy_from_slice(&value.to_be_bytes());
    Some(())
}

/// Moves the text segments of every `cmap` subtable; `Err` names what stood
/// in the way, with the bytes possibly half-patched, so the caller starts
/// over from the source.
fn patch_cmap(bytes: &mut [u8]) -> Result<(), &'static str> {
    let num_tables = be16(bytes, 4).ok_or("short header")? as usize;
    let mut cmap = None;
    for i in 0..num_tables {
        let record = 12 + 16 * i;
        if bytes.get(record..record + 4) == Some(b"cmap") {
            cmap = Some(be32(bytes, record + 8).ok_or("short directory")? as usize);
        }
    }
    let cmap = cmap.ok_or("no cmap table")?;
    let encodings = be16(bytes, cmap + 2).ok_or("short cmap")? as usize;
    let mut done: Vec<usize> = Vec::new();
    for i in 0..encodings {
        let offset = be32(bytes, cmap + 8 + 8 * i).ok_or("short cmap")? as usize;
        let subtable = cmap + offset;
        if done.contains(&subtable) {
            continue;
        }
        done.push(subtable);
        if be16(bytes, subtable).ok_or("short subtable")? != 4 {
            return Err("a cmap subtable format other than 4");
        }
        patch_format4(bytes, subtable)?;
    }
    Ok(())
}

/// Format 4: parallel arrays of segment end codes, start codes, deltas
/// and range offsets. Every segment that ends below the private-use area
/// (the sentinel segment at `0xFFFF` aside) moves into the surrogate
/// block, in order, keeping its length; a segment whose glyphs come from
/// its delta keeps its glyph ids by shifting the delta the other way.
fn patch_format4(bytes: &mut [u8], at: usize) -> Result<(), &'static str> {
    let seg_x2 = be16(bytes, at + 6).ok_or("short format 4")? as usize;
    let segments = seg_x2 / 2;
    let ends = at + 14;
    let starts = at + 16 + seg_x2;
    let deltas = at + 16 + 2 * seg_x2;
    let range_offsets = at + 16 + 3 * seg_x2;
    let mut cursor = UNREACHABLE;
    for k in 0..segments {
        let end = u32::from(be16(bytes, ends + 2 * k).ok_or("short format 4")?);
        let start = u32::from(be16(bytes, starts + 2 * k).ok_or("short format 4")?);
        if end >= PRIVATE_USE || end == 0xFFFF {
            continue;
        }
        let len = end.saturating_sub(start);
        if cursor + len >= UNREACHABLE + UNREACHABLE_LEN {
            return Err("more text than the surrogate block holds");
        }
        let new_start = cursor;
        cursor += len + 1;
        // The segment keeps its length and its glyphs: with a zero range
        // offset the glyph is `code + delta`, so the delta moves by the
        // same amount in the other direction.
        if be16(bytes, range_offsets + 2 * k).ok_or("short format 4")? == 0 {
            let delta = be16(bytes, deltas + 2 * k).ok_or("short format 4")?;
            // The arithmetic is modulo 2^16 by the format's definition.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let shift = (i64::from(start) - i64::from(new_start)) as u16;
            put16(bytes, deltas + 2 * k, delta.wrapping_add(shift)).ok_or("short format 4")?;
        }
        // The code points fit in u16: both are below 0xE000.
        #[allow(clippy::cast_possible_truncation)]
        {
            put16(bytes, starts + 2 * k, new_start as u16).ok_or("short format 4")?;
            put16(bytes, ends + 2 * k, (new_start + len) as u16).ok_or("short format 4")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::Font as _;

    fn file(bytes: &[u8]) -> FontFile {
        FontFile {
            family: "Test".to_owned(),
            bytes: bytes.to_vec(),
            index: 0,
            hinted: true,
        }
    }

    #[test]
    fn the_icon_font_keeps_its_icons_and_maps_no_text() {
        let source = egui_phosphor::Variant::Regular.font_bytes();
        let patched = icon_font(source);
        assert_ne!(patched, source, "something moved");
        let before = ab_glyph::FontRef::try_from_slice(source).unwrap_or_else(|e| panic!("{e}"));
        let after = ab_glyph::FontRef::try_from_slice(&patched).unwrap_or_else(|e| panic!("{e}"));
        for text in [' ', '-', 'a', 'm', 'z', 'A', '0'] {
            assert_eq!(after.glyph_id(text).0, 0, "{text:?} is no longer mapped");
        }
        for icon in [
            icons::BACK,
            icons::FOLDER,
            icons::MENU,
            icons::SEARCH,
            icons::TRASH,
            icons::CLOSE,
        ] {
            let c = icon.chars().next().unwrap_or_else(|| panic!("an icon"));
            assert_ne!(after.glyph_id(c).0, 0, "{c:?} still mapped");
            assert_eq!(
                after.glyph_id(c),
                before.glyph_id(c),
                "{c:?} keeps its glyph"
            );
        }
        assert_eq!(after.glyph_count(), before.glyph_count());
    }

    #[test]
    fn a_font_that_cannot_be_patched_is_returned_as_it_is() {
        assert_eq!(icon_font(b"not a font"), b"not a font");
        // A font with no cmap: the directory alone.
        let no_cmap = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(icon_font(&no_cmap), no_cmap);
    }

    #[test]
    fn without_system_fonts_the_icons_lead_and_the_bundled_fonts_follow() {
        let fonts = definitions(Fonts::default());
        assert_eq!(fonts.families[&FontFamily::Proportional][0], PHOSPHOR);
        assert_eq!(fonts.families[&FontFamily::Proportional][1], "Ubuntu-Light");
        assert_eq!(fonts.families[&FontFamily::Monospace][0], PHOSPHOR);
        assert_eq!(fonts.families[&FontFamily::Monospace][1], "Hack");
        assert!(!fonts.font_data.contains_key(SYSTEM_UI));
        assert!(
            fonts
                .families
                .contains_key(&FontFamily::Name(PHOSPHOR.into()))
        );
        // The regular weight has the same code points: behind it the fill
        // weight would never be drawn.
        let filled = &fonts.families[&FontFamily::Name(icons::FILL_FAMILY.into())];
        assert_eq!(filled[0], icons::FILL_FAMILY);
    }

    #[test]
    fn a_system_font_that_parses_goes_right_after_the_icons() {
        // Any real font file does; the fill icon font is one at hand.
        let real = egui_phosphor::Variant::Fill.font_bytes();
        let system = Fonts {
            ui: Some(file(real)),
            mono: Some(file(real)),
            ..Fonts::default()
        };
        let fonts = definitions(system.clone());
        let after = |family: FontFamily, name: &str| {
            fonts.families[&family]
                .iter()
                .position(|n| n == name)
                .is_some_and(|i| i > 1)
        };
        assert_eq!(fonts.families[&FontFamily::Proportional][0], PHOSPHOR);
        assert_eq!(fonts.families[&FontFamily::Proportional][1], SYSTEM_UI);
        assert!(
            after(FontFamily::Proportional, "Ubuntu-Light"),
            "the bundled font stays as fallback"
        );
        assert_eq!(fonts.families[&FontFamily::Monospace][0], PHOSPHOR);
        assert_eq!(fonts.families[&FontFamily::Monospace][1], SYSTEM_MONO);
        assert!(after(FontFamily::Monospace, "Hack"));
        assert_eq!(fonts.font_data[SYSTEM_UI].index, 0);
    }

    /// The families' fonts in their order: the medium weight before the
    /// regular one, and where there is none the same as the regular family.
    #[test]
    fn the_medium_weight_leads_a_family_of_its_own() {
        let medium_of =
            |fonts: &FontDefinitions| fonts.families[&FontFamily::Name(MEDIUM.into())].clone();
        let none = definitions(Fonts::default());
        assert_eq!(medium_of(&none), none.families[&FontFamily::Proportional]);

        let real = egui_phosphor::Variant::Fill.font_bytes();
        let system = Fonts {
            ui: Some(file(real)),
            ..Fonts::default()
        };
        // The UI font has no file for it and no weights to choose from.
        let none = definitions(system.clone());
        assert_eq!(medium_of(&none), none.families[&FontFamily::Proportional]);
        let broken = definitions(Fonts {
            medium: Some(file(b"not a font")),
            ..system.clone()
        });
        assert_eq!(medium_of(&broken), medium_of(&none));

        let medium = file(egui_phosphor::Variant::Regular.font_bytes());
        let fonts = definitions(Fonts {
            medium: Some(medium.clone()),
            ..system
        });
        assert_eq!(medium_of(&fonts)[..3], [PHOSPHOR, MEDIUM, SYSTEM_UI]);
        assert_eq!(*fonts.font_data[MEDIUM].font, *medium.bytes);
        assert!(!fonts.families[&FontFamily::Proportional].contains(&MEDIUM.to_owned()));

        // The UI font does not parse, and the text is in the bundled font:
        // the medium weight is not of another one.
        let system = Fonts {
            ui: Some(file(b"not a font")),
            medium: Some(medium),
            mono: None,
        };
        let fonts = definitions(system.clone());
        assert_eq!(medium_of(&fonts), fonts.families[&FontFamily::Proportional]);
    }

    /// Where the system hints nothing, neither weight is hinted; the icons
    /// and the bundled fonts, which no system names, stay as they are.
    #[test]
    fn a_font_the_system_does_not_hint_is_not_hinted() {
        let bytes = with_weight_axis(egui_phosphor::Variant::Fill.font_bytes());
        let hinting = |hinted: bool| {
            let font = FontFile {
                hinted,
                ..file(&bytes)
            };
            let fonts = definitions(Fonts {
                ui: Some(font.clone()),
                medium: None,
                mono: Some(font),
            });
            [SYSTEM_UI, MEDIUM, SYSTEM_MONO, PHOSPHOR, "Hack"]
                .map(|name| fonts.font_data[name].tweak.hinting)
        };
        assert_eq!(hinting(true), [None; 5]);
        let off = Some(false);
        assert_eq!(hinting(false), [off, off, off, None, None]);
    }

    /// A system font has megabytes, and egui copies bytes it is given to
    /// own for every font and once more for itself: the weights of a font,
    /// and a second look at the same file, share one copy that stays.
    #[test]
    fn the_bytes_of_a_system_font_are_kept_once() {
        let bytes = with_weight_axis(egui_phosphor::Variant::Fill.font_bytes());
        let system = Fonts {
            ui: Some(file(&bytes)),
            ..Fonts::default()
        };
        let kept = |fonts: &FontDefinitions, name: &str| match fonts.font_data[name].font {
            std::borrow::Cow::Borrowed(bytes) => bytes.as_ptr(),
            std::borrow::Cow::Owned(_) => panic!("{name} would be copied"),
        };
        let (first, second) = (definitions(system.clone()), definitions(system));
        let ui = kept(&first, SYSTEM_UI);
        assert_eq!(ui, kept(&first, MEDIUM));
        assert_eq!(ui, kept(&second, SYSTEM_UI));
    }

    /// A variable font has every weight in one file.
    #[test]
    fn a_variable_ui_font_is_set_to_the_medium_weight() {
        let bytes = with_weight_axis(egui_phosphor::Variant::Fill.font_bytes());
        let system = Fonts {
            ui: Some(file(&bytes)),
            ..Fonts::default()
        };
        let fonts = definitions(system.clone());
        let coords = |name: &str| fonts.font_data[name].tweak.coords.clone();
        assert_eq!(coords(MEDIUM), VariationCoords::new([(b"wght", 500.0)]));
        assert_eq!(coords(SYSTEM_UI), VariationCoords::default());
    }

    /// `font` with an `fvar` table that names the weights 100 to 900.
    fn with_weight_axis(font: &[u8]) -> Vec<u8> {
        let mut fvar: Vec<u8> = Vec::new();
        for value in [1u16, 0, 16, 2, 1, 20, 0, 8] {
            fvar.extend(value.to_be_bytes());
        }
        fvar.extend(b"wght");
        for value in [100u32, 400, 900] {
            fvar.extend((value << 16).to_be_bytes());
        }
        fvar.extend([0, 0, 1, 0]);
        // One more record in the directory, sorted by tag, which moves
        // every table by its 16 bytes.
        let tables = usize::from(be16(font, 4).unwrap_or(0));
        let end = 12 + 16 * tables;
        let shifted = |at: usize| be32(font, at).unwrap_or(0) + 16;
        let mut records: Vec<Vec<u8>> = (0..tables)
            .map(|i| {
                let at = 12 + 16 * i;
                let mut record = font[at..at + 16].to_vec();
                record[8..12].copy_from_slice(&shifted(at + 8).to_be_bytes());
                record
            })
            .collect();
        let mut body = font[end..].to_vec();
        body.resize(body.len().next_multiple_of(4), 0);
        let mut record = b"fvar".to_vec();
        record.extend([0; 4]);
        record.extend(
            u32::try_from(end + 16 + body.len())
                .unwrap_or(0)
                .to_be_bytes(),
        );
        record.extend(u32::try_from(fvar.len()).unwrap_or(0).to_be_bytes());
        records.push(record);
        records.sort();
        let mut out = font[..4].to_vec();
        out.extend(u16::try_from(tables + 1).unwrap_or(0).to_be_bytes());
        out.extend(&font[6..12]);
        out.extend(records.concat());
        out.extend(body);
        out.extend(fvar);
        out
    }

    #[test]
    fn a_file_that_does_not_parse_keeps_the_bundled_font() {
        let system = Fonts {
            ui: Some(file(b"\x00\x01\x00\x00 not a font at all")),
            ..Fonts::default()
        };
        let fonts = definitions(system.clone());
        assert_eq!(fonts.families[&FontFamily::Proportional][1], "Ubuntu-Light");
        assert!(!fonts.font_data.contains_key(SYSTEM_UI));
        // And a context takes them without complaint.
        let ctx = egui::Context::default();
        install(&ctx, system);
    }
}
