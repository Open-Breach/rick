//! One tab's content: toolbar with path bar, the file view, and the foot
//! with the status line and the filter. Between the toolbar and the view
//! stand, when there is a reason for them, the time slider, the bar that
//! suggests a plugin for the folder, and a banner.

use ext::t;
use std::collections::{BTreeMap, BTreeSet};

use app::Command;
use egui::Align;
use ext::Level;
use model::{IconSize, SettingsChange, TimelineState, ViewMode};
use platform::ShareAddress;
use types::Location;

use crate::copy_button::{CopyButton, Hover};
use crate::dnd::{self, Spring, Target, Zone};
use crate::keys::Intent;
use crate::shell::{PaneCx, PaneDrag, Request};
use crate::theme::{self, FOOTER_CONTROL, ICON, TEXT_BODY, TEXT_CAPS, TEXT_SECONDARY};
use crate::widgets::{divider, switch, tool_button};
use crate::{format, icons, paths, views};

pub use crate::widgets::HANDLE_WIDTH;
/// The view options menu card's width.
const MENU_WIDTH: f32 = 260.0;
/// A row of the view options menu.
const MENU_ROW: f32 = 32.0;
/// The Up button on the breadcrumb bar.
const UP: egui::Vec2 = egui::vec2(28.0, 26.0);
/// The breadcrumb bar's padding at its left and at its right.
const BAR_PAD: (f32, f32) = (6.0, 8.0);
/// The room between two things on the breadcrumb bar.
const BAR_GAP: f32 = 6.0;
/// What a segment's highlight has at each side of its text: inside the
/// gap, so the texts stand [`BAR_GAP`] from their carets.
const CRUMB_PAD: f32 = 4.0;
/// The copy button on the bar: its 16 px glyph with 2 px at each side.
const BAR_COPY: f32 = 20.0;
/// The footer's filter field: 200 px wide, 26 px tall (SPEC.md *Footer*).
const FILTER_FIELD: egui::Vec2 = egui::vec2(200.0, FOOTER_CONTROL);
/// The least a filter field is of use at: the counts give way before it
/// is narrower.
const FILTER_LEAST: f32 = 110.0;
/// The room between two things in the footer.
const FOOT_GAP: f32 = 12.0;
/// The room the selection pill has around its text, both sides together.
const PILL_PAD: egui::Vec2 = egui::vec2(16.0, 6.0);
/// The padding inside the filter field.
const FIELD_PAD: f32 = 8.0;
/// The include-subfolders toggle inside the field's right end.
const FIELD_TOGGLE: f32 = 22.0;
/// The horizontal padding inside the path field (SPEC.md *Path bar*).
const PATH_FIELD_PAD: i8 = 10;

/// Draws the whole tab.
pub fn show(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    // No frame of its own: the toolbar sits on the pane's `bg/pane`, the
    // active workspace tab's colour, so the tab reads as attached to its
    // pane; only the column header band is tinted (SPEC.md *Workspace
    // tabs*, *File list*). egui's panel frame would paint `bg/window`.
    egui::Panel::top(egui::Id::new(("toolbar", cx.tab_id)))
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| toolbar(ui, cx));
    crate::timeline_bar::show(ui, cx);
    suggestion_bar(ui, cx);
    if cx.tab.failure.is_some() {
        egui::Panel::top(egui::Id::new(("failure", cx.tab_id)))
            .show_separator_line(true)
            .show(ui, |ui| failure_banner(ui, cx));
    } else if cx.tab.missing.is_some() {
        egui::Panel::top(egui::Id::new(("missing", cx.tab_id)))
            .show_separator_line(true)
            .show(ui, |ui| missing_banner(ui, cx));
    }
    // The list before the footer, the order in which Tab goes through
    // them, above the room the footer takes. The footer paints its own
    // hairline and sits on `bg/pane` like the toolbar: no panel frame, no
    // second line.
    let rest = ui.available_rect_before_wrap();
    let split = (rest.bottom() - theme::metrics(ui.ctx()).footer_height()).max(rest.top());
    let (list, footer) = rest.split_top_bottom_at_y(split);
    ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
        ui.shrink_clip_rect(list);
        views::show(ui, cx);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer), |ui| {
        ui.shrink_clip_rect(footer);
        foot(ui, cx);
    });
}

/// The suggestion bar (specs/plugin-distribution.md §8, *The file list*):
/// between the toolbar and the list of a pane whose folder holds an entry
/// that is a plugin's marker, while that plugin is not there. One bar a
/// pane; it goes when the pane leaves the folder.
///
/// After **Install** or **Enable** the plugin is no longer suggested, and
/// the bar that offered it reads *Git is installed. Restart Rick to use
/// it.* with **Restart now**, until the pane leaves the folder.
fn suggestion_bar(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    use crate::suggestion::{self, Place, Shown};
    cx.tab_ui.suggestion = None;
    let offer = cx.app.folder_suggestion(cx.pane);
    // What the bar offered in this folder, and what it says of it now.
    let before = cx
        .tab_ui
        .suggested
        .take()
        .filter(|(location, _)| *location == cx.tab.location)
        .map(|(_, shown)| shown);
    let (shown, after) = match (&offer, before) {
        (Some(offer), _) => (Shown::of(offer), None),
        (None, Some(shown)) => match shown.after(cx.app) {
            Some(text) => (shown, Some(text)),
            None => return,
        },
        (None, None) => return,
    };
    egui::Panel::top(egui::Id::new(("suggestion", cx.tab_id)))
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let id = egui::Id::new(("suggestion-bar", cx.tab_id));
            let (rect, answer) = match (&offer, &after) {
                (Some(offer), _) => suggestion::bar(ui, id, offer),
                (None, Some(text)) => suggestion::note(ui, id, text),
                (None, None) => return,
            };
            cx.tab_ui.suggestion = Some(rect);
            if let Some(answer) = answer {
                cx.requests.push(answer.request(&shown.id, Place::Pane));
            }
        });
    cx.tab_ui.suggested = Some((cx.tab.location.clone(), shown));
}

/// The banner over a list that could not be read: why, and *Retry*, which
/// lists the location again. A connection error is never a modal dialogue.
fn failure_banner(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let Some(failure) = cx.tab.failure.as_deref() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{} {failure}", icons::FAILED))
                .color(ui.visuals().warn_fg_color),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button(t!("retry")).clicked() {
                cx.requests
                    .push(Request::Command(Command::Refresh(cx.pane)));
            }
        });
    });
}

/// The banner over the list of the folder a typed path led to when only
/// its beginning exists (SPEC.md *A path that exists only in part*):
/// *`reports/2026/q3` does not exist here*, the missing rest in the
/// monospace. It has no *Retry*, and the next navigation takes it away.
fn missing_banner(ui: &mut egui::Ui, cx: &PaneCx<'_>) {
    /// Where the path goes in the sentence, which is laid out around it.
    const PATH: &str = "\u{1}";
    let Some(missing) = cx.tab.missing.as_deref() else {
        return;
    };
    // The sentence around the path, in the language's own order.
    let sentence = t!("pane-path-missing", path = PATH);
    let (before, after) = sentence.split_once(PATH).unwrap_or(("", sentence.as_str()));
    let colour = ui.visuals().warn_fg_color;
    let spoken = format!("{before}{missing}{after}");
    let row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(egui::RichText::new(format!("{} {before}", icons::FAILED)).color(colour));
            ui.label(egui::RichText::new(missing).monospace().color(colour));
            ui.label(egui::RichText::new(after).color(colour));
        })
        .response;
    row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &spoken));
}

fn intent(cx: &mut PaneCx<'_>, intent: Intent) {
    cx.requests.push(Request::Intent {
        intent,
        pane: cx.pane,
    });
}

/// The side of an icon-only tool button, `button/size` of the density, so
/// the two icon groups keep their width whatever the window size.
fn button_size(ui: &egui::Ui) -> f32 {
    crate::theme::metrics(ui.ctx()).button_size
}

/// The toolbar row's height for a density: a tool button plus the toolbar
/// padding above and below it, the density being the single knob.
#[must_use]
pub fn toolbar_height(density: model::Density) -> f32 {
    crate::theme::Metrics::of(density).toolbar_height()
}

/// The footer row's height for a density: the hairline, the filter field
/// and the toolbar padding above and below it (SPEC.md *Footer*,
/// QUESTIONS.md 254).
#[must_use]
pub fn footer_height(density: model::Density) -> f32 {
    crate::theme::Metrics::of(density).footer_height()
}

/// The toolbar: a fixed group of navigation icons on the left, a fixed group
/// of view controls on the right, and the breadcrumb flexing in between,
/// never overlapping either; `space/toolbar-x` of padding at both ends
/// (SPEC.md *Toolbar*).
fn toolbar(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    cx.tab_ui.toolbar_rects.clear();
    let metrics = theme::metrics(ui.ctx());
    let height = metrics.toolbar_height();
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    cx.tab_ui.toolbar_row = Some(row);
    let inner = row.shrink2(egui::vec2(metrics.space_toolbar_x, 0.0));
    // Left group, fixed.
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    left_group(&mut left, cx);
    let left_edge = left.min_rect().right();
    // The right group is as wide as its icons, whatever the window's size:
    // the breadcrumb is laid out against that and drawn first, so that Tab
    // goes from left to right.
    let right_edge = inner.right() - right_group_width(ui);
    // The breadcrumb gets what is left, clipped to it.
    let gap = ui.spacing().item_spacing.x;
    let middle = egui::Rect::from_min_max(
        egui::pos2(left_edge + gap, inner.top()),
        egui::pos2((right_edge - gap).max(left_edge + gap), inner.bottom()),
    );
    let mut centre = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(middle)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    centre.set_clip_rect(middle.intersect(centre.clip_rect()));
    path_bar(&mut centre, cx, middle);
    // Right group, fixed.
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    right_group(&mut right, cx);
}

/// A tool button of the toolbar: an icon alone, `button/size` square;
/// `name` is its accessible name and its tooltip.
fn icon_button(ui: &mut egui::Ui, glyph: &str, enabled: bool, name: &str) -> egui::Response {
    let size = button_size(ui);
    tool_button(ui, glyph, size, enabled, None, name).on_hover_text(name)
}

fn remember(cx: &mut PaneCx<'_>, group: &'static str, rect: egui::Rect) {
    cx.tab_ui.toolbar_rects.push((group, rect));
}

fn left_group(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let back = icon_button(
        ui,
        icons::BACK,
        !cx.tab.history.back.is_empty(),
        &t!("pane-back"),
    );
    remember(cx, "left", back.rect);
    if back.clicked() {
        intent(cx, Intent::Back);
    }
    let forward = icon_button(
        ui,
        icons::FORWARD,
        !cx.tab.history.forward.is_empty(),
        &t!("pane-forward"),
    );
    remember(cx, "left", forward.rect);
    if forward.clicked() {
        intent(cx, Intent::Forward);
    }
}

/// The width of [`right_group`].
fn right_group_width(ui: &egui::Ui) -> f32 {
    crate::widgets::HANDLE_WIDTH + 1.0 + button_size(ui) + 2.0 * ui.spacing().item_spacing.x
}

/// The grab handle, a hairline and the view options button, right to left
/// (SPEC.md *Toolbar*).
fn right_group(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    handle(ui, cx);
    divider(ui, 16.0);
    view_options(ui, cx);
}

/// The pane's grab handle ([`crate::widgets::pane_handle`]): dragging it
/// starts the pane drag (SPEC.md *Panes*).
fn handle(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let response = crate::widgets::pane_handle(ui);
    remember(cx, "right", response.rect);
    if response.drag_started() {
        *cx.pane_drag = Some(PaneDrag {
            tab: cx.tab_id,
            pane: cx.pane,
        });
    }
}

/// The glyph of a view mode.
#[must_use]
pub fn view_mode_icon(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::List => icons::VIEW_LIST,
        ViewMode::Details => icons::VIEW_DETAILS,
        ViewMode::Tree => icons::VIEW_TREE,
        ViewMode::Icons(_) => icons::VIEW_ICONS,
    }
}

/// The view options button — the sliders, a 7 px `accent/focus` dot at
/// their top right while a type filter is on — and its menu (SPEC.md *View
/// options menu*).
fn view_options(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let scheme = theme::scheme(ui);
    let label = egui::RichText::new(icons::VIEW_OPTIONS)
        .size(ICON)
        .color(scheme.icon_default);
    let button = egui::Button::new(label).min_size(egui::Vec2::splat(button_size(ui)));
    let before = std::sync::Arc::clone(ui.style());
    crate::widgets::ghost(ui);
    let response = egui::containers::menu::MenuButton::from_button(button)
        // The switches and the type checkboxes flip without closing the
        // menu; a view pick or Refresh closes it themselves.
        .config(
            egui::containers::menu::MenuConfig::new()
                .style(menu_style)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        )
        .ui(ui, |ui| view_options_menu(ui, cx))
        .0;
    ui.set_style(before);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("pane-view-options"))
    });
    remember(cx, "right", response.rect);
    if cx.tab.types.is_some() {
        // The filter-active dot, over the icon's top right corner.
        let at = response.rect.center() + egui::vec2(ICON / 2.0, -ICON / 2.0);
        ui.painter().circle_filled(at, 3.5, scheme.accent_focus);
    }
    response.on_hover_text(t!("pane-view-options"));
}

/// The menu as a `bg/card` card with no padding of its own: the rows pad
/// themselves.
fn menu_style(style: &mut egui::Style) {
    style.spacing.menu_margin = egui::Margin::same(7);
    style.spacing.item_spacing = egui::Vec2::ZERO;
}

/// The three titled groups of the view options menu: *View*, *Refresh*
/// and *Filter*.
fn view_options_menu(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    ui.set_width(MENU_WIDTH - 14.0);
    let keys = cx.keys;
    let text_for = |intent: Intent| keys.text_for(intent).unwrap_or_default();

    group_title(ui, &t!("pane-group-view"));
    let modes = [
        (
            icons::VIEW_DETAILS,
            t!("pane-view-details"),
            ViewMode::Details,
            text_for(Intent::ViewDetails),
        ),
        (
            icons::VIEW_LIST,
            t!("pane-view-list"),
            ViewMode::List,
            text_for(Intent::ViewList),
        ),
    ];
    for (icon, label, mode, shortcut) in modes {
        let row = menu_row(ui, icon, &label, cx.tab.view == mode, |ui| {
            ui.label(
                egui::RichText::new(shortcut)
                    .size(TEXT_SECONDARY)
                    .color(theme::scheme(ui).text_secondary),
            );
        });
        if row.clicked() {
            cx.requests.push(Request::Command(Command::SetView {
                pane: cx.pane,
                mode,
            }));
            ui.close();
        }
    }
    let icons_on = matches!(cx.tab.view, ViewMode::Icons(_));
    let current_size = match cx.tab.view {
        ViewMode::Icons(size) => Some(size),
        _ => None,
    };
    let mut picked: Option<IconSize> = None;
    let row = menu_row(
        ui,
        icons::VIEW_ICONS,
        &t!("pane-view-icons"),
        icons_on,
        |ui| {
            picked = icon_sizes(ui, current_size);
        },
    );
    if let Some(size) = picked {
        cx.requests.push(Request::Command(Command::SetView {
            pane: cx.pane,
            mode: ViewMode::Icons(size),
        }));
        ui.close();
    } else if row.clicked() {
        cx.requests.push(Request::Command(Command::SetView {
            pane: cx.pane,
            // In the size the tab shows, or the one chosen last.
            mode: ViewMode::Icons(current_size.unwrap_or(cx.app.model().settings.icon_size)),
        }));
        ui.close();
    }
    let hidden = cx.tab.show_hidden;
    let row = switch_row(ui, icons::HIDDEN_SHOWN, &t!("pane-show-hidden"), hidden);
    if row.clicked() {
        intent(cx, Intent::ToggleHidden);
    }
    timeline_row(ui, cx);
    let folders_first = cx.app.model().settings.folders_first;
    let row = switch_row(ui, icons::FOLDER, &t!("pane-folders-first"), folders_first);
    if row.clicked() {
        cx.requests.push(Request::Command(Command::Settings(
            SettingsChange::FoldersFirst(!folders_first),
        )));
    }
    crate::groups::submenu(ui, cx);

    menu_separator(ui);
    group_title(ui, &t!("pane-group-refresh"));
    let shortcut = text_for(Intent::Refresh);
    let row = menu_row(ui, icons::REFRESH, &t!("pane-refresh-now"), false, |ui| {
        ui.label(
            egui::RichText::new(shortcut)
                .size(TEXT_SECONDARY)
                .color(theme::scheme(ui).text_secondary),
        );
    });
    if row.clicked() {
        intent(cx, Intent::Refresh);
        ui.close();
    }

    menu_separator(ui);
    group_title(ui, &t!("pane-group-filter"));
    type_filter_rows(ui, cx);
}

/// *Show all*, then one checkbox row per file type in the folder with its
/// icon and count, folders as *Folders*; ticking types narrows the list to
/// them.
fn type_filter_rows(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    // Every entry of the folder the tab shows, the view's filter
    // notwithstanding.
    let mut counts: BTreeMap<String, (usize, &'static str)> = BTreeMap::new();
    for entry in cx.tab.unfiltered(&cx.app.model().settings) {
        let slot = counts
            .entry(model::type_of(entry))
            .or_insert((0, icons::for_entry(entry)));
        slot.0 += 1;
    }
    let all = cx.tab.types.is_none();
    let row = check_row(ui, all, None, &t!("pane-show-all"), None);
    if row.clicked() && !all {
        cx.requests.push(Request::Command(Command::TypeFilter {
            pane: cx.pane,
            types: None,
        }));
    }
    let folder = model::FOLDER_TYPE;
    let mut ordered: Vec<(&String, &(usize, &'static str))> = counts.iter().collect();
    // Folders first, then the types by count, the biggest first.
    ordered.sort_by(|(a, (na, _)), (b, (nb, _))| {
        (*b == folder)
            .cmp(&(*a == folder))
            .then(nb.cmp(na))
            .then(a.cmp(b))
    });
    for (type_name, (count, icon)) in ordered {
        let on = cx.tab.types.as_ref().is_some_and(|t| t.contains(type_name));
        let label = if type_name == folder {
            t!("pane-type-folders")
        } else {
            crate::format::type_label(type_name.clone())
        };
        let row = check_row(ui, on, Some(icon), &label, Some(*count));
        if row.clicked() {
            let mut types: BTreeSet<String> = cx.tab.types.clone().unwrap_or_default();
            if on {
                types.remove(type_name);
            } else {
                types.insert(type_name.clone());
            }
            cx.requests.push(Request::Command(Command::TypeFilter {
                pane: cx.pane,
                types: Some(types),
            }));
        }
    }
}

/// A group title: 11 px capitals in `text/secondary`.
fn group_title(ui: &mut egui::Ui, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 27.0), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y + 2.0),
        egui::Align2::LEFT_CENTER,
        text.to_uppercase(),
        egui::FontId::proportional(TEXT_CAPS),
        theme::scheme(ui).text_secondary,
    );
}

/// A hairline between two groups, with 4 px of air on each side.
fn menu_separator(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
    let y = rect.center().y.round() + 0.5;
    ui.painter().line_segment(
        [
            egui::pos2(rect.left() + 6.0, y),
            egui::pos2(rect.right() - 6.0, y),
        ],
        theme::scheme(ui).hairline(),
    );
}

/// A row with a switch at its right: the whole row flips it, and the row
/// is the checkbox a screen reader hears.
fn switch_row(ui: &mut egui::Ui, icon: &str, label: &str, on: bool) -> egui::Response {
    menu_row_with(ui, icon, label, false, Some(on), |ui| switch(ui, on))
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
        ui.horizontal(|ui| {
            ui.add_space(36.0);
            ui.label(
                egui::RichText::new(reason)
                    .size(TEXT_SECONDARY)
                    .color(theme::scheme(ui).text_secondary),
            );
        });
        return;
    }
    if switch_row(ui, icons::TIMELINE, &t!("pane-timeline"), on).clicked() {
        intent(cx, Intent::ToggleTimeline);
    }
}

/// One row of the menu: a 16 px icon slot at 10 px, the label at 36 px,
/// and `right` laid out from the right edge. The active entry and the
/// hovered one are `bg/selected-soft`.
fn menu_row(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    active: bool,
    right: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    menu_row_with(ui, icon, label, active, None, right)
}

/// The room between a label and what is at the right of its row.
const LABEL_GAP: f32 = 8.0;

/// [`menu_row`] whose accessible node is a checkbox in state `toggled`
/// when that is given, a button otherwise.
fn menu_row_with(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    active: bool,
    toggled: Option<bool>,
    right: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let scheme = theme::scheme(ui);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), MENU_ROW),
        egui::Sense::click(),
    );
    response.widget_info(|| match toggled {
        Some(on) => egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label),
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label),
    });
    crate::menus::line(ui, &response);
    if active || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            scheme.bg_selected_soft,
        );
    }
    let colour = if active {
        scheme.text_on_selected
    } else {
        scheme.text_primary
    };
    ui.painter().text(
        egui::pos2(rect.left() + 10.0 + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        egui::FontId::proportional(ICON),
        if active {
            scheme.text_on_selected
        } else {
            scheme.icon_default
        },
    );
    let mut side = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.left() + 36.0, rect.top()),
                egui::pos2(rect.right() - 10.0, rect.bottom()),
            ))
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    right(&mut side);
    // The label has the room the right side leaves; a longer one is cut
    // with an ellipsis, and whole in its tooltip.
    let left = rect.left() + 36.0;
    let room = side.min_rect().left() - LABEL_GAP - left;
    let font = egui::FontId::proportional(TEXT_BODY);
    let galley = crate::widgets::elided(ui, label, font, colour, room);
    let cut = galley.elided;
    let at = egui::pos2(left, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, colour);
    if cut {
        return response.on_hover_text(label);
    }
    response
}

/// A checkbox row: a 16 px box with a `border/strong` border, filled
/// `accent/focus` with a white check when ticked; then the icon slot, the
/// label and the count at the right.
fn check_row(
    ui: &mut egui::Ui,
    on: bool,
    icon: Option<&str>,
    label: &str,
    count: Option<usize>,
) -> egui::Response {
    let scheme = theme::scheme(ui);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), MENU_ROW),
        egui::Sense::click(),
    );
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label));
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            scheme.bg_selected_soft,
        );
    }
    let box_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.0 + ICON / 2.0, rect.center().y),
        egui::Vec2::splat(ICON),
    );
    if on {
        ui.painter().rect_filled(box_rect, 3.0, scheme.accent_focus);
        ui.painter().text(
            box_rect.center(),
            egui::Align2::CENTER_CENTER,
            icons::DONE,
            egui::FontId::proportional(12.0),
            theme::on_fill(scheme.accent_focus),
        );
    } else {
        ui.painter().rect_stroke(
            box_rect,
            3.0,
            egui::Stroke::new(1.0, scheme.border_strong),
            egui::StrokeKind::Inside,
        );
    }
    let mut x = rect.left() + 36.0;
    if let Some(icon) = icon {
        ui.painter().text(
            egui::pos2(x + ICON / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(ICON),
            scheme.icon_default,
        );
        x += ICON + 10.0;
    }
    ui.painter().text(
        egui::pos2(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(TEXT_BODY),
        scheme.text_primary,
    );
    if let Some(count) = count {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            count.to_string(),
            egui::FontId::proportional(TEXT_SECONDARY),
            scheme.text_secondary,
        );
    }
    response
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

/// The path bar in `rect`: the breadcrumb, or the text field while editing.
fn path_bar(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, rect: egui::Rect) {
    if cx.tab_ui.path_edit.is_some() {
        path_edit(ui, cx, rect);
        return;
    }
    breadcrumb(ui, cx, rect);
}

/// The breadcrumb as an editable text field (SPEC.md *Path bar*,
/// *Editing*): the control height of Back and Forward, on their line, the
/// breadcrumb's whole width; `bg/control` with a 1 px `accent/focus` ring
/// and `radius/control` corners, the path in 13 px `text/primary`, the
/// whole path selected on entry so typing replaces it. Enter navigates;
/// Escape, and losing the focus, restore the breadcrumb unchanged.
fn path_edit(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, rect: egui::Rect) {
    remember(cx, "middle", rect);
    let height = button_size(ui);
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let home = cx.app.platform().home_dir();
    // Text pasted into the field goes in expanded (SPEC.md *Path bar*,
    // *Expansion*); the address of a share is no path and stays as it is.
    ui.input_mut(|input| {
        for event in &mut input.events {
            if let egui::Event::Paste(pasted) = event
                && !ShareAddress::looks_like(pasted)
            {
                *pasted = paths::expand_here(pasted, &home);
            }
        }
    });
    let Some(text) = cx.tab_ui.path_edit.as_mut() else {
        return;
    };
    let frame = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(PATH_FIELD_PAD, 0))
        .fill(scheme.bg_control)
        .stroke(egui::Stroke::new(1.0, scheme.accent_focus))
        .corner_radius(radius);
    let output = egui::TextEdit::singleline(text)
        .frame(frame)
        .desired_width(rect.width())
        .min_size(egui::vec2(rect.width(), height))
        .vertical_align(Align::Center)
        .font(egui::TextStyle::Body)
        .text_color(scheme.text_primary)
        .show(ui);
    crate::focus::frame(ui, &output.response, output.response.rect, radius);
    if cx.tab_ui.focus_path {
        output.response.request_focus();
        let end = text.chars().count();
        let mut state = output.state;
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            )));
        state.store(ui.ctx(), output.response.id);
        cx.tab_ui.focus_path = false;
    }
    let enter = output.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if enter {
        let typed = text.trim().to_owned();
        cx.tab_ui.path_edit = None;
        if !typed.is_empty() {
            go_to_typed(cx, &typed);
        }
    } else if escape || (output.response.lost_focus() && !enter) {
        cx.tab_ui.path_edit = None;
    }
}

/// Goes where `text`, typed into the bar or pasted, leads: the address of
/// a network share is handed to the system as the *Add network share*
/// dialogue hands it, with a note where it is none; a path is a folder, a
/// file in its folder, or as far as it exists, with a leading `~` and the
/// environment's variables expanded before it is used.
fn go_to_typed(cx: &mut PaneCx<'_>, text: &str) {
    let pane = cx.pane;
    cx.requests.push(if ShareAddress::looks_like(text) {
        match ShareAddress::parse(text) {
            Ok(address) => Request::Command(Command::ConnectShare { pane, address }),
            Err(problem) => Request::Toast(Level::Error, crate::share_dialog::problem(problem)),
        }
    } else {
        let typed = paths::expand_here(text, &cx.app.platform().home_dir());
        Request::Command(Command::GoTo {
            pane,
            to: paths::typed(&cx.tab.location, &typed),
        })
    });
}

/// Which segments fit: the index of the first shown segment and the width
/// they use, from the right, with the chevron reserved as soon as one has
/// to go. Even the last segment stays, truncated, when nothing fits.
fn fit_segments(widths: &[f32], separator_w: f32, chevron_w: f32, available: f32) -> (usize, f32) {
    let last = widths.len().saturating_sub(1);
    let mut first_shown = widths.len();
    let mut used = 0.0;
    for i in (0..widths.len()).rev() {
        let need = widths[i] + if i < last { separator_w } else { 0.0 };
        let reserve = if i > 0 { chevron_w } else { 0.0 };
        if used + need + reserve > available {
            if i == last {
                first_shown = last;
                used += need;
            }
            break;
        }
        used += need;
        first_shown = i;
    }
    (first_shown, used)
}

/// The breadcrumb bar at rest (SPEC.md *Path bar*): one rounded surface,
/// `button/size` tall on the line of Back and Forward, `bg/subtle` with
/// `radius/control` corners in the focused pane, 6 px of padding at its
/// left and 8 px at its right, and a 1 px `border/strong` border while the
/// pointer is over it. In a pane without focus it has no fill and its path
/// is `text/secondary`, all in the same place.
/// On it: the Up button, the segments from the right as far as
/// they fit — the rest folded into a chevron with a dropdown, the last
/// one cut when even it does not fit — and the copy button. A click on
/// the empty part edits the path; a right-click anywhere on the bar opens
/// its menu (*The bar's menu*).
// The bar's surface, what is on it and its menu in one pass.
#[allow(clippy::too_many_lines)]
fn breadcrumb(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, rect: egui::Rect) {
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let bar = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2(rect.width(), button_size(ui).min(rect.height())),
    );
    remember(cx, "middle", rect);
    if cx.focused {
        ui.painter().rect_filled(bar, radius, scheme.bg_subtle);
    }
    if ui.rect_contains_pointer(bar) {
        ui.painter().rect_stroke(
            bar,
            radius,
            egui::Stroke::new(1.0, scheme.border_strong),
            egui::StrokeKind::Inside,
        );
    }
    let inner = egui::Rect::from_min_max(
        egui::pos2(bar.left() + BAR_PAD.0, bar.top()),
        egui::pos2(
            (bar.right() - BAR_PAD.1).max(bar.left() + BAR_PAD.0),
            bar.bottom(),
        ),
    );
    let mut on_bar = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    on_bar.set_clip_rect(inner.intersect(ui.clip_rect()));
    // Everything on the bar is placed by hand: the gaps are the design's.
    on_bar.spacing_mut().item_spacing.x = 0.0;
    let ui = &mut on_bar;

    let segments: Vec<paths::Crumb> = cx.tab_ui.crumbs_of(&cx.tab.location).to_vec();
    let last = segments.len().saturating_sub(1);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_width = |ui: &egui::Ui, text: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
    };
    // A caret stands `BAR_GAP` from the texts at its sides, of which each
    // segment's highlight takes `CRUMB_PAD`.
    let beside = BAR_GAP - CRUMB_PAD;
    let separator_w = beside + ICON + beside;
    let chevron_w = ICON + 2.0 * CRUMB_PAD + separator_w;
    let widths: Vec<f32> = segments
        .iter()
        .map(|crumb| text_width(ui, &crumb.label) + 2.0 * CRUMB_PAD)
        .collect();

    // The Up button comes first and takes its room off the segments', and
    // so does the copy button at the other end.
    let lead = UP.x + beside;
    let available = (inner.width() - lead - BAR_COPY).max(0.0);
    let (first_shown, used) = fit_segments(&widths, separator_w, chevron_w, available);
    up_button(ui, cx);
    ui.add_space(beside);

    let height = UP.y.min(bar.height() - 2.0);
    let caret = |ui: &mut egui::Ui| {
        ui.add_space(beside);
        let (at, _) = ui.allocate_exact_size(egui::vec2(ICON, ICON), egui::Sense::hover());
        ui.painter().text(
            at.center(),
            egui::Align2::CENTER_CENTER,
            icons::SEGMENT,
            egui::FontId::proportional(ICON),
            scheme.icon_default,
        );
        ui.add_space(beside);
    };
    if first_shown > 0 {
        let hidden: Vec<paths::Crumb> = segments[..first_shown].to_vec();
        // The folded ancestors: a button of the bar's kind, `bg/control`
        // under the pointer and while its dropdown is open.
        let folded = ui
            .scope(|ui| {
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                widgets.inactive.bg_stroke = egui::Stroke::NONE;
                for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
                    state.weak_bg_fill = scheme.bg_control;
                    state.bg_stroke = egui::Stroke::NONE;
                    state.expansion = 0.0;
                }
                ui.spacing_mut().button_padding = egui::vec2(CRUMB_PAD, 0.0);
                let button = egui::Button::new(
                    egui::RichText::new(icons::COLLAPSED)
                        .size(ICON)
                        .color(scheme.icon_default),
                )
                .min_size(egui::vec2(ICON + 2.0 * CRUMB_PAD, height));
                // The folded ancestors, on the menu card every menu is
                // (SPEC.md *Context menu*): a folder to an entry.
                egui::containers::menu::MenuButton::from_button(button)
                    .config(
                        egui::containers::menu::MenuConfig::new().style(crate::menus::menu_style),
                    )
                    .ui(ui, |ui| {
                        crate::menus::card_contents(ui, |ui| {
                            for crumb in hidden {
                                let entry =
                                    crate::menus::item(ui, Some(icons::FOLDER), &crumb.label);
                                if entry.clicked() {
                                    cx.requests.push(Request::Command(Command::Navigate {
                                        pane: cx.pane,
                                        to: crumb.location,
                                    }));
                                    ui.close();
                                }
                            }
                        });
                    })
            })
            .inner;
        let name = t!("pane-hidden-ancestors");
        folded.0.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name.as_str())
        });
        folded.0.on_hover_text(name.as_str());
        caret(ui);
    }
    let room_for_last = (available - (used - widths[last])).max(24.0);
    for (i, crumb) in segments.iter().enumerate().skip(first_shown) {
        // The last segment is the folder shown: in the stronger text, and
        // cut where even it does not fit.
        let width = if i == last {
            widths[i].min(room_for_last)
        } else {
            widths[i]
        };
        let colour = if !cx.focused {
            scheme.text_secondary
        } else if i == last {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().text_color()
        };
        let (at, response) = bar_item(ui, egui::vec2(width, height), true);
        let galley = crate::widgets::elided(
            ui,
            &crumb.label,
            font.clone(),
            colour,
            width - 2.0 * CRUMB_PAD,
        );
        ui.painter().galley(
            egui::pos2(at.left() + CRUMB_PAD, at.center().y - galley.size().y / 2.0),
            galley,
            colour,
        );
        let label = crumb.label.clone();
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_str())
        });
        response
            .clone()
            .on_hover_text(paths::text_of(&crumb.location));
        crumb_zone(ui, cx, i, i != last, &crumb.location, response.rect);
        if response.clicked() && i != last {
            cx.requests.push(Request::Command(Command::Navigate {
                pane: cx.pane,
                to: crumb.location.clone(),
            }));
        }
        if i != last {
            caret(ui);
        }
    }

    // The copy button, inside the breadcrumb at its right end; empty space
    // after it switches to editing.
    let copy = CopyButton::new(&t!("pane-copy-path"))
        .hover(Hover::Tile)
        .fill(scheme.bg_control)
        .show(ui, egui::vec2(BAR_COPY, height));
    if copy.clicked() {
        copy_path(cx);
    }
    let remaining = ui.available_size_before_wrap();
    // No stop of Tab: the path is edited with its own shortcut.
    let (_, empty) = ui.allocate_exact_size(
        egui::vec2(remaining.x.max(0.0), bar.height()),
        egui::Sense::CLICK,
    );
    if empty.clicked() {
        cx.tab_ui.path_edit = Some(paths::text_of(&cx.tab.location));
        cx.tab_ui.focus_path = true;
    }
    bar_menu(cx, &empty, bar);
}

/// Runs *Copy path* on the pane's folder.
fn copy_path(cx: &mut PaneCx<'_>) {
    cx.requests.push(Request::RunAction {
        action: ext::ActionId("core.copy_path"),
        ctx: ext::ActionCtx {
            pane: cx.pane,
            location: cx.tab.location.clone(),
            selection: Vec::new(),
            invoked_from: ext::Invocation::Menu,
            other: None,
        },
    });
}

/// The menu of the breadcrumb bar (SPEC.md *The bar's menu*): a
/// right-click anywhere on `bar` — a segment, the empty part, the Up
/// button — opens it at the pointer. *Paste from clipboard* goes where
/// the clipboard's text leads, expanded, as if it had been typed and
/// confirmed, and the text field never shows; the clipboard is read when
/// the menu opens, not watched.
fn bar_menu(cx: &mut PaneCx<'_>, anchor: &egui::Response, bar: egui::Rect) {
    let ctx = &anchor.ctx;
    let opened = ctx.input(|i| i.pointer.secondary_clicked())
        && ctx
            .pointer_interact_pos()
            .is_some_and(|at| bar.contains(at))
        && ctx.layer_id_at(ctx.pointer_interact_pos().unwrap_or_default()) == Some(anchor.layer_id);
    if opened {
        cx.tab_ui.bar_clipboard = cx.app.platform().text().ok().flatten();
    }
    let pick =
        crate::menus::path_bar_menu(anchor, opened, cx.tab_ui.bar_clipboard.as_deref(), cx.keys);
    match pick {
        Some(crate::menus::BarPick::Paste(text)) => {
            go_to_typed(cx, &text);
        }
        Some(crate::menus::BarPick::CopyPath) => copy_path(cx),
        Some(crate::menus::BarPick::Edit) => intent(cx, Intent::FocusPath),
        None => {}
    }
}

/// One thing on the breadcrumb bar that takes a click, `size` large:
/// `bg/control` with `radius/control` corners under the pointer, one step
/// up from the surface, on which the `bg/subtle` of a hovered tool button
/// would not show (SPEC.md *Path bar*). `enabled` is whether it does
/// anything.
fn bar_item(ui: &mut egui::Ui, size: egui::Vec2, enabled: bool) -> (egui::Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    if enabled && response.hovered() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            theme::scheme(ui).bg_control,
        );
    }
    (rect, response)
}

/// The Up button, the first thing on the breadcrumb bar: `ARROW_UP`, click
/// for the parent folder, with no fill of its own (SPEC.md *Path bar*). A
/// location without a parent shows it faded.
fn up_button(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let has_parent = cx.tab_ui.crumbs_of(&cx.tab.location).len() >= 2;
    let size = egui::vec2(UP.x, UP.y.min(ui.max_rect().height() - 2.0));
    let (rect, response) = bar_item(ui, size, has_parent);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            has_parent,
            t!("pane-parent-directory"),
        )
    });
    let scheme = theme::scheme(ui);
    let colour = if has_parent {
        scheme.icon_default
    } else {
        scheme.icon_default.gamma_multiply(0.5)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::UP,
        egui::FontId::proportional(ICON),
        colour,
    );
    if response
        .on_hover_text(t!("pane-parent-directory"))
        .clicked()
    {
        intent(cx, Intent::Parent);
    }
    // A drop on the button goes to the parent folder, as on a segment.
    if has_parent && let Some(parent) = paths::parent_of(cx.tab_ui.crumbs_of(&cx.tab.location)) {
        crumb_zone(ui, cx, usize::MAX, true, &parent, rect);
    }
}

/// A breadcrumb segment as a drop target: into that ancestor; hovering one
/// that is not the current folder drills into it.
fn crumb_zone(
    ui: &egui::Ui,
    cx: &mut PaneCx<'_>,
    index: usize,
    ancestor: bool,
    to: &Location,
    rect: egui::Rect,
) {
    if cx.dnd.active()
        && cx.dnd.zone(Zone {
            key: egui::Id::new(("dnd-crumb", cx.tab_id, index)),
            rect,
            target: dnd::into_pane(
                cx.tab,
                Target::Folder {
                    to: to.clone(),
                    device: dnd::listing_device(cx.tab),
                    spring: ancestor.then_some(Spring::Pane(cx.pane)),
                },
            ),
        })
    {
        dnd::highlight(ui.painter(), ui.visuals(), rect);
    }
}

/// The footer (SPEC.md *Footer*, QUESTIONS.md 254): the Figma status
/// bar's height — a hairline, then the 26 px controls with the toolbar
/// padding above and below — with `space/toolbar-x` padding. Left to
/// right: the hidden-files toggle, the statistics, the selection pill
/// while something is selected, the pane's note; at the right the filter,
/// an icon until it is used. In a pane too narrow for all of it the field
/// narrows, then the total size goes, then the counts, and last the pill's
/// text is cut.
fn foot(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let metrics = theme::metrics(ui.ctx());
    let height = metrics.footer_height();
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    cx.tab_ui.footer_row = Some(row);
    let scheme = theme::scheme(ui);
    ui.painter()
        .hline(row.x_range(), row.top() + 0.5, scheme.hairline());
    let inner = row.shrink2(egui::vec2(metrics.space_toolbar_x, 0.0));
    let gap = ui.spacing().item_spacing.x;
    let open = filter_open(ui, cx);
    // The field keeps room for its text; the second toggle takes its width
    // from that.
    let least = match (open, cx.tab.subtree) {
        (false, _) => FOOTER_CONTROL,
        (true, false) => FILTER_LEAST,
        (true, true) => FILTER_LEAST + FIELD_TOGGLE + 2.0,
    };
    // The counts and the pill from the left, clipped before the least the
    // field can be.
    let left_rect = egui::Rect::from_min_max(
        inner.min,
        egui::pos2(
            (inner.right() - least - gap).max(inner.left()),
            inner.bottom(),
        ),
    );
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(left_rect.intersect(left.clip_rect()));
    left.spacing_mut().item_spacing.x = FOOT_GAP;
    hidden_toggle(&mut left, cx);
    let pill = (!cx.tab.selection.is_empty()).then(|| {
        let text = selection_text(cx);
        // The pill with the gap before it.
        let galley = pill_galley(&left, &text, f32::INFINITY, scheme.text_primary);
        let width = FOOT_GAP + galley.size().x + PILL_PAD.x;
        (text, width)
    });
    let beside = pill.as_ref().map_or(0.0, |(_, width)| *width);
    statistics(&mut left, cx, left_rect.right() - beside);
    if let Some((text, _)) = &pill {
        selection_pill(&mut left, text, left_rect.right(), cx.focused);
    }
    let taken = left.min_rect().right();
    // The filter at the right: its icon, or the field as wide as they leave.
    let width = if open {
        (inner.right() - gap - taken).clamp(least, FILTER_FIELD.x)
    } else {
        FOOTER_CONTROL
    };
    let field_rect =
        egui::Rect::from_min_max(egui::pos2(inner.right() - width, inner.top()), inner.max);
    if let Some(note) = cx.tab.note.as_deref() {
        // Between the two, cut where the field begins.
        let note_rect = egui::Rect::from_min_max(
            egui::pos2(taken + FOOT_GAP, inner.top()),
            egui::pos2(field_rect.left() - gap, inner.bottom()),
        );
        if note_rect.is_positive() {
            let mut between = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(note_rect)
                    .layout(egui::Layout::left_to_right(Align::Center)),
            );
            between.set_clip_rect(note_rect.intersect(between.clip_rect()));
            between.spacing_mut().item_spacing.x = FOOT_GAP;
            divider(&mut between, 16.0);
            between.add(
                egui::Label::new(
                    egui::RichText::new(note)
                        .size(TEXT_SECONDARY)
                        .color(scheme.text_secondary),
                )
                .selectable(false)
                .truncate(),
            );
        }
    }
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field_rect)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    if open {
        filter_field(&mut right, cx, width);
    } else {
        filter_icon(&mut right, cx);
    }
}

/// The id of a tab's filter field.
fn filter_id(cx: &PaneCx<'_>) -> egui::Id {
    // The window belongs to it: a pane dragged from one window to another
    // is drawn in both in the frame it moves.
    let window = cx.app.model().window_of(cx.pane);
    egui::Id::new(("filter-field", window, cx.tab_id))
}

/// The id of one of the toggles inside the filter field.
fn filter_toggle_id(cx: &PaneCx<'_>, toggle: &'static str) -> egui::Id {
    filter_id(cx).with(toggle)
}

/// Whether the filter is its field and not its icon: while it holds a
/// filter, while the field or a toggle inside it has the focus, and while
/// the pointer presses something in it, which takes the focus off the text
/// before the click is done.
fn filter_open(ui: &egui::Ui, cx: &PaneCx<'_>) -> bool {
    let focused = ui.memory(|memory| {
        [
            filter_id(cx),
            filter_toggle_id(cx, "subtree"),
            filter_toggle_id(cx, "contents"),
        ]
        .into_iter()
        .any(|id| memory.has_focus(id))
    });
    let pressed = || {
        let Some(rect) = cx.tab_ui.filter_field else {
            return false;
        };
        ui.input(|input| {
            let at = if input.pointer.any_released() {
                input.pointer.latest_pos()
            } else {
                input.pointer.press_origin()
            };
            at.is_some_and(|at| rect.contains(at))
        })
    };
    !cx.tab.filter.is_empty() || cx.tab_ui.focus_filter || focused || pressed()
}

/// The filter at rest: its `MAGNIFYING_GLASS` as a ghost button that opens
/// the field in its place, with the shortcut in its tooltip.
fn filter_icon(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let name = t!("footer-filter");
    let response = tool_button(ui, icons::SEARCH, FOOTER_CONTROL, true, None, &name);
    cx.tab_ui.filter_rect = Some(response.rect);
    cx.tab_ui.filter_field = None;
    let hint = match cx.keys.text_for(Intent::Filter) {
        Some(keys) => format!("{name} ({keys})"),
        None => name,
    };
    if response.on_hover_text(hint).clicked() {
        cx.tab_ui.focus_filter = true;
    }
}

/// The hidden-files toggle, icon only and the filter field's 26 px: `EYE`
/// with the tint of an active toggle while hidden files are shown,
/// `EYE_SLASH` as a ghost button while they are hidden.
fn hidden_toggle(ui: &mut egui::Ui, cx: &mut PaneCx<'_>) {
    let shown = cx.tab.show_hidden;
    let (glyph, text) = if shown {
        (icons::HIDDEN_SHOWN, t!("footer-hide-hidden"))
    } else {
        (icons::HIDDEN_HIDDEN, t!("pane-show-hidden"))
    };
    if tool_button(ui, glyph, FOOTER_CONTROL, true, Some(shown), &text)
        .on_hover_text(text)
        .clicked()
    {
        intent(cx, Intent::ToggleHidden);
    }
}

/// The statistics in 12 px `text/secondary`: the counts and, after them,
/// the files' total size where it ends before `right`; the counts too are
/// there only where they fit. *listing…* follows while entries still
/// arrive.
fn statistics(ui: &mut egui::Ui, cx: &PaneCx<'_>, right: f32) {
    let listing_text = (!cx.tab.listing.complete).then(|| t!("footer-listing"));
    let width = |ui: &egui::Ui, text: &str| {
        let font = egui::FontId::proportional(TEXT_SECONDARY);
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER);
        galley.size().x
    };
    let right = listing_text
        .as_deref()
        .map_or(right, |text| right - width(ui, text) - FOOT_GAP);
    let (counts, whole) = counts_text(cx);
    if let Some(text) = whole.iter().chain(&counts).find(|text| {
        // Half a pixel for the rounding of the label's own layout.
        ui.cursor().left() + width(ui, text) <= right + 0.5
    }) {
        secondary_text(ui, text);
    }
    if let Some(text) = listing_text {
        secondary_text(ui, &text);
    }
}

/// The statistics in words, without and with the files' total size: *4
/// folders, 2 files* and *4 folders, 2 files · 84 B*. A count of none is
/// left out, and an empty folder reads *Empty*. While a filter narrows the
/// list the counts are *12 of 340 files*, of the folder as the tab shows
/// it: the hidden entries it leaves out are no part of the total. There
/// are none while a list without entries is on its way or could not be
/// read, and no size without files.
fn counts_text(cx: &PaneCx<'_>) -> (Option<String>, Option<String>) {
    let shown = cx.tab.listing.counts();
    let searching = cx.tab.is_searching();
    let narrowed = !searching && (!cx.tab.filter.is_empty() || cx.tab.types.is_some());
    let all = if narrowed {
        cx.tab
            .listing
            .unfiltered_counts(cx.tab.show_hidden, cx.app.model().settings.show_system)
    } else {
        shown
    };
    let nothing = shown.folders + shown.files == 0;
    if nothing && (!cx.tab.listing.complete || cx.tab.failure.is_some()) {
        return (None, None);
    }
    if nothing && all.folders + all.files == 0 {
        let text = if searching {
            t!("footer-files", count = 0)
        } else {
            t!("footer-empty")
        };
        return (Some(text), None);
    }
    // A filter that leaves nothing says of how many.
    let counts_for = |shown: usize, all: usize| shown > 0 || nothing && all > 0;
    let folders = counts_for(shown.folders, all.folders).then(|| {
        if narrowed {
            t!(
                "footer-folders-of",
                shown = shown.folders,
                total = all.folders
            )
        } else {
            t!("footer-folders", count = shown.folders)
        }
    });
    let files = counts_for(shown.files, all.files).then(|| {
        if narrowed {
            t!("footer-files-of", shown = shown.files, total = all.files)
        } else {
            t!("footer-files", count = shown.files)
        }
    });
    let counts = match (folders, files) {
        (Some(folders), Some(files)) => t!(
            "footer-counts",
            folders = folders.as_str(),
            files = files.as_str()
        ),
        (folders, files) => folders.or(files).unwrap_or_default(),
    };
    let sized = (shown.files > 0).then(|| {
        t!(
            "footer-counts-size",
            counts = counts.as_str(),
            size = format::size(Some(shown.bytes)).as_str()
        )
    });
    (Some(counts), sized)
}

/// A 12 px `text/secondary` label.
fn secondary_text(ui: &mut egui::Ui, text: &str) {
    let scheme = theme::scheme(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(TEXT_SECONDARY)
                .color(scheme.text_secondary),
        )
        .selectable(false),
    );
}

/// What the selection pill says: *1 selected · 568 B*, the size being that
/// of what has one, and *1 selected* alone where nothing has.
fn selection_text(cx: &PaneCx<'_>) -> String {
    let selected = cx.tab.selected_rows();
    let count = selected.rows.len();
    match selected.bytes {
        Some(bytes) => t!(
            "footer-selected",
            count = count,
            size = format::size(Some(bytes)).as_str()
        ),
        None => t!("footer-selected-unsized", count = count),
    }
}

/// The pill's text laid out for `width`, cut with an ellipsis where it is
/// longer.
fn pill_galley(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    colour: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    crate::widgets::elided(
        ui,
        text,
        egui::FontId::proportional(TEXT_SECONDARY),
        colour,
        width,
    )
}

/// The selection pill with `text` in it, ending before `right`, in the
/// colours of the rows it counts: `bg/selected-soft` with
/// `text/on-selected` in the focused pane, `bg/selected-inactive` with
/// `text/primary` in another.
fn selection_pill(ui: &mut egui::Ui, text: &str, right: f32, focused: bool) {
    let scheme = theme::scheme(ui);
    let (fill, colour) = if focused {
        (scheme.bg_selected_soft, scheme.text_on_selected)
    } else {
        (scheme.bg_selected_inactive, scheme.text_primary)
    };
    let galley = pill_galley(ui, text, right - ui.cursor().left() - PILL_PAD.x, colour);
    let size = galley.size() + PILL_PAD;
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
    let cut = galley.elided;
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, colour);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
    if cut {
        response.on_hover_text(text);
    }
}

/// The filter field (SPEC.md *Footer*): `width` × 26, 200 px of it where
/// there is room, a `MAGNIFYING_GLASS` at
/// 60 % opacity, the placeholder *Filter*, and inside its right end the
/// include-subfolders toggle, with the one for the text inside the files
/// beside it while the subfolders are searched. Typing
/// narrows the list live, Escape clears the text and returns the focus to
/// the list, Enter opens the first match.
fn filter_field(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, width: f32) {
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    // A click beside the text is one into the field. No stop of Tab.
    let (rect, surface) =
        ui.allocate_exact_size(egui::vec2(width, FILTER_FIELD.y), egui::Sense::CLICK);
    cx.tab_ui.filter_rect = Some(rect);
    cx.tab_ui.filter_field = Some(rect);
    ui.painter().rect(
        rect,
        radius,
        scheme.bg_pane,
        egui::Stroke::new(1.0, scheme.border_default),
        egui::StrokeKind::Inside,
    );
    let glass = egui::Rect::from_min_size(
        rect.min + egui::vec2(FIELD_PAD, 0.0),
        egui::vec2(ICON, rect.height()),
    );
    ui.painter().text(
        glass.center(),
        egui::Align2::CENTER_CENTER,
        icons::SEARCH,
        egui::FontId::proportional(ICON),
        scheme.icon_default.gamma_multiply(0.6),
    );
    // The toggle is always there: where the location cannot be searched
    // beneath it is disabled and says why (SPEC.md *Footer*).
    let toggle = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 2.0 - FIELD_TOGGLE / 2.0, rect.center().y),
        egui::vec2(FIELD_TOGGLE, FIELD_TOGGLE),
    );
    let beside = cx
        .tab
        .subtree
        .then(|| toggle.translate(egui::vec2(-FIELD_TOGGLE - 2.0, 0.0)));
    let right = beside.unwrap_or(toggle).left() - 4.0;
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(glass.right() + 6.0, rect.top()),
        egui::pos2(right.max(glass.right() + 6.0), rect.bottom()),
    );
    let mut field = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    field.set_clip_rect(text_rect.intersect(field.clip_rect()));
    let mut text = cx.tab.filter.clone();
    let output = egui::TextEdit::singleline(&mut text)
        .id(filter_id(cx))
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .font(egui::FontId::proportional(TEXT_BODY))
        .text_color(scheme.text_primary)
        .hint_text(
            egui::RichText::new(t!("footer-filter"))
                .size(TEXT_BODY)
                .color(scheme.text_placeholder),
        )
        .desired_width(text_rect.width())
        .vertical_align(Align::Center)
        .show(&mut field);
    crate::focus::frame(ui, &output.response, rect, radius);
    if cx.tab_ui.focus_filter {
        output.response.request_focus();
        cx.tab_ui.focus_filter = false;
    }
    if output.response.changed() {
        cx.requests.push(Request::Command(Command::Filter {
            pane: cx.pane,
            text,
        }));
    }
    if output.response.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            intent(cx, Intent::Open);
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) && !cx.tab.filter.is_empty() {
            cx.requests.push(Request::Command(Command::Filter {
                pane: cx.pane,
                text: String::new(),
            }));
        }
    }
    if let Some(beside) = beside {
        contents_toggle(ui, cx, beside);
    }
    subtree_toggle(ui, cx, toggle);
    if surface.clicked() {
        cx.tab_ui.focus_filter = true;
    }
}

/// A toggle in the filter field was used: a click on it took the focus off
/// the text and gives it back, so that an empty field does not fold. From
/// the keyboard the focus stays on the toggle.
fn after_toggle(ui: &egui::Ui, cx: &mut PaneCx<'_>) {
    if ui.input(|input| input.pointer.any_released()) {
        cx.tab_ui.focus_filter = true;
    }
}

/// The include-subfolders toggle inside the filter field: `TREE_STRUCTURE`,
/// disabled with the reason where the location cannot be searched
/// beneath — its provider has no `SEARCH_SUBTREE` and no search index is
/// under it.
fn subtree_toggle(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, rect: egui::Rect) {
    let on = cx.tab.subtree;
    let hint = if on {
        t!("footer-subtree-on")
    } else {
        t!("footer-subtree-off")
    };
    let toggle = FieldToggle {
        id: filter_toggle_id(cx, "subtree"),
        icon: icons::SUBTREE,
        label: t!("footer-subtree"),
        hint,
        on,
        available: cx.app.subtree_search(&cx.tab.location),
    };
    if toggle.show(ui, rect) {
        after_toggle(ui, cx);
        intent(cx, Intent::ToggleSubtree);
    }
}

/// The toggle beside it, there while the subfolders are searched:
/// `FILE_TEXT`, for the text inside the files in place of their names.
/// Disabled with the reason where no search index walks the location.
fn contents_toggle(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, rect: egui::Rect) {
    let on = cx.tab.contents;
    let hint = if on {
        t!("footer-contents-on")
    } else {
        t!("footer-contents-off")
    };
    let toggle = FieldToggle {
        id: filter_toggle_id(cx, "contents"),
        icon: icons::CONTENTS,
        label: t!("footer-contents"),
        hint,
        on,
        available: cx.app.contents_search(&cx.tab.location),
    };
    if toggle.show(ui, rect) {
        after_toggle(ui, cx);
        cx.requests.push(Request::Command(Command::SubtreeContents {
            pane: cx.pane,
            on: !on,
        }));
    }
}

/// A toggle inside the filter field: an icon, on `bg/selected-soft` while
/// on; disabled, in `text/placeholder` with the reason as its tooltip,
/// where it is not available.
struct FieldToggle {
    id: egui::Id,
    icon: &'static str,
    label: String,
    hint: String,
    on: bool,
    available: ext::Availability,
}

impl FieldToggle {
    /// Draws it in `rect`; whether it was clicked.
    fn show(self, ui: &mut egui::Ui, rect: egui::Rect) -> bool {
        let scheme = theme::scheme(ui);
        let glyph = |ui: &egui::Ui, colour| {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                self.icon,
                egui::FontId::proportional(ICON),
                colour,
            );
        };
        if let ext::Availability::Disabled(reason) = self.available {
            let response = ui.interact(rect, self.id, egui::Sense::hover());
            glyph(ui, scheme.text_placeholder);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, false, self.label.clone())
            });
            response.on_hover_text(reason);
            return false;
        }
        let response = ui.interact(rect, self.id, egui::Sense::click());
        let colour = if self.on {
            ui.painter().rect_filled(rect, 4.0, scheme.bg_selected_soft);
            scheme.accent_focus
        } else {
            if response.hovered() {
                ui.painter().rect_filled(rect, 4.0, scheme.bg_subtle);
            }
            scheme.icon_default
        };
        glyph(ui, colour);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, self.on, self.label.clone())
        });
        response.on_hover_text(self.hint).clicked()
    }
}
