//! Reads the outlines of a font's glyphs without taking forever.
//!
//! A glyph can be put together from others, and those from others again:
//! parts of parts in TrueType, subroutines in the PostScript outlines of
//! OpenType. `skrifa` bounds how deep that goes, not how much it comes to,
//! and a file of a few kilobytes can ask for more steps than a computer
//! takes in a year. So the steps of a glyph are counted, TrueType's before
//! it is drawn and PostScript's while it is, and those of all glyphs
//! together.

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphFormat, OutlinePen};
use skrifa::raw::ps::cff::blend::BlendState;
use skrifa::raw::ps::cff::charset::Charset;
use skrifa::raw::ps::cff::dict;
use skrifa::raw::ps::cff::index::Index;
use skrifa::raw::ps::cff::v1::Cff;
use skrifa::raw::ps::cff::v2::Cff2;
use skrifa::raw::ps::cff::{CffFontRef, Subfont};
use skrifa::raw::ps::cs::{self, CharstringContext, CharstringKind, NopFilterSink, TransformSink};
use skrifa::raw::ps::encoding::PredefinedEncoding;
use skrifa::raw::ps::error::Error as PsError;
use skrifa::raw::tables::glyf::{Glyf, Glyph};
use skrifa::raw::tables::loca::Loca;
use skrifa::raw::{FontData, FontRead as _, TableProvider as _};
use skrifa::{FontRef, GlyphId, OutlineGlyphCollection, Tag};

/// The most steps a glyph may take: the points and contours of a TrueType
/// one, all of its parts together, or the bytes of drawing instructions a
/// PostScript one runs through, with a subroutine counted each time it is
/// called. The most ornate glyphs have some ten thousand.
const MAX_STEPS: usize = 128 * 1024;

/// The most steps all the glyphs of a sample may take. A sample of Chinese
/// has some hundred thousand.
const MAX_STEPS_IN_ALL: usize = 2 * 1024 * 1024;

/// How deep parts may be nested.
const MAX_DEPTH: u32 = 16;

/// The most bytes of the dictionary at the top of a PostScript font, which
/// is read several times over. A few hundred are usual.
const MAX_TOP_DICT: usize = 16 * 1024;

/// The most numbers a value of a variable PostScript font may depend on: its
/// axes, times the regions of the design space it changes in. A few hundred
/// are usual.
const MAX_BLEND: usize = 8 * 1024;

/// So many of those numbers count as a step.
const BLEND_STEP: usize = 32;

const TOO_MANY: usize = MAX_STEPS + 1;

/// The outlines of a font.
pub(crate) enum Glyphs<'a> {
    /// Quadratic ones, from the table `glyf`.
    TrueType(Box<TrueType<'a>>),
    /// Cubic ones, from the table `CFF ` or `CFF2`.
    PostScript(Box<PostScript<'a>>),
}

impl<'a> Glyphs<'a> {
    /// The outlines of `font`; `None` for a font of pictures, and for one
    /// whose outlines cannot be read.
    ///
    /// The outlines of parts that vary each on their own (`VARC`) are left
    /// out: such a font has its common characters in `glyf` as well.
    pub fn of(font: &FontRef<'a>) -> Option<Self> {
        TrueType::new(font)
            .map(|glyphs| Self::TrueType(Box::new(glyphs)))
            .or_else(|| {
                let table = font.table_data(Tag::new(b"CFF2"))?;
                PostScript::new(font, table.as_bytes(), true)
                    .map(|glyphs| Self::PostScript(Box::new(glyphs)))
            })
            .or_else(|| {
                let table = font.table_data(Tag::new(b"CFF "))?;
                PostScript::new(font, table.as_bytes(), false)
                    .map(|glyphs| Self::PostScript(Box::new(glyphs)))
            })
    }

    /// Draws `glyph` with `pen` in the font's own units, if it takes no more
    /// steps than it may. `None` when it does or cannot be read; the pen may
    /// have a part of it then.
    pub fn draw(&mut self, glyph: GlyphId, pen: &mut impl OutlinePen) -> Option<()> {
        match self {
            Self::TrueType(glyphs) => glyphs.draw(glyph, pen),
            Self::PostScript(glyphs) => glyphs.draw(glyph, pen),
        }
    }
}

/// The TrueType outlines of a font.
pub(crate) struct TrueType<'a> {
    outlines: OutlineGlyphCollection<'a>,
    loca: Loca<'a>,
    glyf: Glyf<'a>,
    /// The steps counted so far; a glyph that is being counted has
    /// [`TOO_MANY`], so one that is part of itself is refused.
    counted: HashMap<GlyphId, usize>,
    /// The steps left for the glyphs to come, and for counting them.
    left: usize,
}

impl<'a> TrueType<'a> {
    fn new(font: &FontRef<'a>) -> Option<Self> {
        Some(Self {
            outlines: OutlineGlyphCollection::with_format(font, OutlineGlyphFormat::Glyf)?,
            loca: font.loca(None).ok()?,
            glyf: font.glyf().ok()?,
            counted: HashMap::new(),
            left: MAX_STEPS_IN_ALL,
        })
    }

    fn draw(&mut self, glyph: GlyphId, pen: &mut impl OutlinePen) -> Option<()> {
        let steps = self.count(glyph, 0);
        if steps > self.left.min(MAX_STEPS) {
            return None;
        }
        self.left -= steps;
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        self.outlines.get(glyph)?.draw(settings, pen).ok()?;
        Some(())
    }

    /// How many points and contours `glyph` has, with those of its parts and
    /// one for each part, or [`TOO_MANY`].
    fn count(&mut self, glyph: GlyphId, depth: u32) -> usize {
        if let Some(&steps) = self.counted.get(&glyph) {
            return steps;
        }
        if depth > MAX_DEPTH {
            return TOO_MANY;
        }
        self.counted.insert(glyph, TOO_MANY);
        let mut steps = 1;
        match self.loca.get_glyf(glyph, &self.glyf) {
            // `read-fonts` 0.41 panics on one without points that has flags.
            Ok(Some(Glyph::Simple(simple)))
                if simple.num_points() == 0 && !simple.glyph_data().is_empty() =>
            {
                return TOO_MANY;
            }
            Ok(Some(Glyph::Simple(simple))) => {
                steps += simple.num_points() + simple.end_pts_of_contours().len();
            }
            Ok(Some(Glyph::Composite(composite))) => {
                for (part, _) in composite.component_glyphs_and_flags() {
                    // To look at a part takes a step too, also when the
                    // glyph is refused in the end.
                    self.left = self.left.saturating_sub(1);
                    if self.left == 0 {
                        return TOO_MANY;
                    }
                    steps += self.count(part.into(), depth + 1);
                    if steps > MAX_STEPS {
                        return TOO_MANY;
                    }
                }
            }
            _ => {}
        }
        self.counted.insert(glyph, steps);
        steps
    }
}

/// The PostScript outlines of a font.
pub(crate) struct PostScript<'a> {
    font: CffFontRef<'a>,
    cff2: bool,
    /// The dictionary at the top, when it is that of the only part.
    top: &'a [u8],
    /// The dictionaries of the font's parts, which a font may have.
    parts: Option<Index<'a>>,
    /// The parts read so far; `None` for one that cannot be.
    read: HashMap<u16, Option<Subfont>>,
    /// The glyphs of the 256 codes an accented glyph can name its two parts
    /// with, looked up when the first one does.
    standard: OnceCell<Vec<Option<usize>>>,
    /// How many steps a byte of instructions counts as.
    byte: usize,
    /// The steps left for the glyphs to come.
    left: usize,
}

impl<'a> PostScript<'a> {
    fn new(font: &FontRef<'a>, data: &'a [u8], cff2: bool) -> Option<Self> {
        let units = i32::from(font.head().ok()?.units_per_em());
        let top = if cff2 {
            Cff2::read(FontData::new(data)).ok()?.top_dict_data()
        } else {
            let table = Cff::read(FontData::new(data)).ok()?;
            table.top_dicts().get(0).ok()?
        };
        if top.len() > MAX_TOP_DICT {
            return None;
        }
        let mut left = MAX_STEPS_IN_ALL;
        pay_for(top, 1, &mut left)?;
        // As `CffFontRef` finds them: the last ones, if they can be read.
        let mut parts = None;
        for entry in dict::entries(top, None).filter_map(Result::ok) {
            if let dict::Entry::FdArrayOffset(at) = entry {
                parts = data
                    .get(at..)
                    .and_then(|index| Index::new(index, cff2).ok());
            }
        }
        let font = if cff2 {
            CffFontRef::new_cff2(data, Some(units))
        } else {
            CffFontRef::new_cff(data, 0, Some(units))
        }
        .ok()?;
        let mut numbers = 0;
        if let Some(store) = font.var_store() {
            let axes = store.variation_region_list().ok()?.axis_count();
            // Sixteen regions are worked out before they are asked for.
            let regions = store
                .item_variation_data()
                .iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|data| data.region_index_count())
                .fold(16, u16::max);
            numbers = usize::from(axes) * usize::from(regions);
        }
        (numbers <= MAX_BLEND).then(|| Self {
            font,
            cff2,
            top,
            parts,
            read: HashMap::new(),
            standard: OnceCell::new(),
            byte: 1 + numbers / BLEND_STEP,
            left,
        })
    }

    fn draw(&mut self, glyph: GlyphId, pen: &mut impl OutlinePen) -> Option<()> {
        let part = self.part(self.font.subfont_index(glyph)?)?;
        let most = self.left.min(MAX_STEPS);
        let left = Cell::new(most);
        let drawn = self.run(glyph, &part, &left, pen);
        self.left -= most - left.get();
        drawn.ok()
    }

    /// The part of the font at `index`, read once, its bytes counted.
    fn part(&mut self, index: u16) -> Option<Subfont> {
        let entry = match self.read.entry(index) {
            Entry::Occupied(entry) => return *entry.get(),
            Entry::Vacant(entry) => entry,
        };
        let mut read = || {
            let dict = match &self.parts {
                Some(parts) => parts.get(usize::from(index)).ok()?,
                None => self.top,
            };
            pay_for(dict, 1, &mut self.left)?;
            for entry in dict::entries(dict, None).filter_map(Result::ok) {
                if let dict::Entry::PrivateDictRange(range) = entry {
                    pay_for(self.font.data().get(range)?, self.byte, &mut self.left)?;
                }
            }
            self.font.subfont(index, &[]).ok()
        };
        *entry.insert(read())
    }

    /// The glyph a part of an accented glyph is, from its code in Adobe's
    /// standard encoding. `read-fonts` finds it as well, but looks for it to
    /// the end of the file each time.
    fn standard(&self, code: i32) -> Option<usize> {
        let glyphs = self.standard.get_or_init(|| {
            // Characters of a font in parts have no names to go by.
            let named = if self.font.is_cid() {
                None
            } else {
                self.font.charset()
            };
            let count = self.font.num_glyphs();
            let named = named.or_else(|| Charset::new(FontData::default(), 0, count).ok());
            let mut by_name = HashMap::new();
            for (glyph, name) in named.iter().flat_map(Charset::iter) {
                by_name
                    .entry(name.to_u16())
                    .or_insert(glyph.to_u32() as usize);
            }
            (0..=u8::MAX)
                .map(|code| {
                    let name = PredefinedEncoding::Standard.sid(code)?;
                    by_name.get(&name.to_u16()).copied()
                })
                .collect()
        });
        *glyphs.get(usize::try_from(code).ok()?)?
    }

    /// Runs the instructions of `glyph`, as `CffFontRef::draw` does, until
    /// none of the steps `left` are.
    fn run(
        &self,
        glyph: GlyphId,
        part: &Subfont,
        left: &Cell<usize>,
        pen: &mut impl OutlinePen,
    ) -> Result<(), PsError> {
        let charstrings = self.font.charstrings();
        let subroutines = match part.subrs_offset() {
            0 => Index::Empty,
            offset => {
                let data = usize::try_from(offset)
                    .ok()
                    .and_then(|offset| self.font.data().get(offset..))
                    .unwrap_or_default();
                Index::new(data, self.cff2)?
            }
        };
        let blend = match self.font.var_store() {
            Some(store) => Some(BlendState::new(store.clone(), &[], part.vs_index())?),
            None => None,
        };
        let context = Counted {
            inner: (
                self.font.data(),
                charstrings,
                self.font.global_subrs(),
                &subroutines,
            ),
            standard: &|code| self.standard(code),
            byte: self.byte,
            left,
        };
        let index =
            usize::try_from(glyph.to_u32()).map_err(|_| PsError::InvalidIndexOffsetSize(0))?;
        let instructions = context.count(charstrings.get(index)?)?;
        let mut simplified = NopFilterSink::new(pen);
        let mut placed = TransformSink::new(&mut simplified, self.font.transform(part, None));
        cs::evaluate(&context, blend, instructions, &mut placed)?;
        Ok(())
    }
}

/// Takes the steps it takes to read `dictionary` from those `left`; `None`
/// when they are not. Its numbers are read again for each of the operators
/// that place the font (12 7).
fn pay_for(dictionary: &[u8], byte: usize, left: &mut usize) -> Option<()> {
    let once = dictionary.len().saturating_mul(byte);
    // Before the operators are counted, which takes as many.
    *left = left.checked_sub(once)?;
    let again = dictionary
        .windows(2)
        .filter(|pair| pair == &[12, 7])
        .count();
    *left = left.checked_sub(once.saturating_mul(again))?;
    Some(())
}

/// Hands out subroutines until too many bytes of them have run.
struct Counted<'a> {
    inner: (&'a [u8], &'a Index<'a>, &'a Index<'a>, &'a Index<'a>),
    /// Finds the glyph of a code in the standard encoding.
    standard: &'a dyn Fn(i32) -> Option<usize>,
    /// How many steps a byte counts as.
    byte: usize,
    /// The steps left; none once it was too much.
    left: &'a Cell<usize>,
}

impl Counted<'_> {
    fn steps(&self, steps: usize) -> Result<(), PsError> {
        let left = self.left.get().saturating_sub(steps);
        self.left.set(left);
        if left == 0 {
            return Err(PsError::CharstringNestingDepthLimitExceeded);
        }
        Ok(())
    }

    fn count<'d>(&self, instructions: &'d [u8]) -> Result<&'d [u8], PsError> {
        // An empty subroutine takes a step as well.
        self.steps((instructions.len() + 1).saturating_mul(self.byte))?;
        Ok(instructions)
    }
}

impl CharstringContext for Counted<'_> {
    fn kind(&self) -> CharstringKind {
        CharstringKind::Type2
    }

    fn seac_components(&self, base: i32, accent: i32) -> Result<[&[u8]; 2], PsError> {
        let part = |code| {
            let glyph = (self.standard)(code).ok_or(PsError::InvalidSeacCode(code))?;
            self.count(self.inner.1.get(glyph)?)
        };
        Ok([part(base)?, part(accent)?])
    }

    fn global_subr(&self, index: i32) -> Result<&[u8], PsError> {
        self.count(self.inner.global_subr(index)?)
    }

    fn subr(&self, index: i32) -> Result<&[u8], PsError> {
        self.count(self.inner.subr(index)?)
    }
}

#[cfg(test)]
mod tests {
    use skrifa::MetadataProvider as _;

    use super::*;

    /// Writes down what it is told to draw.
    #[derive(Default, PartialEq, Debug)]
    struct Steps(Vec<(char, [f32; 6])>);

    impl OutlinePen for Steps {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push(('m', [x, y, 0.0, 0.0, 0.0, 0.0]));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push(('l', [x, y, 0.0, 0.0, 0.0, 0.0]));
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.0.push(('q', [cx, cy, x, y, 0.0, 0.0]));
        }
        fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
            self.0.push(('c', [ax, ay, bx, by, x, y]));
        }
        fn close(&mut self) {
            self.0.push(('z', [0.0; 6]));
        }
    }

    /// Every glyph of `bytes` as `skrifa` draws it on its own, which has no
    /// limits.
    fn same_as_skrifa(bytes: &[u8]) -> usize {
        let font = FontRef::new(bytes).unwrap_or_else(|e| panic!("{e}"));
        let mut glyphs = Glyphs::of(&font).unwrap_or_else(|| panic!("no outlines"));
        let settings = || DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        let mut drawn = 0;
        for (id, outline) in font.outline_glyphs().iter() {
            let mut expected = Steps::default();
            let result = outline.draw(settings(), &mut expected);
            let mut steps = Steps::default();
            let counted = glyphs.draw(id, &mut steps);
            assert_eq!(counted.is_some(), result.is_ok(), "{id}");
            assert_eq!(steps, expected, "{id}");
            drawn += usize::from(!steps.0.is_empty());
        }
        drawn
    }

    #[test]
    fn the_steps_are_counted_and_the_outlines_are_those_of_skrifa() {
        for (bytes, glyphs) in [
            (&include_bytes!("../tests/fixtures/latin.ttf")[..], 96),
            (include_bytes!("../tests/fixtures/latin.otf"), 95),
            (include_bytes!("../tests/fixtures/cff.otf"), 28),
            (include_bytes!("../tests/fixtures/accent.otf"), 28),
            (include_bytes!("../tests/fixtures/cff2.otf"), 28),
        ] {
            assert_eq!(same_as_skrifa(bytes), glyphs);
        }
    }

    #[test]
    fn a_glyph_costs_its_points_its_contours_and_its_parts() {
        let bytes = include_bytes!("../tests/fixtures/latin.ttf");
        let font = FontRef::new(bytes).unwrap_or_else(|e| panic!("{e}"));
        let mut glyphs = TrueType::new(&font).unwrap_or_else(|| panic!("no outlines"));
        let glyph = |c: char| font.charmap().map(c).unwrap_or(GlyphId::NOTDEF);
        // *A* is the code 65: two bars, a stem and a foot of a curve.
        let a = glyphs.count(glyph('A'), 0);
        assert_eq!(a, 1 + 4 * 4 + 4);
        let e = glyphs.count(glyph('E'), 0);
        assert_eq!(glyphs.count(glyph('Æ'), 0), 1 + a + e);
    }

    /// A glyph that is refused has been counted, which takes time as well.
    #[test]
    fn counting_a_glyph_that_is_refused_is_not_free() {
        let bytes = include_bytes!("../tests/fixtures/parts.ttf");
        let font = FontRef::new(bytes).unwrap_or_else(|e| panic!("{e}"));
        let mut glyphs = TrueType::new(&font).unwrap_or_else(|| panic!("no outlines"));
        // `skrifa` would follow the parts of each to list them.
        let count = font.maxp().map_or(0, |maxp| maxp.num_glyphs());
        for glyph in 0..count {
            glyphs.count(glyph.into(), 0);
        }
        assert!(glyphs.left < MAX_STEPS_IN_ALL);
        glyphs.left = 1;
        glyphs.counted.clear();
        let refused = (0..count).filter(|glyph| glyphs.count((*glyph).into(), 0) == TOO_MANY);
        assert!(refused.count() > 0);
        assert_eq!(glyphs.left, 0);
    }
}
