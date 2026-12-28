//! The dialogue frame (SPEC.md *Dialogues*): a `dialog/bg` window with
//! 12 px corners and a soft shadow in three bands — a fixed header with an
//! icon, the title and a secondary line, a body that scrolls when the
//! window is too short, and a fixed footer under a hairline with the
//! buttons right-aligned, the primary last and filled `accent/button`,
//! *Cancel* before it, a note at the left. A form's fields sit in a
//! two-column grid, labels left of their controls; grouped fields sit in
//! cards with hairlines between rows under a caps heading; a disclosure
//! card folds its fields away; the preview draws as a card of effects.
//! The prompt and the confirmation take the same frame.
//!
//! A summary row is one line and stays one line (issue 377): where its
//! text is cut, the whole of it, the problem included, is the row's
//! tooltip, and *Copy* in its right-click menu copies the same. A form
//! whose primary button is held back says why in its footer and under the
//! pointer on the button; where only problems the user may override are
//! left ([`PreviewRow::overridable`]), the caution button *… anyway*
//! stands in the primary's place, and a click on it — never Enter —
//! confirms the form with [`Values::anyway`] set.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use egui::{Align, Align2, FontId, Rect, Sense, pos2, vec2};
use ext::t;
use ext::{Field, FieldKind, Form, Header, HeaderIcon, PreviewRow, Value, Values};

use crate::copy_button::CopyButton;
use crate::host::Ask;
use crate::theme::{self, CARD_RADIUS, DIALOG_RADIUS, ICON, Scheme, TEXT_BODY, TEXT_SECONDARY};
use crate::{icons, row, widgets};

/// A form dialogue's width (SPEC.md *Install dialogue*).
pub const FORM_WIDTH: f32 = 560.0;
/// A prompt's or a confirmation's width.
const NARROW_WIDTH: f32 = 400.0;
/// The padding inside the bands.
pub(crate) const PAD: f32 = 24.0;
/// The label column of the field grid.
const LABEL_COLUMN: f32 = 128.0;
/// A control's height.
pub(crate) const FIELD_HEIGHT: f32 = widgets::FIELD_HEIGHT;
/// The gap between rows.
const ROW_GAP: f32 = 12.0;
/// The header's app icon.
const HEADER_ICON: f32 = 48.0;
/// The round close button in a header.
const CLOSE_BUTTON: f32 = 28.0;
/// The title's size.
const TEXT_TITLE: f32 = 15.0;
/// The body scrolls beyond this share of the screen's height.
const BODY_SHARE: f32 = 0.75;
/// A footer's height.
const FOOTER: f32 = 68.0;
/// The least height of the body of a form the user resized.
const BODY_MIN: f32 = 160.0;
/// The room a resized form leaves to the window's edges.
const EDGE: f32 = 16.0;
/// How far a resize grip reaches inside the dialogue's edge.
const GRIP_IN: f32 = 2.0;
/// How far a resize grip reaches outside the dialogue's edge.
const GRIP_OUT: f32 = 6.0;
/// The side of a corner's resize grip inside the dialogue.
const GRIP_CORNER: f32 = 12.0;
/// The copy button at the end of a summary row.
const ROW_COPY: f32 = 24.0;

/// The size the user gave a form's dialogue by dragging its edges. A part
/// that was not dragged is the dialogue's own: [`FORM_WIDTH`], and a body
/// as tall as its content up to a share of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Resized {
    /// The dialogue's width.
    pub width: Option<f32>,
    /// The height of the body, the band between header and footer.
    pub body: Option<f32>,
}

/// What a form's text field, folder or file field wants from the
/// platform: a folder dialogue, or a file dialogue with its filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Browse {
    /// The folder dialogue.
    Folder,
    /// The file dialogue, limited to these filters.
    Files(Vec<(&'static str, &'static [&'static str])>),
}

/// The dialogue's own state the shell keeps between frames.
pub struct State<'a> {
    /// A form's values as typed so far.
    pub values: &'a mut Values,
    /// A form's preview rows for the values.
    pub rows: &'a mut Vec<PreviewRow>,
    /// A prompt's text.
    pub input: &'a mut String,
    /// Give the first field the keyboard this frame.
    pub focus: &'a mut bool,
    /// A form's size, once the user dragged an edge.
    pub size: &'a mut Resized,
}

/// What a frame of the dialogue decided.
#[derive(Debug, Default)]
pub struct Outcome {
    /// `Some(true)` when confirmed, `Some(false)` when cancelled.
    pub decided: Option<bool>,
    /// A field asked for the platform's dialogue.
    pub browse: Option<(&'static str, Browse)>,
    /// The modal was dismissed by a click outside it.
    pub dismissed: bool,
    /// Text for the clipboard: *Copy* of a summary row.
    pub copy: Option<String>,
}

/// Lets the fields of `form` that carry a clipboard rule take their value
/// from `clipboard`, the clipboard's text as it is when the form opens
/// (SPEC.md *A form field can take its value from the clipboard*). The
/// trimmed text is searched for each rule; where one matches, the field's
/// value in `values` becomes the match — the first capture group where
/// the rule has one, the whole match otherwise. A field keeps its written
/// value without a match, without text, where its rule is no regular
/// expression — which the log notes — and where its value is not text.
/// Each rule fills its own field and no other.
pub fn take_from_clipboard(form: &Form, values: &mut Values, clipboard: Option<&str>) {
    let Some(text) = clipboard.map(str::trim).filter(|text| !text.is_empty()) else {
        return;
    };
    for field in &form.fields {
        let Some(rule) = &field.clipboard else {
            continue;
        };
        if !matches!(
            field.kind,
            FieldKind::Text { .. } | FieldKind::Folder { .. } | FieldKind::File { .. }
        ) {
            continue;
        }
        let rule = match regex::Regex::new(rule) {
            Ok(rule) => rule,
            Err(error) => {
                tracing::warn!(field = field.key, %error, "a clipboard rule that is no regular expression");
                continue;
            }
        };
        let taken = rule.captures(text).and_then(|found| {
            // The first group where the rule has one and it took part in
            // the match, the whole match otherwise.
            found.get(1).or_else(|| found.get(0))
        });
        if let Some(taken) = taken {
            values.set(field.key, Value::Text(taken.as_str().to_owned()));
        }
    }
}

/// Draws the dialogue for `ask` and returns what it decided.
#[must_use]
pub fn show(ctx: &egui::Context, id: egui::Id, ask: &Ask, mut state: State<'_>) -> Outcome {
    let scheme = theme::scheme_of(ctx);
    let mut outcome = Outcome::default();
    let width = match ask {
        // A form is as wide as the user dragged it, within the window.
        Ask::Form(_) => state
            .size
            .width
            .map_or(FORM_WIDTH, |width| width.clamp(FORM_WIDTH, widest(ctx))),
        _ => NARROW_WIDTH,
    };
    let modal = modal(ctx, id, width, |ui| {
        match ask {
            Ask::Form(form) => form_ui(ui, id, form, &mut state, &mut outcome),
            Ask::Prompt { title, .. } => {
                header(ui, title, None, false);
                body(ui, |ui| {
                    let output = text_field(ui, state.input, "", false, None, *state.focus);
                    *state.focus = false;
                    if output.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        outcome.decided = Some(true);
                    }
                });
                footer_ui(ui, None, &t!("shell-ok"), None, state.values, &mut outcome);
            }
            Ask::Confirm { title, text } => {
                header(ui, title, None, false);
                body(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .size(TEXT_BODY)
                                .color(scheme.text_primary),
                        )
                        .wrap(),
                    );
                });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    outcome.decided = Some(true);
                }
                footer_ui(ui, None, &t!("shell-ok"), None, state.values, &mut outcome);
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            outcome.decided = Some(false);
        }
    });
    if modal.should_close() && outcome.decided.is_none() {
        outcome.dismissed = true;
    }
    outcome
}

/// The dialogue window: a `dialog/bg` modal `width` wide with 12 px
/// corners and a soft shadow, its content laid out without gaps so the
/// header, body and footer bands meet.
pub(crate) fn modal<R>(
    ctx: &egui::Context,
    id: egui::Id,
    width: f32,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let scheme = theme::scheme_of(ctx);
    let frame = egui::Frame::new()
        .fill(scheme.dialog_bg)
        .corner_radius(DIALOG_RADIUS)
        .shadow(egui::epaint::Shadow {
            offset: [0, 8],
            blur: 32,
            spread: 0,
            color: scheme.shadow(),
        })
        .inner_margin(0);
    egui::Modal::new(id).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        content(ui)
    })
}

/// The form: header, the fields in their groups with the preview, footer.
fn form_ui(
    ui: &mut egui::Ui,
    id: egui::Id,
    form: &Form,
    state: &mut State<'_>,
    outcome: &mut Outcome,
) {
    let title = form
        .header
        .as_ref()
        .and_then(|h| h.title.as_deref())
        .unwrap_or(&form.title);
    header(ui, title, form.header.as_ref(), false);
    let tallest = tallest_body(ui.ctx(), ui.min_rect().height());
    let height = state.size.body.map(|body| body.clamp(BODY_MIN, tallest));
    let mut changed = false;
    let body = body_sized(ui, height, |ui| {
        fields_ui(ui, form, state, outcome, &mut changed);
    });
    if changed {
        *state.rows = form.preview_rows(state.values);
    }
    let held = Held::of(form, state.values, state.rows);
    // Enter is the primary button: it confirms nothing while that button
    // is held back, and it never chooses *… anyway*.
    if held.is_some() && outcome.decided == Some(true) {
        outcome.decided = None;
    }
    footer_ui(
        ui,
        form.note.as_deref(),
        &form.ok,
        held.as_ref(),
        state.values,
        outcome,
    );
    resize_ui(ui, id, body, tallest, state.size);
}

/// The widest a form may be dragged: the window less a margin, and its
/// own width at least.
fn widest(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().width() - 2.0 * EDGE).max(FORM_WIDTH)
}

/// The tallest the body of a form may be dragged under a header `header`
/// tall: what the window leaves beside header, footer and a margin.
fn tallest_body(ctx: &egui::Context, header: f32) -> f32 {
    (ctx.content_rect().height() - 2.0 * EDGE - header - FOOTER).max(BODY_MIN)
}

/// The grips a form's dialogue is resized by: its left and right edge for
/// the width, its bottom edge for the height and the two bottom corners
/// for both. The dialogue stays centred, so the edge under the pointer
/// follows it and the opposite one mirrors it. `body` is the body's
/// height as drawn and `tallest` the most it may have; the width stays
/// between [`FORM_WIDTH`] and [`widest`], the body at [`BODY_MIN`] at
/// least.
fn resize_ui(ui: &egui::Ui, id: egui::Id, body: f32, tallest: f32, size: &mut Resized) {
    let rect = ui.min_rect();
    let chrome = rect.height() - body;
    // Where the dialogue is centred: its own rectangle is a frame behind
    // while it grows.
    let centre = ui.ctx().content_rect().center();
    let beside = egui::Rangef::new(rect.top(), rect.bottom() - GRIP_CORNER);
    let below = egui::Rangef::new(rect.bottom() - GRIP_IN, rect.bottom() + GRIP_OUT);
    let corner = egui::Rangef::new(rect.bottom() - GRIP_CORNER, rect.bottom() + GRIP_OUT);
    let left = egui::Rangef::new(rect.left() - GRIP_OUT, rect.left() + GRIP_IN);
    let right = egui::Rangef::new(rect.right() - GRIP_IN, rect.right() + GRIP_OUT);
    let left_corner = egui::Rangef::new(rect.left() - GRIP_OUT, rect.left() + GRIP_CORNER);
    let right_corner = egui::Rangef::new(rect.right() - GRIP_CORNER, rect.right() + GRIP_OUT);
    let between = egui::Rangef::new(left_corner.max, right_corner.min);
    // Each grip: its name, its place, whether it sets the width and the
    // height, and the pointer it shows.
    let grips = [
        (
            "left",
            left,
            beside,
            true,
            false,
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            "right",
            right,
            beside,
            true,
            false,
            egui::CursorIcon::ResizeHorizontal,
        ),
        (
            "bottom",
            between,
            below,
            false,
            true,
            egui::CursorIcon::ResizeVertical,
        ),
        (
            "bottom-left",
            left_corner,
            corner,
            true,
            true,
            egui::CursorIcon::ResizeNeSw,
        ),
        (
            "bottom-right",
            right_corner,
            corner,
            true,
            true,
            egui::CursorIcon::ResizeNwSe,
        ),
    ];
    for (name, x, y, wide, tall, cursor) in grips {
        let grip = Rect::from_x_y_ranges(x, y);
        // A click is taken too, so that one on the part outside the edge
        // does not dismiss the dialogue.
        let response = ui.interact(grip, id.with(("resize", name)), Sense::click_and_drag());
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|_| response.dragged())
        else {
            continue;
        };
        if wide {
            let width = 2.0 * (pointer.x - centre.x).abs();
            size.width = Some(width.clamp(FORM_WIDTH, widest(ui.ctx())));
        }
        if tall {
            let height = 2.0 * (pointer.y - centre.y).abs() - chrome;
            size.body = Some(height.clamp(BODY_MIN, tallest));
        }
    }
}

/// What holds a form's primary button back: the required fields left
/// empty, the numbers out of their bounds and the problems of the preview's
/// rows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    /// The reasons as the footer says them, in the dialogue's order: the
    /// fields first, then the rows.
    reasons: Vec<String>,
    /// Every reason is a problem the user may override
    /// ([`PreviewRow::overridable`]): the footer offers *… anyway*.
    overridable: bool,
    /// The problems the user may override, as their rows word them.
    warnings: Vec<String>,
}

/// Why `field` holds its form back: it is required and empty, or a number
/// that is none within its bounds.
fn missing(field: &Field, values: &Values) -> Option<String> {
    if left_empty(field, values) {
        return Some(t!("dialog-required", field = field.label.get()));
    }
    match (&field.kind, values.get(field.key)) {
        (FieldKind::Integer { min, max, .. }, Some(Value::Text(_))) => Some(t!(
            "connection-field-range",
            field = field.label.get(),
            min = *min,
            max = *max
        )),
        _ => None,
    }
}

/// Whether `field` must have a value and its line is empty.
fn left_empty(field: &Field, values: &Values) -> bool {
    field.required
        && matches!(values.get(field.key), Some(Value::Text(text)) if text.trim().is_empty())
}

impl Held {
    /// What holds `form` back with these values and preview rows; `None`
    /// when its primary button is free.
    fn of(form: &Form, values: &Values, rows: &[PreviewRow]) -> Option<Self> {
        let mut reasons: Vec<String> = form
            .fields
            .iter()
            .filter_map(|f| missing(f, values))
            .collect();
        let mut overridable = reasons.is_empty();
        let mut warnings = Vec::new();
        if form.preview.is_some() {
            let action = lower_first(&form.ok);
            for row in rows {
                if let Some(problem) = &row.problem {
                    reasons.push(t!(
                        "dialog-held-back",
                        action = action.as_str(),
                        reason = problem.as_str()
                    ));
                    overridable &= row.overridable;
                    if row.overridable {
                        warnings.push(problem.clone());
                    }
                }
            }
        }
        (!reasons.is_empty()).then_some(Self {
            reasons,
            overridable,
            warnings,
        })
    }

    /// The line the footer shows and the disabled button's tooltip: the
    /// first reason, and how many more there are.
    fn reason(&self) -> String {
        first_and_more(&self.reasons)
    }

    /// The line above the buttons while *… anyway* is offered: the first
    /// problem that is overridden by it, as a sentence, and how many more
    /// there are. `None` while something else holds the form back.
    fn warning(&self) -> Option<String> {
        self.overridable
            .then(|| upper_first(&first_and_more(&self.warnings)))
    }
}

/// The first of `reasons` and, behind it, how many more there are.
fn first_and_more(reasons: &[String]) -> String {
    let first = reasons.first().map_or("", String::as_str);
    match reasons.len().saturating_sub(1) {
        0 => first.to_owned(),
        // A problem that is a sentence loses its full stop before the
        // count.
        more => t!(
            "dialog-and-more",
            reason = first.trim_end_matches('.'),
            count = more
        ),
    }
}

/// `text` with its first letter in upper case: a problem worded for the
/// end of a row, standing as a line of its own.
fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// `label` with its first letter in lower case: a button's label inside a
/// sentence, *Can't install: …*.
fn lower_first(label: &str) -> String {
    let mut chars = label.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// The header band: the icon, the title in medium weight and, under it,
/// the pill and the secondary line; a round close button at the right
/// when `close` is asked, whose click is the return; a hairline below.
pub(crate) fn header(ui: &mut egui::Ui, title: &str, header: Option<&Header>, close: bool) -> bool {
    let scheme = theme::scheme(ui);
    let icon_size = match header.map(|h| &h.icon) {
        Some(HeaderIcon::Glyph(_)) | None => ICON,
        Some(_) => HEADER_ICON,
    };
    let has_line = header.is_some_and(|h| h.pill.is_some() || h.subtitle.is_some());
    let height = if has_line { 88.0 } else { 64.0 };
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let icon_rect = Rect::from_center_size(
        pos2(band.left() + PAD + icon_size / 2.0, band.center().y),
        vec2(icon_size, icon_size),
    );
    match header.map(|h| &h.icon) {
        Some(HeaderIcon::Glyph(name)) => {
            ui.painter().text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                icons::declared(name),
                FontId::proportional(ICON),
                scheme.icon_default,
            );
        }
        Some(HeaderIcon::Monogram { letter, seed }) => monogram(ui, icon_rect, *letter, seed),
        Some(HeaderIcon::Image { bytes, svg }) if !*svg && png_icon(ui, icon_rect, bytes) => {}
        Some(HeaderIcon::Image { .. }) => {
            monogram(ui, icon_rect, title.chars().next().unwrap_or('?'), title);
        }
        None => {}
    }
    let text_x = icon_rect.right() + 16.0;
    let title_y = if has_line {
        band.top() + 34.0
    } else {
        band.center().y
    };
    ui.painter().text(
        pos2(text_x, title_y),
        Align2::LEFT_CENTER,
        title,
        crate::fonts::medium(TEXT_TITLE),
        scheme.text_primary,
    );
    // The title is read aloud as the dialogue's heading.
    let heading = Rect::from_min_max(
        pos2(text_x, title_y - 10.0),
        pos2(band.right() - PAD - CLOSE_BUTTON - 12.0, title_y + 10.0),
    );
    let response = ui.interact(heading, ui.id().with("dialog-title"), Sense::hover());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, title.to_owned()));
    if let Some(header) = header
        && has_line
    {
        let line_y = band.top() + 58.0;
        let mut x = text_x;
        if let Some(pill) = &header.pill {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        pos2(x, line_y - 10.0),
                        pos2(band.right(), line_y + 10.0),
                    ))
                    .layout(egui::Layout::left_to_right(Align::Center)),
            );
            let rect = widgets::pill(
                &mut child,
                pill,
                scheme.bg_selected_soft,
                scheme.text_on_selected,
            );
            x = rect.right() + 10.0;
        }
        if let Some(subtitle) = &header.subtitle {
            // One line, cut with an ellipsis before the close button:
            // nothing runs under the button, and the whole text is the
            // line's tooltip.
            let right = if close {
                band.right() - PAD - CLOSE_BUTTON - 12.0
            } else {
                band.right() - PAD
            };
            widgets::line(
                ui,
                pos2(x, line_y),
                subtitle,
                FontId::proportional(TEXT_SECONDARY),
                scheme.text_secondary,
                right - x,
            );
        }
    }
    ui.painter()
        .hline(band.x_range(), band.bottom() - 0.5, scheme.hairline());
    close && close_button(ui, band)
}

/// The side of the icon tile in a [`band`].
const TILE: f32 = 40.0;

/// The header band of the dialogues of 0.4 (SPEC.md *Dialogues*): the
/// title and, under it, the secondary line, each on one line and cut with
/// an ellipsis before the close button, so nothing runs under the button
/// and no dialogue grows for a long name; before them, when `icon` gives
/// a glyph, a 40 px `bg/subtle` tile holding it; the round close button at
/// the right, whose click is the return; a hairline below.
pub(crate) fn band(ui: &mut egui::Ui, icon: Option<&str>, title: &str, subtitle: &str) -> bool {
    let scheme = theme::scheme(ui);
    let height = if icon.is_some() { 72.0 } else { 64.0 };
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut text_x = band.left() + PAD;
    if let Some(glyph) = icon {
        let rect =
            Rect::from_min_size(pos2(text_x, band.center().y - TILE / 2.0), vec2(TILE, TILE));
        ui.painter()
            .rect_filled(rect, CARD_RADIUS, scheme.bg_subtle);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(20.0),
            scheme.icon_default,
        );
        text_x = rect.right() + 12.0;
    }
    let width = band.right() - PAD - CLOSE_BUTTON - 12.0 - text_x;
    widgets::line(
        ui,
        pos2(text_x, band.center().y - 8.0),
        title,
        crate::fonts::medium(TEXT_TITLE),
        scheme.text_primary,
        width,
    );
    widgets::line(
        ui,
        pos2(text_x, band.center().y + 11.0),
        subtitle,
        FontId::proportional(TEXT_SECONDARY),
        scheme.text_secondary,
        width,
    );
    ui.painter()
        .hline(band.x_range(), band.bottom() - 0.5, scheme.hairline());
    close_button(ui, band)
}

/// The round close button at the right of a header band: `bg/control`,
/// `bg/active` under the pointer, the `CLOSE` glyph; named *Close*.
fn close_button(ui: &mut egui::Ui, band: Rect) -> bool {
    let scheme = theme::scheme(ui);
    let center = pos2(band.right() - PAD - CLOSE_BUTTON / 2.0, band.center().y);
    let rect = Rect::from_center_size(center, vec2(CLOSE_BUTTON, CLOSE_BUTTON));
    let response = ui.interact(rect, ui.id().with("dialog-close"), Sense::click());
    ui.painter().circle_filled(
        center,
        CLOSE_BUTTON / 2.0,
        if response.hovered() {
            scheme.bg_active
        } else {
            scheme.bg_control
        },
    );
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        icons::CLOSE,
        FontId::proportional(14.0),
        scheme.icon_default,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("close")));
    response.clicked()
}

/// The monogram: the letter, white on a colour derived from `seed`.
fn monogram(ui: &egui::Ui, rect: Rect, letter: char, seed: &str) {
    let mut hasher = DefaultHasher::new();
    seed.hash(&mut hasher);
    #[allow(clippy::cast_precision_loss)]
    let hue = (hasher.finish() % 360) as f32 / 360.0;
    let colour: egui::Color32 = egui::ecolor::Hsva::new(hue, 0.55, 0.72, 1.0).into();
    ui.painter().rect_filled(rect, DIALOG_RADIUS, colour);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter.to_uppercase().to_string(),
        FontId::proportional(rect.height() * 0.46),
        Scheme::ON_BUTTON,
    );
}

/// Paints a PNG icon in `rect` with 12 px corners, decoded once and kept
/// as a texture; `false` when the bytes are not a PNG egui can show.
fn png_icon(ui: &egui::Ui, rect: Rect, bytes: &[u8]) -> bool {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let key = egui::Id::new(("dialog-icon", hasher.finish()));
    let cached: Option<egui::TextureHandle> = ui.ctx().data(|d| d.get_temp(key));
    let texture = if let Some(texture) = cached {
        texture
    } else {
        let Ok(image) = image::load_from_memory(bytes) else {
            return false;
        };
        let image = image.into_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let colour = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        let texture = ui.ctx().load_texture(
            format!("dialog-icon-{}", hasher.finish()),
            colour,
            egui::TextureOptions::LINEAR,
        );
        ui.ctx().data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    };
    // A rounded rectangle filled with the texture: the corners are cut.
    ui.painter().add(
        egui::epaint::RectShape::filled(rect, DIALOG_RADIUS, egui::Color32::WHITE).with_texture(
            texture.id(),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        ),
    );
    true
}

/// The body: a scroll area with the band's padding, capped at a share of
/// the screen's height.
pub(crate) fn body(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    body_sized(ui, None, content);
}

/// [`body`], `height` tall where one is given: the body of a dialogue the
/// user resized, which is that tall whatever it holds. Returns the height
/// the body took.
fn body_sized(ui: &mut egui::Ui, height: Option<f32>, content: impl FnOnce(&mut egui::Ui)) -> f32 {
    let area = egui::ScrollArea::vertical().id_salt("dialog-body");
    let area = match height {
        Some(height) => area
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false]),
        None => area
            .max_height(ui.ctx().content_rect().height() * BODY_SHARE)
            .auto_shrink([false, true]),
    };
    area.show(ui, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(PAD as i8, 20))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, ROW_GAP);
                ui.set_width(ui.available_width());
                content(ui);
            });
        crate::focus::reveal(ui);
    })
    .inner_rect
    .height()
}

/// The footer band under a hairline: `right` lays out the buttons from
/// the right edge inwards, `left` whatever sits at the left in the room
/// that remains.
pub(crate) fn footer(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    footer_band(ui, true, left, right);
}

/// [`footer`], without its hairline where something of the footer stands
/// above the band already.
fn footer_band(
    ui: &mut egui::Ui,
    hairline: bool,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    let scheme = theme::scheme(ui);
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOTER), Sense::hover());
    if hairline {
        ui.painter()
            .hline(band.x_range(), band.top() + 0.5, scheme.hairline());
    }
    let inner = band.shrink2(vec2(PAD, 16.0));
    let mut buttons = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    buttons.spacing_mut().item_spacing.x = 10.0;
    right(&mut buttons);
    let limit = buttons.min_rect().left() - 16.0;
    let mut rest = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                inner.min,
                pos2(limit.max(inner.left()), inner.bottom()),
            ))
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    rest.spacing_mut().item_spacing.x = 10.0;
    left(&mut rest);
}

/// A form's footer: the note at the left, *Cancel* and the primary at the
/// right. While something the user cannot override holds the primary back
/// (`held`), the reason stands in the note's place in `status/danger`, on
/// one line with the whole of it as its tooltip when it is cut, and the
/// disabled primary shows the same under the pointer. While only problems
/// that can be overridden are left, the caution button *… anyway* stands
/// in the primary's place: a click on it sets [`ext::ANYWAY`] in `values`
/// and confirms. What it overrides stands above the buttons then
/// ([`anyway_reason`]), and the note stays.
fn footer_ui(
    ui: &mut egui::Ui,
    note: Option<&str>,
    ok: &str,
    held: Option<&Held>,
    values: &mut Values,
    outcome: &mut Outcome,
) {
    let scheme = theme::scheme(ui);
    let reason = held.filter(|h| !h.overridable).map(Held::reason);
    let warning = held.and_then(Held::warning);
    if let Some(warning) = &warning {
        anyway_reason(ui, warning);
    }
    footer_band(
        ui,
        warning.is_none(),
        |left| {
            if let Some(reason) = &reason {
                let room = left.max_rect();
                widgets::line(
                    left,
                    pos2(room.left(), room.center().y),
                    reason,
                    FontId::proportional(TEXT_SECONDARY),
                    scheme.status_danger,
                    room.width(),
                );
            } else if let Some(note) = note {
                left.add(
                    egui::Label::new(
                        egui::RichText::new(note)
                            .size(TEXT_SECONDARY)
                            .color(scheme.text_secondary),
                    )
                    .truncate()
                    .selectable(false),
                );
            }
        },
        |right| {
            match (held, &reason) {
                (None, _) => {
                    if widgets::button(right, ok, true, true).clicked() {
                        outcome.decided = Some(true);
                    }
                }
                (Some(_), Some(reason)) => {
                    widgets::button(right, ok, true, false).on_hover_text(reason);
                }
                (Some(_), None) => {
                    let anyway = t!("dialog-anyway", action = ok);
                    if widgets::caution_button(right, &anyway, true).clicked() {
                        values.set(ext::ANYWAY, Value::Check(true));
                        outcome.decided = Some(true);
                    }
                }
            }
            if widgets::button(right, &t!("cancel"), false, true).clicked() {
                outcome.decided = Some(false);
            }
        },
    );
}

/// The line above a footer's buttons while *… anyway* is offered: what the
/// button overrides, in `status/warning` after the warning glyph, under
/// the footer's hairline. It is never cut: a long reason wraps.
fn anyway_reason(ui: &mut egui::Ui, reason: &str) {
    /// The room above the line, under the hairline.
    const ABOVE: f32 = 12.0;
    let scheme = theme::scheme(ui);
    let inset = PAD + ICON + 6.0;
    let galley = ui.painter().layout(
        reason.to_owned(),
        FontId::proportional(TEXT_SECONDARY),
        scheme.status_warning,
        (ui.available_width() - inset - PAD).max(0.0),
    );
    let first_line = galley.rows.first().map_or(ICON, |row| row.height());
    let height = ABOVE + galley.size().y.max(ICON);
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter()
        .hline(band.x_range(), band.top() + 0.5, scheme.hairline());
    let top = band.top() + ABOVE;
    ui.painter().text(
        pos2(
            band.left() + PAD + ICON / 2.0,
            top + first_line.max(ICON) / 2.0,
        ),
        Align2::CENTER_CENTER,
        icons::FAILED,
        FontId::proportional(14.0),
        scheme.status_warning,
    );
    let rect = Rect::from_min_size(
        pos2(
            band.left() + inset,
            top + (ICON - first_line).max(0.0) / 2.0,
        ),
        galley.size(),
    );
    ui.painter().galley(rect.min, galley, scheme.status_warning);
    ui.interact(rect, ui.id().with("anyway-reason"), Sense::hover())
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, reason.to_owned())
        });
}

/// A group of fields: the implicit first one, a titled section, or a
/// disclosure card.
struct Group<'a> {
    head: Option<&'a Field>,
    fields: Vec<&'a Field>,
}

/// The fields in their groups, with the preview card at its marker or
/// after the last group.
#[allow(clippy::too_many_lines)]
fn fields_ui(
    ui: &mut egui::Ui,
    form: &Form,
    state: &mut State<'_>,
    outcome: &mut Outcome,
    changed: &mut bool,
) {
    let mut groups: Vec<Group<'_>> = vec![Group {
        head: None,
        fields: Vec::new(),
    }];
    let mut preview_at: Option<usize> = None;
    for field in &form.fields {
        match &field.kind {
            FieldKind::Section { .. } | FieldKind::Disclosure { .. } => groups.push(Group {
                head: Some(field),
                fields: Vec::new(),
            }),
            FieldKind::Preview => {
                preview_at = Some(groups.len());
                groups.push(Group {
                    head: None,
                    fields: Vec::new(),
                });
            }
            _ => {
                if let Some(group) = groups.last_mut() {
                    group.fields.push(field);
                }
            }
        }
    }
    let scheme = theme::scheme(ui);
    let mut first = true;
    for (index, group) in groups.iter().enumerate() {
        if preview_at == Some(index) && form.preview.is_some() {
            preview_ui(ui, form, state.rows, &mut outcome.copy);
        }
        match group.head.map(|f| &f.kind) {
            None => {
                for field in &group.fields {
                    field_row(ui, field, state, outcome, changed, &mut first);
                }
            }
            Some(FieldKind::Section { title, card }) => {
                if let Some(title) = title {
                    widgets::caps_heading(ui, title);
                }
                if *card {
                    card_frame(ui, |ui| {
                        for field in &group.fields {
                            field_row(ui, field, state, outcome, changed, &mut first);
                        }
                    });
                } else {
                    for field in &group.fields {
                        field_row(ui, field, state, outcome, changed, &mut first);
                    }
                }
            }
            Some(FieldKind::Disclosure {
                summary, counted, ..
            }) => {
                let Some(head) = group.head else { continue };
                let open = state.values.check(head.key);
                card_frame(ui, |ui| {
                    let (row, response) = ui.allocate_exact_size(
                        vec2(
                            ui.available_width(),
                            if open || summary.is_empty() {
                                40.0
                            } else {
                                52.0
                            },
                        ),
                        Sense::click(),
                    );
                    ui.painter().text(
                        pos2(row.left() + 14.0 + ICON / 2.0, row.top() + 20.0),
                        Align2::CENTER_CENTER,
                        if open {
                            icons::TREE_OPEN
                        } else {
                            icons::TREE_CLOSED
                        },
                        FontId::proportional(ICON),
                        scheme.icon_default,
                    );
                    let text_x = row.left() + 14.0 + ICON + 12.0;
                    ui.painter().text(
                        pos2(text_x, row.top() + 20.0),
                        Align2::LEFT_CENTER,
                        head.label.get(),
                        FontId::proportional(TEXT_BODY),
                        scheme.text_primary,
                    );
                    if !open && !summary.is_empty() {
                        // A truncating label: the summary never leaves the
                        // card.
                        let mut line = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_max(
                                    pos2(text_x, row.top() + 30.0),
                                    pos2(row.right() - 14.0, row.top() + 46.0),
                                ))
                                .layout(egui::Layout::left_to_right(Align::Center)),
                        );
                        line.add(
                            egui::Label::new(
                                egui::RichText::new(summary)
                                    .size(TEXT_SECONDARY)
                                    .color(scheme.text_secondary),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Checkbox,
                            true,
                            open,
                            head.label.get(),
                        )
                    });
                    if *counted {
                        let checks: Vec<&Field> = group
                            .fields
                            .iter()
                            .copied()
                            .filter(|f| matches!(f.kind, FieldKind::Check { .. }))
                            .collect();
                        let on = checks.iter().filter(|f| state.values.check(f.key)).count();
                        let mut side = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_max(
                                    pos2(text_x, row.top()),
                                    pos2(row.right() - 14.0, row.top() + 40.0),
                                ))
                                .layout(egui::Layout::right_to_left(Align::Center)),
                        );
                        side.spacing_mut().item_spacing.x = 12.0;
                        let all = side.add(
                            egui::Label::new(
                                egui::RichText::new(t!("menu-select-all"))
                                    .size(TEXT_SECONDARY)
                                    .color(scheme.accent_focus),
                            )
                            .sense(Sense::click())
                            .selectable(false),
                        );
                        if all.clicked() {
                            for field in &checks {
                                state.values.set(field.key, Value::Check(true));
                            }
                            *changed = true;
                        }
                        widgets::pill(
                            &mut side,
                            &t!("footer-of", shown = on, total = checks.len()),
                            scheme.bg_selected_soft,
                            scheme.text_on_selected,
                        );
                    }
                    if response.clicked() {
                        state.values.set(head.key, Value::Check(!open));
                    }
                    if open {
                        for field in &group.fields {
                            field_row(ui, field, state, outcome, changed, &mut first);
                        }
                    }
                });
            }
            Some(_) => {}
        }
    }
    if preview_at.is_none() && form.preview.is_some() {
        preview_ui(ui, form, state.rows, &mut outcome.copy);
    }
}

/// A `bg/card` card with `border/default` around rows separated by
/// hairlines.
pub(crate) fn card_frame(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let scheme = theme::scheme(ui);
    egui::Frame::new()
        .fill(scheme.bg_card)
        .stroke(egui::Stroke::new(1.0, scheme.border_default))
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
            content(ui);
        });
}

/// One row of the grid: the label at the left, the control at the right;
/// a required field's warning under it while it is empty.
#[allow(clippy::too_many_lines)]
fn field_row(
    ui: &mut egui::Ui,
    field: &Field,
    state: &mut State<'_>,
    outcome: &mut Outcome,
    changed: &mut bool,
    first: &mut bool,
) {
    let scheme = theme::scheme(ui);
    let focus_this = *first && *state.focus && matches!(field.kind, FieldKind::Text { .. });
    if matches!(field.kind, FieldKind::Text { .. }) {
        *first = false;
    }
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), FIELD_HEIGHT), Sense::hover());
    let mut control_ui = row::labelled(
        ui,
        rect,
        LABEL_COLUMN,
        &label_text(&field.label.get(), scheme),
    );
    let control = control_ui.max_rect();
    match &field.kind {
        FieldKind::Text { hint, .. } => {
            let mut text = state.values.text(field.key).to_owned();
            let warning = left_empty(field, state.values);
            let output = text_field(
                &mut control_ui,
                &mut text,
                hint,
                field.mono,
                warning.then_some(scheme.status_warning_border),
                focus_this,
            );
            if focus_this {
                *state.focus = false;
            }
            if output.changed() {
                state.values.set(field.key, Value::Text(text));
                *changed = true;
            }
            if output.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                outcome.decided = Some(true);
            }
        }
        FieldKind::Integer { min, max, .. } => {
            // What is typed stays as it is, a text, until it is a number
            // within the bounds; till then it holds the form back.
            let mut text = match state.values.get(field.key) {
                Some(Value::Integer(number)) => number.to_string(),
                _ => state.values.text(field.key).to_owned(),
            };
            let border = missing(field, state.values).map(|_| scheme.status_warning_border);
            let output = text_field(&mut control_ui, &mut text, "", field.mono, border, false);
            if output.changed() {
                let value = match text.trim().parse::<i64>() {
                    Ok(number) if (*min..=*max).contains(&number) => Value::Integer(number),
                    _ => Value::Text(text),
                };
                state.values.set(field.key, value);
                *changed = true;
            }
            if output.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                outcome.decided = Some(true);
            }
        }
        FieldKind::Secret => {
            let mut text = state.values.text(field.key).to_owned();
            let output = secret_field(&mut control_ui, &mut text, "");
            if output.changed() {
                state.values.set(field.key, Value::Text(text));
                *changed = true;
            }
            if output.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                outcome.decided = Some(true);
            }
        }
        FieldKind::Folder { .. } | FieldKind::File { .. } => {
            let mut text = state.values.text(field.key).to_owned();
            let button_width = 90.0;
            let mut field_ui = control_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        control.min,
                        pos2(control.right() - button_width - 8.0, control.bottom()),
                    ))
                    .layout(egui::Layout::left_to_right(Align::Center)),
            );
            let output = text_field(&mut field_ui, &mut text, "", field.mono, None, false);
            if output.changed() {
                state.values.set(field.key, Value::Text(text));
                *changed = true;
            }
            let mut button_ui = control_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        pos2(control.right() - button_width, control.top()),
                        control.max,
                    ))
                    .layout(egui::Layout::right_to_left(Align::Center)),
            );
            let (label, browse) = match &field.kind {
                FieldKind::File { filters, .. } => {
                    (t!("dialog-choose"), Browse::Files(filters.clone()))
                }
                _ => (t!("shell-browse"), Browse::Folder),
            };
            if widgets::button(&mut button_ui, &label, false, true).clicked() {
                outcome.browse = Some((field.key, browse));
            }
        }
        FieldKind::Check { .. } => {
            let on = state.values.check(field.key);
            let response =
                control_ui.interact(control, control_ui.id().with(field.key), Sense::click());
            let mut switch_ui = control_ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(control)
                    .layout(egui::Layout::right_to_left(Align::Center)),
            );
            widgets::switch(&mut switch_ui, on);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, field.label.get())
            });
            if response.clicked() {
                state.values.set(field.key, Value::Check(!on));
                *changed = true;
            }
        }
        FieldKind::Choice { options, .. } => {
            let selected = state.values.choice(field.key);
            if let Some(picked) = widgets::dropdown(
                &mut control_ui,
                egui::Id::new(("dialog-choice", field.key)),
                control.width(),
                options,
                selected,
                field.mono,
            ) {
                state.values.set(field.key, Value::Choice(picked));
                *changed = true;
            }
        }
        FieldKind::Segmented { options, .. } => {
            let selected = state.values.choice(field.key);
            let id = control_ui.id().with(("dialog-segmented", field.key));
            if let Some(index) = widgets::segmented(&mut control_ui, control, id, options, selected)
            {
                state.values.set(field.key, Value::Choice(index));
                *changed = true;
            }
        }
        FieldKind::Section { .. } | FieldKind::Disclosure { .. } | FieldKind::Preview => {}
    }
    // A required field's warning.
    if let Some(warning) = &field.warning
        && left_empty(field, state.values)
    {
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        let x = line.left() + LABEL_COLUMN;
        ui.painter().text(
            pos2(x + ICON / 2.0, line.center().y),
            Align2::CENTER_CENTER,
            icons::FAILED,
            FontId::proportional(14.0),
            scheme.status_warning,
        );
        let text_rect = Rect::from_min_max(pos2(x + ICON + 6.0, line.top()), line.max);
        let mut warn_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        warn_ui.add(
            egui::Label::new(
                egui::RichText::new(warning)
                    .size(TEXT_SECONDARY)
                    .color(scheme.status_warning),
            )
            .truncate()
            .selectable(false),
        );
    }
}

/// A text field: a `border/default` frame with `radius/control` corners,
/// `border` in another colour when given, the text in the body or the
/// monospace font, the hint in `text/placeholder`.
pub(crate) fn text_field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    mono: bool,
    border: Option<egui::Color32>,
    focus: bool,
) -> egui::Response {
    text_field_with(ui, text, hint, mono, border, focus, |_| {})
}

/// A [`text_field`] that shows dots for what is typed: a password, a key
/// or a token.
pub(crate) fn secret_field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    field(ui, text, hint, false, None, false, true, |_| {})
}

/// A form's label as a row's text: `text/secondary`, wrapped to its
/// column.
fn label_text<'a>(label: &'a str, scheme: &Scheme) -> row::Text<'a> {
    row::Text::new(label, None)
        .colour(scheme.text_secondary)
        .wrapped_title()
}

/// A row of the field grid `height` tall: `label` in `text/secondary` in
/// the label column, centred on the row, and `control` laid out in the
/// column right of it, which it fills.
pub(crate) fn labelled_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    height: f32,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let scheme = theme::scheme(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut control_ui = row::labelled(ui, rect, LABEL_COLUMN, &label_text(label, scheme));
    control(&mut control_ui)
}

/// A line of 12 px `text/secondary` under a control of the field grid, in
/// the control's column: what there is to say about the field above it.
pub(crate) fn field_note(ui: &mut egui::Ui, text: &str) {
    let scheme = theme::scheme(ui);
    // Closer to its field than the next row is.
    ui.add_space(6.0 - ROW_GAP);
    // Laid out by hand at the column's width, so the line has its height
    // in its first frame and nothing below it moves in the second.
    let width = (ui.available_width() - LABEL_COLUMN).max(0.0);
    let galley = ui.painter().layout(
        text.to_owned(),
        FontId::proportional(TEXT_SECONDARY),
        scheme.text_secondary,
        width,
    );
    let (row, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
    let rect = Rect::from_min_size(pos2(row.left() + LABEL_COLUMN, row.top()), galley.size());
    ui.painter().galley(rect.min, galley, scheme.text_secondary);
    ui.interact(rect, ui.id().with(("field-note", text)), Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.to_owned()));
}

/// [`text_field`] with `trailing` laid out inside its right end, from the
/// right edge inwards — a pill, a hint — and the text kept clear of it.
pub(crate) fn text_field_with(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    mono: bool,
    border: Option<egui::Color32>,
    focus: bool,
    trailing: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    field(ui, text, hint, mono, border, focus, false, trailing)
}

/// The text field behind [`text_field_with`] and [`secret_field`];
/// `masked` shows dots for the text.
// One widget with its options spelled out; the two public faces above
// name the combinations in use.
#[allow(clippy::too_many_arguments)]
fn field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    mono: bool,
    border: Option<egui::Color32>,
    focus: bool,
    masked: bool,
    trailing: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), FIELD_HEIGHT), Sense::hover());
    ui.painter().rect(
        rect,
        radius,
        scheme.bg_pane,
        egui::Stroke::new(1.0, border.unwrap_or(scheme.border_default)),
        egui::StrokeKind::Inside,
    );
    let mut tail = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0, 0.0)))
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    tail.spacing_mut().item_spacing.x = 8.0;
    trailing(&mut tail);
    let taken = if tail.min_rect().is_positive() {
        tail.min_rect().width() + 8.0
    } else {
        0.0
    };
    let text_rect = Rect::from_min_max(
        rect.min + vec2(10.0, 0.0),
        pos2(
            (rect.right() - 10.0 - taken).max(rect.left() + 10.0),
            rect.bottom(),
        ),
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    let font = if mono {
        FontId::monospace(TEXT_BODY)
    } else {
        FontId::proportional(TEXT_BODY)
    };
    let output = egui::TextEdit::singleline(text)
        .password(masked)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .font(font.clone())
        .text_color(scheme.text_primary)
        .hint_text(
            egui::RichText::new(hint)
                .font(font)
                .color(scheme.text_placeholder),
        )
        .desired_width(f32::INFINITY)
        .vertical_align(Align::Center)
        .show(&mut inner);
    crate::focus::frame(ui, &output.response, rect, radius);
    if focus {
        output.response.request_focus();
        let end = output.galley.text().len();
        let mut state = output.state;
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            )));
        state.store(ui.ctx(), output.response.id);
    }
    output.response.response
}

/// The label of a row of the summary card in the language in use. The
/// installer plugin writes these in English in every language, which is what
/// [`row_icon`] goes by; any other label stands as it is.
fn row_label(label: &str) -> String {
    match label {
        "App files" => t!("dialog-row-app-files"), // i18n: ok
        "Archive" => t!("dialog-row-archive"),
        "Checksum" => t!("dialog-row-checksum"),
        "Command" => t!("dialog-row-command"),
        "Desktop entry" => t!("dialog-row-desktop-entry"), // i18n: ok
        "Hint" => t!("dialog-row-hint"),
        "Icon" => t!("dialog-row-icon"),
        "Main executable" => t!("dialog-row-main-executable"), // i18n: ok
        "Mode" => t!("dialog-row-mode"),
        "Not run" => t!("dialog-row-not-run"), // i18n: ok
        "Scope" => t!("dialog-row-scope"),
        "Variable" => t!("dialog-row-variable"),
        "Warning" => t!("dialog-row-warning"),
        other => other.to_owned(),
    }
}

/// The icon of a preview row, by what it describes.
fn row_icon(label: &str) -> Option<&'static str> {
    Some(match label {
        "App files" => icons::FOLDER,                   // i18n: ok
        "Launcher" | "Desktop entry" => icons::MACHINE, // i18n: ok
        "Command" | "PATH" | "Variable" => icons::TERMINAL,
        "Previous version" | "Mode" => icons::RECENT, // i18n: ok
        "Archive" => icons::ARCHIVE,
        "Checksum" => icons::HASH,
        "Icon" => icons::PREVIEW,
        "Main executable" => icons::FILE, // i18n: ok
        "Scope" => icons::HOME,
        "Hint" | "Not run" => icons::INFO, // i18n: ok
        _ => return None,
    })
}

/// A summary row's text as it is said whole: the detail and, after a
/// dash, the problem where the row has one.
fn row_text(row: &PreviewRow) -> String {
    match &row.problem {
        Some(problem) => format!("{} — {problem}", row.to),
        None => row.to.clone(),
    }
}

/// The colour of a summary row's text: `status/danger` for a problem,
/// `status/warning` for one the user may override, `plain` without one.
fn row_colour(row: &PreviewRow, scheme: &Scheme, plain: egui::Color32) -> egui::Color32 {
    match (&row.problem, row.overridable) {
        (Some(_), true) => scheme.status_warning,
        (Some(_), false) => scheme.status_danger,
        (None, _) => plain,
    }
}

/// Paints `text` on one line from `at`, its left centre, cut with an
/// ellipsis at `width` and never wrapped. Returns whether it was cut.
fn one_line(
    ui: &egui::Ui,
    at: egui::Pos2,
    text: &str,
    font: FontId,
    colour: egui::Color32,
    width: f32,
) -> bool {
    let galley = widgets::elided(ui, text, font, colour, width);
    let cut = galley.elided;
    ui.painter()
        .galley(pos2(at.x, at.y - galley.size().y / 2.0), galley, colour);
    cut
}

/// The part of a summary row in `rect` that holds `text`, which was
/// painted there on one line: a label named `spoken` for a screen reader
/// and, where the text was `cut`, the whole of it as the tooltip and
/// *Copy* in a right-click menu, which puts the same text in `copy`.
fn summary_text(
    ui: &egui::Ui,
    rect: Rect,
    id: egui::Id,
    text: &str,
    spoken: &str,
    cut: bool,
    copy: &mut Option<String>,
) {
    let sense = if cut { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken.to_owned())
    });
    if !cut {
        return;
    }
    crate::menus::card(&response, |ui| {
        if crate::menus::item(ui, Some(icons::COPY), &t!("dialog-copy")).clicked() {
            *copy = Some(text.to_owned());
            ui.close();
        }
    });
    response.on_hover_text(text);
}

/// The copy button at the right end of the summary row `row`, named
/// `name`: faint until the pointer is on the row. A click puts `text` in
/// `copy`. Returns the button's place.
fn row_copy(
    ui: &mut egui::Ui,
    row: Rect,
    index: usize,
    name: &str,
    text: &str,
    copy: &mut Option<String>,
) -> Rect {
    let button = Rect::from_center_size(
        pos2(row.right() - ROW_COPY / 2.0, row.center().y),
        vec2(ROW_COPY, ROW_COPY),
    );
    let lit = ui.rect_contains_pointer(row);
    if CopyButton::new(name)
        .faint(lit)
        .show_at(ui, button, ("preview-copy", index))
        .clicked()
    {
        *copy = Some(text.to_owned());
    }
    button
}

/// The preview: under its caps title a card with a row per effect — an
/// icon, the label and the detail in the monospace font, a problem in
/// `status/danger`, or in `status/warning` when it can be overridden — or,
/// without a title, the from-to table. Either way a row is one line: text
/// that does not fit ends in an ellipsis, shows whole under the pointer
/// and is copied whole by *Copy* in its right-click menu, into `copy`.
/// Every row, cut or not, ends in a copy button that copies its text.
fn preview_ui(ui: &mut egui::Ui, form: &Form, rows: &[PreviewRow], copy: &mut Option<String>) {
    let scheme = theme::scheme(ui);
    if let Some(title) = &form.preview_title {
        widgets::caps_heading(ui, title);
        card_frame(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, row) in rows.iter().enumerate() {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                if index > 0 {
                    ui.painter()
                        .hline(rect.x_range(), rect.top() + 0.5, scheme.hairline());
                }
                let mut x = rect.left();
                if let Some(icon) = row_icon(&row.from) {
                    ui.painter().text(
                        pos2(x + ICON / 2.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        icon,
                        FontId::proportional(ICON),
                        scheme.icon_default,
                    );
                }
                x += ICON + 12.0;
                let label = row_label(&row.from);
                ui.painter().text(
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    &label,
                    FontId::proportional(TEXT_BODY),
                    scheme.text_primary,
                );
                let detail_x = rect.left() + 150.0;
                let detail = row_text(row);
                let button = row_copy(
                    ui,
                    rect,
                    index,
                    &t!("dialog-copy-row", row = label.as_str()),
                    &detail,
                    copy,
                );
                let text_right = button.left() - COPY_GAP;
                let cut = one_line(
                    ui,
                    pos2(detail_x, rect.center().y),
                    &detail,
                    FontId::monospace(TEXT_SECONDARY),
                    row_colour(row, scheme, scheme.text_secondary),
                    text_right - detail_x,
                );
                // The label is read with its detail, the problem included.
                summary_text(
                    ui,
                    Rect::from_min_max(rect.min, pos2(text_right, rect.bottom())),
                    ui.id().with(("preview-row", index)),
                    &detail,
                    &format!("{label} · {detail}"),
                    cut,
                    copy,
                );
            }
            if rows.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(t!("dialog-nothing-to-preview"))
                            .size(TEXT_SECONDARY)
                            .color(scheme.text_secondary),
                    )
                    .selectable(false),
                );
            }
        });
        return;
    }
    // The from-to table of the rename and compress previews.
    let problems = rows.iter().filter(|r| r.problem.is_some()).count();
    ui.add(
        egui::Label::new(
            egui::RichText::new(match (rows.len(), problems) {
                (0, _) => t!("dialog-nothing-to-preview"),
                (n, 0) => t!("dialog-entries", count = n),
                (n, p) => t!("dialog-entries-with-problems", count = n, problems = p),
            })
            .size(TEXT_SECONDARY)
            .color(scheme.text_secondary),
        )
        .selectable(false),
    );
    let row_height = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::vertical()
        .id_salt("dialog-preview")
        .max_height(240.0)
        .auto_shrink([false, true])
        .show_rows(ui, row_height, rows.len(), |ui, range| {
            table_rows(ui, rows, range, row_height, copy);
        });
}

/// The least width of a column of the from-to table: of the first, and of
/// the arrow's between the two.
const COLUMN_MIN: f32 = 80.0;
/// The room between a summary row's text and what follows it: the arrow,
/// the copy button.
const COPY_GAP: f32 = 8.0;

/// The rows `range` of the from-to table: what is there now, an arrow and
/// what it becomes, with the problem after it, and the copy button, which
/// copies the row as *from*, an arrow, *to*. The first column is as wide as its
/// widest text among these rows, at most half of what the arrow and the
/// button leave, and the last takes the rest; each cell is one line, cut
/// with an ellipsis where it does not fit, with its tooltip and *Copy*
/// then.
fn table_rows(
    ui: &mut egui::Ui,
    rows: &[PreviewRow],
    range: std::ops::Range<usize>,
    row_height: f32,
    copy: &mut Option<String>,
) {
    let scheme = theme::scheme(ui);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let plain = ui.visuals().text_color();
    let stripe = ui.visuals().faint_bg_color;
    let gap = ui.spacing().item_spacing.y;
    let width = ui.available_width();
    let widest = rows[range.clone()]
        .iter()
        .map(|row| {
            ui.painter()
                .layout_no_wrap(row.from.clone(), font.clone(), plain)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let space = COPY_GAP;
    let text_width = width - ROW_COPY - COPY_GAP;
    let half = ((text_width - COLUMN_MIN) / 2.0).max(0.0);
    let from_width = (widest.ceil() + space).max(COLUMN_MIN).min(half);
    let to_width = (text_width - COLUMN_MIN - from_width).max(0.0);
    for index in range {
        let row = &rows[index];
        let (rect, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
        if index % 2 == 1 {
            ui.painter()
                .rect_filled(rect.expand2(vec2(2.0, gap / 2.0)), 2.0, stripe);
        }
        let y = rect.center().y;
        let cut = one_line(
            ui,
            pos2(rect.left(), y),
            &row.from,
            font.clone(),
            plain,
            from_width - space,
        );
        summary_text(
            ui,
            Rect::from_min_size(rect.min, vec2(from_width - space, row_height)),
            ui.id().with(("preview-from", index)),
            &row.from,
            &row.from,
            cut,
            copy,
        );
        ui.painter().text(
            pos2(rect.left() + from_width, y),
            Align2::LEFT_CENTER,
            icons::FORWARD,
            font.clone(),
            plain,
        );
        let to_x = rect.left() + from_width + COLUMN_MIN;
        let to = row_text(row);
        row_copy(
            ui,
            rect,
            index,
            &t!("dialog-copy-row", row = row.from.as_str()),
            &t!(
                "dialog-copy-from-to",
                from = row.from.as_str(),
                to = to.as_str()
            ),
            copy,
        );
        let cut = one_line(
            ui,
            pos2(to_x, y),
            &to,
            font.clone(),
            row_colour(row, scheme, plain),
            to_width,
        );
        summary_text(
            ui,
            Rect::from_min_size(pos2(to_x, rect.top()), vec2(to_width, row_height)),
            ui.id().with(("preview-to", index)),
            &to,
            &to,
            cut,
            copy,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header names its icon, and the glyph of that name is drawn.
    #[test]
    fn a_headers_glyph_is_an_icons_name() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx, platform::Fonts::default());
        let head = Header::new(HeaderIcon::Glyph("CODE"));
        let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
            header(ui, "Clone", Some(&head), false);
        });
        // Nothing renders the frame, so nothing takes its textures.
        drawn.textures_delta.clear();
        let texts: Vec<&str> = drawn
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&icons::CODE), "{texts:?}");
    }

    /// A form with a field per case of the clipboard rule.
    fn form() -> Form {
        Form::new("Test", "OK")
            // A rule with a capture group: the group is taken.
            .field(Field::text("issue", "Issue", "none", "").from_clipboard(r"#(\d+)"))
            // A rule without one: the whole match is taken.
            .field(Field::text("mail", "Mail", "", "").from_clipboard(r"\S+@\S+"))
            // A rule that takes the whole text anchors itself.
            .field(Field::text("word", "Word", "written", "").from_clipboard(r"^\w+$"))
            // No rule: the clipboard is nothing to it.
            .field(Field::text("plain", "Plain", "as written", ""))
            // A folder holds text too.
            .field(Field::folder("folder", "Folder", "/tmp").from_clipboard(r"^/\S+$"))
            // A rule that is no regular expression, and a checkbox.
            .field(Field::text("broken", "Broken", "kept", "").from_clipboard(r"(unclosed"))
            .field(Field::check("check", "Check", true).from_clipboard(r".+"))
    }

    fn opened_with(clipboard: Option<&str>) -> Values {
        let form = form();
        let mut values = form.defaults();
        take_from_clipboard(&form, &mut values, clipboard);
        values
    }

    /// SPEC.md *A form field can take its value from the clipboard*: the
    /// first capture group where the rule has one, the whole match
    /// otherwise, searched for in the trimmed text; each rule fills its
    /// own field and no other.
    #[test]
    fn a_field_takes_the_match_of_its_rule_from_the_clipboard() {
        let values = opened_with(Some("  see #4821, ask sam@example.org\n"));
        assert_eq!(values.text("issue"), "4821", "the group");
        assert_eq!(values.text("mail"), "sam@example.org", "the whole match");
        assert_eq!(values.text("word"), "written", "not the whole text");
        assert_eq!(values.text("plain"), "as written");
        assert_eq!(values.text("folder"), "/tmp");

        // The text is trimmed before it is searched.
        let values = opened_with(Some("\n  rick \t"));
        assert_eq!(values.text("word"), "rick");
        assert_eq!(values.text("issue"), "none", "no match: as written");
        assert_eq!(values.text("mail"), "");

        let values = opened_with(Some("/srv/projects"));
        assert_eq!(values.text("folder"), "/srv/projects");
    }

    /// Without text on the clipboard, or without a clipboard, every field
    /// opens as written; so does a field whose rule is no regular
    /// expression, and one whose value is not text.
    #[test]
    fn a_field_opens_as_written_without_a_match_or_a_clipboard() {
        let written = form().defaults();
        assert_eq!(opened_with(None), written, "no clipboard");
        assert_eq!(opened_with(Some("")), written, "no text");
        assert_eq!(opened_with(Some(" \n\t ")), written, "white space");
        assert_eq!(opened_with(Some("???")), written, "nothing matches");

        let values = opened_with(Some("(unclosed"));
        assert_eq!(values.text("broken"), "kept", "no regular expression");
        assert!(values.check("check"), "a checkbox takes no text");
    }

    /// A rule whose group took no part in the match gives the whole match.
    #[test]
    fn a_group_that_took_no_part_gives_the_whole_match() {
        let form = Form::new("Test", "OK")
            .field(Field::text("id", "Id", "", "").from_clipboard(r"(?:id=(\d+)|[A-Z]{3}-\d+)"));
        let mut values = form.defaults();
        take_from_clipboard(&form, &mut values, Some("id=77"));
        assert_eq!(values.text("id"), "77");
        take_from_clipboard(&form, &mut values, Some("ABC-12"));
        assert_eq!(values.text("id"), "ABC-12");
    }

    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    /// A form dialogue and what its frames decided.
    struct Shown {
        ask: Ask,
        values: Values,
        rows: Vec<PreviewRow>,
        focus: bool,
        size: Resized,
        decided: Option<bool>,
        copied: Option<String>,
    }

    /// `form` in the dialogue, in a window the size of a small screen.
    fn shown(form: Form) -> Harness<'static, Shown> {
        crate::english();
        let values = form.defaults();
        let rows = form.preview_rows(&values);
        let state = Shown {
            ask: Ask::Form(form),
            values,
            rows,
            focus: true,
            size: Resized::default(),
            decided: None,
            copied: None,
        };
        let mut harness = Harness::builder()
            .with_size(vec2(900.0, 700.0))
            .build_ui_state(
                |ui, state: &mut Shown| {
                    if !crate::fonts::installed(ui.ctx()) {
                        return;
                    }
                    let mut input = String::new();
                    let outcome = show(
                        ui.ctx(),
                        egui::Id::new("dialogue-under-test"),
                        &state.ask,
                        State {
                            values: &mut state.values,
                            rows: &mut state.rows,
                            input: &mut input,
                            focus: &mut state.focus,
                            size: &mut state.size,
                        },
                    );
                    if outcome.decided.is_some() {
                        state.decided = outcome.decided;
                    }
                    if outcome.copy.is_some() {
                        state.copied = outcome.copy;
                    }
                },
                state,
            );
        for _ in 0..3 {
            harness.step();
        }
        harness
    }

    fn click(harness: &mut Harness<'_, Shown>, at: egui::Pos2, button: egui::PointerButton) {
        harness.event(egui::Event::PointerMoved(at));
        harness.step();
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
        harness.step();
    }

    /// Rests the pointer at `at` until a tooltip had the time to show.
    fn rest_at(harness: &mut Harness<'_, Shown>, at: egui::Pos2) {
        harness.event(egui::Event::PointerMoved(at));
        for _ in 0..12 {
            harness.step();
        }
    }

    /// How often the exact label `text` stands in the window.
    fn count(harness: &Harness<'_, Shown>, text: &str) -> usize {
        harness.query_all_by_label(text).count()
    }

    /// The colour the text `text` was painted in, whole or cut.
    fn colour_of(harness: &Harness<'_, Shown>, text: &str) -> Option<egui::Color32> {
        harness
            .output()
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.job.text == text => Some(
                    shape
                        .galley
                        .job
                        .sections
                        .first()
                        .map_or(shape.fallback_color, |s| s.format.color),
                ),
                _ => None,
            })
    }

    const LONG: &str =
        "Camera white appartment 5-14-2026 1.32.41pm GMT2 - 5-14-2026 1.33.08pm GMT2";

    /// A form whose preview is `rows`, as a card of effects under `title`
    /// or, without one, as the from-to table.
    fn form_of(title: Option<&str>, rows: Vec<PreviewRow>) -> Form {
        let form = Form::new("Test", "Install")
            .field(Field::text("name", "Name", "fixture", ""))
            .note("Archive: fixture.tar.gz")
            .preview(std::sync::Arc::new(move |_: &Values| rows.clone()));
        match title {
            Some(title) => form.preview_title(title),
            None => form,
        }
    }

    fn row(from: &str, to: &str, problem: Option<&str>, overridable: bool) -> PreviewRow {
        PreviewRow {
            from: from.to_owned(),
            to: to.to_owned(),
            problem: problem.map(str::to_owned),
            overridable,
        }
    }

    /// Issue 377, settled 1 and 2, the card of effects: a row whose text
    /// does not fit stays one line, and the whole of it, the problem
    /// included, is its tooltip, what *Copy* in its right-click menu
    /// copies, and part of its accessible name. A row that fits has
    /// neither tooltip nor menu.
    #[test]
    fn a_cut_card_row_shows_its_whole_text_on_hover_and_copies_it() {
        let problem = "this AppImage is built for x86-64; this machine is arm64";
        let to = "Anytype-0.50.5.AppImage, copied as it is; nothing in it is run";
        let whole = format!("{to} — {problem}");
        let mut harness = shown(form_of(
            Some("What Rick will do"),
            vec![
                row("AppImage", to, Some(problem), true),
                row("Mode", "new install", None, false),
            ],
        ));
        // The accessible name holds the problem.
        let cut = harness.get_by_label(&format!("AppImage · {whole}")).rect();
        let fits = harness.get_by_label("Mode · new install").rect();
        assert!(cut.height() <= 30.0 && fits.height() <= 30.0, "one line");
        assert!(cut.width() <= FORM_WIDTH, "the dialogue did not grow");
        assert_eq!(count(&harness, &whole), 0, "no tooltip yet");

        rest_at(&mut harness, cut.center());
        assert_eq!(count(&harness, &whole), 1, "the tooltip is the whole text");
        click(&mut harness, cut.center(), egui::PointerButton::Secondary);
        let copy = harness.get_by_label("Copy").rect().center();
        click(&mut harness, copy, egui::PointerButton::Primary);
        assert_eq!(harness.state().copied.as_deref(), Some(whole.as_str()));
        assert_eq!(harness.state().decided, None, "the dialogue stays");

        // The row that fits: nothing under the pointer, nothing on a
        // right-click.
        rest_at(&mut harness, fits.center());
        assert_eq!(count(&harness, "new install"), 0);
        click(&mut harness, fits.center(), egui::PointerButton::Secondary);
        assert!(harness.query_by_label("Copy").is_none());
    }

    /// The same for the from-to table of the rename and compress previews:
    /// each cell is one line inside the dialogue, and a cell that is cut
    /// has its whole text, the problem included, as its name, its tooltip
    /// and its *Copy*.
    #[test]
    fn a_cut_table_cell_shows_its_whole_text_on_hover_and_copies_it() {
        let from = format!("{LONG}.mp4");
        let to = format!("{LONG} (renamed).mp4");
        let whole = format!("{to} — the name is taken");
        let mut harness = shown(form_of(
            None,
            vec![
                row(&from, &to, Some("the name is taken"), false),
                row("a.txt", "b.txt", None, false),
            ],
        ));
        let from_cell = harness.get_by_label(&from).rect();
        let to_cell = harness.get_by_label(&whole).rect();
        let dialogue = from_cell.union(to_cell);
        assert!(
            dialogue.width() <= FORM_WIDTH - 2.0 * PAD + 1.0,
            "{dialogue:?}"
        );
        assert!(from_cell.right() <= to_cell.left(), "side by side");
        assert!((from_cell.top() - to_cell.top()).abs() < 0.5, "on one line");
        harness.get_by_label("a.txt");
        harness.get_by_label("b.txt");

        rest_at(&mut harness, to_cell.center());
        assert_eq!(count(&harness, &whole), 2, "the cell and its tooltip");
        click(
            &mut harness,
            to_cell.center(),
            egui::PointerButton::Secondary,
        );
        let copy = harness.get_by_label("Copy").rect().center();
        click(&mut harness, copy, egui::PointerButton::Primary);
        assert_eq!(harness.state().copied.as_deref(), Some(whole.as_str()));

        rest_at(&mut harness, from_cell.center());
        assert_eq!(count(&harness, &from), 2, "the cell and its tooltip");
        // A cell that fits has no tooltip.
        let short = harness.get_by_label("b.txt").rect().center();
        rest_at(&mut harness, short);
        assert_eq!(count(&harness, "b.txt"), 1);
    }

    /// Issue 377, settled 4: a problem is drawn in `status/danger`, one
    /// that can be overridden in `status/warning`, in both layouts.
    #[test]
    fn an_overridable_problem_is_drawn_in_the_warning_colour() {
        let rows = vec![
            row("Archive", "a.tar.gz", Some("built for x86-64"), true),
            row(
                "App files",
                "~/.local/opt/a",
                Some("the name is empty"),
                false,
            ),
            row("Mode", "new install", None, false),
        ];
        for title in [Some("What Rick will do"), None] {
            let harness = shown(form_of(title, rows.clone()));
            let scheme = theme::scheme_of(&harness.ctx);
            assert_eq!(
                colour_of(&harness, "a.tar.gz — built for x86-64"),
                Some(scheme.status_warning),
                "{title:?}"
            );
            assert_eq!(
                colour_of(&harness, "~/.local/opt/a — the name is empty"),
                Some(scheme.status_danger),
                "{title:?}"
            );
            assert_ne!(
                colour_of(&harness, "new install"),
                Some(scheme.status_danger)
            );
        }
    }

    /// Issue 377, settled 3: a primary button that is held back says why.
    /// The first reason stands in the footer in the note's place, with how
    /// many more there are, and under the pointer on the disabled button;
    /// a required field that is empty is a reason, before the rows'.
    #[test]
    fn a_disabled_primary_says_why_in_the_footer_and_under_the_pointer() {
        let form = form_of(
            Some("What Rick will do"),
            vec![
                row(
                    "Archive",
                    "a.tar.gz",
                    Some("the archive holds no program"),
                    false,
                ),
                row(
                    "App files",
                    "~/.local/opt/a",
                    Some("the name is empty"),
                    false,
                ),
                row("Checksum", "verified", Some("64 hex digits"), false),
            ],
        );
        let reason = "Can't install: the archive holds no program and 2 more";
        let mut harness = shown(form.clone());
        assert_eq!(count(&harness, reason), 1, "in the footer");
        assert!(
            harness.query_by_label("Archive: fixture.tar.gz").is_none(),
            "in the note's place"
        );
        let install = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Install");
        assert!(install.accesskit_node().is_disabled());
        let install = install.rect().center();
        rest_at(&mut harness, install);
        assert_eq!(count(&harness, reason), 2, "and as the button's tooltip");
        assert!(harness.query_by_label("Install anyway").is_none());
        // A click on the disabled button and Enter in the field confirm
        // nothing.
        click(&mut harness, install, egui::PointerButton::Primary);
        let name = harness.get_by_label("Name").rect();
        click(
            &mut harness,
            pos2(name.left() + LABEL_COLUMN + 40.0, name.center().y),
            egui::PointerButton::Primary,
        );
        harness.key_press(egui::Key::Enter);
        harness.step();
        harness.step();
        assert_eq!(harness.state().decided, None);

        // One reason stands alone; a required field comes first.
        let mut values = form.defaults();
        let one = [row(
            "Archive",
            "a.tar.gz",
            Some("it holds source code"),
            false,
        )];
        let held = Held::of(&form, &values, &one).unwrap_or_else(|| panic!("held back"));
        assert_eq!(held.reason(), "Can't install: it holds source code");
        assert!(!held.overridable);
        let form = form.field(Field::text("version", "Version", "", "").warning("Type it."));
        values.set("version", Value::Text("  ".to_owned()));
        let held = Held::of(&form, &values, &one).unwrap_or_else(|| panic!("held back"));
        assert_eq!(held.reason(), "Version is required and 1 more");
        // Nothing holds a form without problems back.
        assert_eq!(Held::of(&form_of(None, Vec::new()), &values, &[]), None);
    }

    /// A number field holds what is typed as a text until it is a number
    /// within its bounds, and holds the form back till then.
    #[test]
    fn a_number_out_of_its_bounds_holds_the_form_back() {
        let form = Form::new("Test", "Go")
            .field(Field::integer("days", "Days", 7, 1, 30).required())
            .field(Field::text("name", "Name", "x", ""));
        let held = |form: &Form, values: &Values| Held::of(form, values, &[]).map(|h| h.reason());
        let mut harness = shown(form.clone());
        assert_eq!(harness.state().values.integer("days"), 7);
        let days = harness.get_by_label("Days").rect();
        click(
            &mut harness,
            pos2(days.left() + LABEL_COLUMN + 100.0, days.center().y),
            egui::PointerButton::Primary,
        );
        let mut type_text = |text: &str| {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.event(egui::Event::Text(text.to_owned()));
            harness.step();
            harness.step();
            harness.state().values.clone()
        };
        let values = type_text("12");
        assert_eq!(values.get("days"), Some(&Value::Integer(12)));
        assert_eq!(held(&form, &values), None);
        let values = type_text("31");
        assert_eq!(values.get("days"), Some(&Value::Text("31".to_owned())));
        assert_eq!(values.integer("days"), 0);
        assert_eq!(
            held(&form, &values).as_deref(),
            Some("Days must be a number from 1 to 30.")
        );
        let values = type_text(" ");
        assert_eq!(held(&form, &values).as_deref(), Some("Days is required"));
        let go = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Go");
        assert!(go.accesskit_node().is_disabled());
    }

    /// A secret is typed masked: its text is nowhere in the window.
    #[test]
    fn a_secret_in_a_form_shows_dots_and_is_read_as_text() {
        let form = Form::new("Test", "Go").field(Field::secret("pass", "Password").required());
        let mut harness = shown(form.clone());
        assert_eq!(
            Held::of(&form, &harness.state().values, &[]).map(|h| h.reason()),
            Some("Password is required".to_owned())
        );
        let row = harness.get_by_label("Password").rect();
        click(
            &mut harness,
            pos2(row.left() + LABEL_COLUMN + 100.0, row.center().y),
            egui::PointerButton::Primary,
        );
        harness.event(egui::Event::Text("hunter2".to_owned()));
        harness.step();
        harness.step();
        assert_eq!(harness.state().values.text("pass"), "hunter2");
        assert_eq!(colour_of(&harness, "hunter2"), None);
        assert!(colour_of(&harness, "•••••••").is_some());
    }

    /// Issue 377, settled 4 and task 3: where every problem can be
    /// overridden the caution button *Install anyway* stands in the
    /// primary's place, the note stays, and only a click on it confirms —
    /// Enter does not — with the values saying so. One hard problem among
    /// them and it is not offered.
    #[test]
    fn install_anyway_is_offered_for_overridable_problems_only_and_needs_a_click() {
        let warning = row("Archive", "a.tar.gz", Some("built for x86-64"), true);
        let mut harness = shown(form_of(Some("What Rick will do"), vec![warning.clone()]));
        harness.get_by_label("Archive: fixture.tar.gz");
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::Button, "Install")
                .is_none(),
            "in the primary's place"
        );
        let anyway = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Install anyway")
            .rect()
            .center();
        // The name has the keyboard when the dialogue opens: Enter there
        // is the primary button, which is not this one.
        harness.key_press(egui::Key::Enter);
        harness.step();
        harness.step();
        assert_eq!(harness.state().decided, None, "Enter chose it");
        assert!(!harness.state().values.anyway());
        click(&mut harness, anyway, egui::PointerButton::Primary);
        assert_eq!(harness.state().decided, Some(true));
        assert!(harness.state().values.anyway());

        // With a hard problem beside it: the reason, and no way round.
        let hard = row(
            "App files",
            "~/.local/opt/a",
            Some("the name is empty"),
            false,
        );
        let harness = shown(form_of(Some("What Rick will do"), vec![warning, hard]));
        assert!(harness.query_by_label("Install anyway").is_none());
        harness.get_by_label("Can't install: built for x86-64 and 1 more");

        // And a form nothing holds back is confirmed by Enter as before.
        let mut harness = shown(form_of(Some("What Rick will do"), Vec::new()));
        harness.key_press(egui::Key::Enter);
        harness.step();
        harness.step();
        assert_eq!(harness.state().decided, Some(true));
        assert!(!harness.state().values.anyway());
    }

    /// The dialogue's frame, from its buttons: *Cancel* stands [`PAD`]
    /// from the left of the primary, which stands [`PAD`] from the right
    /// edge and 16 px from the bottom.
    fn frame(harness: &Harness<'_, Shown>) -> Rect {
        let cancel = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Cancel")
            .rect();
        let right = harness
            .get_all_by_role(egui::accesskit::Role::Button)
            .map(|button| button.rect().right())
            .fold(cancel.right(), f32::max)
            + PAD;
        let centre = harness.ctx.content_rect().center();
        let bottom = cancel.bottom() + 16.0;
        Rect::from_min_max(
            pos2(2.0 * centre.x - right, 2.0 * centre.y - bottom),
            pos2(right, bottom),
        )
    }

    /// Drags the pointer from `from` to `to` with the primary button.
    fn drag(harness: &mut Harness<'_, Shown>, from: egui::Pos2, to: egui::Pos2) {
        harness.event(egui::Event::PointerMoved(from));
        harness.step();
        harness.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
        for step in 1..=4_u8 {
            let at = from + (to - from) * (f32::from(step) / 4.0);
            harness.event(egui::Event::PointerMoved(at));
            harness.step();
        }
        harness.event(egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        for _ in 0..6 {
            harness.step();
        }
    }

    const ICON_PATH: &str = "share/icons/hicolor/512x512/apps/tmog-task-manager.png · 512×512";

    /// PR 378, round 2, point 1, with Serge's decision on the open list:
    /// a dropdown keeps the width of its field whatever it shows, the
    /// chosen option cut inside it and whole under the pointer. The open
    /// list is as wide as its longest option, wider than the field, so
    /// its entries show whole; it stays inside the window, and only an
    /// option longer than that is cut.
    #[test]
    fn a_dropdown_keeps_the_width_of_its_field_and_its_list_shows_options_whole() {
        let form = |options: Vec<String>| {
            Form::new("Test", "Install")
                .field(Field::text("name", "Name", "fixture", ""))
                .field(Field::choice(
                    "kind",
                    "Kind",
                    vec!["GUI application".to_owned(), "Command-line tool".to_owned()],
                    0,
                ))
                .field(Field::choice("icon", "Icon", options, 0).mono())
        };
        let mut harness = shown(form(vec![ICON_PATH.to_owned(), "(none)".to_owned()]));
        let window = harness.ctx.content_rect();
        let dialogue = frame(&harness);
        let combos: Vec<Rect> = harness
            .get_all_by_role(egui::accesskit::Role::ComboBox)
            .map(|combo| combo.rect())
            .collect();
        let [kind, icon] = combos.as_slice() else {
            panic!("two dropdowns: {combos:?}");
        };
        let field = FORM_WIDTH - 2.0 * PAD - LABEL_COLUMN;
        assert!((kind.width() - field).abs() < 1.0, "{kind:?}");
        assert!((icon.width() - field).abs() < 1.0, "{icon:?}");
        assert!((icon.left() - kind.left()).abs() < 0.5);
        assert!(icon.right() <= dialogue.right() - PAD + 0.5, "{icon:?}");

        // The whole text under the pointer, for the one that is cut only.
        assert_eq!(count(&harness, ICON_PATH), 0);
        rest_at(&mut harness, icon.center());
        assert_eq!(count(&harness, ICON_PATH), 1, "the tooltip");
        rest_at(&mut harness, kind.center());
        assert_eq!(count(&harness, "GUI application"), 0, "it fits");

        // Open, the list is as wide as its longest option: wider than the
        // field, inside the window, the option whole and so without a
        // tooltip.
        click(&mut harness, icon.center(), egui::PointerButton::Primary);
        harness.run_steps(4);
        let option = harness.get_by_label(ICON_PATH).rect();
        assert!(option.width() > icon.width(), "{option:?} {icon:?}");
        assert!(window.contains_rect(option), "{option:?}");
        rest_at(&mut harness, option.center());
        assert_eq!(count(&harness, ICON_PATH), 1, "the option, no tooltip");

        // An option longer than the window is the one that is cut: the
        // list ends inside the window, and the option shows whole under
        // the pointer.
        let endless = [ICON_PATH; 4].join("/");
        let mut harness = shown(form(vec!["(none)".to_owned(), endless.clone()]));
        let icon = harness
            .get_all_by_role(egui::accesskit::Role::ComboBox)
            .nth(1)
            .unwrap_or_else(|| panic!("the Icon dropdown"))
            .rect();
        assert!((icon.width() - field).abs() < 1.0, "{icon:?}");
        click(&mut harness, icon.center(), egui::PointerButton::Primary);
        harness.run_steps(4);
        let option = harness.get_by_label(&endless).rect();
        assert!(window.contains_rect(option), "{option:?}");
        assert!(option.width() > icon.width(), "{option:?}");
        rest_at(&mut harness, option.center());
        assert_eq!(count(&harness, &endless), 2, "the option and its tooltip");
    }

    /// PR 378, round 2, point 2: a form's dialogue is resized by its
    /// edges. The fields and the summary rows stretch with it, so a wider
    /// dialogue cuts less; it is never narrower than it opened, never
    /// wider than the window leaves, and its body has a least height.
    #[test]
    fn a_form_is_resized_by_its_edges_and_its_rows_stretch_with_it() {
        let to = format!("/home/serge/.local/opt/{LONG}/current/bin");
        let mut harness = shown(form_of(
            Some("What Rick will do"),
            vec![row("App files", &to, None, false)],
        ));
        let opened = frame(&harness);
        assert!((opened.width() - FORM_WIDTH).abs() < 1.0, "{opened:?}");
        let cut = harness
            .get_by_label(&format!("App files · {to}"))
            .rect()
            .width();

        // The right edge, 100 px outwards: the dialogue stays centred, so
        // both edges move.
        let grip = pos2(opened.right() + 2.0, opened.center().y);
        drag(&mut harness, grip, grip + vec2(100.0, 0.0));
        let wide = frame(&harness);
        assert!(
            (wide.width() - (FORM_WIDTH + 204.0)).abs() < 2.0,
            "{wide:?}"
        );
        assert!((wide.center().x - opened.center().x).abs() < 1.0);
        let stretched = harness
            .get_by_label(&format!("App files · {to}"))
            .rect()
            .width();
        assert!((stretched - cut - 204.0).abs() < 2.0, "the row stretched");
        assert_eq!(harness.state().decided, None, "the dialogue stays");

        // The left edge, far inwards: not narrower than it opened.
        let grip = pos2(wide.left() - 2.0, wide.center().y);
        drag(&mut harness, grip, pos2(wide.center().x - 20.0, grip.y));
        let narrow = frame(&harness);
        assert!((narrow.width() - FORM_WIDTH).abs() < 1.0, "{narrow:?}");
        // And far outwards: the window's width less its margin.
        let grip = pos2(narrow.left() - 2.0, narrow.center().y);
        drag(&mut harness, grip, pos2(-50.0, grip.y));
        let widest = frame(&harness);
        assert!(
            (widest.width() - (900.0 - 2.0 * EDGE)).abs() < 1.0,
            "{widest:?}"
        );

        // The bottom edge: the body grows, and has a least height.
        let grip = pos2(widest.center().x, widest.bottom() + 2.0);
        drag(&mut harness, grip, grip + vec2(0.0, 40.0));
        let tall = frame(&harness);
        assert!(
            (tall.height() - (widest.height() + 84.0)).abs() < 2.0,
            "{tall:?}"
        );
        let grip = pos2(tall.center().x, tall.bottom() + 2.0);
        drag(&mut harness, grip, pos2(grip.x, tall.center().y));
        assert_eq!(harness.state().size.body, Some(BODY_MIN));
        assert_eq!(harness.state().decided, None);
    }

    /// PR 378, round 2, point 3: every summary row, cut or not, ends in
    /// the copy button, in the card and in the from-to table. A click
    /// copies the row's text and the button answers with its tick.
    #[test]
    fn every_summary_row_ends_in_a_copy_button() {
        let problem = "this AppImage is built for x86_64; this machine is aarch64";
        let to = "Anytype-0.50.5.AppImage, copied as it is; nothing in it is run";
        let mut harness = shown(form_of(
            Some("What Rick will do"),
            vec![
                row("AppImage", to, Some(problem), true),
                row("Mode", "new install", None, false),
            ],
        ));
        let dialogue = frame(&harness);
        let button = |harness: &Harness<'_, Shown>, name: &str| {
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, name)
                .rect()
        };
        for (name, text) in [
            ("Copy AppImage", format!("{to} — {problem}")),
            ("Copy Mode", "new install".to_owned()),
        ] {
            let copy = button(&harness, name);
            assert!(copy.right() <= dialogue.right() - PAD, "{copy:?}");
            let row = harness
                .get_by_label_contains(&format!("{} · ", &name[5..]))
                .rect();
            assert!(row.right() <= copy.left(), "the text ends before it");
            click(&mut harness, copy.center(), egui::PointerButton::Primary);
            assert_eq!(harness.state().copied.as_deref(), Some(text.as_str()));
            // The tick: the button reads *Copied* for a moment.
            harness.get_by_role_and_label(egui::accesskit::Role::Button, "Copied");
            harness.state_mut().copied = None;
            // Until the tick is gone.
            std::thread::sleep(std::time::Duration::from_secs_f64(
                crate::copy_button::SHOWN + 0.1,
            ));
            harness.step();
            harness.step();
        }
        assert_eq!(harness.state().decided, None, "the dialogue stays");

        // The from-to table: one button per row, which copies the row.
        let from = format!("{LONG}.mp4");
        let renamed = format!("{LONG} (renamed).mp4");
        let mut harness = shown(form_of(
            None,
            vec![
                row(&from, &renamed, Some("the name is taken"), false),
                row("a.txt", "b.txt", None, false),
            ],
        ));
        let dialogue = frame(&harness);
        let copy = button(&harness, "Copy a.txt");
        assert!(copy.right() <= dialogue.right() - PAD + 0.5, "{copy:?}");
        assert!(harness.get_by_label("b.txt").rect().right() <= copy.left());
        click(&mut harness, copy.center(), egui::PointerButton::Primary);
        assert_eq!(
            harness.state().copied.as_deref(),
            Some("a.txt \u{2192} b.txt")
        );
        let copy = button(&harness, &format!("Copy {from}"));
        let cell = harness
            .get_by_label(&format!("{renamed} — the name is taken"))
            .rect();
        assert!(cell.right() <= copy.left(), "the cut cell ends before it");
        click(&mut harness, copy.center(), egui::PointerButton::Primary);
        assert_eq!(
            harness.state().copied,
            Some(format!("{from} \u{2192} {renamed} — the name is taken"))
        );
    }

    /// PR 378, round 2, point 4: while *… anyway* is offered, what it
    /// overrides stands on a line of its own above the buttons, in the
    /// warning colour, whole, and the note stays. More than one problem:
    /// the first and how many more. No line without such a problem, and
    /// none while a hard problem holds the form back.
    #[test]
    fn what_install_anyway_overrides_stands_above_the_buttons() {
        let problem = "this archive is built for x86_64; this machine is aarch64";
        let line = "This archive is built for x86_64; this machine is aarch64";
        let arch = row(
            "Archive",
            "TaskManagerOG-1.1.1-linux-x86_64.tar.gz (tar.gz)",
            Some(problem),
            true,
        );
        let harness = shown(form_of(Some("What Rick will do"), vec![arch.clone()]));
        let scheme = theme::scheme_of(&harness.ctx);
        let reason = harness.get_by_label(line).rect();
        let anyway = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Install anyway")
            .rect();
        let note = harness.get_by_label("Archive: fixture.tar.gz").rect();
        assert!(reason.bottom() <= anyway.top(), "above the buttons");
        assert!(reason.bottom() <= note.top(), "and above the note");
        assert!(anyway.top() - reason.bottom() < 24.0, "directly above");
        assert_eq!(colour_of(&harness, line), Some(scheme.status_warning));
        let row_of = harness.get_by_label_contains("Archive · ").rect();
        assert!(reason.top() >= row_of.bottom(), "under the body");

        // Two of them: the first, and one more.
        let other = row("Warning", "", Some("it needs FUSE 2."), true);
        let harness = shown(form_of(
            Some("What Rick will do"),
            vec![arch.clone(), other],
        ));
        harness.get_by_label(&format!("{line} and 1 more"));

        // A long reason wraps, it is not cut.
        let long = format!("{problem}, and {LONG} {LONG}");
        let wrapped = row("Archive", "a.tar.gz", Some(&long), true);
        let harness = shown(form_of(Some("What Rick will do"), vec![wrapped]));
        let reason = harness
            .get_by_label_contains("This archive is built for x86_64")
            .rect();
        assert!(reason.height() > 20.0, "on two lines: {reason:?}");
        assert!(reason.width() <= FORM_WIDTH - 2.0 * PAD);

        // A hard problem beside it: the footer's reason, and no line.
        let hard = row("App files", "~/a", Some("the name is empty"), false);
        let harness = shown(form_of(Some("What Rick will do"), vec![arch, hard]));
        assert!(harness.query_by_label(line).is_none());
        // And none for a form nothing holds back.
        let harness = shown(form_of(
            Some("What Rick will do"),
            vec![row("Mode", "new install", None, false)],
        ));
        assert!(harness.query_by_label_contains("built for").is_none());
    }
}
