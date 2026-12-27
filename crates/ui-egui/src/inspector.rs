//! The Preview tab's content: the content is the point of it, everything
//! else is one row. Top to bottom: a toolbar, the explorer toolbar's
//! height (the entry's file-type icon, the controls for this kind of
//! content and the previewer's own, the info button, close, a hairline and
//! the pane handle), the File info card when it is pinned, the content,
//! and a one-line status bar, the explorer footer's height under its
//! hairline, in the file list's status size. The pane shows
//! no heading: the dock tab's label is enough, and the word "Inspector"
//! appears nowhere in it. It shows the selection of the explorer tab the
//! preview follows ([`App::preview_pane`]), whichever window that is in.
//!
//! One card shows a file's facts ([`crate::info_card`]): the previewer's
//! sections in order, then the decorators' panels, with the entry's
//! *Modified* time after the *Size* row. While the pointer is on the info
//! button, or on the card that opened, the card hangs under the button; a
//! click on the button or on the card's pin pins it above the content, and
//! the pin is remembered per previewer in the settings. With no file
//! selected the pane shows a glyph and two lines, and its toolbar holds
//! only the info button, close and the handle. Line numbers and wrap are
//! settings too; pretty print is the previewer's own control and starts
//! off for every file.
//!
//! Nothing here asks for width: the pane is as wide as the dock makes it,
//! labels truncate, rows clip, and the content is fitted or scrolled.

use std::time::Duration;

use app::{App, Command, PreviewDocument, PreviewTable};
use egui::{Align, Align2, FontId, Rect, pos2, vec2};
use ext::t;
use ext::{Content, ControlValue, Invocation, PreviewControl};
use model::{PaneId, SettingsChange, TextPreview};
use types::{Entry, EntryId, ExtId};

use crate::copy_button::{CopyButton, Hover};
use crate::icons;
use crate::info_card::{self, Card, Row};
use crate::preview::{Around, PreviewAct, Previews, Slot};
use crate::shell::{PaneDrag, Request};
use crate::theme::{self, CARD_RADIUS, TEXT_SECONDARY};

/// The rows the card shows before *Show all n fields*: as a popover, and
/// pinned.
const ROWS_POPOVER: usize = 5;
const ROWS_PINNED: usize = 4;
/// The popover's greatest width.
const POPOVER_WIDTH: f32 = 360.0;
/// The content's margin around the pinned card.
const CARD_MARGIN: f32 = 12.0;
/// The least width the pane lays anything out in; the dock sizes it.
pub const MIN_WIDTH: f32 = 96.0;

/// Where the pane's parts were drawn in the last frame, for tests.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PaneRects {
    /// The toolbar row.
    pub toolbar: Option<Rect>,
    /// The pane handle at the toolbar's right end.
    pub handle: Option<Rect>,
    /// The suggestion bar under the toolbar, while a plugin that is not
    /// there would show the file the hex view shows.
    pub suggestion: Option<Rect>,
    /// The File info card pinned above the content, when it is pinned.
    pub panel: Option<Rect>,
    /// The File info card hanging under the info button, while it is open.
    pub popover: Option<Rect>,
    /// The content area.
    pub content: Option<Rect>,
    /// The status bar.
    pub status: Option<Rect>,
}

/// One toolbar control as drawn: its tooltip and, for a toggle, its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarItem {
    /// The tooltip text.
    pub label: String,
    /// `Some(on)` for a toggle, `None` for a button or the file icon.
    pub on: Option<bool>,
}

/// The info button as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Info {
    /// Nothing to show: no file, or the card stands centred already.
    #[default]
    Inert,
    /// A card to open, not pinned.
    Unpinned,
    /// The card is pinned above the content.
    Pinned,
}

/// The pane's own state between frames.
#[derive(Debug, Default)]
pub struct PaneState {
    /// What the last frame drew.
    pub rects: PaneRects,
    /// The toolbar's controls of the last frame, left to right.
    pub toolbar: Vec<ToolbarItem>,
    /// The info button of the last frame.
    pub info: Info,
    /// The File info card's rows of the last frame, as label and value,
    /// every section's in order.
    pub fields: Vec<(String, String)>,
    /// The status bar's text of the last frame.
    pub status: String,
    /// The folds of the File info card.
    card: info_card::State,
    /// The popover is open: the pointer is on the info button or on the
    /// card it opened.
    popover: bool,
    /// The plugin the pane showed the offer of, and the file it was
    /// shown for: after **Install** the pane says so until the selection
    /// moves on.
    suggested: Option<(EntryId, crate::suggestion::Shown)>,
}

/// The pane handle's wiring: the drag it starts and where the window keeps
/// the drag in progress (SPEC.md *Panes*).
pub struct Handle<'a> {
    /// The Preview tab and its pane, what the model moves.
    pub drag: PaneDrag,
    /// The window's pane drag, which the handle starts.
    pub slot: &'a mut Option<PaneDrag>,
}

/// An info section as the pane shows it, from either source: the
/// previewer's sections and the decorators' panels.
pub(crate) struct Section {
    pub(crate) title: String,
    pub(crate) rows: Vec<(String, String)>,
}

/// The info sections for a document and its entry: the previewer's, then
/// one per decorator with a panel for the entry.
pub(crate) fn sections_for(app: &App, slot: Option<&Slot>, entry: Option<&Entry>) -> Vec<Section> {
    let mut sections: Vec<Section> = slot
        .map_or_default(Slot::sections)
        .iter()
        .map(|s| Section {
            title: s.title.get(),
            rows: s.rows.clone(),
        })
        .collect();
    if let Some(entry) = entry {
        for decorator in app.registry().decorators() {
            if let Some(panel) = decorator.panel(entry) {
                sections.push(Section {
                    title: panel.title,
                    rows: panel.rows,
                });
            }
        }
    }
    sections
}

/// The row of `rows` that says how large the file is. A previewer that
/// labels its rows in the language in use is recognised by the value: the
/// last row that writes the file's `bytes`, after an archive's rows for
/// what it holds.
fn size_row(rows: &[(String, String)], bytes: Option<u64>) -> Option<usize> {
    rows.iter()
        .position(|(label, _)| label == "Size")
        .or_else(|| {
            let bytes = bytes?;
            rows.iter()
                .rposition(|(_, value)| writes_size(value, bytes))
        })
}

/// Whether `value` is `bytes` as a previewer writes a size, `640 B` or
/// `2.0 KiB`, with as many decimals as it has.
fn writes_size(value: &str, bytes: u64) -> bool {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let Some((number, unit)) = value.split_once(' ') else {
        return false;
    };
    let Some(power) = UNITS.iter().position(|u| *u == unit) else {
        return false;
    };
    let decimals = number.split_once('.').map_or(0, |(_, d)| d.len());
    let scaled = bytes as f64 / 1024_f64.powi(power as i32);
    number == format!("{scaled:.decimals$}")
}

/// The File info card's rows (SPEC.md *File info card*, the fields): the
/// sections' rows in order, each section after the first beginning under
/// its title, with the entry's *Modified* time — which the pane supplies,
/// written as the *Date format* setting has it — after the first section's *Size* row, or at
/// that section's end when it has none.
pub(crate) fn card_rows(
    sections: &[Section],
    entry: Option<&Entry>,
    dates: crate::format::Dates,
) -> Vec<Row> {
    let modified = entry
        .and_then(|entry| entry.modified)
        .map(|time| Row::new(t!("preview-modified"), dates.text(time)));
    let mut rows = Vec::new();
    if sections.is_empty() {
        rows.extend(modified);
        return rows;
    }
    let mut modified = modified;
    let size = size_row(&sections[0].rows, entry.and_then(|entry| entry.size));
    for (index, section) in sections.iter().enumerate() {
        for (at, (label, value)) in section.rows.iter().enumerate() {
            let mut row = Row::new(label, value);
            if index > 0 && at == 0 {
                row.section = Some(section.title.clone());
            }
            rows.push(row);
            if index == 0 && Some(at) == size {
                rows.extend(modified.take());
            }
        }
        if index == 0 {
            rows.extend(modified.take());
        }
    }
    rows
}

/// *Set as desktop background*, the core action the toolbar's button runs.
const DESKTOP_BACKGROUND: ext::ActionId = ext::ActionId("core.set_desktop_background");

/// What a toolbar control asked for.
enum Act {
    Setting(SettingsChange),
    Page(isize),
    ActualSize(bool),
    Control(ext::ControlId, ControlValue),
    /// Show the part of the document at this position.
    Choose(ext::ControlId, usize),
    /// The transport: play or pause.
    PlayPause,
    /// The transport: jump to a position.
    Seek(Duration),
    /// The transport: set the volume, 0.0 to 1.0.
    Volume(f32),
    /// Copy the whole file's text to the clipboard.
    Copy,
    /// Set the file shown as the desktop's background, with the context
    /// the action runs in.
    DesktopBackground(ext::ActionCtx),
    Close,
}

/// The transport's facts for the toolbar, read from the document.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TransportView {
    playing: bool,
    position: Duration,
    duration: Option<Duration>,
    volume: f32,
}

/// Everything the pane draws from, gathered before drawing so the slot is
/// not borrowed while the widgets run.
// The kinds of content are independent flags, not states of one machine.
#[allow(clippy::struct_excessive_bools)]
struct View<'a> {
    /// The pane whose selection is shown, when an explorer tab is followed.
    pane: Option<PaneId>,
    target: Option<EntryId>,
    entry: Option<&'a Entry>,
    selected: usize,
    /// The previewer that shows the file, by its extension's id.
    previewer: Option<ExtId>,
    is_text: bool,
    is_raster: bool,
    actual_size: bool,
    pages: Option<usize>,
    shown_page: usize,
    text_settings: TextPreview,
    controls: Vec<PreviewControl>,
    /// The type and the size, as the card's head has them.
    line: String,
    /// The File info card's rows.
    rows: Vec<Row>,
    /// Whether the card is pinned for this previewer.
    pinned: bool,
    status: Vec<String>,
    /// Whether the preview has a text layer to copy: text, code, Markdown,
    /// HTML, CSV; never a file list or a paged document.
    copy: bool,
    /// The media transport, when the document is media.
    transport: Option<TransportView>,
    /// What *Set as desktop background* runs with, when the action applies
    /// to the file shown: the followed pane's selection, which is that
    /// file. `None` wherever the context menu does not offer the action.
    background: Option<ext::ActionCtx>,
}

impl View<'_> {
    /// The File info card for the file shown, with its pin button in the
    /// state `pin` and `first` rows before *Show all n fields*; `None`
    /// while there is no document to describe.
    fn card(&self, pin: Option<bool>, first: usize) -> Option<Card<'_>> {
        let entry = self.entry?;
        self.previewer?;
        Some(Card {
            glyph: icons::for_entry(entry),
            name: &entry.name,
            line: &self.line,
            rows: &self.rows,
            first: Some(first),
            pin,
            ..Card::default()
        })
    }

    /// Pins or unpins the card for the previewer that shows the file.
    fn pin(&self, pinned: bool) -> Act {
        Act::Setting(SettingsChange::PreviewPin {
            previewer: self
                .previewer
                .map_or_else(String::new, |id| id.0.to_owned()),
            pinned,
        })
    }
}

/// Draws the pane for the selection of the explorer tab the preview
/// follows. Returns `true` when the close button was pressed.
pub fn show(
    ui: &mut egui::Ui,
    app: &App,
    previews: &mut Previews,
    state: &mut PaneState,
    requests: &mut Vec<Request>,
    handle: &mut Handle<'_>,
) -> bool {
    let width = ui.available_width().max(MIN_WIDTH);
    ui.set_max_width(width);
    ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
    ui.spacing_mut().item_spacing.y = 0.0;

    let view = collect(ui, app, previews);

    // Toolbar: the explorer toolbar's height (SPEC.md *Preview*).
    let toolbar_h = theme::metrics(ui.ctx()).toolbar_height();
    let (row, _) = ui.allocate_exact_size(vec2(width, toolbar_h), egui::Sense::hover());
    state.rects.toolbar = Some(row);
    state.toolbar.clear();
    state.fields = view
        .rows
        .iter()
        .map(|row| (row.label.clone(), row.value.clone()))
        .collect();
    let mut acts = Vec::new();
    let info = toolbar(ui, row, &view, state, &mut acts, handle);
    separator(ui, width);

    let suggestion = suggestion_bar(ui, app, previews, &view, state, requests);

    // Status bar at the foot, the explorer footer's height with its
    // hairline (SPEC.md *Footer*); the content gets what is left.
    let status_h = theme::metrics(ui.ctx()).footer_height();
    let content_h = (ui.available_height() - status_h).max(0.0);
    let (content, _) = ui.allocate_exact_size(vec2(width, content_h), egui::Sense::hover());
    state.rects.content = Some(content);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    inner.set_clip_rect(content.intersect(ui.clip_rect()));
    inner.spacing_mut().item_spacing.y = 0.0;

    // The pinned card: at the top of the content, inside its margin, and
    // the content below it.
    state.rects.panel = None;
    if view.pinned
        && let Some(card) = view.card(Some(true), ROWS_PINNED)
    {
        inner.add_space(10.0);
        let mut pinned = inner.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
            pos2(content.left() + CARD_MARGIN, inner.cursor().top()),
            pos2(content.right() - CARD_MARGIN, content.bottom()),
        )));
        let outcome = info_card::show(&mut pinned, &card, &mut state.card, content.height() * 0.5);
        if outcome.pin {
            acts.push(view.pin(false));
        }
        state.rects.panel = outcome.rect;
        let used = outcome.rect.map_or(0.0, |rect| rect.height());
        inner.add_space(used + 10.0);
    }
    let body = inner.available_rect_before_wrap();
    let mut body_ui = inner.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
    match view.pane.filter(|_| view.target.is_some()) {
        Some(pane) => {
            let home = app.platform().home_dir();
            let plugins = app.platform().config_dir().join("plugins");
            let around = Around {
                home: &home,
                plugins: &plugins,
                still: app.platform().reduce_motion(),
                dates: crate::format::Dates::of(&app.model().settings),
                columns: &app.model().settings.preview.columns,
                suggestion: suggestion.as_ref().and_then(Suggested::offer),
                installed: suggestion.as_ref().and_then(|said| said.pending(app)),
            };
            let act = previews.content(
                &mut body_ui,
                pane,
                view.target,
                view.entry,
                view.text_settings,
                &around,
            );
            // Either button of the size-limit card clears the card at
            // once: the download is what the pane shows from here.
            if matches!(
                act,
                Some(PreviewAct::PreviewAnyway | PreviewAct::PreviewAlways)
            ) {
                previews.fetching(pane);
            }
            match act {
                Some(PreviewAct::Columns(widths)) => {
                    if let Some(previewer) = view.previewer {
                        acts.push(Act::Setting(SettingsChange::PreviewColumns {
                            previewer: previewer.0.to_owned(),
                            widths,
                        }));
                    }
                }
                Some(act) => apply_preview_act(act, pane, app, ui.ctx(), requests),
                None => {}
            }
        }
        None => nothing_selected(&mut body_ui),
    }
    status_bar(ui, width, status_h, &view, state);
    popover(ui, &view, state, info, content, &mut acts);

    apply_acts(acts, view.pane, previews, requests)
}

/// What the pane has to say of a plugin for the file it shows.
enum Suggested {
    /// A plugin that is not there would show the file.
    Offer(app::Suggestion),
    /// The plugin the pane offered was installed or switched on: it
    /// waits for the next start. The plugin, and the sentence that says
    /// so.
    After(crate::suggestion::Shown, String),
}

impl Suggested {
    /// The offer, while there is one.
    fn offer(&self) -> Option<&app::Suggestion> {
        match self {
            Self::Offer(offer) => Some(offer),
            Self::After(..) => None,
        }
    }

    /// The plugin that waits for the next start, by its id, and what it
    /// waits as.
    fn pending(&self, app: &App) -> Option<(&str, app::Pending)> {
        match self {
            Self::Offer(_) => None,
            Self::After(shown, _) => app
                .plugin_pending(&shown.id)
                .map(|pending| (shown.id.as_str(), pending)),
        }
    }
}

/// The suggestion for the file the pane shows
/// (specs/plugin-distribution.md §8): a plugin that is not there would
/// show it. Where the hex view shows the file, it is the bar drawn here,
/// at the top of the pane under the toolbar; on the *No previewer* card
/// it is the card's button, and nothing is drawn here. After **Install**
/// or **Enable** the plugin is no longer suggested, and the place that
/// offered it says *… is installed. Restart Rick to use it.* with
/// **Restart now**, until the selection moves on. Returns what there is
/// to say either way.
fn suggestion_bar(
    ui: &mut egui::Ui,
    app: &App,
    previews: &Previews,
    view: &View<'_>,
    state: &mut PaneState,
    requests: &mut Vec<Request>,
) -> Option<Suggested> {
    use crate::suggestion::{self, Place, Shown};
    state.rects.suggestion = None;
    let before = state.suggested.take();
    let pane = view.pane?;
    let target = view.target?;
    let said = if let Some(offer) = app.preview_suggestion(pane) {
        Suggested::Offer(offer)
    } else {
        // What the pane offered for this very file.
        let (_, shown) = before.filter(|(entry, _)| *entry == target)?;
        let text = shown.after(app)?;
        Suggested::After(shown, text)
    };
    let shown = match &said {
        Suggested::Offer(offer) => Shown::of(offer),
        Suggested::After(shown, _) => shown.clone(),
    };
    let on_card = previews
        .get(pane)
        .is_some_and(|slot| slot.placeholder().is_some());
    if !on_card {
        let id = egui::Id::new("preview-suggestion");
        let (rect, answer) = match &said {
            Suggested::Offer(offer) => suggestion::bar(ui, id, offer),
            Suggested::After(_, text) => suggestion::note(ui, id, text),
        };
        state.rects.suggestion = Some(rect);
        if let Some(answer) = answer {
            requests.push(answer.request(&shown.id, Place::Pane));
        }
    }
    state.suggested = Some((target, shown));
    Some(said)
}

/// What a button in the content asked for.
fn apply_preview_act(
    act: PreviewAct,
    pane: PaneId,
    app: &App,
    ctx: &egui::Context,
    requests: &mut Vec<Request>,
) {
    match act {
        PreviewAct::LoadMore => requests.push(Request::Command(Command::PreviewMore(pane))),
        PreviewAct::PreviewAnyway => {
            requests.push(Request::Command(Command::PreviewAnyway(pane)));
        }
        PreviewAct::PreviewAlways => {
            requests.push(Request::Command(Command::PreviewAlways(pane)));
        }
        PreviewAct::Retry => requests.push(Request::Command(Command::PreviewRetry(pane))),
        PreviewAct::Browse { setting, filters } => requests.push(Request::BrowseLibrary {
            pane,
            setting,
            filters,
        }),
        PreviewAct::OpenWith => {
            if let Some(ctx) = app.action_ctx(pane, Invocation::ContextMenu) {
                requests.push(Request::RunAction {
                    action: ext::ActionId("core.open_with"),
                    ctx,
                });
            }
        }
        PreviewAct::Trash => {
            if let Some(ctx) = app.action_ctx(pane, Invocation::ContextMenu) {
                requests.push(Request::RunAction {
                    action: ext::ActionId("core.trash"),
                    ctx,
                });
            }
        }
        PreviewAct::Suggestion(answer, id) => {
            requests.push(answer.request(&id, crate::suggestion::Place::Pane));
        }
        PreviewAct::Download(address) => ctx.open_url(egui::OpenUrl::new_tab(address)),
        // The pane itself stores a table's widths.
        PreviewAct::Columns(_) => {}
        PreviewAct::OpenFolder(folder) => {
            // The folder a library goes into is made when it is first shown.
            let shown = std::fs::create_dir_all(&folder)
                .map_err(types::Error::from_io)
                .and_then(|()| app.platform().open(&folder));
            if let Err(error) = shown {
                requests.push(Request::Toast(ext::Level::Error, error.to_string()));
            }
        }
    }
}

/// The empty state (SPEC.md *Nothing selected*): a 72 px `bg/subtle`
/// circle holding the file glyph, *No file selected* and, under it,
/// *Select a file to preview it here*, centred in the content.
fn nothing_selected(ui: &mut egui::Ui) {
    let scheme = theme::scheme(ui);
    let rect = ui.available_rect_before_wrap();
    let centre = rect.center();
    let circle = centre - vec2(0.0, 36.0);
    ui.painter().circle_filled(circle, 36.0, scheme.bg_subtle);
    ui.painter().text(
        circle,
        Align2::CENTER_CENTER,
        icons::FILE,
        FontId::proportional(32.0),
        scheme.icon_default,
    );
    let line = |text: String, y: f32, size: f32, colour: egui::Color32| {
        let galley = ui
            .painter()
            .layout_no_wrap(text.clone(), FontId::proportional(size), colour);
        let at = Rect::from_center_size(pos2(centre.x, y), galley.size());
        ui.painter().galley(at.min, galley, colour);
        ui.interact(
            at,
            ui.id().with(("empty", y.to_bits())),
            egui::Sense::hover(),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.clone()));
    };
    line(
        t!("preview-no-file-selected"),
        centre.y + 18.0,
        14.0,
        scheme.text_secondary,
    );
    line(
        t!("inspector-select-a-file-to-preview"),
        centre.y + 43.0,
        TEXT_SECONDARY,
        scheme.text_placeholder,
    );
}

/// The card hanging under the info button (SPEC.md *File info card*, the
/// popover): open while the pointer is on the button or on the card that
/// opened, its right edge on the button's, at most 360 px wide, with a
/// soft shadow and a pin in its head. Leaving both closes it.
fn popover(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut PaneState,
    info: Option<egui::Response>,
    content: Rect,
    acts: &mut Vec<Act>,
) {
    let last = state.rects.popover.take();
    let Some(info) = info.filter(|_| !view.pinned) else {
        state.popover = false;
        return;
    };
    let Some(card) = view.card(Some(false), ROWS_POPOVER) else {
        state.popover = false;
        return;
    };
    let pointer = ui.ctx().pointer_hover_pos();
    // The way from the button down to the card belongs to both.
    let over_card = state.popover
        && last.is_some_and(|rect| {
            let reach = rect.union(info.rect).expand(4.0);
            pointer.is_some_and(|at| reach.contains(at))
        });
    state.popover = info.hovered() || over_card;
    if !state.popover {
        return;
    }
    let scheme = theme::scheme(ui);
    let width = POPOVER_WIDTH.min(content.width() - 16.0).max(MIN_WIDTH);
    let right = info.rect.right().min(content.right() - 8.0);
    let at = pos2(
        (right - width).max(content.left() + 8.0),
        content.top() + 6.0,
    );
    let area = egui::Area::new(ui.id().with("file-info-popover"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .constrain(false)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .corner_radius(CARD_RADIUS)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 6],
                    blur: 20,
                    spread: 0,
                    color: scheme.shadow(),
                })
                .show(ui, |ui| {
                    ui.set_width(width);
                    info_card::show(ui, &card, &mut state.card, content.height() * 0.6)
                })
                .inner
        });
    if area.inner.pin {
        acts.push(view.pin(true));
    }
    state.rects.popover = area.inner.rect;
}

/// Applies what the toolbar asked for; returns whether the close button
/// was pressed.
fn apply_acts(
    acts: Vec<Act>,
    pane: Option<PaneId>,
    previews: &mut Previews,
    requests: &mut Vec<Request>,
) -> bool {
    let mut close = false;
    for act in acts {
        match (act, pane) {
            (Act::Setting(change), _) => {
                requests.push(Request::Command(Command::Settings(change)));
            }
            (Act::Page(delta), Some(pane)) => {
                previews.get_mut(pane).turn(delta);
            }
            (Act::ActualSize(on), Some(pane)) => previews.get_mut(pane).actual_size = on,
            (Act::Control(id, value), Some(pane)) => {
                previews.get_mut(pane).set_control(id, value);
            }
            (Act::Choose(id, index), Some(pane)) => previews.get_mut(pane).choose(id, index),
            (Act::PlayPause, Some(pane)) => {
                if let Some(transport) = previews.get_mut(pane).transport() {
                    if transport.playing() {
                        transport.pause();
                    } else {
                        transport.play();
                    }
                }
            }
            (Act::Seek(to), Some(pane)) => {
                if let Some(transport) = previews.get_mut(pane).transport() {
                    transport.seek(to);
                }
            }
            (Act::Volume(volume), Some(pane)) => {
                if let Some(transport) = previews.get_mut(pane).transport() {
                    transport.set_volume(volume);
                }
            }
            (Act::Copy, Some(pane)) => {
                requests.push(Request::Command(
                    match previews.get(pane).and_then(copied_content) {
                        Some(Content::Grid(grid)) => {
                            Command::PreviewCopyTable(pane, PreviewTable(grid))
                        }
                        Some(Content::Document(document)) => {
                            Command::PreviewCopyDocument(pane, PreviewDocument(document))
                        }
                        _ => Command::PreviewCopy(pane),
                    },
                ));
            }
            (Act::DesktopBackground(ctx), _) => requests.push(Request::RunAction {
                action: DESKTOP_BACKGROUND,
                ctx,
            }),
            (Act::Close, _) => close = true,
            (
                Act::Page(_)
                | Act::ActualSize(_)
                | Act::Control(..)
                | Act::Choose(..)
                | Act::PlayPause
                | Act::Seek(_)
                | Act::Volume(_)
                | Act::Copy,
                None,
            ) => {}
        }
    }
    close
}

/// Plays or pauses the media the pane shows, if any: Space while the
/// preview pane has the focus.
pub fn play_pause(previews: &mut Previews, pane: Option<PaneId>) {
    if let Some(transport) = pane.and_then(|pane| previews.get_mut(pane).transport()) {
        if transport.playing() {
            transport.pause();
        } else {
            transport.play();
        }
    }
}

/// Gathers what the pane shows: the followed explorer tab's selection, the
/// slot's facts and the decorators' sections.
fn collect<'a>(ui: &egui::Ui, app: &'a App, previews: &mut Previews) -> View<'a> {
    let pane = app.preview_pane();
    let target = app
        .preview_target()
        .filter(|(p, _)| Some(*p) == pane)
        .map(|(_, id)| id);
    let tab = app
        .model()
        .preview_follows()
        .and_then(|id| app.model().tab(id));
    let selected = tab.map_or(0, |t| t.selected_rows().rows.len());
    let entry = tab
        .filter(|_| selected == 1)
        .and_then(|t| t.selected().next())
        .filter(|one| target == Some(one.id));
    let settings = &app.model().settings;
    let slot: Option<&Slot> = pane.map(|pane| previews.sync(ui.ctx(), pane, target));
    // The card belongs to a document that is shown: a file no previewer
    // took, or one that failed, has its card centred in the content.
    let previewer = slot
        .filter(|s| s.has_doc() && !matches!(s.content(), Some(Content::MissingLibrary(_))))
        .and_then(Slot::previewer);
    let rows = if previewer.is_some() {
        card_rows(
            &sections_for(app, slot, entry),
            entry,
            crate::format::Dates::of(settings),
        )
    } else {
        Vec::new()
    };
    let pinned = previewer.is_some_and(|id| settings.preview.pinned.contains_key(id.0));
    // The controls belong to a document that is shown; with the card
    // centred in the content there is nothing for them to act on.
    let shown = slot.filter(|_| previewer.is_some());
    let copy = shown.is_some_and(|s| {
        copied_content(s).is_some()
            || s.text_layer().is_some()
                && s.pages().is_none()
                && !matches!(s.content(), Some(Content::Listing(_)))
    });
    let mut view = View {
        pane,
        target,
        entry,
        selected,
        previewer,
        is_text: shown.is_some_and(Slot::is_text),
        is_raster: shown.is_some_and(Slot::is_raster),
        actual_size: shown.is_some_and(|s| s.actual_size),
        pages: shown.and_then(Slot::pages),
        shown_page: shown.map_or(0, super::preview::Slot::page),
        text_settings: settings.preview.text,
        controls: shown.map_or_default(|s| s.controls().to_vec()),
        line: entry.map_or_else(String::new, |e| crate::preview::type_and_size(e, false)),
        rows,
        pinned,
        status: slot.map_or_default(|s| s.status().to_vec()),
        copy,
        transport: None,
        background: None,
    };
    // One action in two places: the toolbar asks the action itself, with
    // what the context menu of the file would hand it.
    view.background = pane
        .filter(|_| entry.is_some() && shown.is_some())
        .and_then(|pane| app.action_ctx(pane, Invocation::ContextMenu))
        .filter(|ctx| {
            app.registry().actions().iter().any(|action| {
                action.id() == DESKTOP_BACKGROUND
                    && action.availability(ctx) == ext::Availability::Enabled
            })
        });
    view.transport = pane
        .filter(|_| target.is_some())
        .and_then(|pane| previews.get_mut(pane).transport())
        .map(|t| TransportView {
            playing: t.playing(),
            position: t.position(),
            duration: t.duration(),
            volume: t.volume(),
        });
    view
}

/// What *Copy* copies: the table or the document shown, where the file has
/// no text of its own to copy instead.
fn copied_content(slot: &Slot) -> Option<Content> {
    slot.content()
        .filter(|content| {
            slot.text_layer().is_none()
                && matches!(content, Content::Grid(_) | Content::Document(_))
        })
        .cloned()
}

/// `m:ss`, or `h:mm:ss` from an hour on.
fn clock(d: Duration) -> String {
    let secs = d.as_secs();
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The transport in the toolbar's middle group: play or pause, a seek bar
/// and the elapsed and total time (SPEC.md, Preview, *Toolbar*: "Media:
/// the transport").
fn transport_controls(
    ui: &mut egui::Ui,
    transport: TransportView,
    state: &mut PaneState,
    acts: &mut Vec<Act>,
) {
    let (glyph, label) = if transport.playing {
        (icons::PAUSE, t!("preview-pause"))
    } else {
        (icons::PLAY, t!("preview-play"))
    };
    if button(ui, state, glyph, &label, true) {
        acts.push(Act::PlayPause);
    }
    let total = transport.duration.map_or(0.0, |d| d.as_secs_f64());
    let mut at = transport.position.as_secs_f64().min(total.max(0.0));
    let width = (ui.available_width() - 160.0).clamp(40.0, 240.0);
    ui.spacing_mut().slider_width = width;
    let slider = ui.add(
        egui::Slider::new(&mut at, 0.0..=total.max(0.001))
            .show_value(false)
            .trailing_fill(true),
    );
    crate::focus::keeps(ui.ctx(), slider.id, crate::focus::Keys::SLIDER);
    if slider.changed() {
        acts.push(Act::Seek(Duration::from_secs_f64(at.max(0.0))));
    }
    let total_text = transport.duration.map_or_else(|| "–:––".to_owned(), clock); // i18n: ok
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!("{} / {total_text}", clock(transport.position))).small(),
        )
        .selectable(false),
    );
    // The volume, a short slider behind the speaker glyph.
    ui.add(egui::Label::new(egui::RichText::new(icons::VOLUME).size(15.0)).selectable(false))
        .on_hover_text(t!("preview-volume"));
    let mut volume = transport.volume.clamp(0.0, 1.0);
    ui.spacing_mut().slider_width = 56.0;
    let slider = ui
        .add(egui::Slider::new(&mut volume, 0.0..=1.0).show_value(false))
        .on_hover_text(t!("preview-volume"));
    crate::focus::keeps(ui.ctx(), slider.id, crate::focus::Keys::SLIDER);
    if slider.changed() {
        acts.push(Act::Volume(volume));
    }
    if transport.playing {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
}

/// One line of text, the file list's status size: the previewer's facts
/// joined with a dot, or what is known about the selection without one.
/// Never wraps; truncates.
/// The footer: the explorer footer's height, its hairline on top, the
/// previewer's facts in 12 px `text/secondary` with `space/toolbar-x` of
/// padding, truncated when the pane is narrow.
fn status_bar(ui: &mut egui::Ui, width: f32, height: f32, view: &View<'_>, state: &mut PaneState) {
    let (status, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    state.rects.status = Some(status);
    let scheme = crate::theme::scheme(ui);
    let metrics = crate::theme::metrics(ui.ctx());
    ui.painter()
        .hline(status.x_range(), status.top() + 0.5, scheme.hairline());
    let text = if view.status.is_empty() {
        match (view.entry, view.selected) {
            (Some(entry), _) => crate::format::type_text(entry),
            // Nothing selected: the footer is empty.
            (None, 0) => String::new(),
            (None, n) => t!("preview-items-selected", count = n),
        }
    } else {
        view.status.join(" · ")
    };
    state.status.clone_from(&text);
    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(status.shrink2(vec2(metrics.space_toolbar_x, 0.0)))
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    bar.set_clip_rect(status.intersect(ui.clip_rect()));
    bar.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(crate::theme::TEXT_SECONDARY)
                .color(scheme.text_secondary),
        )
        .selectable(false)
        .truncate(),
    );
}

fn separator(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

/// One row with `space/toolbar-x` padding: the file icon, the controls,
/// then from the right the pane handle after a hairline, the close button
/// and the info button. Icons only, labels as tooltips. Returns the info
/// button's response while it has a card to open.
fn toolbar(
    ui: &mut egui::Ui,
    row: Rect,
    view: &View<'_>,
    state: &mut PaneState,
    acts: &mut Vec<Act>,
    handle: &mut Handle<'_>,
) -> Option<egui::Response> {
    let inner = row.shrink2(vec2(theme::metrics(ui.ctx()).space_toolbar_x, 0.0));
    // Right: the handle and its hairline, close, then the info button, so
    // they keep their place.
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    right.set_clip_rect(row.intersect(ui.clip_rect()));
    let grip = crate::widgets::pane_handle(&mut right);
    state.rects.handle = Some(grip.rect);
    if grip.drag_started() {
        *handle.slot = Some(handle.drag);
    }
    crate::widgets::divider(&mut right, 16.0);
    if icon_button(&mut right, icons::CLOSE, &t!("close"), None).clicked() {
        acts.push(Act::Close);
    }
    let info = info_button(&mut right, view, state, acts);
    let right_edge = right.min_rect().left();

    // Left: the file icon, then the controls.
    let left_rect = Rect::from_min_max(
        inner.min,
        pos2(right_edge.max(inner.left()), inner.bottom()),
    );
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(left_rect.intersect(ui.clip_rect()));
    if let Some(entry) = view.entry {
        left.add(
            egui::Label::new(egui::RichText::new(icons::for_entry(entry)).size(16.0))
                .selectable(false),
        );
        state.toolbar.push(ToolbarItem {
            label: "File".to_owned(),
            on: None,
        });
        left.add_space(6.0);
    }
    standard_controls(&mut left, view, state, acts);
    previewer_controls(&mut left, view, state, acts);
    if let Some(transport) = view.transport {
        transport_controls(&mut left, transport, state, acts);
    }
    // Copy closes the middle group of every text-based preview: the whole
    // file's text, the raw source of a rendered one, never the file.
    if view.copy {
        let label = t!("inspector-copy");
        state.toolbar.push(ToolbarItem {
            label: label.clone(),
            on: None,
        });
        let colour = left.visuals().widgets.inactive.fg_stroke.color;
        let copy = CopyButton::new(&label)
            .glyph(15.0)
            .hover(Hover::Bare)
            .colour(colour)
            .show(&mut left, vec2(24.0, 24.0));
        if copy.clicked() {
            acts.push(Act::Copy);
        }
    }
    info
}

/// The info button: one for every file. With a document shown it opens
/// the File info card under itself while the pointer is on it, and a click
/// pins or unpins the card; pinned, it carries the tint of an active
/// toggle. With nothing to describe it is there and inert.
fn info_button(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut PaneState,
    acts: &mut Vec<Act>,
) -> Option<egui::Response> {
    let name = t!("preview-file-info");
    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), egui::Sense::hover());
    if view.card(None, 0).is_none() {
        state.info = Info::Inert;
        let scheme = theme::scheme(ui);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icons::INFO,
            FontId::proportional(theme::ICON),
            scheme.icon_default,
        );
        ui.interact(rect, ui.id().with("file-info-inert"), egui::Sense::hover())
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, false, name.clone())
            });
        return None;
    }
    state.info = if view.pinned {
        Info::Pinned
    } else {
        Info::Unpinned
    };
    // No tooltip of its own: the card is what the pointer brings up.
    let scheme = theme::scheme(ui);
    let radius = theme::metrics(ui.ctx()).corner_radius();
    let response = ui.interact(rect, ui.id().with("file-info"), egui::Sense::click());
    let open = state.popover;
    if view.pinned {
        ui.painter()
            .rect_filled(rect, radius, scheme.bg_selected_soft);
    } else if response.hovered() || open {
        ui.painter().rect_filled(rect, radius, scheme.bg_subtle);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icons::INFO,
        FontId::proportional(theme::ICON),
        if view.pinned {
            scheme.accent_focus
        } else {
            scheme.icon_default
        },
    );
    let pinned = view.pinned;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, pinned, name.clone())
    });
    if response.clicked() {
        acts.push(view.pin(!view.pinned));
    }
    Some(response)
}

/// The controls the kind of document supplies: line numbers and wrap for
/// text, the pager for pages, Fit and 1:1 for a raster.
fn standard_controls(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut PaneState,
    acts: &mut Vec<Act>,
) {
    if view.is_text {
        let numbers = view.text_settings.line_numbers;
        let name = t!("preview-line-numbers");
        if toggle(ui, state, icons::LINE_NUMBERS, &name, numbers) {
            acts.push(Act::Setting(SettingsChange::PreviewLineNumbers(!numbers)));
        }
        let wrap = view.text_settings.wrap;
        if toggle(ui, state, icons::WRAP, &t!("preview-word-wrap"), wrap) {
            acts.push(Act::Setting(SettingsChange::PreviewWrap(!wrap)));
        }
    }
    if let Some(pages) = view.pages {
        let previous = t!("preview-previous-page");
        if button(ui, state, icons::BACK, &previous, view.shown_page > 0) {
            acts.push(Act::Page(-1));
        }
        ui.add(egui::Label::new(format!("{} / {pages}", view.shown_page + 1)).selectable(false));
        if button(
            ui,
            state,
            icons::FORWARD,
            &t!("preview-next-page"),
            view.shown_page + 1 < pages,
        ) {
            acts.push(Act::Page(1));
        }
    }
    if view.is_raster {
        if toggle(ui, state, icons::FIT, &t!("preview-fit"), !view.actual_size) {
            acts.push(Act::ActualSize(false));
        }
        if toggle(ui, state, icons::ACTUAL_SIZE, "1:1", view.actual_size) {
            acts.push(Act::ActualSize(true));
        }
        // After them, for an image the action applies to (SPEC.md
        // *Toolbar*): absent wherever the context menu's entry is.
        if let Some(ctx) = &view.background
            && button(
                ui,
                state,
                icons::MONITOR,
                &t!("action-set-desktop-background"),
                true,
            )
        {
            acts.push(Act::DesktopBackground(ctx.clone()));
        }
    }
}

/// The previewer's own controls, after the standard ones.
fn previewer_controls(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut PaneState,
    acts: &mut Vec<Act>,
) {
    for control in &view.controls {
        match control {
            PreviewControl::Toggle {
                id,
                icon,
                label,
                on,
            } => {
                if toggle(ui, state, icons::for_icon(*icon), label, *on) {
                    acts.push(Act::Control(*id, ControlValue::Bool(!*on)));
                }
            }
            PreviewControl::Button {
                id,
                icon,
                label,
                enabled,
            } => {
                if button(ui, state, icons::for_icon(*icon), label, *enabled) {
                    acts.push(Act::Control(*id, ControlValue::Pressed));
                }
            }
            PreviewControl::Choice {
                id,
                label,
                names,
                current,
            } => {
                if let Some(index) = choice(ui, state, *id, &label.get(), names, *current) {
                    acts.push(Act::Choose(*id, index));
                }
            }
            // Pointer gestures are the frame's, not the toolbar's, and a
            // control this pane does not know is left out.
            _ => {}
        }
    }
}

/// The widest the button of a [`choice`] gets, and the narrowest.
const CHOICE_WIDTH: std::ops::RangeInclusive<f32> = 48.0..=180.0;

/// What a [`choice`] leaves of the toolbar's room: the copy button beside
/// it.
const CHOICE_BESIDE: f32 = 40.0;

/// A choice of one of `names` in the toolbar: a button with the name of the
/// `current` one, cut with an ellipsis where it does not fit, and a caret,
/// which opens the menu card with all of them. Returns the one picked.
fn choice(
    ui: &mut egui::Ui,
    state: &mut PaneState,
    id: ext::ControlId,
    label: &str,
    names: &[String],
    current: usize,
) -> Option<usize> {
    const PAD: f32 = 8.0;
    let name = names.get(current).map_or("", String::as_str);
    state.toolbar.push(ToolbarItem {
        label: label.to_owned(),
        on: None,
    });
    let scheme = theme::scheme(ui);
    let around = PAD + 4.0 + theme::ICON + PAD / 2.0;
    let most =
        (ui.available_width() - CHOICE_BESIDE).clamp(*CHOICE_WIDTH.start(), *CHOICE_WIDTH.end());
    let galley = crate::widgets::elided(
        ui,
        name,
        FontId::proportional(TEXT_SECONDARY),
        scheme.text_primary,
        most - around,
    );
    let (rect, _) =
        ui.allocate_exact_size(vec2(galley.size().x + around, 24.0), egui::Sense::hover());
    let response = ui.interact(rect, ui.id().with(("choice", id)), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let fill = if response.hovered() || open {
        scheme.bg_active
    } else {
        scheme.bg_subtle
    };
    let radius = theme::metrics(ui.ctx()).corner_radius();
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().galley(
        pos2(rect.left() + PAD, rect.center().y - galley.size().y / 2.0),
        galley,
        scheme.text_primary,
    );
    ui.painter().text(
        pos2(
            rect.right() - PAD / 2.0 - theme::ICON / 2.0,
            rect.center().y,
        ),
        Align2::CENTER_CENTER,
        icons::DROPDOWN,
        FontId::proportional(theme::ICON),
        scheme.icon_default,
    );
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, label);
        info.current_text_value = Some(name.to_owned());
        info
    });
    let mut picked = None;
    crate::menus::card_under(&response, |ui| {
        for (index, name) in names.iter().enumerate() {
            let entry = crate::menus::check_item(ui, crate::menus::outside(name), index == current);
            if entry.clicked() {
                picked = Some((index, entry.has_focus()));
                ui.close();
            }
        }
    });
    if let Some((_, keyboard)) = picked {
        // The part is read from the pane's next frame on. A keyboard that
        // picked it goes back to the control; the pointer takes nothing
        // from the file list.
        if keyboard {
            crate::focus::take(ui.ctx(), response.id);
        }
        ui.ctx().request_repaint();
    }
    if !open {
        response.on_hover_text(format!("{label}: {name}"));
    }
    picked.map(|(index, _)| index)
}

/// A toggle in the toolbar: records itself for tests, returns whether it
/// was clicked.
fn toggle(ui: &mut egui::Ui, state: &mut PaneState, glyph: &str, label: &str, on: bool) -> bool {
    state.toolbar.push(ToolbarItem {
        label: label.to_owned(),
        on: Some(on),
    });
    icon_button(ui, glyph, label, Some(on)).clicked()
}

/// A one-shot button in the toolbar, greyed out when not `enabled`.
fn button(
    ui: &mut egui::Ui,
    state: &mut PaneState,
    glyph: &str,
    label: &str,
    enabled: bool,
) -> bool {
    state.toolbar.push(ToolbarItem {
        label: label.to_owned(),
        on: None,
    });
    ui.add_enabled_ui(enabled, |ui| icon_button(ui, glyph, label, None))
        .inner
        .clicked()
}

/// A ghost button with an icon; a toggle that is on has the tint of an
/// active one, `accent/focus` on `bg/selected-soft`.
fn icon_button(ui: &mut egui::Ui, glyph: &str, label: &str, on: Option<bool>) -> egui::Response {
    let scheme = theme::scheme(ui);
    let active = on == Some(true);
    let mut text = egui::RichText::new(glyph).size(15.0);
    if active {
        text = text.color(scheme.accent_focus);
    }
    let behind = ui.painter().add(egui::Shape::Noop);
    let response = ui.add(
        egui::Button::new(text)
            .frame(false)
            .selected(active)
            .min_size(vec2(24.0, 24.0)),
    );
    let fill = if active {
        Some(scheme.bg_selected_soft)
    } else {
        (response.enabled() && response.hovered()).then_some(scheme.bg_subtle)
    };
    if let Some(fill) = fill {
        let radius = theme::metrics(ui.ctx()).corner_radius();
        ui.painter().set(
            behind,
            egui::epaint::RectShape::filled(response.rect, radius, fill),
        );
    }
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter()
            .map(|(label, value)| ((*label).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn the_size_row_is_found_in_any_language() {
        // A packed text: its own size is the packed one, and comes last.
        let german = rows(&[
            ("Format", "GZIP"),
            ("Entpackt", "9.8 KiB"),
            ("Gepackt", "2.0 KiB"),
            ("Größe", "2.0 KiB"),
            ("Verschlüsselt", "Nein"),
        ]);
        assert_eq!(size_row(&german, Some(2048)), Some(3));
        assert_eq!(size_row(&german, Some(4096)), None);
        assert_eq!(size_row(&german, None), None);
        let english = rows(&[("Size", "2.0 KiB"), ("Shown", "1.0 KiB")]);
        assert_eq!(size_row(&english, Some(1024)), Some(0));
    }

    #[test]
    fn a_size_is_read_with_the_decimals_it_has() {
        assert!(writes_size("640 B", 640));
        assert!(writes_size("1.00 GiB", 1024 * 1024 * 1024));
        assert!(writes_size("115 KiB", 117_964));
        assert!(!writes_size("641 B", 640));
        assert!(!writes_size("512 × 512 px", 512));
        assert!(!writes_size("UTF-8", 8));
    }
}
