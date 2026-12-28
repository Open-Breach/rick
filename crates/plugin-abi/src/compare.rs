//! What a comparison found, as the structures of the contract, and back.

use std::ops::Range;
use std::sync::Arc;

use ext::{Diff, FolderDiff, FolderRow, Hunk, HunkKind, RowStatus, Side, TextDiff};

use crate::args::{Args, Fault, Pack, bad, location, missing, raw_location, time_of, time_parts};
use crate::content::each;
use crate::contract::compared_given;
use crate::convert::{Named as _, lossy};
use crate::raw::{RickArray, RickBytes, RickComparedRow, RickComparedSide, RickHunk};

/// What a comparison came to: the difference, or why there is none.
pub type Compared = Result<Arc<Diff>, String>;

impl Pack<'_> {
    /// What a comparison came to.
    pub fn compared(&mut self, result: Compared) {
        let diff = match result {
            Ok(diff) => diff,
            Err(error) => return self.text("error", error),
        };
        match &*diff {
            Diff::Text(text) => self.record("text", |record| {
                let lines = |line: &String| RickBytes::of(line.as_bytes());
                record.structures("left", &text.left, |_, line| lines(line));
                record.structures("right", &text.right, |_, line| lines(line));
                record.structures("hunks", &text.hunks, |_, hunk| RickHunk {
                    left_start: hunk.left.start as u64,
                    left_end: hunk.left.end as u64,
                    right_start: hunk.right.start as u64,
                    right_end: hunk.right.end as u64,
                    kind: hunk.kind.number(),
                    reserved: 0,
                });
            }),
            Diff::Folders(folders) => self.record("folders", |record| {
                record.own_location("left", folders.left.clone());
                record.own_location("right", folders.right.clone());
                record.structures("rows", &folders.rows, |pack, row| RickComparedRow {
                    name: RickBytes::of(row.name.as_bytes()),
                    left: pack.array::<RickComparedSide>(row.left.iter().map(raw_side).collect()),
                    right: pack.array::<RickComparedSide>(row.right.iter().map(raw_side).collect()),
                    status: row.status.number(),
                    reserved: 0,
                });
            }),
            Diff::Binary { identical } => self.bool("identical", *identical),
        }
        self.keep(vec![diff]);
    }
}

fn raw_side(side: &Side) -> RickComparedSide {
    let mut given = 0;
    let mut note = |there: bool, bit| given |= if there { bit } else { 0 };
    note(side.is_dir, compared_given::DIR);
    note(side.size.is_some(), compared_given::SIZE);
    note(side.modified.is_some(), compared_given::MODIFIED);
    let (modified_secs, modified_nanos) = side.modified.map_or((0, 0), time_parts);
    RickComparedSide {
        location: raw_location(&side.location),
        size: side.size.unwrap_or(0),
        modified_secs,
        modified_nanos,
        given,
    }
}

impl Args<'_> {
    /// What a comparison came to.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is nothing this side knows, or not whole.
    pub fn compared(&mut self) -> Result<Result<Diff, String>, Fault> {
        if let Some(error) = self.text("error") {
            return Ok(Err(error.to_owned()));
        }
        Ok(Ok(if self.given("text") {
            Diff::Text(self.record("text")?.text_diff()?)
        } else if self.given("folders") {
            Diff::Folders(self.record("folders")?.folder_diff()?)
        } else if self.given("identical") {
            Diff::Binary {
                identical: self.bool("identical"),
            }
        } else {
            return Err(missing("text"));
        }))
    }

    fn text_diff(&self) -> Result<TextDiff, Fault> {
        let lines = |name| -> Result<Vec<String>, Fault> {
            let array = self.array::<RickBytes>(name)?;
            // SAFETY: an array of texts, lent while these arguments are, and
            // so are the texts.
            Ok(unsafe { each::<RickBytes>(array).map(|line| lossy(line)) }.collect())
        };
        let (left, right) = (lines("left")?, lines("right")?);
        let mut hunks = Vec::new();
        let (mut at_left, mut at_right) = (0, 0);
        // SAFETY: an array of hunks, lent while these arguments are.
        for raw in unsafe { each::<RickHunk>(self.array::<RickHunk>("hunks")?) } {
            // Whoever draws them goes by their lines.
            hunks.push(Hunk {
                kind: HunkKind::numbered(raw.kind).unwrap_or(HunkKind::Replace),
                left: follows(&mut at_left, raw.left_start, raw.left_end)?,
                right: follows(&mut at_right, raw.right_start, raw.right_end)?,
            });
        }
        if (at_left, at_right) != (left.len(), right.len()) {
            return Err(bad("a comparison that does not cover its texts"));
        }
        Ok(TextDiff { left, right, hunks })
    }

    fn folder_diff(&self) -> Result<FolderDiff, Fault> {
        // SAFETY: an array of rows, lent while these arguments are.
        let rows = unsafe { each::<RickComparedRow>(self.array::<RickComparedRow>("rows")?) };
        let row = |raw: RickComparedRow| {
            Ok(FolderRow {
                // SAFETY: what a row points to is lent like the row.
                name: unsafe { lossy(raw.name) },
                status: RowStatus::numbered(raw.status).unwrap_or(RowStatus::Changed),
                // SAFETY: as above.
                left: unsafe { self.side(raw.left) }?,
                // SAFETY: as above.
                right: unsafe { self.side(raw.right) }?,
            })
        };
        Ok(FolderDiff {
            left: self.location("left")?.clone(),
            right: self.location("right")?.clone(),
            rows: rows.map(row).collect::<Result<_, Fault>>()?,
        })
    }

    /// # Safety
    ///
    /// If it is an array of sides, they are there while this reads them.
    unsafe fn side(&self, array: RickArray) -> Result<Option<Side>, Fault> {
        // SAFETY: the caller's word.
        let Some(raw) = unsafe { each::<RickComparedSide>(array) }.next() else {
            return Ok(None);
        };
        let given = |bit| raw.given & bit != 0;
        // SAFETY: as above.
        let at = unsafe { location(self.link(), raw.location) }.map_err(bad)?;
        Ok(Some(Side {
            location: at.ok_or_else(|| missing("location"))?,
            is_dir: given(compared_given::DIR),
            size: given(compared_given::SIZE).then_some(raw.size),
            modified: given(compared_given::MODIFIED)
                .then(|| time_of(raw.modified_secs, raw.modified_nanos))
                .flatten(),
        }))
    }
}

/// The lines from `start` to `end`, which go on `at` where the last ended.
/// A side without lines, that of an insertion say, is put there: programs
/// that compare texts do not agree on where it is, and nobody draws it.
fn follows(at: &mut usize, start: u64, end: u64) -> Result<Range<usize>, Fault> {
    if start == end {
        return Ok(*at..*at);
    }
    let end = usize::try_from(end).ok().filter(|end| *end >= *at);
    match end {
        Some(end) if start == *at as u64 => Ok(std::mem::replace(at, end)..end),
        _ => Err(bad("a comparison whose parts do not follow each other")),
    }
}
