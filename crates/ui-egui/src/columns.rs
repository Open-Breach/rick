//! Which columns the details list has and in what order (SPEC.md *File
//! list*): the header's titles sort on a click and move by a drag, and a
//! right-click on the header lists every column with a tick. The choice is
//! the tab's, beside its widths.

use std::collections::BTreeMap;

use egui::Sense;
use ext::{ColumnDef, t};
use model::{Column, SortDir, Tab};

use crate::menus;
use crate::shell::{PaneCx, Request};
use crate::theme::{self, TEXT_SECONDARY};
use crate::views::NAME_INSET;

/// The list's own columns in their default order; the decorators' columns
/// follow them.
const OWN: [Column; 6] = [
    Column::Name,
    Column::Size,
    Column::Type,
    Column::Modified,
    Column::Created,
    Column::Accessed,
];

/// The id of a column in the tab's maps: the list's own, then the
/// decorators' columns by their own ids.
pub(crate) fn key(column: Column) -> &'static str {
    match column {
        Column::Name => "name",
        Column::Size => "size",
        Column::Type => "type",
        Column::Modified => "modified",
        Column::Created => "created",
        Column::Accessed => "accessed",
        Column::Items => "items",
    }
}

/// The list's own column with this id.
fn own(id: &str) -> Option<Column> {
    OWN.into_iter().find(|column| key(*column) == id)
}

/// The title of a column.
pub(crate) fn title(id: &str, extra: &[ColumnDef]) -> String {
    match id {
        "name" => t!("list-column-name"),
        "size" => t!("list-column-size"),
        "type" => t!("list-column-type"),
        "modified" => t!("list-column-modified"),
        "created" => t!("list-column-created"),
        "accessed" => t!("list-column-accessed"),
        _ => extra
            .iter()
            .find(|d| d.id.0 == id)
            .map_or_default(|d| d.label.get()),
    }
}

/// The ids of every column there is, shown or not, in the tab's order. One
/// the order does not name, as a plugin's added since, is at the end.
fn all(tab: &Tab, extra: &[ColumnDef]) -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = OWN.into_iter().map(key).collect();
    ids.extend(extra.iter().map(|def| def.id.0));
    ids.sort_by_key(|id| {
        tab.column_order
            .iter()
            .position(|other| other == id)
            .unwrap_or(usize::MAX)
    });
    ids
}

/// Whether the user chose to see the column: it keeps its place in a
/// narrow pane.
pub(crate) fn chosen(tab: &Tab, id: &str) -> bool {
    tab.columns_shown.get(id) == Some(&true)
}

/// The ids of the columns the tab shows, in order: all but Created and
/// Accessed unless the user chose otherwise, and always Name.
pub(crate) fn wanted(tab: &Tab, extra: &[ColumnDef]) -> Vec<&'static str> {
    all(tab, extra)
        .into_iter()
        .filter(|id| {
            *id == "name"
                || tab
                    .columns_shown
                    .get(*id)
                    .copied()
                    .unwrap_or(!matches!(*id, "created" | "accessed"))
        })
        .collect()
}

/// A column being dragged by its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnDrag {
    /// The column.
    id: &'static str,
    /// Where it would go: before the shown column of this index, after the
    /// last at their count.
    to: usize,
}

/// The header's cells as they are drawn, for what is done to them after
/// the table.
#[derive(Debug, Default)]
pub(crate) struct Header {
    cells: Vec<(&'static str, egui::Response)>,
}

impl Header {
    /// The right edge of every cell: the boundaries between the columns.
    pub(crate) fn edges(&self) -> Vec<f32> {
        self.cells
            .iter()
            .map(|(_, cell)| cell.rect.right())
            .collect()
    }

    /// One title: 12 px `text/secondary`, the sort glyph after the sorted
    /// column's. The whole cell is one widget, so that it can be taken by
    /// anything beside the text too.
    pub(crate) fn cell(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        is_last: bool,
        cx: &PaneCx<'_>,
        extra: &[ColumnDef],
    ) {
        let sort = cx.tab.sort;
        let mut text = title(id, extra);
        if own(id) == Some(sort.by) {
            text.push(' ');
            text.push_str(match sort.dir {
                SortDir::Ascending => crate::icons::SORT_ASC,
                SortDir::Descending => crate::icons::SORT_DESC,
            });
        }
        let rect = ui.max_rect();
        let response = ui.interact(
            rect,
            egui::Id::new(("column-title", cx.tab_id, id)),
            Sense::CLICK | Sense::DRAG,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text.clone())
        });
        // The first title starts where the rows' content does, and a last
        // column's text on the right ends as far from the pane's edge.
        let (at, align) = if id == key(Column::Size) {
            let inset = if is_last { NAME_INSET } else { 0.0 };
            (rect.right() - inset, egui::Align2::RIGHT_CENTER)
        } else {
            let inset = if self.cells.is_empty() {
                NAME_INSET
            } else {
                0.0
            };
            (rect.left() + inset, egui::Align2::LEFT_CENTER)
        };
        let scheme = theme::scheme(ui);
        let dragged = cx.tab_ui.column_drag.is_some_and(|drag| drag.id == id);
        ui.painter().text(
            egui::pos2(at, rect.center().y),
            align,
            text,
            egui::FontId::proportional(TEXT_SECONDARY),
            if dragged {
                scheme.accent_focus
            } else {
                scheme.text_secondary
            },
        );
        self.cells.push((id, response));
    }

    /// What the user did with the titles: a click sorts, a drag moves the
    /// column to where the line in `accent/focus` stands, and a right-click
    /// anywhere on the `band` opens the menu of the columns.
    pub(crate) fn finish(
        self,
        ui: &mut egui::Ui,
        cx: &mut PaneCx<'_>,
        band: egui::Response,
        extra: &[ColumnDef],
    ) {
        for (id, cell) in &self.cells {
            if cell.clicked()
                && let Some(by) = own(id)
            {
                let dir = match cx.tab.sort {
                    model::Sort {
                        by: sorted,
                        dir: SortDir::Ascending,
                        ..
                    } if sorted == by => SortDir::Descending,
                    _ => SortDir::Ascending,
                };
                cx.requests.push(Request::Command(app::Command::Sort {
                    pane: cx.pane,
                    by,
                    dir,
                }));
            }
            self.dragged(ui, cx, &band, id, cell, extra);
        }
        if ui.ctx().dragged_id().is_none() {
            cx.tab_ui.column_drag = None;
        }
        let shown: Vec<&'static str> = self.cells.iter().map(|(id, _)| *id).collect();
        let whole = self
            .cells
            .into_iter()
            .fold(band, |whole, (_, cell)| whole.union(cell));
        menus::context_popup(&whole)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| menus::card_contents(ui, |ui| menu(ui, cx, &shown, extra)));
    }

    /// The drag of one title.
    fn dragged(
        &self,
        ui: &egui::Ui,
        cx: &mut PaneCx<'_>,
        band: &egui::Response,
        id: &'static str,
        cell: &egui::Response,
        extra: &[ColumnDef],
    ) {
        if cell.dragged_by(egui::PointerButton::Primary)
            && let Some(pointer) = cell.interact_pointer_pos()
        {
            let to = self
                .cells
                .iter()
                .filter(|(_, other)| other.rect.center().x < pointer.x)
                .count();
            cx.tab_ui.column_drag = Some(ColumnDrag { id, to });
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let half_gap = ui.spacing().item_spacing.x / 2.0;
            let x = match self.cells.get(to) {
                Some((_, before)) => before.rect.left() - half_gap,
                None => band.rect.right() - 1.0,
            };
            ui.painter().vline(
                x.max(band.rect.left() + 1.0),
                band.rect.y_range(),
                egui::Stroke::new(2.0, theme::scheme(ui).accent_focus),
            );
        }
        // Escape takes the drag away before the button comes up.
        if cell.drag_stopped()
            && let Some(drag) = cx.tab_ui.column_drag.take_if(|drag| drag.id == id)
        {
            let mut order = all(cx.tab, extra);
            let before = order.clone();
            order.retain(|other| *other != id);
            // Beside the shown column before the place; the hidden ones
            // keep theirs.
            let at = self.cells[..drag.to]
                .iter()
                .rev()
                .find(|(other, _)| *other != id)
                .and_then(|(other, _)| order.iter().position(|o| o == other))
                .map_or(0, |i| i + 1);
            order.insert(at, id);
            if order != before {
                cx.requests
                    .push(Request::Command(app::Command::ColumnOrder {
                        tab: cx.tab_id,
                        order: order.into_iter().map(ToOwned::to_owned).collect(),
                    }));
            }
        }
    }
}

/// The header's menu: every column there is, a tick at the ones the header
/// has now, and Name, which always stays. It stays open for the next tick.
fn menu(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, shown: &[&'static str], extra: &[ColumnDef]) {
    for id in all(cx.tab, extra) {
        let label = title(id, extra);
        if id == key(Column::Name) {
            menus::greyed_item(
                ui,
                Some(crate::icons::DONE),
                &label,
                &t!("list-column-name-stays"),
            );
            continue;
        }
        let on = shown.contains(&id);
        if menus::check_item(ui, &label, on).clicked() {
            cx.requests
                .push(Request::Command(app::Command::ShowColumns {
                    tab: cx.tab_id,
                    columns: BTreeMap::from([(id.to_owned(), !on)]),
                }));
        }
    }
}
