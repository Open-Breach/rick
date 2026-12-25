//! The keyboard focus of a window: who has it, which keys it takes from
//! the file list, and the 2 px `accent/focus` ring that shows where it is
//! (specs/gui-look.md *Accessibility*).
//!
//! egui moves the focus from control to control with Tab, in the order
//! they are drawn. The file list is one stop on that way, [`list`]. It
//! also has the keyboard while nothing else does, which is how a window
//! starts and what a click into the list leaves.
//!
//! The ring is painted in one place, [`Ring`], around whatever has the
//! focus at the end of a pass, so that no control can forget it. A control
//! whose ring is not its own rectangle paints it itself and says so with
//! [`frame`] or [`shown`].

use egui::{Id, Key, Rect, Sense, StrokeKind, vec2};
use model::{TabId, WindowId};

use crate::theme;

/// A control lower or narrower than this has its ring around it, not on
/// its edge, where it would cover the control.
const SMALL: f32 = 24.0;

/// The keys a control uses itself while it has the focus, beside Enter and
/// Space, which press it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Keys {
    /// Every key: a console.
    All,
    /// These, with no modifier.
    Bare(&'static [Key]),
    /// The arrows with Shift or Mod: the divider between two panes.
    HeldArrows,
}

impl Keys {
    /// A slider's.
    pub(crate) const SLIDER: Self = Self::Bare(&[Key::ArrowLeft, Key::ArrowRight]);

    fn has(self, modifiers: egui::Modifiers, key: Key) -> bool {
        match self {
            Self::All => true,
            Self::Bare(keys) => modifiers.is_none() && keys.contains(&key),
            Self::HeldArrows => {
                (modifiers.shift || modifiers.command)
                    && matches!(
                        key,
                        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
                    )
            }
        }
    }
}

/// The control that painted its own ring in this pass.
#[derive(Clone, Copy)]
struct Shown(Id);

/// The control that uses some of the list's keys itself.
#[derive(Clone, Copy)]
struct Keeps(Id, Keys);

/// A control that has the focus and nothing to do with it.
#[derive(Clone, Copy)]
struct Idle(Id);

/// What had the focus when the last pass of a window ended, and whether it
/// is a text field.
#[derive(Clone, Copy)]
struct Last {
    focus: Id,
    text: bool,
}

fn last(ctx: &egui::Context) -> Option<Last> {
    remembered(ctx, "focus-last")
}

/// What is remembered of the window under `what`. The id is made before the
/// memory is opened: it asks the context for the window, and the context
/// locked twice waits for ever once another thread wants a frame between.
fn remembered<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, what: &str) -> Option<T> {
    let id = per_window(ctx, what);
    ctx.data(|d| d.get_temp(id))
}

/// The widget that has the focus, as it was last drawn. Read, not asked for
/// with `Context::read_response`: that looks at the pointer once more, and
/// takes the focus a dialogue's field was given by the click that opened
/// the dialogue.
pub(crate) fn holder(ctx: &egui::Context) -> Option<egui::WidgetRect> {
    let id = ctx.memory(egui::Memory::focused)?;
    ctx.viewport(|viewport| {
        let widgets = [&viewport.this_pass.widgets, &viewport.prev_pass.widgets];
        widgets.into_iter().find_map(|w| w.get(id).copied())
    })
}

/// [`holder`] in the pass in which it got the focus.
pub(crate) fn gained(ctx: &egui::Context) -> Option<egui::WidgetRect> {
    let before = last(ctx).map(|last| last.focus);
    holder(ctx).filter(|control| before != Some(control.id))
}

/// How many controls the layer of `ui` has in this pass so far.
pub(crate) fn drawn(ui: &egui::Ui) -> usize {
    ui.ctx()
        .viewport(|v| v.this_pass.widgets.get_layer(ui.layer_id()).count())
}

/// Whether the control that got the focus in this pass was drawn into the
/// layer of `ui` after the `first` ones ([`drawn`]).
pub(crate) fn gained_since(ui: &egui::Ui, first: usize) -> bool {
    gained(ui.ctx())
        .and_then(|control| ui.ctx().viewport(|v| v.this_pass.widgets.order(control.id)))
        .is_some_and(|(layer, at)| layer == ui.layer_id() && at >= first)
}

fn per_window(ctx: &egui::Context, what: &str) -> Id {
    Id::new((what, ctx.viewport_id()))
}

/// The list of `tab` in `window` as a stop of Tab. The window belongs to
/// it: a tab that is dragged from one window to another is drawn in both
/// in the frame it moves.
pub(crate) fn list_id(window: Option<WindowId>, tab: TabId) -> Id {
    Id::new(("file-list", window, tab))
}

/// Where the file list stands with the focus.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stop {
    /// The keyboard is the list's: it has the focus, or nothing has. A
    /// menu that is open has the keyboard only until it closes.
    pub(crate) keyboard: bool,
    /// Tab came to the list.
    pub(crate) focused: bool,
    /// It came in this pass.
    pub(crate) gained: bool,
}

/// Makes the list `id`, in `rect`, a stop of Tab: one stop, whatever number
/// of rows it has.
pub(crate) fn list(ui: &egui::Ui, id: Id, rect: Rect, name: &str) -> Stop {
    let response = ui.interact(rect, id, Sense::focusable_noninteractive());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, name));
    if response.has_focus() {
        // Its own ring: the row's with the keyboard cursor. The arrows and
        // Escape are the list's, not egui's to move or drop the focus by.
        shown(&response);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: false,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }
    let holder = ui.memory(egui::Memory::focused);
    Stop {
        keyboard: holder.is_none_or(|holder| holder == id) || egui::Popup::is_any_open(ui.ctx()),
        focused: response.has_focus(),
        gained: response.gained_focus(),
    }
}

/// A control other than the list that has the keyboard focus.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Control {
    /// A text field, or a console: every key is its own.
    pub(crate) all: bool,
    keys: Keys,
}

impl Control {
    /// Whether the control uses the key itself.
    pub(crate) fn uses(&self, modifiers: egui::Modifiers, key: Key) -> bool {
        self.all
            || modifiers.is_none() && matches!(key, Key::Enter | Key::Space)
            || self.keys.has(modifiers, key)
    }
}

/// The control that has the focus, if one other than a file list has.
pub(crate) fn control(ctx: &egui::Context, list: Option<Id>) -> Option<Control> {
    let id = ctx
        .memory(egui::Memory::focused)
        .filter(|id| Some(*id) != list)?;
    let keys = remembered::<Keeps>(ctx, "focus-keeps")
        .filter(|keeps| keeps.0 == id)
        .map_or(Keys::Bare(&[]), |keeps| keeps.1);
    Some(Control {
        all: matches!(keys, Keys::All) || ctx.text_edit_focused(),
        keys,
    })
}

/// Says that `control` uses `keys` itself while it has the focus.
pub(crate) fn keeps(ctx: &egui::Context, control: Id, keys: Keys) {
    if ctx.memory(|m| m.has_focus(control)) {
        let id = per_window(ctx, "focus-keeps");
        ctx.data_mut(|d| d.insert_temp(id, Keeps(control, keys)));
    }
}

/// Gives the keyboard back to the list, and keeps the arrow that did it
/// from moving the focus on to the control beside.
pub(crate) fn release(ctx: &egui::Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
        m.move_focus(egui::FocusDirection::None);
    });
}

/// Moves the focus to `id`, and keeps the key that did it from moving it
/// on.
pub(crate) fn take(ctx: &egui::Context, id: Id) {
    ctx.memory_mut(|m| {
        m.request_focus(id);
        m.move_focus(egui::FocusDirection::None);
    });
}

/// Keeps the focus where it is, whatever arrow was pressed.
pub(crate) fn hold(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
}

/// Says that the control `id` is the pointer's alone, although egui gives
/// it the focus: Tab goes past it.
pub(crate) fn pointer_only(ctx: &egui::Context, id: Id) {
    if ctx.memory(|m| m.has_focus(id)) {
        let idle = per_window(ctx, "focus-idle");
        ctx.data_mut(|d| d.insert_temp(idle, Idle(id)));
    }
}

/// Whether Tab goes past the control: it is the pointer's alone, or not to
/// be seen — a hidden tab bar of the dock keeps its widget, with no height.
fn passed(ctx: &egui::Context, control: &egui::WidgetRect) -> bool {
    !control.rect.is_positive()
        || remembered::<Idle>(ctx, "focus-idle").is_some_and(|idle| idle.0 == control.id)
}

/// Follows Tab, and takes it past the controls that have no use for the
/// focus. Called before anything is drawn.
pub(crate) fn follow_tab(ctx: &egui::Context) {
    let direction = per_window(ctx, "focus-direction");
    if let Some(back) = ctx.input(|i| i.key_pressed(Key::Tab).then_some(i.modifiers.shift)) {
        ctx.data_mut(|d| d.insert_temp(direction, back));
        return;
    }
    if holder(ctx).is_some_and(|control| passed(ctx, &control)) {
        let back = ctx.data(|d| d.get_temp::<bool>(direction)).unwrap_or(false);
        ctx.memory_mut(|m| {
            m.move_focus(if back {
                egui::FocusDirection::Previous
            } else {
                egui::FocusDirection::Next
            });
        });
    }
}

/// Whether Escape has just taken the focus from a control. egui does that
/// before the frame begins; the key has then done its work.
pub(crate) fn escaped(ctx: &egui::Context) -> bool {
    last(ctx).is_some_and(|last| !last.text)
        && ctx.memory(egui::Memory::focused).is_none()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
}

/// Says that `response` shows its focus itself.
pub(crate) fn shown(response: &egui::Response) {
    let ctx = &response.ctx;
    let id = per_window(ctx, "focus-shown");
    ctx.data_mut(|d| d.insert_temp(id, Shown(response.id)));
}

/// Paints the ring of `response` on `frame`, the rectangle that is drawn
/// around it, while it has the focus: a text field in a frame of ours, a
/// button whose fill is the ring's own colour.
pub(crate) fn frame(
    ui: &egui::Ui,
    response: &egui::Response,
    frame: Rect,
    radius: impl Into<egui::CornerRadius>,
) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            frame,
            radius,
            theme::scheme(ui).focus_ring(),
            StrokeKind::Inside,
        );
        shown(response);
    }
}

/// Scrolls the control that has just taken the focus into view. Called at
/// the end of a scroll area's content.
pub(crate) fn reveal(ui: &egui::Ui) {
    if let Some(control) = gained(ui.ctx())
        && control.layer_id == ui.layer_id()
        && ui.min_rect().contains_rect(control.rect)
    {
        ui.scroll_to_rect(control.rect.expand(4.0), None);
    }
}

/// The ring around whatever has the focus, painted when a pass ends.
pub(crate) struct Ring;

impl egui::Plugin for Ring {
    fn debug_name(&self) -> &'static str {
        "focus ring"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let own = per_window(ctx, "focus-shown");
        let own = ctx.data_mut(|d| {
            let shown = d.get_temp::<Shown>(own);
            d.remove::<Shown>(own);
            shown
        });
        let last = per_window(ctx, "focus-last");
        let text = ctx.text_edit_focused();
        let focus = ctx.memory(egui::Memory::focused);
        ctx.data_mut(|d| {
            d.remove::<Last>(last);
            if let Some(focus) = focus {
                d.insert_temp(last, Last { focus, text });
            }
        });
        let Some(control) = holder(ctx).filter(|c| own.is_none_or(|own| own.0 != c.id)) else {
            return;
        };
        let rect = control.rect;
        if passed(ctx, &control) {
            // The next frame goes on ([`follow_tab`]).
            ctx.request_repaint();
            return;
        }
        if !rect.is_finite() || !control.interact_rect.is_positive() {
            return;
        }
        let small = rect.width() < SMALL || rect.height() < SMALL;
        let ring = if small { rect.expand(3.0) } else { rect };
        let mut painter = ctx.layer_painter(control.layer_id);
        // Half scrolled out of its area, the control and its ring are cut
        // at the area's edge.
        let visible = control.interact_rect;
        if !visible.expand2(vec2(0.5, 0.5)).contains_rect(rect) {
            painter.set_clip_rect(visible);
        }
        painter.rect_stroke(
            ring,
            theme::metrics(ctx).corner_radius(),
            theme::scheme_of(ctx).focus_ring(),
            StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// egui's context is behind one lock, and a reader that takes it again
    /// inside itself waits for ever once a writer stands between the two:
    /// a job that asks for a frame from its own thread, say.
    #[test]
    fn what_is_remembered_is_read_while_another_thread_asks_for_frames() {
        let ctx = egui::Context::default();
        let done = AtomicBool::new(false);
        let control = egui::WidgetRect {
            id: Id::new("control"),
            parent_id: Id::NULL,
            layer_id: egui::LayerId::background(),
            rect: Rect::from_min_size(egui::Pos2::ZERO, vec2(50.0, 50.0)),
            interact_rect: Rect::ZERO,
            sense: Sense::click(),
            enabled: true,
        };
        ctx.memory_mut(|m| m.request_focus(control.id));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    ctx.request_repaint();
                }
            });
            for _ in 0..50_000 {
                assert!(last(&ctx).is_none());
                assert!(!passed(&ctx, &control));
                assert!(super::control(&ctx, None).is_some());
            }
            done.store(true, Ordering::Relaxed);
        });
    }
}
