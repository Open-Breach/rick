//! What the headers of a RAW file say: its embedded pictures, the size of
//! the photo and its tags.

use types::Error;

use crate::jpeg;
use crate::photo::Photo;
use crate::source::Source;

/// A JPEG longer than this is not read; the largest cameras write some
/// 50 MiB.
const MAX_JPEG: u64 = 128 * 1024 * 1024;

/// An embedded picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picture {
    /// Where it lies in the file, and how long it is.
    pub(crate) at: u64,
    pub(crate) len: u64,
    /// Width and height as stored.
    pub(crate) size: (u32, u32),
}

impl Picture {
    fn pixels(self) -> u64 {
        u64::from(self.size.0) * u64::from(self.size.1)
    }

    /// Whether it has the shape of `other`. Cameras fill their smallest
    /// picture up with black bars.
    fn is_like(self, other: Self) -> bool {
        let one = u64::from(self.size.0) * u64::from(other.size.1);
        let two = u64::from(other.size.0) * u64::from(self.size.1);
        one.abs_diff(two) * 50 <= two
    }
}

/// What the headers of a RAW file say.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// The embedded JPEGs, the largest first.
    pub(crate) pictures: Vec<Picture>,
    /// The largest small picture stored without compression, three bytes a
    /// pixel, for a file that has no JPEG.
    pub(crate) plain: Option<Picture>,
    /// The size of a picture that was left out for it.
    pub(crate) too_large: Option<(u32, u32)>,
    /// The size of the photo without the edges the sensor has more.
    pub(crate) crop: Option<(u32, u32)>,
    /// The size of the raw picture.
    pub(crate) raw: Option<(u32, u32)>,
    pub(crate) photo: Photo,
    /// Whether the file names something that lies after its end.
    pub(crate) broken: bool,
}

impl Found {
    /// Takes note of the JPEG said to lie at `at`, if it is one that can be
    /// shown.
    pub(crate) fn picture(&mut self, source: &mut Source, at: u64, len: u64) -> Result<(), Error> {
        if len == 0 || self.pictures.iter().any(|picture| picture.at == at) {
            return Ok(());
        }
        if at.checked_add(len).is_none_or(|end| end > source.size()) {
            self.broken = true;
            return Ok(());
        }
        let Some(jpeg::Head { size, most }) = jpeg::head(source, at)? else {
            return Ok(());
        };
        let picture = Picture { at, len, size };
        if picture.pixels() > most || len > MAX_JPEG {
            self.too_large = Some(size);
            return Ok(());
        }
        let larger = |other: &Picture| other.pixels() >= picture.pixels();
        let place = self.pictures.partition_point(larger);
        self.pictures.insert(place, picture);
        Ok(())
    }

    /// Takes note of a picture without compression that lies at `at`.
    pub(crate) fn plain(&mut self, source: &Source, at: u64, size: (u32, u32), len: u64) {
        let picture = Picture { at, len, size };
        if picture.pixels().checked_mul(3) != Some(len) || !(1..=MAX_JPEG).contains(&len) {
            return;
        }
        if at.checked_add(len).is_none_or(|end| end > source.size()) {
            self.broken = true;
        } else if self.plain.is_none_or(|known| known.len < len) {
            self.plain = Some(picture);
        }
    }

    /// The picture at this place among the JPEGs, or the one without
    /// compression where there are none.
    pub(crate) fn get(&self, index: usize) -> Option<Picture> {
        self.pictures.get(index).copied().or(self.plain)
    }

    /// The size of the photo as stored. What the file gives as such comes
    /// before the size of the raw picture, which has a few pixels more at
    /// the edges; where a NEF says only that, the camera's JPEG of full
    /// size has the photo's.
    pub(crate) fn size(&self) -> Option<(u32, u32)> {
        let nearly = |part: u32, whole: u32| part <= whole && part >= whole - whole / 50;
        self.crop.or_else(|| self.photo.pixels()).or_else(|| {
            let raw = self.raw?;
            let jpeg = self.pictures.first().map(|picture| picture.size);
            jpeg.filter(|size| nearly(size.0, raw.0) && nearly(size.1, raw.1))
                .or(Some(raw))
        })
    }

    /// The smallest picture that fills a square of `side` pixels, or else
    /// the largest.
    pub(crate) fn thumbnail(&self, side: u32) -> usize {
        let Some(&largest) = self.pictures.first() else {
            return 0;
        };
        self.pictures
            .iter()
            .rposition(|picture| {
                picture.is_like(largest) && picture.size.0.max(picture.size.1) >= side
            })
            .unwrap_or(0)
    }
}
