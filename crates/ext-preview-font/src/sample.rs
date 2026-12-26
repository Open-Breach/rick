//! The picture a font is shown as: its name, the alphabet, the digits, the
//! punctuation and one sentence at several sizes, or the characters it has
//! where it has no Latin letters; and *Aa* for the Icons view.

use skrifa::{FontRef, GlyphId};
use tiny_skia::{FillRule, Mask, Rect, Transform};

use crate::error::FontError;
use crate::facts;
use crate::outlines::{Outline, Outlines};

const CAPITALS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const SMALL: &str = "abcdefghijklmnopqrstuvwxyz";
const DIGITS: &str = "0123456789";
const PUNCTUATION: &str = ".,:;!?…'\"“”-–()[]{}/\\&@#%*+=$€£";

/// The sentence for a font that lacks a letter of the translated one.
const ENGLISH: &str = "The quick brown fox jumps over the lazy dog";

/// Sizes and distances, in points.
const PADDING: f32 = 20.0;
const TITLE: f32 = 32.0;
const SMALLEST_TITLE: f32 = 14.0;
const ALPHABET: f32 = 22.0;
const SENTENCES: [f32; 7] = [12.0, 16.0, 20.0, 28.0, 40.0, 56.0, 72.0];
const GAP: f32 = 14.0;
const CELL: f32 = 48.0;
const CHARACTER: f32 = 28.0;

/// The characters a font without Latin letters is shown with, at most.
const MOST_CHARACTERS: usize = 600;

/// The most work the filling of a sample may be ([`Outline::work`]), a
/// good second. An ordinary one is a hundredth of it; the glyphs an ornate
/// one has beyond it are left out.
const MOST_FILLED: f32 = 100_000_000.0;

/// The same for a thumbnail, of which a folder has many.
const MOST_FILLED_THUMBNAIL: f32 = 10_000_000.0;

/// How strong the line under the name is, of 255.
const RULE: u8 = 48;

/// The share of its square the letters of a thumbnail take.
const THUMBNAIL: f32 = 0.7;

/// The space a sample is drawn into, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    /// The width.
    pub width: u32,
    /// The height; `None` for as much as the sample needs.
    pub height: Option<u32>,
    /// Pixels per point.
    pub scale: f32,
}

/// How much of each pixel the drawing covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// A byte per pixel, row by row.
    pub data: Vec<u8>,
}

/// The most pixels a sample is high when it takes what it needs.
const MAX_HEIGHT: f32 = 8192.0;

/// The sample of `font`, with `sentence` in the language of the interface.
///
/// # Errors
///
/// Fails for a font without a single outline.
pub fn sample(font: &FontRef<'_>, sentence: &str, space: Space) -> Result<Coverage, FontError> {
    let mut outlines = Outlines::new(font);
    lay_out(&mut outlines, font, sentence, space)?.draw(&mut outlines)
}

/// Where the glyphs of the sample go.
fn lay_out(
    outlines: &mut Outlines<'_>,
    font: &FontRef<'_>,
    sentence: &str,
    space: Space,
) -> Result<Page, FontError> {
    let mut page = Page::new(space);
    let latin = has_letters(outlines);
    let characters = if latin {
        Vec::new()
    } else {
        outlines.characters(MOST_CHARACTERS)
    };
    if !latin && characters.is_empty() {
        return Err(nothing(outlines));
    }
    title(outlines, &mut page, font);
    if latin {
        letters(outlines, &mut page, sentence);
    } else {
        grid(outlines, &mut page, &characters);
    }
    Ok(page)
}

/// The two letters a font is recognised by, *Aa*, in a square of `side`
/// pixels; the first characters it has where it lacks those.
///
/// # Errors
///
/// Fails for a font without a single outline.
pub fn thumbnail(font: &FontRef<'_>, side: u32) -> Result<Coverage, FontError> {
    let mut outlines = Outlines::new(font);
    let text = if !outlines.is_symbol() && outlines.draws_all("Aa") {
        vec!['A', 'a']
    } else {
        outlines.characters(2)
    };
    let mut glyphs = Vec::new();
    let mut x = 0.0;
    let mut area: Option<Rect> = None;
    // At a size of one, scaled to the square below.
    for c in text {
        if let Some(glyph) = outlines.glyph(c)
            && let Some(outline) = outlines.outline(glyph)
        {
            let place = Transform::from_translate(x / outlines.scale(1.0), 0.0);
            if let Some(bounds) = outline.path.bounds().transform(place) {
                area = Some(match area {
                    Some(area) => join(area, bounds).unwrap_or(area),
                    None => bounds,
                });
            }
            glyphs.push((outline, place));
        }
        x += outlines.advance(c, 1.0);
    }
    let area = area.ok_or_else(|| nothing(&outlines))?;
    let side = side.clamp(1, 4096);
    // Pixels, which an f32 counts exactly up to 16 million.
    #[allow(clippy::cast_precision_loss)]
    let width = side as f32;
    let scale = width * THUMBNAIL / area.width().max(area.height()).max(1.0);
    let centre = Transform::from_translate(
        -(area.left() + area.width() / 2.0),
        -(area.top() + area.height() / 2.0),
    )
    .post_scale(scale, scale)
    .post_translate(width / 2.0, width / 2.0);
    let mut canvas = Canvas::new(side, side, MOST_FILLED_THUMBNAIL)?;
    for (outline, place) in glyphs {
        canvas.fill(&outline, place.post_concat(centre));
    }
    Ok(canvas.coverage())
}

/// Why there is nothing to show.
fn nothing(outlines: &Outlines<'_>) -> FontError {
    if outlines.has_outlines() && !outlines.has_characters() {
        FontError::NoCharacters
    } else {
        FontError::NoOutlines
    }
}

/// The smallest rectangle around both.
fn join(a: Rect, b: Rect) -> Option<Rect> {
    Rect::from_ltrb(
        a.left().min(b.left()),
        a.top().min(b.top()),
        a.right().max(b.right()),
        a.bottom().max(b.bottom()),
    )
}

/// Whether the font has the Latin alphabet, or most of it: the capitals or
/// the small letters.
fn has_letters(outlines: &mut Outlines<'_>) -> bool {
    !outlines.is_symbol()
        && [CAPITALS, SMALL]
            .iter()
            .any(|letters| outlines.drawable(letters).len() > letters.len() / 2)
}

/// The name of the font in its own letters, and a line under it. A font
/// that cannot write any of its names has none: *File info* names it. So
/// has one that would have to be written from right to left.
fn title(outlines: &mut Outlines<'_>, page: &mut Page, font: &FontRef<'_>) {
    if outlines.is_symbol() {
        return;
    }
    let Some(name) = facts::names(font)
        .into_iter()
        .find(|name| !name.chars().any(is_right_to_left) && outlines.draws_all(name))
    else {
        return;
    };
    let wide = width(outlines, &name, TITLE);
    // Half a point less, or rounding could make it wider than the page.
    let size = (TITLE * (page.text_width() - 0.5) / wide.max(1.0)).clamp(SMALLEST_TITLE, TITLE);
    page.text(outlines, &name, size, Break::Words);
    page.rule();
}

/// Whether `c` belongs to a script that is written from right to left, such
/// as Hebrew and Arabic.
fn is_right_to_left(c: char) -> bool {
    matches!(
        u32::from(c),
        0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x1_0800..=0x1_0fff | 0x1_e800..=0x1_efff
    )
}

/// The alphabet, the digits, the punctuation, and the sentence from small
/// to large, as far as there is space.
fn letters(outlines: &mut Outlines<'_>, page: &mut Page, sentence: &str) {
    for line in [CAPITALS, SMALL, DIGITS, PUNCTUATION] {
        let line = outlines.drawable(line);
        page.text(outlines, &line, ALPHABET, Break::Anywhere);
    }
    page.gap();
    let sentence = [
        sentence.to_owned(),
        ENGLISH.to_owned(),
        ENGLISH.to_uppercase(),
        ENGLISH.to_lowercase(),
    ]
    .into_iter()
    .find(|sentence| outlines.draws_all(sentence));
    if let Some(sentence) = sentence {
        for size in SENTENCES {
            if !page.text(outlines, &sentence, size, Break::Words) {
                break;
            }
        }
    }
}

/// `characters`, each in the middle of a square, as many as there is space
/// for.
fn grid(outlines: &mut Outlines<'_>, page: &mut Page, characters: &[char]) {
    // At least one, and no more than are drawn anyway.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let columns = ((page.text_width() / CELL) as usize).clamp(1, MOST_CHARACTERS);
    for row in characters.chunks(columns) {
        if !page.fits(CELL) {
            break;
        }
        let mut x = PADDING;
        for c in row {
            if let Some(glyph) = outlines.glyph(*c)
                && let Some(outline) = outlines.outline(glyph)
            {
                let bounds = outline.path.bounds();
                let largest = bounds.width().max(bounds.height());
                // An ornament larger than the font's size stays in its square.
                let size = CHARACTER
                    .min(CHARACTER * CELL * 0.85 / (largest * outlines.scale(CHARACTER)).max(1.0));
                let scale = outlines.scale(size);
                page.glyphs.push(Placed {
                    glyph,
                    size,
                    x: x + CELL / 2.0 - (bounds.left() + bounds.width() / 2.0) * scale,
                    y: page.y + CELL / 2.0 - (bounds.top() + bounds.height() / 2.0) * scale,
                });
            }
            x += CELL;
        }
        page.y += CELL;
    }
}

/// How wide `text` is at `size`.
fn width(outlines: &Outlines<'_>, text: &str, size: f32) -> f32 {
    text.chars().map(|c| outlines.advance(c, size)).sum()
}

/// What is drawn on, and how much work may go into it yet.
struct Canvas {
    mask: Mask,
    left: f32,
}

impl Canvas {
    fn new(width: u32, height: u32, left: f32) -> Result<Self, FontError> {
        let mask =
            Mask::new(width, height).ok_or(FontError::TooLarge("preview-font-reason-picture"))?;
        Ok(Self { mask, left })
    }

    /// Fills `outline`, unless that is too much work.
    fn fill(&mut self, outline: &Outline, place: Transform) {
        let work = outline.work(place.sy.abs(), self.mask.height());
        if work <= self.left {
            self.left -= work;
            self.mask
                .fill_path(&outline.path, FillRule::Winding, true, place);
        }
    }

    fn coverage(self) -> Coverage {
        Coverage {
            width: self.mask.width(),
            height: self.mask.height(),
            data: self.mask.take(),
        }
    }
}

/// Where a line may end.
#[derive(Clone, Copy, PartialEq)]
enum Break {
    /// Between words, and within one that is wider than the page.
    Words,
    /// After any character.
    Anywhere,
}

/// A glyph and where its origin goes, in points.
struct Placed {
    glyph: GlyphId,
    size: f32,
    x: f32,
    y: f32,
}

/// What is laid out so far, in points from the top left corner.
struct Page {
    space: Space,
    width: f32,
    /// The lowest point the sample may reach.
    bottom: f32,
    /// Where the next line starts.
    y: f32,
    glyphs: Vec<Placed>,
    rules: Vec<f32>,
}

impl Page {
    // Pixels, which an f32 counts exactly up to 16 million.
    #[allow(clippy::cast_precision_loss)]
    fn new(space: Space) -> Self {
        let height = space.height.map_or(MAX_HEIGHT, |height| height as f32);
        Self {
            space,
            width: space.width as f32 / space.scale,
            bottom: height / space.scale,
            y: PADDING,
            glyphs: Vec::new(),
            rules: Vec::new(),
        }
    }

    /// How wide a line may be.
    fn text_width(&self) -> f32 {
        (self.width - 2.0 * PADDING).max(1.0)
    }

    /// Whether `height` more fit. The first line always does, cut off.
    fn fits(&self, height: f32) -> bool {
        self.glyphs.is_empty() || self.y + height <= self.bottom
    }

    fn gap(&mut self) {
        self.y += GAP;
    }

    /// A thin line across the page.
    fn rule(&mut self) {
        self.y += GAP / 2.0;
        self.rules.push(self.y);
        self.y += GAP;
    }

    /// Lays out `text`, in as many lines as it takes; `false` when there
    /// was no space for all of it.
    fn text(&mut self, outlines: &Outlines<'_>, text: &str, size: f32, at: Break) -> bool {
        let mut rest: Vec<char> = text.chars().collect();
        while !rest.is_empty() {
            if !self.fits(outlines.line_height(size)) {
                return false;
            }
            let end = self.line_end(outlines, &rest, size, at);
            let baseline = self.y + outlines.ascent(size);
            let mut x = PADDING;
            for c in rest.drain(..end) {
                if let Some(glyph) = outlines.glyph(c) {
                    self.glyphs.push(Placed {
                        glyph,
                        size,
                        x,
                        y: baseline,
                    });
                }
                x += outlines.advance(c, size);
            }
            // The space a line was broken at is not on the next one.
            let spaces = rest.iter().take_while(|c| c.is_whitespace()).count();
            rest.drain(..spaces);
            self.y += outlines.line_height(size);
        }
        true
    }

    /// How many of `text`'s characters go on one line, at least one.
    fn line_end(&self, outlines: &Outlines<'_>, text: &[char], size: f32, at: Break) -> usize {
        let mut x = 0.0;
        let mut word = None;
        for (index, c) in text.iter().enumerate() {
            if c.is_whitespace() {
                word = Some(index);
            }
            x += outlines.advance(*c, size);
            if x > self.text_width() && !c.is_whitespace() {
                return match (at, word) {
                    (Break::Words, Some(word)) if word > 0 => word,
                    _ => index.max(1),
                };
            }
        }
        text.len()
    }

    /// Draws what is laid out.
    fn draw(self, outlines: &mut Outlines<'_>) -> Result<Coverage, FontError> {
        let width = self.space.width.max(1);
        // Between one pixel and `MAX_HEIGHT`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let height = self.space.height.unwrap_or_else(|| {
            ((self.y + PADDING) * self.space.scale).clamp(1.0, MAX_HEIGHT) as u32
        });
        let mut canvas = Canvas::new(width, height.max(1), MOST_FILLED)?;
        for y in &self.rules {
            // Whole pixels, so that the line is as thin as it can be.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (row, edge) = (
                (y * self.space.scale) as usize,
                (PADDING * self.space.scale) as usize,
            );
            let width = width as usize;
            let row = row * width;
            if let Some(line) = canvas
                .mask
                .data_mut()
                .get_mut(row + edge..(row + width).saturating_sub(edge))
            {
                line.fill(RULE);
            }
        }
        for placed in &self.glyphs {
            if let Some(outline) = outlines.outline(placed.glyph) {
                let scale = outlines.scale(placed.size) * self.space.scale;
                let place = Transform::from_row(
                    scale,
                    0.0,
                    0.0,
                    scale,
                    placed.x * self.space.scale,
                    placed.y * self.space.scale,
                );
                canvas.fill(&outline, place);
            }
        }
        Ok(canvas.coverage())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FontFile;

    const SPACE: Space = Space {
        width: 500,
        height: Some(700),
        scale: 1.0,
    };

    /// The sizes the glyphs of the sample have, from the first to the last,
    /// each one a glyph the font has and one with an outline, or a space.
    fn sizes(bytes: &[u8], sentence: &str) -> Vec<f32> {
        let file = FontFile::new(bytes.to_vec()).unwrap_or_else(|e| panic!("{e}"));
        let font = file.font(0).unwrap_or_else(|e| panic!("{e}"));
        let mut outlines = Outlines::new(&font);
        let page = lay_out(&mut outlines, &font, sentence, SPACE).unwrap_or_else(|e| panic!("{e}"));
        let space = outlines.glyph(' ');
        for placed in &page.glyphs {
            assert_ne!(placed.glyph, GlyphId::NOTDEF, "an empty box");
            assert!(Some(placed.glyph) == space || outlines.outline(placed.glyph).is_some());
        }
        page.glyphs.iter().map(|placed| placed.size).collect()
    }

    #[test]
    fn a_font_with_letters_shows_its_name_the_alphabet_and_a_sentence() {
        let sizes = sizes(include_bytes!("../tests/fixtures/latin.ttf"), ENGLISH);
        assert_eq!(sizes.iter().filter(|size| **size == TITLE).count(), 17);
        // What the font lacks of the punctuation is left out.
        assert_eq!(sizes.iter().filter(|size| **size == ALPHABET).count(), 87);
        for size in &SENTENCES[..5] {
            assert!(sizes.contains(size), "{size}");
        }
    }

    #[test]
    fn a_font_that_lacks_a_letter_of_the_sentence_shows_the_english_one() {
        let bytes = include_bytes!("../tests/fixtures/latin.ttf");
        assert_eq!(sizes(bytes, "Zwölf Boxkämpfer"), sizes(bytes, ENGLISH));
        assert_ne!(sizes(bytes, "Franz jagt"), sizes(bytes, ENGLISH));
    }

    /// The Greek one can write its Greek name, the symbols have none.
    #[test]
    fn a_font_without_latin_letters_shows_the_characters_it_has() {
        let greek = sizes(include_bytes!("../tests/fixtures/greek.ttf"), ENGLISH);
        assert_eq!(greek.iter().filter(|size| **size == TITLE).count(), 6);
        assert_eq!(greek.iter().filter(|size| **size == CHARACTER).count(), 51);
        let symbols = sizes(include_bytes!("../tests/fixtures/symbol.ttf"), ENGLISH);
        assert_eq!(symbols, vec![CHARACTER; 40]);
    }

    #[test]
    fn a_narrow_page_breaks_between_words_and_within_a_long_one() {
        let bytes = include_bytes!("../tests/fixtures/latin.ttf");
        let file = FontFile::new(bytes.to_vec()).unwrap_or_else(|e| panic!("{e}"));
        let font = file.font(0).unwrap_or_else(|e| panic!("{e}"));
        let outlines = Outlines::new(&font);
        // Ten characters of six points each.
        let page = Page::new(Space {
            width: 100,
            height: None,
            scale: 1.0,
        });
        let end = |text: &str| {
            let text: Vec<char> = text.chars().collect();
            page.line_end(&outlines, &text, 10.0, Break::Words)
        };
        assert_eq!(end("one two three"), 7);
        assert_eq!(end("unbreakable word"), 10);
        assert_eq!(end("short"), 5);
        assert_eq!(end("exactly te n"), 10);
    }
    /// However wide the page is, its name fits on a line once it is made
    /// small enough.
    #[test]
    fn a_name_that_is_made_smaller_is_on_one_line() {
        let bytes = include_bytes!("../tests/fixtures/latin.otf");
        let file = FontFile::new(bytes.to_vec()).unwrap_or_else(|e| panic!("{e}"));
        let font = file.font(0).unwrap_or_else(|e| panic!("{e}"));
        let mut outlines = Outlines::new(&font);
        let mut smaller = 0;
        for width in 200..420 {
            let mut page = Page::new(Space {
                width,
                height: None,
                scale: 1.0,
            });
            title(&mut outlines, &mut page, &font);
            let first = &page.glyphs[0];
            assert_eq!(page.glyphs.len(), "Rick Test Medium".len());
            assert!(
                page.glyphs
                    .iter()
                    .all(|glyph| (glyph.y - first.y).abs() < 0.01),
                "{width}"
            );
            smaller += u32::from(first.size < TITLE);
        }
        assert!(smaller > 100, "{smaller}");
    }

    #[test]
    fn a_script_from_right_to_left_is_known() {
        assert!("עברית".chars().all(is_right_to_left));
        assert!("العربية".chars().all(is_right_to_left));
        assert!(!"Δοκιμή ไทย 中文".chars().any(is_right_to_left));
    }
}
