//! What a decorator says besides its decorations: its section of the info
//! panel, and the earlier states of a folder.

use ext::{PanelSection, TimePoint, Timeline};

use crate::args::{Args, Fault, Pack, missing};

impl Pack<'_> {
    /// A section of the info panel.
    pub fn panel(&mut self, name: &str, panel: PanelSection) {
        self.record(name, |record| {
            record.text("title", panel.title);
            record.records("rows", panel.rows, |row, (name, value)| {
                row.text("name", name);
                row.text("value", value);
            });
        });
    }

    /// The earlier states of a folder.
    pub fn timeline(&mut self, timeline: Timeline) {
        self.own_location("live", timeline.live);
        self.records("points", timeline.points, |record, point| {
            record.time("time", point.time);
            record.text("label", point.label);
            record.text("source", point.source);
            record.own_location("at", point.location);
        });
    }
}

impl Args<'_> {
    /// A section of the info panel.
    ///
    /// # Errors
    ///
    /// [`Fault::Failed`] when there is none or a text is missing.
    pub fn panel(&mut self, name: &str) -> Result<PanelSection, Fault> {
        let mut record = self.record(name)?;
        let rows = record.records("rows");
        let row = |row: &Args<'_>| {
            Ok((
                row.some_text("name")?.to_owned(),
                row.some_text("value")?.to_owned(),
            ))
        };
        Ok(PanelSection {
            title: record.some_text("title")?.to_owned(),
            rows: rows.iter().map(row).collect::<Result<_, Fault>>()?,
        })
    }

    /// The earlier states of a folder; `None` when there are none.
    ///
    /// # Errors
    ///
    /// [`Fault::Failed`] when a state does not say when or where it is.
    pub fn timeline(&mut self) -> Result<Option<Timeline>, Fault> {
        if !self.given("live") {
            return Ok(None);
        }
        let live = self.location("live")?.clone();
        let point = |record: &Args<'_>| {
            Ok(TimePoint {
                time: record.time("time").ok_or_else(|| missing("time"))?,
                label: record.some_text("label")?.to_owned(),
                source: record.some_text("source")?.to_owned(),
                location: record.location("at")?.clone(),
            })
        };
        let points = self.records("points");
        let points = points.iter().map(point).collect::<Result<_, Fault>>()?;
        Ok(Some(Timeline { live, points }))
    }
}
