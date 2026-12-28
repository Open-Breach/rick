//! The outlines of a font's characters, each read once.

use std::collections::HashMap;
use std::rc::Rc;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::OutlinePen;
use skrifa::{FontRef, GlyphId, MetadataProvider as _, charmap::Charmap, metrics::GlyphMetrics};
use tiny_skia::{Path, PathBuilder, PathSegment, Point};

use crate::glyphs::Glyphs;

/// The most lines and curves of a glyph that is drawn. An ornate one has a
/// few thousand.
const MAX_SEGMENTS: usize = 20_000;

/// How many bands the height of an outline is divided in, to estimate how
/// often its lines cross.
const BANDS: usize = 64;

/// The most characters looked at for one with an outline.
const MAX_LOOKED_AT: usize = 4096;

/// The outline of a glyph, and what it takes to fill it.
pub(crate) struct Outline {
    /// The outline.
    pub path: Path,
    /// How high its lines and curves are, all of them together.
    reach: f32,
    /// The most often two of them can cross each other: a line is moved past
    /// each it crosses, one after the other, while the outline is filled.
    crossings: f32,
}

impl Outline {
    // Counts of at most `MAX_SEGMENTS`, and an estimate.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn new(path: Path) -> Self {
        let bounds = path.bounds();
        let band = |y: f32| {
            let band = (y - bounds.top()) / bounds.height() * BANDS as f32;
            (band as usize).min(BANDS - 1)
        };
        // Only lines that share a band can cross.
        let mut enter = [0_i32; BANDS];
        let mut leave = [0_i32; BANDS];
        let mut reach = 0.0;
        let mut count = 0;
        let (mut start, mut at) = (Point::zero(), Point::zero());
        for segment in path.segments() {
            let (points, end) = match segment {
                PathSegment::MoveTo(to) => {
                    (start, at) = (to, to);
                    continue;
                }
                PathSegment::LineTo(to) => ([to; 3], to),
                PathSegment::QuadTo(a, to) => ([a, a, to], to),
                PathSegment::CubicTo(a, b, to) => ([a, b, to], to),
                PathSegment::Close => ([start; 3], start),
            };
            let top = points.iter().fold(at.y, |top, point| top.min(point.y));
            let bottom = points.iter().fold(at.y, |low, point| low.max(point.y));
            at = end;
            enter[band(top)] += 1;
            leave[band(bottom)] += 1;
            reach += bottom - top;
            count += 1;
        }
        let pairs = |lines: i32| lines as f32 * lines as f32 / 2.0;
        let mut inside = 0;
        let mut crossings = 0.0;
        for (enter, leave) in enter.iter().zip(leave) {
            inside += enter;
            crossings += pairs(inside);
            inside -= leave;
        }
        Self {
            path,
            reach,
            crossings: crossings.min(pairs(count)),
        }
    }

    /// How much work it is to fill it at `scale` in a picture of `height`
    /// rows: a step for each row of each line, and for each crossing.
    // An estimate.
    #[allow(clippy::cast_precision_loss)]
    pub fn work(&self, scale: f32, height: u32) -> f32 {
        let lines = self.path.len() as f32;
        lines + (self.reach * scale).min(lines * height as f32) + self.crossings
    }
}

/// The characters of a font and their outlines, in the font's own units
/// with the y axis down.
pub(crate) struct Outlines<'a> {
    charmap: Charmap<'a>,
    /// `None` for a font of pictures only.
    glyphs: Option<Glyphs<'a>>,
    metrics: GlyphMetrics<'a>,
    /// The height of a line in units of the font size: over the baseline,
    /// and in all.
    line: (f32, f32),
    /// How many of the font's units make its size.
    units: f32,
    read: HashMap<GlyphId, Option<Rc<Outline>>>,
}

impl<'a> Outlines<'a> {
    pub fn new(font: &FontRef<'a>) -> Self {
        let place = LocationRef::default();
        let metrics = font.metrics(Size::unscaled(), place);
        let units = f32::from(metrics.units_per_em.max(1));
        // A font may say anything; the lines stay readable.
        let ascent = (metrics.ascent / units).clamp(0.5, 2.0);
        let descent = (-metrics.descent / units).clamp(0.1, 1.5);
        let gap = (metrics.leading / units).clamp(0.0, 0.5);
        Self {
            charmap: font.charmap(),
            glyphs: Glyphs::of(font),
            metrics: font.glyph_metrics(Size::unscaled(), place),
            line: (ascent, ascent + descent + gap),
            units,
            read: HashMap::new(),
        }
    }

    /// Whether there is a list of the font's characters that can be read.
    pub fn has_characters(&self) -> bool {
        self.charmap.has_map()
    }

    /// Whether the font has outlines, not pictures only.
    pub fn has_outlines(&self) -> bool {
        self.glyphs.is_some()
    }

    /// Whether the font maps codes to symbols, not to letters.
    pub fn is_symbol(&self) -> bool {
        self.charmap.is_symbol()
    }

    /// From the top of a line to its baseline, at `size`.
    pub fn ascent(&self, size: f32) -> f32 {
        self.line.0 * size
    }

    /// The height of a line at `size`.
    pub fn line_height(&self, size: f32) -> f32 {
        self.line.1 * size
    }

    /// What the font's units are multiplied by at `size`.
    pub fn scale(&self, size: f32) -> f32 {
        size / self.units
    }

    pub fn glyph(&self, c: char) -> Option<GlyphId> {
        self.charmap
            .map(c)
            .filter(|glyph| *glyph != GlyphId::NOTDEF)
    }

    /// How far the pen moves for `c`, at `size`.
    pub fn advance(&self, c: char, size: f32) -> f32 {
        let units = self
            .glyph(c)
            .and_then(|glyph| self.metrics.advance_width(glyph))
            .filter(|_| self.metrics.glyph_count() > 0)
            .unwrap_or(self.units / 4.0);
        (units / self.units).clamp(0.0, 4.0) * size
    }

    /// The outline of `glyph`; `None` when it has none, when it cannot be
    /// read and when drawing it would take too long.
    pub fn outline(&mut self, glyph: GlyphId) -> Option<Rc<Outline>> {
        if let Some(outline) = self.read.get(&glyph) {
            return outline.clone();
        }
        let mut pen = Pen::default();
        let outline = self
            .glyphs
            .as_mut()
            .and_then(|glyphs| glyphs.draw(glyph, &mut pen))
            .and_then(|()| pen.finish())
            .map(Rc::new);
        self.read.insert(glyph, outline.clone());
        outline
    }

    /// Whether `c` can be drawn: its glyph has an outline, or it is a space.
    pub fn draws(&mut self, c: char) -> bool {
        c.is_whitespace()
            || self
                .glyph(c)
                .is_some_and(|glyph| self.outline(glyph).is_some())
    }

    /// Whether every character of `text` can be drawn.
    pub fn draws_all(&mut self, text: &str) -> bool {
        text.chars().all(|c| self.draws(c))
    }

    /// The characters of `text` that can be drawn.
    pub fn drawable(&mut self, text: &str) -> String {
        text.chars().filter(|c| self.draws(*c)).collect()
    }

    /// Up to `most` characters the font has, each with a glyph of its own:
    /// letters first, then those beyond ASCII, then the rest.
    pub fn characters(&mut self, most: usize) -> Vec<char> {
        let mut known: Vec<(u8, char, GlyphId)> = self
            .charmap
            .mappings()
            .take(usize::from(u16::MAX))
            .filter_map(|(code, glyph)| Some((char::from_u32(code)?, glyph)))
            .filter(|(c, _)| !c.is_whitespace() && !c.is_control())
            .map(|(c, glyph)| {
                let rank = match c {
                    c if c.is_ascii() => 2,
                    c if c.is_alphabetic() => 0,
                    _ => 1,
                };
                (rank, c, glyph)
            })
            .collect();
        known.sort_unstable_by_key(|(rank, c, _)| (*rank, *c));
        let mut taken = std::collections::HashSet::new();
        let mut characters = Vec::new();
        for (_, c, glyph) in known.into_iter().take(MAX_LOOKED_AT) {
            if characters.len() == most {
                break;
            }
            if taken.insert(glyph) && self.outline(glyph).is_some() {
                characters.push(c);
            }
        }
        characters
    }
}

/// Takes an outline from `skrifa`, whose y axis goes up.
#[derive(Default)]
struct Pen {
    path: PathBuilder,
    segments: usize,
}

impl Pen {
    /// One more line or curve, unless there are too many.
    fn more(&mut self) -> bool {
        self.segments += 1;
        self.segments <= MAX_SEGMENTS
    }

    /// The outline, unless it covers nothing or is too much. The letters
    /// of an icon font, there to type an icon's name, are such specks.
    fn finish(self) -> Option<Outline> {
        (self.segments <= MAX_SEGMENTS)
            .then(|| self.path.finish())
            .flatten()
            .filter(|path| path.bounds().width() > 0.0 && path.bounds().height() > 0.0)
            .map(Outline::new)
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(x, -y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if self.more() {
            self.path.line_to(x, -y);
        }
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        if self.more() {
            self.path.quad_to(cx, -cy, x, -y);
        }
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        if self.more() {
            self.path.cubic_to(ax, -ay, bx, -by, x, -y);
        }
    }

    fn close(&mut self) {
        self.path.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that goes up and down between two edges, its upper ends from
    /// left to right and its lower ones from right to left.
    fn zigzag(lines: u16) -> Outline {
        let mut path = PathBuilder::new();
        path.move_to(0.0, 0.0);
        for line in 0..lines {
            let (at, bottom) = (f32::from(line), line % 2 == 1);
            path.line_to(
                if bottom { 5000.0 - at } else { at },
                if bottom { 0.0 } else { 700.0 },
            );
        }
        path.close();
        Outline::new(path.finish().unwrap_or_else(|| panic!("no path")))
    }

    #[test]
    fn lines_that_cross_each_other_are_more_work_than_lines_that_do_not() {
        // Two thousand lines, each across all others.
        let tangled = zigzag(2000).work(0.02, 1000);
        assert!(tangled > 1_900_000.0, "{tangled}");
        // As many in a ladder of small steps, none of which meets another.
        let mut path = PathBuilder::new();
        path.move_to(0.0, 0.0);
        for step in 0..1000_u16 {
            path.line_to(100.0, f32::from(step));
            path.line_to(0.0, f32::from(step));
        }
        let ladder = Outline::new(path.finish().unwrap_or_else(|| panic!("no path")));
        assert!(ladder.work(0.02, 1000) < tangled / 10.0);
    }
}
