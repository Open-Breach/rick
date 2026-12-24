//! Thumbnails for the icon view: textures by entry and pixel size, filled
//! from [`app::Event::Thumbnail`] and asked for through
//! [`app::Command::Thumbnail`]. Until one arrives, or when nothing can draw
//! it, the cell shows the file-type icon.
//!
//! A picture is one of the file as it was when it was asked for: once the
//! file has another name, size or modification time it is asked for again,
//! and so is one that failed. After every frame the application hears which
//! cells still wait on screen ([`Thumbnails::end_frame`]), so that it drops
//! the ones that scrolled away.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use egui::TextureHandle;
use ext::Frame;
use model::PaneId;
use types::{Entry, EntryId};

/// What the cache knows about one thumbnail.
#[derive(Clone)]
pub enum Thumb {
    /// Not asked for by this pane; it is from now on, and the caller sends
    /// the command.
    Missing,
    /// Asked for, not answered yet.
    Pending,
    /// No previewer could draw it; the icon stays.
    Unavailable,
    /// Ready to draw.
    Ready(TextureHandle),
}

/// The state of a file a picture belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    name: String,
    modified: Option<SystemTime>,
    size: Option<u64>,
}

impl Stamp {
    fn of(entry: &Entry) -> Self {
        Self {
            name: entry.name.clone(),
            modified: entry.modified,
            size: entry.size,
        }
    }

    fn is(&self, entry: &Entry) -> bool {
        self.name == entry.name && self.modified == entry.modified && self.size == entry.size
    }
}

/// An answer: a picture, or that there is none.
struct Answer {
    stamp: Stamp,
    texture: Option<TextureHandle>,
    /// The frame that drew it last.
    used: u64,
}

impl Answer {
    /// The bytes its texture takes.
    fn bytes(&self) -> usize {
        self.texture.as_ref().map_or(0, TextureHandle::byte_size)
    }
}

/// An entry at a size in pixels.
type Cell = (EntryId, u32);

/// The cache.
#[derive(Default)]
pub struct Thumbnails {
    answers: HashMap<Cell, Answer>,
    /// The bytes of all textures.
    bytes: usize,
    /// What each pane waits for.
    asked: HashMap<PaneId, HashMap<Cell, Stamp>>,
    /// The cells drawn without an answer in this frame, in drawing order.
    seen: HashMap<PaneId, Vec<Cell>>,
    /// The panes that asked for something in this frame.
    asking: HashSet<PaneId>,
    /// Counts frames.
    frame: u64,
}

/// The bytes of textures kept: several screens full of cells of the
/// largest size. What was drawn last goes last.
const CAPACITY_BYTES: usize = 128 * 1024 * 1024;
/// The answers kept, the ones without a picture included.
const CAPACITY: usize = 4096;

impl std::fmt::Debug for Thumbnails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Thumbnails")
            .field("answers", &self.answers.len())
            .field("bytes", &self.bytes)
            .field(
                "asked",
                &self.asked.values().map(HashMap::len).sum::<usize>(),
            )
            .finish_non_exhaustive()
    }
}

impl Thumbnails {
    /// The thumbnail of `entry` at `size` pixels for a cell of `pane` that
    /// is drawn in this frame.
    pub fn get(&mut self, pane: PaneId, entry: &Entry, size: u32) -> Thumb {
        let cell = (entry.id, size);
        if let Some(answer) = self.answers.get_mut(&cell)
            && answer.stamp.is(entry)
        {
            answer.used = self.frame;
            return match &answer.texture {
                Some(texture) => Thumb::Ready(texture.clone()),
                None => Thumb::Unavailable,
            };
        }
        self.seen.entry(pane).or_default().push(cell);
        let asked = self.asked.entry(pane).or_default();
        if asked.get(&cell).is_some_and(|stamp| stamp.is(entry)) {
            return Thumb::Pending;
        }
        asked.insert(cell, Stamp::of(entry));
        self.asking.insert(pane);
        Thumb::Missing
    }

    /// Every window has drawn its frame: the panes whose waiting cells
    /// changed, each with the ones on screen now, for
    /// [`app::Command::ThumbnailsVisible`]. A cell that is gone is
    /// forgotten here and asked for again when it is back.
    pub fn end_frame(&mut self) -> Vec<(PaneId, Vec<Cell>)> {
        self.frame += 1;
        let mut seen = std::mem::take(&mut self.seen);
        let asking = std::mem::take(&mut self.asking);
        let mut changed = Vec::new();
        self.asked.retain(|pane, asked| {
            let cells = seen.remove(pane).unwrap_or_default();
            let shown: HashSet<Cell> = cells.iter().copied().collect();
            let before = asked.len();
            asked.retain(|cell, _| shown.contains(cell));
            if asked.len() != before || asking.contains(pane) {
                changed.push((*pane, cells));
            }
            !asked.is_empty()
        });
        changed
    }

    /// The user refreshes: what had no picture is tried again.
    pub fn forget_failures(&mut self) {
        self.answers.retain(|_, answer| answer.texture.is_some());
    }

    /// How many are ready.
    #[must_use]
    pub fn ready(&self) -> usize {
        self.answers
            .values()
            .filter(|answer| answer.texture.is_some())
            .count()
    }

    /// Takes a finished render: uploads the frame as a texture, or records
    /// that nothing draws this entry. An answer no cell waits for is
    /// dropped: what it shows is not known to be the file as it is.
    pub fn arrived(&mut self, ctx: &egui::Context, id: EntryId, size: u32, frame: Option<Frame>) {
        let cell = (id, size);
        let mut stamp = None;
        for asked in self.asked.values_mut() {
            stamp = asked.remove(&cell).or(stamp);
        }
        let Some(stamp) = stamp else {
            return;
        };
        let texture = match frame {
            Some(Frame::Rgba {
                width,
                height,
                data,
            }) if width > 0 && height > 0 => {
                let (w, h) = (width as usize, height as usize);
                if data.len() < w * h * 4 {
                    None
                } else {
                    let image =
                        egui::ColorImage::from_rgba_unmultiplied([w, h], &data[..w * h * 4]);
                    Some(ctx.load_texture(
                        format!("thumbnail-{size}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ))
                }
            }
            _ => None,
        };
        let answer = Answer {
            stamp,
            texture,
            used: self.frame,
        };
        self.bytes += answer.bytes();
        if let Some(old) = self.answers.insert(cell, answer) {
            self.bytes -= old.bytes();
        }
        self.trim(CAPACITY_BYTES, CAPACITY);
    }

    /// Drops the answers drawn longest ago until the cache fits. What the
    /// last frame drew stays: dropped, it would be asked for at once.
    fn trim(&mut self, bytes: usize, count: usize) {
        while self.bytes > bytes || self.answers.len() > count {
            let oldest = self
                .answers
                .iter()
                .min_by_key(|(_, answer)| answer.used)
                .filter(|(_, answer)| answer.used + 1 < self.frame)
                .map(|(cell, _)| *cell);
            let Some(answer) = oldest.and_then(|cell| self.answers.remove(&cell)) else {
                break;
            };
            self.bytes -= answer.bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use types::{Attrs, EntryKind, ProviderId, VPath};

    use super::*;

    const PANE: PaneId = PaneId(1);

    fn entry(id: u128) -> Entry {
        Entry {
            id: EntryId::new(ProviderId("local"), id),
            name: format!("{id}.png"),
            path: VPath::from("/x"),
            kind: EntryKind::File,
            size: Some(1),
            created: None,
            modified: None,
            accessed: None,
            attrs: Attrs::empty(),
            mime: None,
        }
    }

    fn frame() -> Frame {
        Frame::Rgba {
            width: 8,
            height: 8,
            data: vec![0; 8 * 8 * 4].into(),
        }
    }

    #[test]
    fn a_cell_that_scrolled_away_is_reported_once_and_asked_for_again() {
        let ctx = egui::Context::default();
        let mut thumbs = Thumbnails::default();
        assert!(matches!(thumbs.get(PANE, &entry(1), 8), Thumb::Missing));
        assert!(matches!(thumbs.get(PANE, &entry(2), 8), Thumb::Missing));
        let cells = vec![(entry(1).id, 8), (entry(2).id, 8)];
        assert_eq!(thumbs.end_frame(), [(PANE, cells)]);
        // The same cells: nothing to say.
        assert!(matches!(thumbs.get(PANE, &entry(1), 8), Thumb::Pending));
        assert!(matches!(thumbs.get(PANE, &entry(2), 8), Thumb::Pending));
        assert_eq!(thumbs.end_frame(), []);
        // The first is gone.
        thumbs.get(PANE, &entry(2), 8);
        assert_eq!(thumbs.end_frame(), [(PANE, vec![(entry(2).id, 8)])]);
        thumbs.arrived(&ctx, entry(1).id, 8, Some(frame()));
        assert_eq!(thumbs.ready(), 0, "nobody waits for it");
        assert!(matches!(thumbs.get(PANE, &entry(1), 8), Thumb::Missing));
        // The pane shows something else altogether.
        thumbs.end_frame();
        assert_eq!(thumbs.end_frame(), [(PANE, Vec::new())]);
        assert_eq!(thumbs.end_frame(), []);
    }

    #[test]
    fn the_picture_drawn_longest_ago_goes_first_and_the_ones_on_screen_stay() {
        let ctx = egui::Context::default();
        let mut thumbs = Thumbnails::default();
        for id in 0..4 {
            thumbs.get(PANE, &entry(id), 8);
            thumbs.arrived(&ctx, entry(id).id, 8, Some(frame()));
            thumbs.end_frame();
        }
        // The first is drawn again, so the second is the oldest.
        thumbs.get(PANE, &entry(0), 8);
        thumbs.end_frame();
        let one = 8 * 8 * 4;
        assert_eq!(thumbs.bytes, 4 * one);
        thumbs.trim(2 * one, 100);
        let mut left: Vec<Cell> = thumbs.answers.keys().copied().collect();
        left.sort();
        assert_eq!(left, [(entry(0).id, 8), (entry(3).id, 8)]);
        assert_eq!(thumbs.bytes, 2 * one);
        thumbs.trim(0, 0);
        assert_eq!(thumbs.ready(), 1, "the one on screen");
    }
}
