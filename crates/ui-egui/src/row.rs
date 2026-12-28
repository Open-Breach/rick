//! The row a setting, a form's field and a described switch are drawn as:
//! a title, an optional description under it, and a control.
//!
//! Every such row in Rick goes through this module, so its three rules
//! hold everywhere (PR 378, the decision of 2026-12-03):
//!
//! 1. [`GAP`] px stand between the title and the description.
//! 2. The title and the description are one block, centred vertically on
//!    the row's control, which stands at the middle of the row's height. A
//!    row without a description centres its title the same way.
//! 3. The controls of one card or page stand in one column: they share a
//!    left edge and a width. [`trailing`] with [`Slot::Column`] is the
//!    column at the right of the settings' rows, [`labelled`] the one
//!    right of a form's labels.
//!
//! [`Text`] is the block alone, for a row that lays out more than a title
//! and a control: an icon before the text, a second line under it.

use std::sync::Arc;

use egui::{Align, Color32, FontId, Galley, Rect, Sense, pos2, vec2};

use crate::theme::{self, TEXT_BODY, TEXT_SECONDARY};
use crate::widgets;

/// The room between a row's title and its description.
pub const GAP: f32 = 4.0;
/// The room between a row's text and the control at its right.
pub const TEXT_GAP: f32 = 16.0;
/// What a row's text keeps of its row, the room before the control
/// included, however wide the control would be.
pub const TEXT_MIN: f32 = 120.0;
/// The room between a form's label and its control.
pub const LABEL_GAP: f32 = 12.0;

/// A row's text: the title in the body size and, [`GAP`] under it, the
/// description in 12 px `text/secondary`.
#[derive(Debug, Clone, Copy)]
pub struct Text<'a> {
    title: &'a str,
    description: Option<&'a str>,
    colour: Option<Color32>,
    wrap_title: bool,
    wrap_description: bool,
    spoken: bool,
}

impl<'a> Text<'a> {
    /// `title` in `text/primary` over `description`, each one line, cut
    /// with an ellipsis where it is longer and whole under the pointer
    /// then. An empty description is none.
    #[must_use]
    pub fn new(title: &'a str, description: Option<&'a str>) -> Self {
        Self {
            title,
            description: description.filter(|text| !text.is_empty()),
            colour: None,
            wrap_title: false,
            wrap_description: false,
            spoken: true,
        }
    }

    /// The title in `colour`: a form's label is `text/secondary`.
    #[must_use]
    pub fn colour(mut self, colour: Color32) -> Self {
        self.colour = Some(colour);
        self
    }

    /// The title wrapped to its width, not cut: a form's label.
    #[must_use]
    pub fn wrapped_title(mut self) -> Self {
        self.wrap_title = true;
        self
    }

    /// The description wrapped to its width, not cut.
    #[must_use]
    pub fn wrapped_description(mut self) -> Self {
        self.wrap_description = true;
        self
    }

    /// The title painted only, where the row's control carries it as its
    /// name and a second label of the same text would be read twice.
    #[must_use]
    pub fn unspoken_title(mut self) -> Self {
        self.spoken = false;
        self
    }

    /// The title and the description laid out for `width`.
    fn galleys(&self, ui: &egui::Ui, width: f32) -> (Arc<Galley>, Option<Arc<Galley>>) {
        let scheme = theme::scheme(ui);
        let layout = |text: &str, size: f32, colour: Color32, wrap: bool| {
            let font = FontId::proportional(size);
            if wrap {
                ui.painter()
                    .layout(text.to_owned(), font, colour, width.max(0.0))
            } else {
                widgets::elided(ui, text, font, colour, width)
            }
        };
        let title = layout(
            self.title,
            TEXT_BODY,
            self.colour.unwrap_or(scheme.text_primary),
            self.wrap_title,
        );
        let description = self.description.map(|text| {
            layout(
                text,
                TEXT_SECONDARY,
                scheme.text_secondary,
                self.wrap_description,
            )
        });
        (title, description)
    }

    /// The height the block takes at `width`.
    #[must_use]
    pub fn height(&self, ui: &egui::Ui, width: f32) -> f32 {
        let (title, description) = self.galleys(ui, width);
        title.size().y + description.map_or(0.0, |galley| GAP + galley.size().y)
    }

    /// Draws the block in the width of `rect`, centred on the middle of
    /// its height, where the row's control stands. Returns the rect the
    /// block took.
    pub fn show(&self, ui: &mut egui::Ui, rect: Rect) -> Rect {
        let height = self.height(ui, rect.width());
        self.show_at(
            ui,
            pos2(rect.left(), rect.center().y - height / 2.0),
            rect.width(),
        )
    }

    /// Draws the block `width` wide from `top_left` down, for a row that
    /// places it itself. Returns the rect the block took.
    pub fn show_at(&self, ui: &mut egui::Ui, top_left: egui::Pos2, width: f32) -> Rect {
        let (title, description) = self.galleys(ui, width);
        let title_rect = Rect::from_min_size(top_left, title.size());
        let mut block = title_rect;
        paint(ui, title_rect, title, self.title, self.spoken);
        if let (Some(galley), Some(text)) = (description, self.description) {
            let rect =
                Rect::from_min_size(pos2(top_left.x, title_rect.bottom() + GAP), galley.size());
            block = block.union(rect);
            paint(ui, rect, galley, text, true);
        }
        block
    }
}

/// Paints `galley` at `rect`. `spoken`, the line is a label for a screen
/// reader, with the whole `text` as its name; a line that was cut shows
/// the whole text under the pointer.
fn paint(ui: &mut egui::Ui, rect: Rect, galley: Arc<Galley>, text: &str, spoken: bool) {
    let cut = galley.elided;
    ui.painter().galley(rect.min, galley, Color32::PLACEHOLDER);
    if !spoken && !cut {
        return;
    }
    // The same text may stand twice in one page: the place tells them
    // apart.
    let place = (rect.left().to_bits(), rect.top().to_bits());
    let response = ui.interact(
        rect,
        ui.id().with(("row-text", text, place)),
        Sense::hover(),
    );
    if spoken {
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.to_owned())
        });
    }
    if cut {
        response.on_hover_text(text);
    }
}

/// Where the control of a [`trailing`] row stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    /// In the column its card or page shares: this wide, ending at the
    /// row's right edge. A dropdown, a text field and a segmented control
    /// fill it, so they have one left edge and one width. The column
    /// leaves the text [`TEXT_MIN`] of the row.
    Column(f32),
    /// At the row's right edge, as wide as it is: a switch, a button, a
    /// pill. The first widget added is the one at the edge.
    End,
}

impl Slot {
    /// The room for the text of a row `row` wide whose control takes
    /// `control`, which is what [`Slot::Column`] gives it.
    #[must_use]
    pub fn text_width(self, row: f32, control: f32) -> f32 {
        let control = match self {
            Self::Column(width) => width,
            Self::End => control,
        };
        row - control.min(row - TEXT_MIN).max(0.0) - TEXT_GAP
    }
}

/// A row with its text at the left and its control at the right, in
/// `rect`: `control` lays the control out in its `slot`, centred on the
/// row's height, and `text` takes what the control leaves, centred on
/// the same line. Returns what `control` does and the width it took.
pub fn trailing<R>(
    ui: &mut egui::Ui,
    rect: Rect,
    text: &Text<'_>,
    slot: Slot,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, f32) {
    let (left, layout) = match slot {
        Slot::Column(width) => (
            rect.right() - width.min(rect.width() - TEXT_MIN).max(0.0),
            egui::Layout::left_to_right(Align::Center),
        ),
        Slot::End => (
            (rect.left() + TEXT_MIN).min(rect.right()),
            egui::Layout::right_to_left(Align::Center),
        ),
    };
    let mut control_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(left, rect.top()), rect.max))
            .layout(layout),
    );
    control_ui.spacing_mut().item_spacing.x = 8.0;
    let result = control(&mut control_ui);
    let control_left = match slot {
        Slot::Column(_) => left,
        Slot::End => control_ui.min_rect().left().min(rect.right()),
    };
    text.show(
        ui,
        Rect::from_min_max(rect.min, pos2(control_left - TEXT_GAP, rect.bottom())),
    );
    (result, rect.right() - control_left)
}

/// A row of a form's grid in `rect`: `text` in the label column, `label`
/// wide with [`LABEL_GAP`] of it left free, centred on the row's height.
/// Returns the column right of it, which the row's control fills: every
/// row of the grid has it at the same edge and of the same width. What
/// is laid out in it is centred on the row's height.
pub fn labelled(ui: &mut egui::Ui, rect: Rect, label: f32, text: &Text<'_>) -> egui::Ui {
    let split = (rect.left() + label).min(rect.right());
    text.show(
        ui,
        Rect::from_min_max(rect.min, pos2(split - LABEL_GAP, rect.bottom())),
    );
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(split, rect.top()), rect.max))
            .layout(egui::Layout::left_to_right(Align::Center)),
    )
}

/// The size a control takes that fills its [`Slot::Column`] or the column
/// of a [`labelled`] row, `height` tall.
#[must_use]
pub fn fill(ui: &egui::Ui, height: f32) -> egui::Vec2 {
    vec2(ui.available_width(), height)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `test` in one frame of a context of its own.
    fn run(test: impl FnMut(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), test);
        // No renderer takes the font atlas in a unit test.
        output.textures_delta.clear();
    }

    const ROW: Rect = Rect::from_min_max(pos2(40.0, 100.0), pos2(640.0, 158.0));

    /// PR 378, rules 1 and 2: the description starts 4 px under the
    /// title, and the two as one block have the row's middle, where the
    /// control stands, as their own; a title alone has it too.
    #[test]
    fn the_title_and_the_description_are_one_block_centred_on_the_control() {
        run(|ui| {
            let described = Text::new("Start with", Some("What Rick opens with"));
            let block = described.show(ui, ROW);
            let (title, description) = described.galleys(ui, ROW.width());
            let description = description.map_or(0.0, |galley| galley.size().y);
            assert!(description > 0.0);
            let gap = block.height() - title.size().y - description;
            assert!((gap - GAP).abs() < 0.01, "{gap} px between the two");
            assert!((GAP - 4.0).abs() < f32::EPSILON);
            assert!(
                (block.center().y - ROW.center().y).abs() < 0.01,
                "the block {block:?} is not centred in {ROW:?}"
            );
            assert!((block.left() - ROW.left()).abs() < 0.01);

            let alone = Text::new("Language", None).show(ui, ROW);
            assert!(
                (alone.center().y - ROW.center().y).abs() < 0.01,
                "{alone:?}"
            );
            assert!((alone.height() - title.size().y).abs() < 0.01);
            // An empty description is none, not a blank line.
            let empty = Text::new("Language", Some("")).show(ui, ROW);
            assert!((empty.height() - alone.height()).abs() < 0.01);
        });
    }

    /// PR 378, rule 3: the controls of rows that share a column have one
    /// left edge and one width, whatever the kind of control and however
    /// long the row's text is; a control at the row's end is as wide as it
    /// is, and the text ends [`TEXT_GAP`] before either.
    #[test]
    fn the_controls_of_a_column_share_their_left_edge_and_their_width() {
        run(|ui| {
            let long = "A description far too long for the room its row has left of the control, \
                        so it is cut with an ellipsis and never pushes the control aside";
            let mut slots = Vec::new();
            for (index, text) in [
                Text::new("Language", None),
                Text::new("Start with", Some(long)),
                Text::new(long, Some("Short")),
            ]
            .iter()
            .enumerate()
            {
                #[allow(clippy::cast_precision_loss)]
                let rect = ROW.translate(vec2(0.0, 60.0 * index as f32));
                let (slot, width) = trailing(ui, rect, text, Slot::Column(250.0), |ui| {
                    let (slot, _) = ui.allocate_exact_size(fill(ui, 36.0), Sense::hover());
                    slot
                });
                assert!((slot.center().y - rect.center().y).abs() < 0.01);
                assert!((width - 250.0).abs() < 0.01, "{width}");
                assert!(
                    text.galleys(ui, slot.left() - TEXT_GAP - rect.left())
                        .0
                        .size()
                        .x
                        <= slot.left() - TEXT_GAP - rect.left() + 0.01
                );
                slots.push(slot);
            }
            for slot in &slots {
                assert!(
                    (slot.left() - (ROW.right() - 250.0)).abs() < 0.01,
                    "{slot:?}"
                );
                assert!((slot.width() - 250.0).abs() < 0.01, "{slot:?}");
            }
            // A column wider than the row leaves the text its share.
            let (wide, _) = trailing(
                ui,
                ROW,
                &Text::new("Language", None),
                Slot::Column(900.0),
                |ui| ui.allocate_exact_size(fill(ui, 36.0), Sense::hover()).0,
            );
            assert!(
                (wide.left() - (ROW.left() + TEXT_MIN)).abs() < 0.01,
                "{wide:?}"
            );
            // A switch stands at the row's end, as wide as it is.
            let (end, width) = trailing(
                ui,
                ROW,
                &Text::new("Zebra stripes", None),
                Slot::End,
                |ui| ui.allocate_exact_size(vec2(32.0, 18.0), Sense::hover()).0,
            );
            assert!((end.right() - ROW.right()).abs() < 0.01, "{end:?}");
            assert!((end.width() - 32.0).abs() < 0.01);
            assert!((width - 32.0).abs() < 0.01, "{width}");
            assert!((end.center().y - ROW.center().y).abs() < 0.01);
        });
    }

    /// PR 378, rules 2 and 3 in a form's grid: the label, wrapped where it
    /// is long, is centred on the row, and every row's control column
    /// starts at the same edge and ends at the row's.
    #[test]
    fn a_forms_label_is_centred_and_its_controls_fill_one_column() {
        run(|ui| {
            let mut columns = Vec::new();
            for (index, label) in ["Name", "Secret access key of the bucket's owner"]
                .iter()
                .enumerate()
            {
                #[allow(clippy::cast_precision_loss)]
                let rect = ROW.translate(vec2(0.0, 60.0 * index as f32));
                let text = Text::new(label, None).wrapped_title();
                // The block alone, beside the grid, to see where it stands.
                let beside = rect.translate(vec2(700.0, 0.0));
                let block = text.show(
                    ui,
                    Rect::from_min_max(
                        beside.min,
                        pos2(beside.left() + 128.0 - LABEL_GAP, beside.bottom()),
                    ),
                );
                assert!((block.center().y - rect.center().y).abs() < 0.01, "{label}");
                assert!(
                    block.width() <= 128.0 - LABEL_GAP + 0.01,
                    "{label}: {block:?}"
                );
                let mut control = labelled(ui, rect, 128.0, &text);
                let (slot, _) = control.allocate_exact_size(fill(&control, 36.0), Sense::hover());
                assert!((slot.center().y - rect.center().y).abs() < 0.01);
                columns.push(slot);
            }
            assert!(columns[1].height() > 0.0);
            for slot in &columns {
                assert!(
                    (slot.left() - (ROW.left() + 128.0)).abs() < 0.01,
                    "{slot:?}"
                );
                assert!((slot.right() - ROW.right()).abs() < 0.01, "{slot:?}");
            }
        });
    }
}
