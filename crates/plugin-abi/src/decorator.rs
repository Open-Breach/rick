//! What a decorator says besides its decorations: its section of the info
//! panel.

use ext::PanelSection;

use crate::args::{Args, Fault, Pack};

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
}
