//! Fonts for the characters the interface's own fonts lack ([`crate::fonts`]):
//! a file named `日本語` reads as that and not as a row of boxes.
//!
//! No UI font has every script, and one that has Chinese is tens of
//! megabytes, so nothing of it is loaded until it is needed. [`Fallback`]
//! looks at the text a pass has drawn; for a character no font in use has it
//! asks the platform for the system's fonts, off the UI thread, and adds the
//! ones that have it after the others. Until then, for a moment, the boxes
//! show. A character is asked about once, so one that no font has costs one
//! search and not one a frame.
//!
//! This finds glyphs and nothing more: text that runs from right to left is
//! still drawn from left to right.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use ab_glyph::Font as _;
use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily, VariationCoords};
use egui::{FontData, FontDefinitions, FontFamily, Shape, ViewportId};
use platform::{FontFile, FontSource};

/// Asks for a frame of every window, from any thread.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// A font that has some of the characters that were missing.
struct Found {
    source: FontSource,
    data: FontData,
}

/// Where a search is.
#[derive(Default)]
enum Search {
    /// None runs.
    #[default]
    Idle,
    /// One runs.
    Running,
    /// One has ended with these fonts, which the next frame takes.
    Done(Vec<Found>),
}

/// Names the fonts for characters that are missing, the best first
/// ([`platform::SystemFonts::fallback_fonts`]).
pub(crate) type Offers = Arc<dyn Fn(&str) -> Vec<FontSource> + Send + Sync>;

/// How many families text is set in.
const FAMILY_COUNT: usize = 3;

/// The families text is set in; the icons have their own.
fn families() -> [FontFamily; FAMILY_COUNT] {
    [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name(crate::fonts::MEDIUM.into()),
    ]
}

/// The characters that were drawn in one family.
#[derive(Default)]
struct Drawn {
    seen: HashSet<char>,
    /// Those seen for the first time, to look for in the fonts in use and
    /// then to search a font for.
    fresh: String,
}

/// Watches the text that is drawn and adds the fonts it needs.
pub(crate) struct Fallback {
    offers: Offers,
    wake: Wake,
    /// The text of each of [`families`], and those.
    drawn: [Drawn; FAMILY_COUNT],
    families: [FontFamily; FAMILY_COUNT],
    search: Arc<Mutex<Search>>,
    /// The fonts added so far.
    added: Vec<FontSource>,
}

impl Fallback {
    pub(crate) fn new(offers: Offers, wake: Wake) -> Self {
        Self {
            offers,
            wake,
            drawn: Default::default(),
            families: families(),
            search: Arc::default(),
            added: Vec::new(),
        }
    }

    /// Notes the characters of `shape` that were not drawn before.
    fn look(&mut self, shape: &Shape) {
        match shape {
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.look(shape);
                }
            }
            Shape::Text(text) => {
                let job = &text.galley.job;
                if job.text.is_ascii() {
                    return;
                }
                for section in &job.sections {
                    let family = &section.format.font_id.family;
                    let Some(at) = self.families.iter().position(|f| f == family) else {
                        continue;
                    };
                    let drawn = &mut self.drawn[at];
                    let range = &section.byte_range;
                    let text = job.text.get(range.start.0..range.end.0);
                    for c in text.unwrap_or_default().chars() {
                        if !c.is_ascii() && drawn.seen.insert(c) && has_glyph(c) {
                            drawn.fresh.push(c);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Starts a search for what the fonts in use lack, one at a time.
    fn start(&mut self, ctx: &egui::Context) {
        if self.drawn.iter().all(|drawn| drawn.fresh.is_empty()) {
            return;
        }
        let mut search = self.search.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*search, Search::Idle) {
            return;
        }
        let fresh = self.drawn.each_mut().map(|d| std::mem::take(&mut d.fresh));
        let missing = ctx.fonts(|fonts| missing(fonts.definitions(), &fresh));
        if missing.is_empty() {
            return;
        }
        *search = Search::Running;
        drop(search);
        let offers = Arc::clone(&self.offers);
        let added = self.added.clone();
        let search = Arc::clone(&self.search);
        let wake = Arc::clone(&self.wake);
        runtime::handle().spawn_blocking(move || {
            let found = find(missing, &added, |missing| offers(missing));
            *search.lock().unwrap_or_else(PoisonError::into_inner) = Search::Done(found);
            wake();
        });
    }

    /// Adds the fonts a search has found, after every other.
    fn take(&mut self, ctx: &egui::Context) {
        let mut search = self.search.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*search, Search::Done(_)) {
            return;
        }
        let Search::Done(found) = std::mem::take(&mut *search) else {
            return;
        };
        drop(search);
        for Found { source, data } in found {
            tracing::debug!(family = %source.family, index = source.index, "fallback font");
            let name = format!("fallback-{}", self.added.len());
            let families = families()
                .map(|family| InsertFontFamily {
                    family,
                    priority: FontPriority::Lowest,
                })
                .to_vec();
            ctx.add_font(FontInsert::new(&name, data, families));
            self.added.push(source);
        }
    }
}

impl egui::Plugin for Fallback {
    fn debug_name(&self) -> &'static str {
        "font fallback"
    }

    /// New fonts are taken before the first window's pass begins, never
    /// between two windows of one frame: they replace the texture that the
    /// text laid out before them was drawn from.
    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id == ViewportId::ROOT {
            self.take(ctx);
        }
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        for clipped in &output.shapes {
            self.look(&clipped.shape);
        }
        self.start(ctx);
    }
}

/// Whether `c` is a character that fonts have a glyph for.
fn has_glyph(c: char) -> bool {
    let none = c.is_control()
        // Zero width and direction marks, which egui leaves out.
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}')
        || matches!(c, '\u{2060}'..='\u{206F}' | '\u{FEFF}')
        // The variation selectors: they choose a glyph and have none.
        || matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
        // The private use areas, where each font has its own.
        || matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}');
    !none
}

/// The characters of the texts, one for each of [`families`], that no font
/// of the text's family has, each once. egui's own `has_glyph` does not
/// tell: it answers no for every character of the font its box is in.
fn missing(fonts: &FontDefinitions, texts: &[String; FAMILY_COUNT]) -> String {
    let mut out = String::new();
    for (family, text) in families().iter().zip(texts) {
        if text.is_empty() {
            continue;
        }
        let names = fonts.families.get(family).into_iter().flatten();
        let faces: Vec<_> = names
            .filter_map(|name| fonts.font_data.get(name))
            .filter_map(|data| {
                ab_glyph::FontRef::try_from_slice_and_index(&data.font, data.index).ok()
            })
            .collect();
        for c in text.chars() {
            if faces.iter().all(|face| face.glyph_id(c).0 == 0) && !out.contains(c) {
                out.push(c);
            }
        }
    }
    out
}

/// Searches the fonts `offers` names for the characters of `missing`, those
/// of `added` left out, until every character has one or no font that is
/// offered has any.
fn find(
    mut missing: String,
    added: &[FontSource],
    offers: impl Fn(&str) -> Vec<FontSource>,
) -> Vec<Found> {
    let mut found = Vec::new();
    let mut tried = added.to_vec();
    loop {
        let before = found.len();
        for source in offers(&missing) {
            if tried.contains(&source) {
                continue;
            }
            tried.push(source.clone());
            let Some(file) = source.read() else {
                continue;
            };
            let left = less(&missing, &file);
            if left.len() == missing.len() {
                continue;
            }
            missing = left;
            found.push(Found {
                source,
                data: data_of(file),
            });
            if missing.is_empty() {
                return found;
            }
        }
        if found.len() == before {
            tracing::debug!(
                characters = missing.chars().count(),
                "no font of the system has them"
            );
            return found;
        }
    }
}

/// The characters of `missing` the font has no outline for: a font may map
/// a character to a bitmap or to a format that is not drawn here. All of
/// them when the file does not parse.
fn less(missing: &str, file: &FontFile) -> String {
    let Ok(font) = ab_glyph::FontRef::try_from_slice_and_index(&file.bytes, file.index) else {
        return missing.to_owned();
    };
    missing
        .chars()
        .filter(|c| {
            let glyph = font.glyph_id(*c);
            glyph.0 == 0 || !c.is_whitespace() && font.outline(glyph).is_none()
        })
        .collect()
}

/// The font as egui takes it, in its regular weight: a variable font may
/// have the thinnest as its default.
///
/// The bytes are given to egui for good. It would otherwise keep a second
/// copy of them, and copy them again whenever its texture fills up, which a
/// folder of Chinese names makes it do. A font is added once and stays until
/// Rick ends, so nothing is lost by it.
fn data_of(file: FontFile) -> FontData {
    let mut data = FontData {
        index: file.index,
        tweak: crate::fonts::tweak_of(&file),
        ..FontData::from_static(file.bytes.leak())
    };
    let weight = data
        .variation_axes()
        .into_iter()
        .find(|axis| axis.tag.as_ref() == b"wght");
    if let Some(axis) = weight {
        data.tweak.coords = VariationCoords::new([(b"wght", axis.range.clamp(400.0))]);
    }
    data
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A TrueType font whose every character of `text` is one square, or for
    /// `blank` a glyph with nothing in it.
    fn font(text: &str, blank: bool) -> Vec<u8> {
        let be16 =
            |values: &[u16]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };
        let be32 =
            |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };
        let mut chars: Vec<u32> = text.chars().map(u32::from).collect();
        chars.sort_unstable();
        // Format 12: one group a character, all of them one glyph.
        let count = u32::try_from(chars.len()).unwrap_or(0);
        let mut cmap = be16(&[0, 1, 3, 10, 0, 12, 12, 0]);
        cmap.extend(be32(&[16 + 12 * count, 0, count]));
        for c in chars {
            cmap.extend(be32(&[c, c, if blank { 2 } else { 1 }]));
        }
        // One contour of four points, on the curve, in 16-bit steps.
        let mut glyf = be16(&[1, 0, 0, 1000, 1000, 3, 0]);
        glyf.extend([1, 1, 1, 1]);
        glyf.extend(be16(&[0, 1000, 0, 64536, 0, 0, 1000, 0]));
        let end = u16::try_from(glyf.len()).unwrap_or(0) / 2;
        let head = be16(&[
            1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1000, 1000, 0,
            8, 2, 0, 0,
        ]);
        let hhea = be16(&[
            1, 0, 1000, 0, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 3,
        ]);
        let maxp = be16(&[1, 0, 3, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
        let tables: [(&[u8; 4], Vec<u8>); 7] = [
            (b"cmap", cmap),
            (b"glyf", glyf),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", be16(&[1000, 0, 1000, 0, 1000, 0])),
            (b"loca", be16(&[0, 0, end, end])),
            (b"maxp", maxp),
        ];
        let mut out = be16(&[1, 0, 7, 64, 2, 48]);
        let mut at = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, table) in &tables {
            let (offset, len) = (u32::try_from(at), u32::try_from(table.len()));
            out.extend(*tag);
            out.extend(be32(&[0, offset.unwrap_or(0), len.unwrap_or(0)]));
            body.extend(table);
            body.resize(body.len().next_multiple_of(4), 0);
            at = 12 + 16 * tables.len() + body.len();
        }
        out.extend(body);
        out
    }

    /// The fonts of a machine: files in a folder, all of them offered for
    /// whatever is missing, and how often they were asked for.
    struct Machine {
        dir: tempfile::TempDir,
        asked: AtomicUsize,
    }

    impl Machine {
        fn new(fonts: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            for (name, text) in fonts {
                std::fs::write(dir.path().join(name), font(text, false))
                    .unwrap_or_else(|e| panic!("{e}"));
            }
            Self {
                dir,
                asked: AtomicUsize::new(0),
            }
        }

        fn offers(&self, names: &[&str]) -> Vec<FontSource> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            names
                .iter()
                .map(|name| FontSource {
                    family: (*name).to_owned(),
                    path: self.dir.path().join(name),
                    index: 0,
                })
                .collect()
        }
    }

    fn families(found: &[Found]) -> Vec<&str> {
        found.iter().map(|f| f.source.family.as_str()).collect()
    }

    #[test]
    fn a_search_takes_only_the_fonts_that_have_something() {
        let machine = Machine::new(&[("latin", "abc"), ("kana", "日本ア"), ("all", "日本ア한")]);
        let offers = |names: &'static [&'static str]| {
            let machine = &machine;
            move |_: &str| machine.offers(names)
        };
        let all = offers(&["latin", "gone", "kana", "all"]);
        // The first that has it, and no more once nothing is missing.
        assert_eq!(families(&find("日ア".to_owned(), &[], all)), ["kana"]);
        assert_eq!(
            families(&find("日한".to_owned(), &[], all)),
            ["kana", "all"]
        );
        // One that is in use already is not read again.
        let used = machine.offers(&["kana"]);
        assert_eq!(families(&find("한".to_owned(), &used, all)), ["all"]);
        assert_eq!(families(&find("ไ".to_owned(), &[], all)), [""; 0]);
    }

    /// Draws `text` in both families until the fonts have settled.
    fn draw(ctx: &egui::Context, text: &str) {
        for _ in 0..40 {
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label(text);
                ui.monospace(text);
            });
            output.drop_without_applying_deltas();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A platform that offers the fonts of a [`Machine`].
    fn context(machine: &Arc<Machine>, names: &'static [&'static str]) -> egui::Context {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx, &platform::Fonts::default());
        let machine = Arc::clone(machine);
        ctx.add_plugin(Fallback::new(
            Arc::new(move |_: &str| machine.offers(names)),
            Arc::new(|| {}),
        ));
        ctx
    }

    #[test]
    fn a_name_in_another_script_gets_its_font_once_it_is_drawn() {
        let machine = Arc::new(Machine::new(&[("cjk", "日本語한")]));
        let ctx = context(&machine, &["cjk"]);
        let in_use = |ctx: &egui::Context| {
            let text = || "日本語한".to_owned();
            ctx.fonts(|fonts| missing(fonts.definitions(), &[text(), text(), text()]))
                .is_empty()
        };
        // What the fonts in use have starts nothing.
        draw(&ctx, "report.txt, Übersicht, отчёт, Αναφορά");
        assert_eq!(machine.asked.load(Ordering::Relaxed), 0);
        assert!(!in_use(&ctx));

        draw(&ctx, "日本語.txt");
        assert!(in_use(&ctx), "in every family");
        assert_eq!(machine.asked.load(Ordering::Relaxed), 1);
        // The next character of the same font needs no search.
        draw(&ctx, "한.txt");
        assert_eq!(machine.asked.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_character_no_font_has_is_searched_for_once() {
        let machine = Arc::new(Machine::new(&[("cjk", "日")]));
        let ctx = context(&machine, &["cjk"]);
        draw(&ctx, "ไทย");
        draw(&ctx, "ไทย and more ไทย");
        assert_eq!(machine.asked.load(Ordering::Relaxed), 1);
        // The marks that have no glyph anywhere are not looked for at all.
        draw(&ctx, "a\u{200B}b\u{FEFF}c\u{E123}\u{FE0F}");
        assert_eq!(machine.asked.load(Ordering::Relaxed), 1);
    }

    /// As a bitmap font looks to the interface: it maps the character and
    /// has nothing to draw for it.
    #[test]
    fn a_font_without_an_outline_does_not_help() {
        let file = |bytes: Vec<u8>| FontFile {
            family: "Test".to_owned(),
            bytes,
            index: 0,
            hinted: true,
        };
        assert_eq!(less("日本", &file(font("日", false))), "本");
        assert_eq!(less("日本", &file(font("日", true))), "日本");
        // Of a space there is nothing to draw.
        assert_eq!(less("\u{3000}", &file(font("\u{3000}", true))), "");
        assert_eq!(less("日", &file(b"not a font".to_vec())), "日");
    }
}
