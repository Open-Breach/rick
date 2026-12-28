//! Small controls shared by the menus, the dialogues and the settings
//! (SPEC.md *Dialogues*, *Settings window*): the switch, the checkbox,
//! the segmented control, a pill, the two button kinds; and the pane
//! handle and the
//! hairline divider every pane's toolbar ends in (SPEC.md *Panes*).

use egui::{Align2, FontId, Rect, Sense, pos2, vec2};
use ext::t;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::icons;
use crate::theme::{self, ICON, Scheme, TEXT_BODY, TEXT_SECONDARY};

/// The height of a field or dropdown in a dialogue.
pub const FIELD_HEIGHT: f32 = 36.0;
/// The grab handle's width.
pub const HANDLE_WIDTH: f32 = 28.0;

/// A pane's grab handle (SPEC.md *Panes*): a [`HANDLE_WIDTH`] wide,
/// `button/size` tall ghost area with `DOTS_SIX_VERTICAL` at 70 %
/// opacity, `bg/subtle` while hovered or dragged, the grab cursor over it
/// and the grabbing cursor while it drags; *Drag pane* as its accessible
/// name and tooltip. The caller starts the pane drag on `drag_started`.
pub fn pane_handle(ui: &mut egui::Ui) -> egui::Response {
    let size = theme::metrics(ui.ctx()).button_size;
    // No stop of Tab: only the pointer drags it.
    let (rect, response) =
        ui.allocate_exact_size(vec2(HANDLE_WIDTH, size), Sense::CLICK | Sense::DRAG);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("pane-drag-pane"))
    });
    let scheme = theme::scheme(ui);
    if response.hovered() || response.dragged() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            scheme.bg_subtle,
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::HANDLE,
        FontId::proportional(ICON),
        scheme.icon_default.gamma_multiply(0.7),
    );
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    response.on_hover_text(t!("pane-drag-pane"))
}

/// The look of a ghost button for the egui buttons `ui` adds from here on
/// (SPEC.md *Controls*): no frame at rest, `bg/subtle` under the pointer
/// and while its menu is open, `bg/active` while pressed, and no padding.
pub fn ghost(ui: &mut egui::Ui) {
    let scheme = theme::scheme(ui);
    ui.spacing_mut().button_padding = egui::Vec2::ZERO;
    let widgets = &mut ui.visuals_mut().widgets;
    for (state, fill) in [
        (&mut widgets.inactive, egui::Color32::TRANSPARENT),
        (&mut widgets.hovered, scheme.bg_subtle),
        (&mut widgets.open, scheme.bg_subtle),
        (&mut widgets.active, scheme.bg_active),
    ] {
        state.weak_bg_fill = fill;
        state.bg_stroke = egui::Stroke::NONE;
    }
}

/// A tool button (SPEC.md *Controls*): a 16 px icon on a ghost button of
/// `size` × `size` with `radius/control` corners. It has no frame at rest,
/// `bg/subtle` under the pointer and `bg/active` while pressed; one that
/// is not `enabled` fades to half. `on` makes it a toggle, which is
/// `accent/focus` on `bg/selected-soft` while it is active. `name` is its
/// accessible name.
pub fn tool_button(
    ui: &mut egui::Ui,
    glyph: &str,
    size: f32,
    enabled: bool,
    on: Option<bool>,
    name: &str,
) -> egui::Response {
    let scheme = theme::scheme(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), sense);
    let active = on == Some(true);
    let fill = if enabled && response.is_pointer_button_down_on() {
        Some(scheme.bg_active)
    } else if active {
        Some(scheme.bg_selected_soft)
    } else {
        (enabled && response.hovered()).then_some(scheme.bg_subtle)
    };
    if let Some(fill) = fill {
        ui.painter()
            .rect_filled(rect, theme::metrics(ui.ctx()).corner_radius(), fill);
    }
    let colour = if active {
        scheme.accent_focus
    } else {
        scheme.icon_default
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(ICON),
        if enabled {
            colour
        } else {
            colour.gamma_multiply(0.5)
        },
    );
    response.widget_info(|| match on {
        Some(on) => egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, on, name),
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name),
    });
    response
}

/// A 1 px hairline, `height` tall, centred in the row.
pub fn divider(ui: &mut egui::Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    let x = rect.center().x.round() + 0.5;
    ui.painter().line_segment(
        [pos2(x, rect.top()), pos2(x, rect.bottom())],
        theme::scheme(ui).hairline(),
    );
}

/// The hairline under a pane's toolbar, across `line`, a strip
/// [`theme::HAIRLINE`] tall: the explorer's and the preview's are one line.
pub fn rule(ui: &egui::Ui, line: egui::Rect) {
    ui.painter().hline(
        line.x_range(),
        line.center().y,
        theme::scheme(ui).hairline(),
    );
}

/// A switch, 32 × 18: `accent/focus` with the knob at the right while on,
/// `bg/switch-off` with it at the left while off. Paint only; the caller
/// owns the click.
pub fn switch(ui: &mut egui::Ui, on: bool) {
    let scheme = theme::scheme(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::hover());
    let fill = if on {
        scheme.accent_focus
    } else {
        scheme.bg_switch_off
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    let knob_x = if on {
        rect.right() - 9.0
    } else {
        rect.left() + 9.0
    };
    ui.painter()
        .circle_filled(pos2(knob_x, rect.center().y), 7.0, Scheme::ON_BUTTON);
}

/// A switch that takes the click itself: [`switch`]'s look, `Sense::click`,
/// read aloud as a checkbox named `label`. Returns the response.
pub fn toggle(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let scheme = theme::scheme(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    let fill = if on {
        scheme.accent_focus
    } else {
        scheme.bg_switch_off
    };
    let fill = if response.hovered() {
        fill.gamma_multiply(0.9)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    let knob_x = if on {
        rect.right() - 9.0
    } else {
        rect.left() + 9.0
    };
    ui.painter()
        .circle_filled(pos2(knob_x, rect.center().y), 7.0, Scheme::ON_BUTTON);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label.to_owned())
    });
    response
}

/// A checkbox with its label: a 16 px box with a `border/strong` border,
/// filled `accent/focus` with a white check when ticked, then `label` in
/// the body size. The box and the label take the click; returns the
/// response.
pub fn checkbox(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let scheme = theme::scheme(ui);
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(TEXT_BODY),
        scheme.text_primary,
    );
    let size = vec2(ICON + 8.0 + galley.size().x, ICON.max(galley.size().y));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let box_rect = Rect::from_center_size(
        pos2(rect.left() + ICON / 2.0, rect.center().y),
        vec2(ICON, ICON),
    );
    paint_check(ui, box_rect, on);
    ui.painter().galley(
        pos2(
            box_rect.right() + 8.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        scheme.text_primary,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label.to_owned())
    });
    response
}

/// The box of a checkbox in `rect`: filled `accent/focus` with a white
/// check when ticked, a `border/strong` outline when not.
fn paint_check(ui: &egui::Ui, rect: Rect, on: bool) {
    let scheme = theme::scheme(ui);
    if on {
        ui.painter().rect_filled(rect, 3.0, scheme.accent_focus);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::DONE,
            FontId::proportional(12.0),
            theme::on_fill(scheme.accent_focus),
        );
    } else {
        ui.painter().rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(1.0, scheme.border_strong),
            egui::StrokeKind::Inside,
        );
    }
}

/// A checkbox without a label of its own, its 16 px box centred on
/// `center`: one cell of a grid whose row and column say what it is, and
/// `name` says it to a screen reader. A little room around the box takes
/// the click too; returns the response, the caller owns the value.
pub fn check_at(ui: &mut egui::Ui, center: egui::Pos2, on: bool, name: &str) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(ICON, ICON));
    let response = ui.interact(
        rect.expand(5.0),
        ui.id().with(("check", name)),
        Sense::click(),
    );
    paint_check(ui, rect, on);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, name.to_owned())
    });
    response
}

/// The room an open dropdown's list leaves to the window's edges.
const LIST_EDGE: f32 = 16.0;
/// The padding of a dropdown's text, at its sides and above and below.
const DROPDOWN_PADDING: egui::Vec2 = vec2(10.0, 8.0);

/// The font of a dropdown's chosen option.
fn dropdown_font(mono: bool) -> FontId {
    if mono {
        FontId::monospace(TEXT_BODY)
    } else {
        FontId::proportional(TEXT_BODY)
    }
}

/// What a dropdown's width holds beside the text: the padding at both
/// sides and the caret.
fn dropdown_frame(spacing: &egui::Spacing) -> f32 {
    2.0 * DROPDOWN_PADDING.x + spacing.icon_spacing + spacing.icon_width
}

/// The width a [`dropdown`] needs to show every one of `options` whole
/// while it is closed: the widest of them with the padding and the caret.
/// For a field that is sized to its dropdown, as a row of the settings
/// window is; the dropdown itself never grows.
#[must_use]
pub fn dropdown_width(ui: &egui::Ui, options: &[String], mono: bool) -> f32 {
    let widest = options
        .iter()
        .map(|option| width_of(ui, option, dropdown_font(mono)))
        .fold(0.0, f32::max);
    widest.ceil() + dropdown_frame(ui.spacing())
}

/// Whether a closed [`dropdown`] `width` wide shows `option` whole, by
/// the measure the dropdown cuts by. For a check from outside a frame.
#[must_use]
pub fn dropdown_shows_whole(ctx: &egui::Context, width: f32, option: &str, mono: bool) -> bool {
    let text = ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                option.to_owned(),
                dropdown_font(mono),
                egui::Color32::PLACEHOLDER,
            )
            .size()
            .x
    });
    text <= width - dropdown_frame(&ctx.global_style().spacing)
}

/// A dropdown `width` wide and never wider: a `bg/pane` button with a
/// `border/default` frame and `radius/control` corners showing the chosen
/// option and a caret. A chosen option that does not fit is cut with an
/// ellipsis and shows whole under the pointer. The list that opens is as
/// wide as its longest option, wider than the dropdown where that takes
/// it, and stays inside the window: only an option longer than the window
/// leaves room for is cut, and shows whole under the pointer then.
/// Returns the option clicked.
pub fn dropdown(
    ui: &mut egui::Ui,
    id: egui::Id,
    width: f32,
    options: &[String],
    selected: usize,
    mono: bool,
) -> Option<usize> {
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let current = options.get(selected).map_or("", String::as_str);
    let font = dropdown_font(mono);
    let mut picked = selected;
    // Its own room, `width` wide: the combo box lays its text out for the
    // room it is given and would take all there is.
    ui.allocate_ui_with_layout(
        vec2(width, FIELD_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            {
                let visuals = ui.visuals_mut();
                visuals.widgets.inactive.weak_bg_fill = scheme.bg_pane;
                visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, scheme.border_default);
                visuals.widgets.hovered.weak_bg_fill = scheme.bg_pane;
                visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, scheme.border_strong);
                visuals.widgets.open.weak_bg_fill = scheme.bg_pane;
                visuals.widgets.inactive.corner_radius = radius;
                visuals.widgets.hovered.corner_radius = radius;
                visuals.widgets.open.corner_radius = radius;
            }
            ui.spacing_mut().interact_size.y = FIELD_HEIGHT;
            ui.spacing_mut().button_padding = DROPDOWN_PADDING;
            let room = width - dropdown_frame(ui.spacing());
            let cut = !fits(ui, current, font.clone(), room);
            let response = egui::ComboBox::from_id_salt(id)
                .selected_text(
                    egui::RichText::new(current)
                        .font(font)
                        .color(scheme.text_primary),
                )
                .width(width)
                .truncate()
                .show_ui(ui, |ui| {
                    // As wide as the longest option, within the window: an
                    // option is cut only where the window ends.
                    let own = ui.available_width();
                    let widest = (ui.ctx().content_rect().width() - 2.0 * LIST_EDGE).max(own);
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let inset = 2.0 * ui.spacing().button_padding.x;
                    let longest = options
                        .iter()
                        .map(|option| width_of(ui, option, font.clone()))
                        .fold(0.0, f32::max);
                    let list = (longest.ceil() + inset).clamp(own, widest);
                    ui.set_max_width(list);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    let room = list - inset;
                    for (i, option) in options.iter().enumerate() {
                        let response = ui.selectable_value(&mut picked, i, option);
                        if !fits(ui, option, font.clone(), room) {
                            response.on_hover_text(option);
                        }
                    }
                })
                .response;
            if cut {
                response.on_hover_text(current);
            }
        },
    );
    (picked != selected).then_some(picked)
}

/// Whether `text` on one line in `font` is no wider than `room`.
fn fits(ui: &egui::Ui, text: &str, font: FontId, room: f32) -> bool {
    width_of(ui, text, font) <= room
}

/// How wide `text` is on one line in `font`.
fn width_of(ui: &egui::Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
}

/// A segmented control in `rect`: a `bg/control` track with `radius`
/// corners, the options side by side, the chosen one raised as a
/// `bg/pane` tile. Returns an option that was clicked.
pub fn segmented(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    options: &[String],
    selected: usize,
) -> Option<usize> {
    segmented_with(ui, rect, id, options, selected, None)
}

/// [`segmented`] with one option that cannot be chosen: `unavailable` is
/// its index and why, shown as its tooltip. The option is drawn washed
/// out, takes no click and is read aloud as disabled.
pub fn segmented_with(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    options: &[String],
    selected: usize,
    unavailable: Option<(usize, &str)>,
) -> Option<usize> {
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    ui.painter().rect_filled(rect, radius, scheme.bg_control);
    let count = options.len().max(1);
    #[allow(clippy::cast_precision_loss)]
    let width = rect.width() / count as f32;
    let mut clicked = None;
    for (index, option) in options.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let tile = Rect::from_min_size(
            pos2(rect.left() + width * index as f32, rect.top()),
            vec2(width, rect.height()),
        )
        .shrink(2.0);
        let why = unavailable
            .filter(|(at, _)| *at == index)
            .map(|(_, why)| why);
        let sense = if why.is_some() {
            Sense::hover()
        } else {
            Sense::click()
        };
        let response = ui.interact(tile, id.with(index), sense);
        if index == selected {
            ui.painter().rect_filled(tile, radius, scheme.bg_pane);
        } else if response.hovered() && why.is_none() {
            ui.painter().rect_filled(tile, radius, scheme.bg_subtle);
        }
        let colour = if index == selected {
            scheme.text_primary
        } else if why.is_some() {
            scheme.text_secondary.gamma_multiply(0.55)
        } else {
            scheme.text_secondary
        };
        ui.painter().text(
            tile.center(),
            Align2::CENTER_CENTER,
            option,
            FontId::proportional(TEXT_BODY),
            colour,
        );
        let spoken = option.clone();
        let enabled = why.is_none();
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                enabled,
                index == selected,
                spoken.clone(),
            )
        });
        if response.clicked() {
            clicked = Some(index);
        }
        if let Some(why) = why {
            response.on_hover_text(why);
        }
    }
    clicked
}

/// The diameter of the [`attention_dot`].
pub const ATTENTION_DOT: f32 = 8.0;

/// The attention dot: 8 px in `status/warning`, centred on `center`. It
/// marks what wants the user's attention — a plugin in the Extensions
/// dialogue, the menu button while a newer Rick is available — and says
/// `label` to the pointer that rests on it and to a screen reader. It
/// takes no room of its own: the caller places it.
pub fn attention_dot(ui: &mut egui::Ui, center: egui::Pos2, id: egui::Id, label: &str) {
    let scheme = theme::scheme(ui);
    ui.painter()
        .circle_filled(center, ATTENTION_DOT / 2.0, scheme.status_warning);
    let dot = Rect::from_center_size(center, vec2(ATTENTION_DOT, ATTENTION_DOT));
    let spoken = label.to_owned();
    ui.interact(dot, id, Sense::hover())
        .on_hover_text(label)
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken.clone()));
}

/// A small pill: `text` in 11 px medium on a rounded `bg` tint. Returns the
/// rectangle it took.
pub fn pill(ui: &mut egui::Ui, text: &str, bg: egui::Color32, fg: egui::Color32) -> Rect {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), crate::fonts::medium(theme::TEXT_CAPS), fg);
    let size = galley.size() + vec2(14.0, 4.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2.0, bg);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, fg);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.to_owned()));
    rect
}

/// A dialogue button, 36 px tall with `radius/control` corners: the
/// primary filled `accent/button` with white text, a secondary one on
/// `bg/control`. Disabled, the primary is washed out and the secondary's
/// text goes `text/secondary`.
pub fn button(ui: &mut egui::Ui, label: &str, primary: bool, enabled: bool) -> egui::Response {
    icon_button(ui, None, label, primary, enabled)
}

/// [`button`] with a 16 px glyph before its label.
pub fn icon_button(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let kind = if primary {
        ButtonKind::Primary
    } else {
        ButtonKind::Secondary
    };
    button_of(ui, glyph, label, kind, enabled)
}

/// What a dialogue button is for, which decides its colours (SPEC.md
/// *Controls*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The dialogue's main action: `accent/button` with white text.
    Primary,
    /// Any other action: `bg/control` with `text/primary`.
    Secondary,
    /// A choice that overwrites something: `trash/mid-bg` with
    /// `trash/mid-text`, amber and not the red of a destructive entry.
    Caution,
    /// A secondary action that destroys something: `bg/control` with its
    /// label in `status/danger`, like *Remove* of the Extensions dialogue.
    Danger,
}

/// A caution button: [`button`] in the amber of [`ButtonKind::Caution`].
pub fn caution_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    button_of(ui, None, label, ButtonKind::Caution, enabled)
}

/// [`icon_button`] of the given kind.
pub fn button_of(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    button_sized(ui, glyph, label, kind, enabled, 36.0)
}

/// The button of a card's action row: [`button_of`] at 32 px, with 12 px
/// of padding (SPEC.md *File info card*).
pub fn card_button(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    label: &str,
    kind: ButtonKind,
) -> egui::Response {
    card_button_when(ui, glyph, label, kind, true)
}

/// [`card_button`], disabled unless `enabled`: for an action that is
/// running already.
pub fn card_button_when(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    button_sized(ui, glyph, label, kind, enabled, 32.0)
}

/// A button `height` tall; a 36 px one has 16 px of padding at its sides,
/// a lower one 12 px.
fn button_sized(
    ui: &mut egui::Ui,
    glyph: Option<&str>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
    height: f32,
) -> egui::Response {
    let paint = glyph.map(|glyph| {
        move |ui: &egui::Ui, centre: egui::Pos2, colour: egui::Color32| {
            ui.painter().text(
                centre,
                Align2::CENTER_CENTER,
                glyph,
                FontId::proportional(theme::ICON),
                colour,
            );
        }
    });
    button_drawn(ui, paint, label, kind, enabled, height)
}

/// [`button_of`] with a glyph the caller paints: `glyph` is given the
/// centre of the glyph's place and the colour of the button's text. For a
/// glyph that changes while the button stays, as the copy button's does.
pub(crate) fn button_with(
    ui: &mut egui::Ui,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
    glyph: impl FnOnce(&egui::Ui, egui::Pos2, egui::Color32),
) -> egui::Response {
    button_drawn(ui, Some(glyph), label, kind, enabled, 36.0)
}

/// The button behind [`button_sized`] and [`button_with`]: `glyph` paints
/// the 16 px glyph before the label, when there is one.
fn button_drawn(
    ui: &mut egui::Ui,
    glyph: Option<impl FnOnce(&egui::Ui, egui::Pos2, egui::Color32)>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
    height: f32,
) -> egui::Response {
    let pad = if height < 36.0 { 12.0 } else { 16.0 };
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let (fill, fg) = match (kind, enabled) {
        (ButtonKind::Primary, true) => (scheme.accent_button, scheme.on_button()),
        (ButtonKind::Primary, false) => (
            scheme.accent_button.gamma_multiply(0.45),
            scheme.on_button(),
        ),
        (ButtonKind::Secondary, true) => (scheme.bg_control, scheme.text_primary),
        (ButtonKind::Secondary, false) => (scheme.bg_control, scheme.text_secondary),
        (ButtonKind::Caution, true) => (scheme.trash_mid_bg, scheme.trash_mid_text),
        (ButtonKind::Caution, false) => (
            scheme.trash_mid_bg.gamma_multiply(0.5),
            scheme.trash_mid_text,
        ),
        (ButtonKind::Danger, true) => (scheme.bg_control, scheme.status_danger),
        (ButtonKind::Danger, false) => {
            (scheme.bg_control, scheme.status_danger.gamma_multiply(0.5))
        }
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(TEXT_BODY), fg);
    let glyph_room = if glyph.is_some() {
        theme::ICON + 8.0
    } else {
        0.0
    };
    let size = vec2(galley.size().x + glyph_room + pad * 2.0, height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() && enabled {
        fill.gamma_multiply(0.9)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, radius, fill);
    // Around the button, clear of it: the primary one is filled with the
    // ring's own blue.
    crate::focus::frame(
        ui,
        &response,
        rect.expand(4.0),
        radius + egui::CornerRadius::same(4),
    );
    let text_left = rect.left() + pad + glyph_room;
    if let Some(glyph) = glyph {
        glyph(
            ui,
            pos2(rect.left() + pad + theme::ICON / 2.0, rect.center().y),
            fg,
        );
    }
    ui.painter().galley(
        pos2(text_left, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label.to_owned())
    });
    response
}

/// One line of text laid out for `width`: cut with an ellipsis at its end
/// when it is longer, never wrapped. The galley's `elided` says whether it
/// was cut.
#[must_use]
pub fn elided(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    colour: egui::Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

/// One line of text laid out for `width`, cut at its **start** when it is
/// longer: an ellipsis and then as much of the text's end as fits. For a
/// path, whose end says the most. Returns the galley and whether it was
/// cut.
#[must_use]
pub fn elided_at_start(
    ui: &egui::Ui,
    text: &str,
    font: &FontId,
    colour: egui::Color32,
    width: f32,
) -> (std::sync::Arc<egui::Galley>, bool) {
    let layout = |text: String| ui.painter().layout_no_wrap(text, font.clone(), colour);
    let whole = layout(text.to_owned());
    if whole.size().x <= width {
        return (whole, false);
    }
    // The longest tail that fits behind the ellipsis. A tail is no wider
    // than a longer one, so the first that fits is found by halving.
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).skip(1).collect();
    let tail = |index: usize| starts.get(index).map_or("", |&at| &text[at..]);
    let (mut low, mut high) = (0, starts.len());
    while low < high {
        let middle = usize::midpoint(low, high);
        if layout(format!("…{}", tail(middle))).size().x <= width {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    (layout(format!("…{}", tail(low))), true)
}

/// How many characters of a name's own end stay behind the ellipsis.
const NAME_TAIL: usize = 5;
/// The most characters what follows a name's last dot has to be its
/// extension; a longer one is a sentence with a dot in it.
const EXTENSION_MAX: usize = 10;

/// A name on one line laid out for `width`, cut in its **middle** when it
/// is longer (specs/gui-main-area.md *Long names*): the ellipsis stands
/// before the last few characters of the name proper, and these and the
/// extension stay, *Camera white ap… GMT2.jpg*; where that leaves less at
/// the front than behind the ellipsis it stands right before the
/// extension, *Camera…jpg*, and the beginning is cut next. `extension` is
/// whether the name can have one, which a folder's cannot. No character is
/// cut in two. Returns the galley and whether it was cut.
#[must_use]
pub fn elided_in_middle(
    ui: &egui::Ui,
    name: &str,
    extension: bool,
    font: &FontId,
    colour: egui::Color32,
    width: f32,
) -> (std::sync::Arc<egui::Galley>, bool) {
    let layout = |text: String| {
        let job = egui::text::LayoutJob::simple_singleline(text, font.clone(), colour);
        ui.painter().layout_job(job)
    };
    let whole = layout(name.to_owned());
    if whole.size().x <= width {
        return (whole, false);
    }
    let dot = extension.then(|| extension_dot(name)).flatten();
    let (proper, dotted) = name.split_at(dot.unwrap_or(name.len()));
    // Where each character of the name proper starts, and its end.
    let mut cuts: Vec<usize> = proper.grapheme_indices(true).map(|(at, _)| at).collect();
    cuts.push(proper.len());
    let count = cuts.len() - 1;
    // The most of the beginning, at least `least` characters and at most
    // `most`, that fits before `end`: more is never narrower, so it is
    // found by halving.
    let fit = |least: usize, most: usize, end: &str| {
        let shortened = |head: usize| layout(format!("{}…{end}", proper[..cuts[head]].trim_end()));
        let fits = |head: usize| shortened(head).size().x <= width;
        if least > most || !fits(least) {
            return None;
        }
        let (mut low, mut high) = (least, most);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if fits(middle) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        Some(shortened(low))
    };
    let tail = count.saturating_sub(NAME_TAIL);
    let short = fit(NAME_TAIL, tail, &name[cuts[tail]..])
        .or_else(|| fit(1, count, dotted.strip_prefix('.').unwrap_or(dotted)))
        .unwrap_or_else(|| elided(ui, name, font.clone(), colour, width));
    (short, true)
}

/// Where the extension of a name starts, at its dot: what follows the last
/// dot that is not the first character, when it is short and has no space
/// in it. The name can be a path, whose folders have none.
fn extension_dot(name: &str) -> Option<usize> {
    let file = name.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let dot = name.rfind('.').filter(|dot| *dot > file)?;
    let extension = &name[dot + 1..];
    let short = (1..=EXTENSION_MAX).contains(&extension.chars().count());
    (short && !extension.contains(char::is_whitespace)).then_some(dot)
}

/// Paints one line of text at `pos` (its left centre), cut with an
/// ellipsis at `width`. The line is a label for a screen reader, with the
/// whole text as its name, and shows the whole text as its tooltip when
/// it was cut. Returns the rect it took.
pub fn line(
    ui: &mut egui::Ui,
    pos: egui::Pos2,
    text: &str,
    font: FontId,
    colour: egui::Color32,
    width: f32,
) -> Rect {
    let galley = elided(ui, text, font, colour, width);
    let size = galley.size();
    let rect = Rect::from_min_size(pos2(pos.x, pos.y - size.y / 2.0), size);
    let cut = galley.elided;
    ui.painter().galley(rect.min, galley, colour);
    // The same text may stand twice in one dialogue: the place tells them
    // apart.
    let place = (rect.left().to_bits(), rect.top().to_bits());
    let response = ui.interact(rect, ui.id().with(("line", text, place)), Sense::hover());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.to_owned()));
    if cut {
        response.on_hover_text(text);
    }
    rect
}

/// A caps heading in 11 px letter-spaced `text/secondary`, as the
/// dialogues title their groups.
pub fn caps_heading(ui: &mut egui::Ui, text: &str) {
    let scheme = theme::scheme(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text.to_uppercase())
                .font(crate::fonts::medium(theme::TEXT_CAPS))
                .color(scheme.text_secondary)
                .extra_letter_spacing(0.66),
        )
        .selectable(false),
    );
    let _ = TEXT_SECONDARY;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What [`elided_in_middle`] writes in `width`, having checked that it
    /// fits.
    fn in_middle(name: &str, extension: bool, width: f32) -> (String, bool) {
        let mut written = None;
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(TEXT_BODY);
            let white = egui::Color32::WHITE;
            let (galley, cut) = elided_in_middle(ui, name, extension, &font, white, width);
            assert!(galley.size().x <= width, "{name} in {width}");
            assert_eq!(galley.rows.len(), 1, "one line, never wrapped");
            written = Some((galley.text().to_owned(), cut));
        });
        output.textures_delta.clear();
        written.unwrap_or_default()
    }

    /// specs/gui-main-area.md *Long names*: the middle goes first, then
    /// the end of the name proper, then its beginning, and the extension
    /// stays.
    #[test]
    fn a_long_name_loses_its_middle_and_keeps_its_extension() {
        let name = "Camera white appartment 5-14-2026 1.32.41pm GMT2.jpg";
        assert_eq!(in_middle(name, true, 900.0), (name.to_owned(), false));
        let mut last = usize::MAX;
        for width in [300.0, 200.0, 150.0, 120.0] {
            let (short, cut) = in_middle(name, true, width);
            assert!(cut);
            assert!(short.ends_with("… GMT2.jpg"), "{short} in {width}");
            assert!(short.starts_with("Camer"), "{short} in {width}");
            assert!(short.chars().count() < last, "{short} in {width}");
            last = short.chars().count();
        }
        let (short, _) = in_middle(name, true, 75.0);
        assert!(short.starts_with("Camer"), "{short}");
        assert!(
            short.ends_with("…jpg") && !short.contains("GMT2"),
            "{short}"
        );
        let (short, _) = in_middle(name, true, 40.0);
        assert!(short.starts_with('C') && short.ends_with("…jpg"), "{short}");
    }

    /// A folder, a file without an extension and a dot in the middle of a
    /// sentence: the name's own last characters stay.
    #[test]
    fn a_name_without_an_extension_keeps_its_own_end() {
        for (name, extension) in [
            ("Photographs of the summer in Norway.2026", false),
            ("Photographs of the summer in Norway 2026", true),
            ("Mr. Smith and all of the letters to 2026", true),
        ] {
            let (short, cut) = in_middle(name, extension, 150.0);
            assert!(cut && short.ends_with("2026"), "{short}");
            assert!(short.contains('…'), "{short}");
        }
        assert_eq!(extension_dot(".gitignore"), None);
        assert_eq!(extension_dot("photos.d/readme"), None);
        assert_eq!(extension_dot("photos.d/a.jpg"), Some(10));
        assert_eq!(extension_dot("ends in a dot."), None);
    }

    /// A character made of several code points is kept or cut whole.
    #[test]
    fn no_character_of_a_name_is_cut_in_two() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let accent = "e\u{301}";
        let name = format!("{}{}.jpg", accent.repeat(30), family.repeat(12));
        let mut width = 300.0;
        while width > 30.0 {
            let (short, _) = in_middle(&name, true, width);
            let (front, _) = short.split_once('…').unwrap_or_default();
            assert!(front.is_empty() || !front.ends_with('e'), "{short:?}");
            assert!(!front.ends_with('\u{200d}'), "{short:?}");
            let left = short.trim_end_matches(".jpg").trim_end_matches("jpg");
            let behind = left.split_once('…').map_or("", |(_, end)| end);
            assert_eq!(behind.replace(family, ""), "", "{short:?}");
            width -= 7.0;
        }
    }

    #[test]
    fn a_long_line_ends_in_an_ellipsis_at_its_width_and_a_short_one_is_whole() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(TEXT_BODY);
            let name =
                "Camera white appartment 5-14-2026 1.32.41pm GMT2 - 5-14-2026 1.33.08pm GMT2.mp4";
            let cut = elided(ui, name, font.clone(), egui::Color32::WHITE, 398.0);
            assert!(cut.elided, "the name is longer than its card");
            assert!(cut.size().x <= 398.0, "{} px", cut.size().x);
            assert_eq!(cut.rows.len(), 1, "one line, never wrapped");
            let last = cut.rows[0].glyphs.last().map(|g| g.chr);
            assert_eq!(last, Some('…'), "it ends in an ellipsis");

            let whole = elided(ui, "notes.md", font, egui::Color32::WHITE, 398.0);
            assert!(!whole.elided);
            assert_eq!(whole.text(), "notes.md");
        });
        // No renderer takes the font atlas in a unit test.
        output.textures_delta.clear();
    }

    /// PR 378: the width a dropdown needs for its options is the one it
    /// shows the longest of them whole in, by the measure it cuts by, and
    /// anything narrower cuts that option.
    #[test]
    fn the_width_a_dropdown_needs_shows_its_longest_option_whole() {
        let ctx = egui::Context::default();
        let options = [
            "Enter it".to_owned(),
            "Open with the system application".to_owned(),
        ];
        let mut needed = [0.0; 2];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            needed = [false, true].map(|mono| dropdown_width(ui, &options, mono));
            assert!(dropdown_width(ui, &options[..1], false) < needed[0]);
        });
        // No renderer takes the font atlas in a unit test.
        output.textures_delta.clear();
        for (mono, width) in [false, true].into_iter().zip(needed) {
            for option in &options {
                assert!(dropdown_shows_whole(&ctx, width, option, mono), "{option}");
            }
            assert!(!dropdown_shows_whole(&ctx, width - 2.0, &options[1], mono));
            assert!(dropdown_shows_whole(&ctx, width - 2.0, &options[0], mono));
        }
    }

    #[test]
    fn a_long_path_is_cut_at_its_start_and_keeps_its_end() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(TEXT_SECONDARY);
            let path = "/home/serge/Documents/Firma/Kunden/2026/Erledigung/Backup";
            let (cut, was_cut) = elided_at_start(ui, path, &font, egui::Color32::WHITE, 160.0);
            assert!(was_cut, "the path is longer than its room");
            assert!(cut.size().x <= 160.0, "{} px", cut.size().x);
            assert_eq!(cut.rows.len(), 1, "one line, never wrapped");
            let text = cut.text();
            assert!(text.starts_with('…'), "{text}");
            assert!(text.ends_with("/Backup"), "the folder itself stays: {text}");
            // As much of the end as fits: one character more would not.
            let kept = text.chars().count() - 1;
            let more: String = path.chars().skip(path.chars().count() - kept - 1).collect();
            let wider =
                ui.painter()
                    .layout_no_wrap(format!("…{more}"), font.clone(), egui::Color32::WHITE);
            assert!(wider.size().x > 160.0, "{more}");

            let (whole, was_cut) = elided_at_start(ui, "/tmp", &font, egui::Color32::WHITE, 160.0);
            assert!(!was_cut);
            assert_eq!(whole.text(), "/tmp");
            // No room at all leaves the ellipsis alone.
            let (none, was_cut) = elided_at_start(ui, path, &font, egui::Color32::WHITE, 1.0);
            assert!(was_cut);
            assert_eq!(none.text(), "…");
        });
        // No renderer takes the font atlas in a unit test.
        output.textures_delta.clear();
    }
}
