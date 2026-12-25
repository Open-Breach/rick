//! The selection rectangle: a drag that begins on the empty space of the
//! file list draws one and selects every entry it touches, in the details,
//! tree, list and icon views alike.
//!
//! What a rectangle touches is worked out from how the view lays its
//! entries out ([`Arrangement`]), not from the rows drawn, since only those
//! in view are: a rectangle that scrolled along keeps what it passed.

use std::ops::Range;

use egui::{PointerButton, Pos2, Rect, Vec2, vec2};
use model::SelectionChange;
use types::EntryId;

use crate::shell::{PaneCx, Request};
use crate::theme;

/// This close to the edge of the list, or past it, the rectangle scrolls
/// the list.
const EDGE: f32 = 24.0;
/// How fast it scrolls: points a second for each point the pointer is
/// into the edge, up to the most.
const SPEED: f32 = 20.0;
const FASTEST: f32 = 1500.0;

/// How a view lays its entries out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    /// One under the other across the whole width, `height` each, the
    /// first at `top`: the details and tree views.
    Lines {
        /// Where the first line begins.
        top: f32,
        /// The height of a line.
        height: f32,
    },
    /// In lines of `columns` cells with `gap` between them: the icon view.
    Grid {
        /// How many cells a line holds.
        columns: usize,
        /// The size of a cell.
        cell: Vec2,
        /// The room between two cells.
        gap: Vec2,
    },
    /// In columns of `rows` cells, the first at `start`: the List view.
    Columns {
        /// How many cells a column holds.
        rows: usize,
        /// The size of a cell.
        cell: Vec2,
        /// Where the first cell begins.
        start: Vec2,
    },
}

/// The entries of a view as they were laid out in the last frame, their
/// places in points from the content's top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrangement {
    /// Where the content shows, on the screen.
    pub viewport: Rect,
    /// How far the content is scrolled.
    pub offset: Vec2,
    /// How large the content is.
    pub content: Vec2,
    /// How many entries there are; in a grouped list how many lines, the
    /// headers among them.
    pub count: usize,
    /// How they are laid out.
    pub order: Order,
}

impl Arrangement {
    /// The entries `area` touches, in ranges of their indices in
    /// ascending order.
    #[must_use]
    pub fn touched(&self, area: Rect) -> Vec<Range<usize>> {
        let ranges = match self.order {
            Order::Lines { top, height } => {
                vec![span(area.y_range(), top, height, height, self.count as f32)]
            }
            Order::Grid { columns, cell, gap } => {
                let lines = self.count.div_ceil(columns.max(1));
                let across = span(area.x_range(), 0.0, cell.x, cell.x + gap.x, columns as f32);
                span(area.y_range(), 0.0, cell.y, cell.y + gap.y, lines as f32)
                    .map(|line| line * columns + across.start..line * columns + across.end)
                    .collect()
            }
            Order::Columns { rows, cell, start } => {
                let columns = self.count.div_ceil(rows.max(1));
                let down = span(area.y_range(), start.y, cell.y, cell.y, rows as f32);
                span(area.x_range(), start.x, cell.x, cell.x, columns as f32)
                    .map(|column| column * rows + down.start..column * rows + down.end)
                    .collect()
            }
        };
        ranges
            .into_iter()
            .map(|r| r.start..r.end.min(self.count))
            .filter(|r| r.start < r.end)
            .collect()
    }

    /// `at`, a point of the screen, as a point of the content.
    fn content_of(&self, at: Pos2) -> Pos2 {
        at - self.viewport.min.to_vec2() + self.offset
    }

    /// The other way round.
    fn screen_of(&self, at: Pos2) -> Pos2 {
        at + self.viewport.min.to_vec2() - self.offset
    }
}

/// Which of `count` cells in a row, `size` large and `pitch` apart from
/// `start` on, `along` touches.
fn span(along: egui::Rangef, start: f32, size: f32, pitch: f32, count: f32) -> Range<usize> {
    if pitch <= 0.0 {
        return 0..0;
    }
    let first = (((along.min - start - size) / pitch).floor() + 1.0).clamp(0.0, count);
    let end = ((along.max - start) / pitch).ceil().clamp(first, count);
    first as usize..end as usize
}

/// A rectangle being drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Marquee {
    /// Where the drag began, in the content's points, so that the corner
    /// stays on what it was put on while the list scrolls.
    origin: Pos2,
    /// What was selected and stays so: everything, out of sight or not,
    /// when the drag began with Ctrl/Cmd or Shift held, nothing otherwise.
    base: Vec<EntryId>,
    /// What the last frame touched: `None` before the first.
    touched: Option<Vec<Range<usize>>>,
}

/// Follows a drag of the primary button on `empty`, the list's empty
/// space: begins, moves and ends the rectangle, asks for the selection it
/// makes, scrolls at the edges and paints it. Called after the view was
/// drawn, which left its [`Arrangement`].
pub fn follow(ui: &egui::Ui, cx: &mut PaneCx<'_>, empty: &egui::Response) {
    let Some(view) = cx.tab_ui.arrangement else {
        cx.tab_ui.marquee = None;
        return;
    };
    if empty.drag_started_by(PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        let held = ui.input(|i| i.modifiers);
        let base = if held.command || held.shift {
            cx.tab.selection.iter().copied().collect()
        } else {
            Vec::new()
        };
        cx.tab_ui.last_click = None;
        cx.tab_ui.marquee = Some(Marquee {
            origin: view.content_of(from),
            base,
            touched: None,
        });
        if !cx.focused {
            cx.requests.push(Request::FocusPane(cx.pane));
        }
    }
    let Some(mut marquee) = cx.tab_ui.marquee.take() else {
        return;
    };
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let (true, Some(pointer)) = (empty.dragged_by(PointerButton::Primary), pointer) else {
        // Let go: the keyboard goes on from what was selected.
        let ends = marquee.touched.as_deref().and_then(|ranges| {
            let (first, last) = (ranges.first()?.start, ranges.last()?.end - 1);
            Some((cx.tab.row(first)?.id, cx.tab.row(last)?.id))
        });
        if let Some((first, last)) = ends {
            cx.tab_ui.anchor = Some(first);
            cx.tab_ui.cursor = Some(last);
        }
        return;
    };
    let at = view.content_of(view.viewport.clamp(pointer));
    let area = Rect::from_two_pos(marquee.origin, at);
    let mut touched = view.touched(area);
    // Grouped, the lines are headers and rows.
    if let Some(grouping) = cx.tab.grouping() {
        touched = touched
            .into_iter()
            .map(|lines| grouping.rows_on(lines))
            .filter(|rows| !rows.is_empty())
            .collect();
    }
    if marquee.touched.as_ref() != Some(&touched) {
        let mut ids = marquee.base.clone();
        let known: std::collections::HashSet<EntryId> = ids.iter().copied().collect();
        ids.extend(
            touched
                .iter()
                .flat_map(Clone::clone)
                .filter_map(|index| cx.tab.row(index).map(|e| e.id))
                .filter(|id| !known.contains(id)),
        );
        cx.requests.push(Request::Command(app::Command::Select {
            pane: cx.pane,
            change: SelectionChange::Set(ids),
        }));
        marquee.touched = Some(touched);
    }
    cx.tab_ui.marquee = Some(marquee);
    scroll(ui, cx, &view, pointer);
    let scheme = theme::scheme(ui);
    ui.painter().with_clip_rect(view.viewport).rect(
        Rect::from_min_max(view.screen_of(area.min), view.screen_of(area.max)),
        0.0,
        scheme.accent_focus.gamma_multiply(0.15),
        egui::Stroke::new(1.0, scheme.accent_focus),
        egui::StrokeKind::Inside,
    );
}

/// Scrolls the list while the pointer is at one of its edges or past it,
/// the faster the farther.
fn scroll(ui: &egui::Ui, cx: &mut PaneCx<'_>, view: &Arrangement, pointer: Pos2) {
    let push = |at: f32, edges: egui::Rangef| {
        let into = (at - edges.max + EDGE).max(0.0) - (edges.min + EDGE - at).max(0.0);
        (into * SPEED).clamp(-FASTEST, FASTEST)
    };
    let speed = vec2(
        push(pointer.x, view.viewport.x_range()),
        push(pointer.y, view.viewport.y_range()),
    );
    let most = (view.content - view.viewport.size()).max(Vec2::ZERO);
    let step = speed * ui.input(|i| i.stable_dt).min(0.1);
    let to = (view.offset + step).clamp(Vec2::ZERO, most);
    if (to - view.offset).abs().max_elem() < 0.01 {
        return;
    }
    // The one direction the view scrolls in.
    cx.tab_ui.pending_offset = Some(match view.order {
        Order::Columns { .. } => to.x,
        Order::Lines { .. } | Order::Grid { .. } => to.y,
    });
    ui.request_repaint();
}

#[cfg(test)]
mod tests {
    use egui::pos2;

    use super::*;

    const NOTHING: [Range<usize>; 0] = [];

    fn arrangement(count: usize, order: Order) -> Arrangement {
        Arrangement {
            viewport: Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)),
            offset: Vec2::ZERO,
            content: Vec2::ZERO,
            count,
            order,
        }
    }

    fn area(from: (f32, f32), to: (f32, f32)) -> Rect {
        Rect::from_two_pos(pos2(from.0, from.1), pos2(to.0, to.1))
    }

    #[test]
    fn lines_are_touched_by_their_height_and_nothing_is_past_the_last() {
        let view = arrangement(
            4,
            Order::Lines {
                top: 0.0,
                height: 32.0,
            },
        );
        assert_eq!(view.touched(area((0.0, 40.0), (5.0, 70.0))), vec![1..3]);
        assert_eq!(view.touched(area((0.0, 33.0), (5.0, 60.0))), vec![1..2]);
        assert_eq!(view.touched(area((0.0, 100.0), (5.0, 900.0))), vec![3..4]);
        assert_eq!(view.touched(area((0.0, 129.0), (5.0, 900.0))), NOTHING);
    }

    #[test]
    fn a_grid_is_touched_by_the_cells_and_not_by_the_gaps() {
        let view = arrangement(
            8,
            Order::Grid {
                columns: 3,
                cell: vec2(100.0, 50.0),
                gap: vec2(10.0, 10.0),
            },
        );
        // The second and third cell of the first two lines.
        assert_eq!(
            view.touched(area((120.0, 20.0), (230.0, 65.0))),
            vec![1..3, 4..6]
        );
        // The last line has two cells.
        assert_eq!(view.touched(area((0.0, 125.0), (400.0, 160.0))), vec![6..8]);
        // Between two lines, and between two cells.
        assert_eq!(view.touched(area((0.0, 52.0), (400.0, 58.0))), NOTHING);
        assert_eq!(view.touched(area((102.0, 0.0), (108.0, 50.0))), NOTHING);
    }

    #[test]
    fn columns_are_touched_top_to_bottom_and_then_across() {
        let view = arrangement(
            10,
            Order::Columns {
                rows: 4,
                cell: vec2(200.0, 26.0),
                start: vec2(8.0, 6.0),
            },
        );
        assert_eq!(
            view.touched(area((100.0, 40.0), (300.0, 70.0))),
            vec![1..3, 5..7]
        );
        // The third column ends with its second entry.
        assert_eq!(
            view.touched(area((420.0, 0.0), (500.0, 200.0))),
            vec![8..10]
        );
        assert_eq!(view.touched(area((420.0, 70.0), (500.0, 90.0))), NOTHING);
    }
}
