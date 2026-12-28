//! The view options button and its menu (specs/gui-main-area.md *View
//! options menu*): nine entries in four groups. What grows with the
//! folder is in a submenu: what the list is grouped by, the columns of
//! the Details view and the filter by file type.

use std::collections::BTreeSet;

use app::Command;
use egui::Align;
use egui::accesskit::Toggled;
use ext::t;
use model::{Column, IconSize, SettingsChange, TimelineState, ViewMode};

use crate::keys::Intent;
use crate::kinds::{self, Present, Ticked};
use crate::shell::{PaneCx, Request};
use crate::theme::{self, ICON, TEXT_BODY, TEXT_SECONDARY};
use crate::widgets::switch;
use crate::{columns, groups, icons, menus};

/// A row of the menu and of its submenus.
const ROW: f32 = 32.0;
/// The padding at the left and at the right of a row.
const PAD: f32 = 10.0;
/// The icon slot with the gap after it.
const SLOT: f32 = ICON + 10.0;
/// The room between a label and what is right after it.
const LABEL_GAP: f32 = 8.0;
/// What the count of a file type keeps free for the caret of its kind.
const CARET: f32 = ICON + 8.0;

/// The view options button — the sliders, a 7 px `accent/focus` dot at
/// their top right while a type filter is on — and its menu.
pub(crate) fn button(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let scheme = theme::scheme(ui);
    let label = egui::RichText::new(icons::VIEW_OPTIONS)
        .size(ICON)
        .color(scheme.icon_default);
    let size = egui::Vec2::splat(crate::pane::button_size(ui));
    let before = std::sync::Arc::clone(ui.style());
    crate::widgets::ghost(ui);
    let response = ui.add(egui::Button::new(label).min_size(size));
    ui.set_style(before);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("pane-view-options"))
    });
    crate::pane::remember(cx, "right", response.rect);
    if cx.tab.types.is_some() {
        // The filter-active dot, over the icon's top right corner.
        let at = response.rect.center() + egui::vec2(ICON / 2.0, -ICON / 2.0);
        ui.painter().circle_filled(at, 3.5, scheme.accent_focus);
    }
    // The switches and the ticks flip without closing the menu; a view
    // pick, a grouping or Refresh closes it.
    menus::staying_card_under(&response, |ui| menu(ui, cx));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if !open {
        response.on_hover_text(t!("pane-view-options"));
    }
}

/// The entries of the menu.
fn menu(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    views(ui, cx);

    menus::divider(ui);
    let hidden = cx.tab.show_hidden;
    if switch_row(ui, icons::HIDDEN_SHOWN, &t!("pane-show-hidden"), hidden).clicked() {
        crate::pane::intent(cx, Intent::ToggleHidden);
    }
    timeline_row(ui, cx);
    let folders_first = cx.app.model().settings.folders_first;
    if switch_row(ui, icons::FOLDER, &t!("pane-folders-first"), folders_first).clicked() {
        cx.requests.push(Request::Command(Command::Settings(
            SettingsChange::FoldersFirst(!folders_first),
        )));
    }

    menus::divider(ui);
    group_by(ui, cx);
    choose_columns(ui, cx);
    file_types(ui, cx);

    menus::divider(ui);
    let refresh = Row::new(icons::REFRESH, &t!("pane-refresh-now"))
        .show(ui, |ui| shortcut(ui, cx, Intent::Refresh));
    if refresh.clicked() {
        crate::pane::intent(cx, Intent::Refresh);
        ui.close();
    }
}

/// The view modes the design shows, the current one as the active entry.
fn views(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let modes = [
        (
            icons::VIEW_DETAILS,
            t!("pane-view-details"),
            ViewMode::Details,
            Intent::ViewDetails,
        ),
        (
            icons::VIEW_LIST,
            t!("pane-view-list"),
            ViewMode::List,
            Intent::ViewList,
        ),
    ];
    let mut mode = None;
    for (icon, label, to, intent) in modes {
        let row = Row::new(icon, &label)
            .active(cx.tab.view == to)
            .show(ui, |ui| shortcut(ui, cx, intent));
        if row.clicked() {
            mode = Some(to);
        }
    }
    let current = match cx.tab.view {
        ViewMode::Icons(size) => Some(size),
        _ => None,
    };
    let mut picked = None;
    let row = Row::new(icons::VIEW_ICONS, &t!("pane-view-icons"))
        .active(current.is_some())
        .show(ui, |ui| picked = icon_sizes(ui, current));
    if picked.is_none() && row.clicked() {
        // In the size the tab shows, or the one chosen last.
        picked = Some(current.unwrap_or(cx.app.model().settings.icon_size));
    }
    if let Some(mode) = picked.map(ViewMode::Icons).or(mode) {
        let pane = cx.pane;
        cx.requests
            .push(Request::Command(Command::SetView { pane, mode }));
        ui.close();
    }
}

/// The shortcut of `intent` at the right of its row.
fn shortcut(ui: &mut egui::Ui, cx: &PaneCx<'_>, intent: Intent) {
    let text = cx.keys.text_for(intent).unwrap_or_default();
    let colour = theme::scheme(ui).text_secondary;
    ui.label(egui::RichText::new(text).size(TEXT_SECONDARY).color(colour));
}

/// *Group by*: None and what the list can be grouped by, the current one
/// ticked.
fn group_by(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let choice = groups::by_name(cx.tab.group);
    let greyed = groups::why_not(cx.tab.view);
    let label = t!("group-by");
    let row = Row::new(icons::GROUP, &label);
    let picked = submenu(ui, row, greyed, &Choice::Own(choice), |ui| {
        let mut picked = None;
        for by in std::iter::once(None).chain(groups::BY.map(Some)) {
            let on = cx.tab.group == by;
            let icon = if on { icons::DONE } else { "" };
            let row = Row::new(icon, &groups::by_name(by))
                .toggled(on)
                .show(ui, |_| ());
            if row.clicked() {
                picked = Some(by);
                ui.close();
            }
        }
        picked
    });
    if let Some(by) = picked.flatten() {
        let pane = cx.pane;
        cx.requests
            .push(Request::Command(Command::GroupBy { pane, by }));
    }
}

/// *Columns*: a tick for every column of the Details view but Name.
fn choose_columns(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let greyed = (cx.tab.view != ViewMode::Details).then(|| t!("pane-columns-details-only"));
    let label = t!("pane-columns");
    let row = Row::new(icons::COLUMNS, &label);
    submenu(ui, row, greyed, &Choice::None, |ui| {
        let extra = crate::views::extra_columns(cx);
        let shown = columns::wanted(cx.tab, &extra);
        for id in columns::all(cx.tab, &extra) {
            if id == columns::key(Column::Name) {
                continue;
            }
            let on = shown.contains(&id);
            let title = columns::title(id, &extra);
            menus::need(ui, columns::entry_label(id, &title), 0.0);
            let row = tick_row(ui, id, if on { Ticked::All } else { Ticked::None });
            row.text(ui, PAD + SLOT, row.end(), &title);
            if row.finish(ui, &title).clicked() {
                cx.requests.push(columns::show(cx.tab_id, id, !on));
            }
        }
    });
}

/// The kind whose types are unfolded, and the pass it was last drawn in:
/// a menu that opens anew has them all folded.
#[derive(Clone, Copy)]
struct Unfolded {
    kind: kinds::Kind,
    pass: u64,
}

/// *File types*: the filter by type, by kind (specs/gui-main-area.md *File
/// types*).
fn file_types(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let counts = cx.tab.type_counts(&cx.app.model().settings);
    let present = kinds::present(&counts);
    let choice = match &cx.tab.types {
        Some(filter) => Choice::Filter(kinds::in_words(&present, filter)),
        None => Choice::Own(t!("pane-types-all")),
    };
    let label = t!("pane-file-types");
    let row = Row::new(icons::FILE_TYPES, &label);
    let picked = submenu(ui, row, None, &choice, |ui| type_rows(ui, cx, &present));
    if let Some(types) = picked.flatten() {
        let pane = cx.pane;
        let types = (!types.is_empty()).then_some(types);
        cx.requests
            .push(Request::Command(Command::TypeFilter { pane, types }));
    }
}

/// The rows of the *File types* submenu: *Show all*, then the kinds in the
/// folder, one of them with its types under it. Returns the filter a click
/// asks for, an empty one for every type.
fn type_rows(ui: &mut egui::Ui, cx: &PaneCx<'_>, present: &[Present]) -> Option<BTreeSet<String>> {
    let none = BTreeSet::new();
    let filter = cx.tab.types.as_ref().unwrap_or(&none);
    let mut picked = None;
    let show_all = t!("pane-show-all");
    menus::need(ui, &show_all, 0.0);
    let all = if cx.tab.types.is_none() {
        Ticked::All
    } else {
        Ticked::None
    };
    let row = tick_row(ui, "show-all", all);
    row.text(ui, PAD + SLOT, row.end(), &show_all);
    if row.finish(ui, &show_all).clicked() && all == Ticked::None {
        picked = Some(BTreeSet::new());
    }
    if !present.is_empty() {
        menus::divider(ui);
    }
    let pass = ui.ctx().cumulative_pass_nr();
    let id = egui::Id::new(("file-types-unfolded", cx.pane));
    let mut unfolded = ui
        .data(|d| d.get_temp::<Unfolded>(id))
        .filter(|unfolded| unfolded.pass + 2 >= pass)
        .map(|unfolded| unfolded.kind);
    for kind in present {
        let open = unfolded == Some(kind.kind);
        let row = kind_row(ui, kind, kind.ticked(filter), open);
        if row.folds {
            unfolded = (!open).then_some(kind.kind);
            ui.ctx().request_repaint();
        }
        if row.ticks {
            picked = Some(kinds::clicked(present, filter, &kind.types));
        }
        if !open || kind.types.len() < 2 {
            continue;
        }
        for one in &kind.types {
            let (name, count) = one;
            let label = crate::format::type_label(name.clone());
            let on = if filter.contains(name) {
                Ticked::All
            } else {
                Ticked::None
            };
            let count = count.to_string();
            let beside = SLOT + menus::HINT_GAP + menus::measured(ui, &count, TEXT_SECONDARY);
            menus::need(ui, menus::outside(&label), beside + CARET);
            let row = tick_row_at(ui, ("type", name), on, PAD + SLOT);
            let right = row.count(ui, &count) - LABEL_GAP;
            let (_, cut) = row.text(ui, PAD + 2.0 * SLOT, right, &label);
            let mut row = row.finish(ui, &label);
            if cut {
                row = row.on_hover_text(&label);
            }
            if row.clicked() {
                picked = Some(kinds::clicked(present, filter, std::slice::from_ref(one)));
            }
        }
    }
    if let Some(kind) = unfolded {
        ui.data_mut(|d| d.insert_temp(id, Unfolded { kind, pass }));
    } else {
        ui.data_mut(|d| d.remove::<Unfolded>(id));
    }
    picked
}

/// What was done with the row of a kind.
struct KindRow {
    /// It was clicked: its types are ticked, or no more.
    ticks: bool,
    /// Its caret was, or the keyboard asked for it: its types fold or
    /// unfold.
    folds: bool,
}

/// The row of a kind: its box, its icon, its name, the types in it, their
/// number and, with more than one type, the caret that unfolds them.
fn kind_row(ui: &mut egui::Ui, present: &Present, on: Ticked, open: bool) -> KindRow {
    let scheme = theme::scheme(ui);
    let kind = present.kind;
    let name = kind.name();
    let types = if kind == kinds::Kind::Folders {
        String::new()
    } else {
        let labels = present.types.iter().map(|(t, _)| t.clone());
        let labels: Vec<String> = labels.map(crate::format::type_label).collect();
        labels.join(", ")
    };
    let count = present.count().to_string();
    // The types are names from outside: they widen the menu up to its most
    // and are cut there.
    let beside = SLOT
        + LABEL_GAP
        + menus::measured(ui, &types, TEXT_SECONDARY)
        + menus::HINT_GAP
        + menus::measured(ui, &count, TEXT_SECONDARY)
        + CARET;
    menus::need(ui, menus::outside(&name), beside);

    let row = tick_row(ui, ("kind", kind as u8), on);
    let rect = row.rect;
    let (font, colour) = icons::content(kind.icon(), ICON, scheme, scheme.icon_default);
    ui.painter().text(
        egui::pos2(rect.left() + PAD + SLOT + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        kind.icon(),
        font,
        colour,
    );
    let right = row.count(ui, &count);
    let (end, _) = row.text(ui, PAD + 2.0 * SLOT, right - LABEL_GAP, &name);
    let end = end + LABEL_GAP;
    let font = egui::FontId::proportional(TEXT_SECONDARY);
    let colour = scheme.text_placeholder;
    let room = right - LABEL_GAP - end;
    let galley = crate::widgets::elided(ui, &types, font, colour, room);
    let cut = galley.elided;
    let at = egui::pos2(end, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, colour);

    let spoken = if types.is_empty() {
        format!("{name}, {count}")
    } else {
        format!("{name}, {types}, {count}")
    };
    if present.types.len() < 2 {
        return KindRow {
            ticks: row.finish(ui, &spoken).clicked(),
            folds: false,
        };
    }
    let slot = egui::Rect::from_min_max(
        egui::pos2(rect.right() - PAD - ICON - LABEL_GAP / 2.0, rect.top()),
        rect.max,
    );
    let caret = ui.interact(slot, row.response.id.with("caret"), egui::Sense::click());
    let label = if open {
        t!("kind-fold", kind = name.as_str())
    } else {
        t!("kind-unfold", kind = name.as_str())
    };
    caret.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.clone()));
    let glyph = if open {
        icons::TREE_OPEN
    } else {
        icons::TREE_CLOSED
    };
    ui.painter().text(
        egui::pos2(rect.right() - PAD - ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(ICON),
        if caret.hovered() || caret.has_focus() {
            scheme.text_primary
        } else {
            scheme.icon_default
        },
    );
    let on_row = row.response.contains_pointer() || caret.has_focus();
    let folds = menus::folding_line(ui, &row.response, on_row, open) || caret.clicked();
    let mut response = row.named(&spoken);
    if cut {
        response = response.on_hover_text(types);
    }
    KindRow {
        ticks: response.clicked(),
        folds,
    }
}

/// A row with a checkbox, its box and its fill drawn.
struct TickRow {
    rect: egui::Rect,
    response: egui::Response,
    ticked: Ticked,
}

/// [`tick_row_at`] with the box in the icon slot.
fn tick_row(ui: &mut egui::Ui, id: impl egui::AsIdSalt, ticked: Ticked) -> TickRow {
    tick_row_at(ui, id, ticked, PAD)
}

/// A checkbox row: a 16 px box `at` px from its left edge with a
/// `border/strong` border, filled `accent/focus` with a white check when
/// ticked and with a dash when it is in part. The row has an id of its
/// own, so that it keeps the keyboard when others unfold above it.
fn tick_row_at(ui: &mut egui::Ui, id: impl egui::AsIdSalt, ticked: Ticked, at: f32) -> TickRow {
    let scheme = theme::scheme(ui);
    let size = egui::vec2(ui.available_width(), ROW);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let response = ui.interact(rect, ui.id().with(id), egui::Sense::click());
    fill(
        ui,
        rect,
        response.contains_pointer() || response.has_focus(),
    );
    let tick = egui::Rect::from_center_size(
        egui::pos2(rect.left() + at + ICON / 2.0, rect.center().y),
        egui::Vec2::splat(ICON),
    );
    let glyph = match ticked {
        Ticked::None => None,
        Ticked::Some => Some(icons::MINIMISE),
        Ticked::All => Some(icons::DONE),
    };
    if let Some(glyph) = glyph {
        ui.painter().rect_filled(tick, 3.0, scheme.accent_focus);
        ui.painter().text(
            tick.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(12.0),
            theme::on_fill(scheme.accent_focus),
        );
    } else {
        ui.painter().rect_stroke(
            tick,
            3.0,
            egui::Stroke::new(1.0, scheme.border_strong),
            egui::StrokeKind::Inside,
        );
    }
    TickRow {
        rect,
        response,
        ticked,
    }
}

impl TickRow {
    /// Where the text of a row without a count ends at the latest.
    fn end(&self) -> f32 {
        self.rect.right() - PAD
    }

    /// Draws `label` `at` px from the row's left edge, cut before `right`.
    /// Returns where it ends and whether it was cut.
    fn text(&self, ui: &egui::Ui, at: f32, right: f32, label: &str) -> (f32, bool) {
        let colour = theme::scheme(ui).text_primary;
        let left = self.rect.left() + at;
        let font = egui::FontId::proportional(TEXT_BODY);
        let galley = crate::widgets::elided(ui, label, font, colour, right - left);
        let (size, cut) = (galley.size(), galley.elided);
        let at = egui::pos2(left, self.rect.center().y - size.y / 2.0);
        ui.painter().galley(at, galley, colour);
        (left + size.x, cut)
    }

    /// Draws the number of entries before the slot of the carets. Returns
    /// where it starts.
    fn count(&self, ui: &egui::Ui, count: &str) -> f32 {
        let right = self.rect.right() - PAD - CARET;
        ui.painter()
            .text(
                egui::pos2(right, self.rect.center().y),
                egui::Align2::RIGHT_CENTER,
                count,
                egui::FontId::proportional(TEXT_SECONDARY),
                theme::scheme(ui).text_secondary,
            )
            .left()
    }

    /// The row's response, read aloud as a checkbox named `label`.
    fn named(self, label: &str) -> egui::Response {
        let on = self.ticked == Ticked::All;
        self.response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label)
        });
        if self.ticked == Ticked::Some {
            let ctx = &self.response.ctx;
            ctx.accesskit_node_builder(self.response.id, |node| node.set_toggled(Toggled::Mixed));
        }
        self.response
    }

    /// [`named`](Self::named) for a row the arrows go to.
    fn finish(self, ui: &egui::Ui, label: &str) -> egui::Response {
        menus::line(ui, &self.response);
        self.named(label)
    }
}

/// The fill of a row that is the active one or under the pointer.
fn fill(ui: &egui::Ui, rect: egui::Rect, lit: bool) {
    if lit {
        let radius = theme::metrics(ui.ctx()).corner_radius();
        let colour = theme::scheme(ui).bg_selected_soft;
        ui.painter().rect_filled(rect, radius, colour);
    }
}

/// What the entry of a submenu says before its caret.
enum Choice {
    /// Nothing.
    None,
    /// The current choice, a word of Rick's own.
    Own(String),
    /// What the list is filtered by, in `accent/focus` and cut where the
    /// menu ends: the menu keeps its width while it changes.
    Filter(String),
}

/// The room the entry *File types* has at least for its choice.
const FILTER_ROOM: f32 = 80.0;

/// The entry `row` with a submenu, `choice` before its caret; greyed with
/// the reason as its tooltip where there is one. Returns what `content`
/// does while the submenu is open.
fn submenu<'a, R>(
    ui: &mut egui::Ui,
    mut row: Row<'a>,
    greyed: Option<String>,
    choice: &'a Choice,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    row.choice = Some(choice);
    if let Some(reason) = greyed {
        ui.add_enabled_ui(false, |ui| {
            row.show(ui, |_| ()).on_disabled_hover_text(reason);
        });
        return None;
    }
    let response = row.show(ui, |_| ());
    let mut done = None;
    menus::staying_submenu(ui, &response, |ui| done = Some(content(ui)));
    done
}

/// One row of the menu: a 16 px icon slot, the label and what is at its
/// right end.
struct Row<'a> {
    icon: &'a str,
    label: &'a str,
    /// The current one of a choice.
    active: bool,
    /// Its state, for a row that is read aloud as a checkbox.
    toggled: Option<bool>,
    /// What stands before the caret of an entry with a submenu.
    choice: Option<&'a Choice>,
}

impl<'a> Row<'a> {
    fn new(icon: &'a str, label: &'a str) -> Self {
        Self {
            icon,
            label,
            active: false,
            toggled: None,
            choice: None,
        }
    }

    fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    /// Draws it with `right` laid out from its right end, and asks the
    /// menu for the width it needs. The active entry, the one under the
    /// pointer or with the keyboard and the one whose submenu is open are
    /// `bg/selected-soft`.
    fn show(self, ui: &mut egui::Ui, right: impl FnOnce(&mut egui::Ui)) -> egui::Response {
        let scheme = theme::scheme(ui);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click());
        self.spoken(&response);
        let open = self.choice.is_some() && menus::submenu_open(ui, response.id);
        // A submenu's row is noted by the submenu that hangs on it.
        if self.choice.is_none() {
            menus::line(ui, &response);
        }
        let lit = self.active || open || response.hovered() || response.has_focus();
        fill(ui, rect, lit);
        let (colour, icon_colour) = if self.active {
            (scheme.text_on_selected, scheme.text_on_selected)
        } else {
            (scheme.text_primary, scheme.icon_default)
        };
        ui.painter().text(
            egui::pos2(rect.left() + PAD + ICON / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            self.icon,
            egui::FontId::proportional(ICON),
            icon_colour,
        );
        let left = rect.left() + PAD + SLOT;
        let inside = egui::Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(rect.right() - PAD, rect.bottom()),
        );
        let label = menus::measured(ui, self.label, TEXT_BODY);
        let beside = if let Some(choice) = self.choice {
            let room = inside.width() - label - menus::HINT_GAP;
            self::choice(ui, inside, choice, room)
        } else {
            let mut side = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inside)
                    .layout(egui::Layout::right_to_left(Align::Center)),
            );
            right(&mut side);
            side.min_rect().width()
        };
        let gap = if beside > 0.0 { menus::HINT_GAP } else { 0.0 };
        menus::need(ui, self.label, gap + beside);
        ui.painter().text(
            egui::pos2(left, rect.center().y),
            egui::Align2::LEFT_CENTER,
            self.label,
            egui::FontId::proportional(TEXT_BODY),
            colour,
        );
        response
    }

    /// What a screen reader hears of it.
    fn spoken(&self, response: &egui::Response) {
        let enabled = response.enabled();
        response.widget_info(|| match (self.choice, self.toggled) {
            (Some(choice), _) => {
                let name = menus::submenu_name(self.label);
                let mut info = egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name);
                if let Choice::Own(now) | Choice::Filter(now) = choice {
                    info.current_text_value = Some(now.clone());
                }
                info
            }
            (None, Some(on)) => {
                egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, on, self.label)
            }
            (None, None) => {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, self.label)
            }
        });
    }
}

/// Draws the caret of a submenu at the right end of `inside` and `choice`
/// before it, in `room` at most. Returns the width they need.
fn choice(ui: &egui::Ui, inside: egui::Rect, choice: &Choice, room: f32) -> f32 {
    let scheme = theme::scheme(ui);
    ui.painter().text(
        egui::pos2(inside.right() - ICON / 2.0, inside.center().y),
        egui::Align2::CENTER_CENTER,
        icons::TREE_CLOSED,
        egui::FontId::proportional(ICON),
        scheme.icon_default,
    );
    let (text, colour) = match choice {
        Choice::None => return ICON,
        Choice::Own(text) => (text, scheme.text_secondary),
        Choice::Filter(text) => (text, scheme.accent_focus),
    };
    let caret = ICON + LABEL_GAP;
    let font = egui::FontId::proportional(TEXT_SECONDARY);
    let galley = crate::widgets::elided(ui, text, font, colour, room - caret);
    let at = egui::pos2(
        inside.right() - caret - galley.size().x,
        inside.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(at, galley, colour);
    caret
        + match choice {
            Choice::Filter(_) => FILTER_ROOM,
            _ => menus::measured(ui, text, TEXT_SECONDARY),
        }
}

/// A row with a switch at its right: the whole row flips it, and the row
/// is the checkbox a screen reader hears.
fn switch_row(ui: &mut egui::Ui, icon: &str, label: &str, on: bool) -> egui::Response {
    Row::new(icon, label)
        .toggled(on)
        .show(ui, |ui| switch(ui, on))
}

/// The *Timeline* switch of the view options menu: absent where no source
/// offers a timeline for the folder, disabled with the reason where the
/// folder turned out to have no earlier states.
fn timeline_row(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let model = cx.app.model();
    let state = model.timeline(cx.pane);
    if matches!(state, TimelineState::None) {
        return;
    }
    let on = model.timeline_shown(cx.pane);
    if matches!(state, TimelineState::Empty) {
        let reason = t!("timeline-empty");
        ui.add_enabled_ui(false, |ui| {
            switch_row(ui, icons::TIMELINE, &t!("pane-timeline"), on)
                .on_disabled_hover_text(&reason);
        });
        menus::need(ui, &reason, 0.0);
        ui.horizontal(|ui| {
            ui.add_space(PAD + SLOT);
            ui.label(
                egui::RichText::new(reason)
                    .size(TEXT_SECONDARY)
                    .color(theme::scheme(ui).text_secondary),
            );
        });
        return;
    }
    if switch_row(ui, icons::TIMELINE, &t!("pane-timeline"), on).clicked() {
        crate::pane::intent(cx, Intent::ToggleTimeline);
    }
}

/// The segmented control of the three icon sizes: a `bg/control` track
/// with the chosen size raised as a `bg/card` tile. Returns a size that
/// was clicked.
fn icon_sizes(ui: &mut egui::Ui, current: Option<IconSize>) -> Option<IconSize> {
    let scheme = theme::scheme(ui);
    let (track, _) = ui.allocate_exact_size(egui::vec2(92.0, 28.0), egui::Sense::hover());
    ui.painter().rect_filled(track, 6.0, scheme.bg_control);
    let mut picked = None;
    let sizes = [
        (IconSize::Small, icons::ICONS_SMALL, t!("pane-icons-small")),
        (
            IconSize::Medium,
            icons::ICONS_MEDIUM,
            t!("pane-icons-medium"),
        ),
        (IconSize::Large, icons::ICONS_LARGE, t!("pane-icons-large")),
    ];
    for (i, (size, glyph, name)) in sizes.into_iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let x = track.left() + 2.0 + i as f32 * 30.0;
        let tile =
            egui::Rect::from_min_size(egui::pos2(x, track.top() + 2.0), egui::vec2(28.0, 24.0));
        let response = ui.interact(tile, ui.id().with(("icon-size", i)), egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                true,
                current == Some(size),
                &name,
            )
        });
        if current == Some(size) {
            ui.painter().rect_filled(tile, 4.0, scheme.bg_card);
        } else if response.hovered() {
            ui.painter().rect_filled(tile, 4.0, scheme.bg_subtle);
        }
        ui.painter().text(
            tile.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(ICON),
            scheme.icon_default,
        );
        if response.on_hover_text(name).clicked() {
            picked = Some(size);
        }
    }
    picked
}
