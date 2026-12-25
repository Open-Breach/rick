//! The side panel: the Places list, the This Machine, Network and Cloud
//! sections, and nothing else; the operations drawer floats over its foot
//! from the shell. The panel is navigation only: it takes the user places
//! and never performs a file operation, highlights no current location and
//! draws no indent guide. Rows are `sidebar/item-height` tall with
//! `radius/control` corners, inset 6 px from the panel's edges; the Trash
//! row carries the trash's size in a pill tinted by the share of its disk;
//! This Machine lists drive cards with a usage bar; section headers are
//! small capitals with a caret.
//!
//! Places is a flat, headerless, user-owned list: a click opens the row in
//! the focused pane, a middle click, a Mod+click or the context menu's
//! *Open in new tab* in a new tab; rows reorder by drag, the context menu
//! offers *Remove* and *Edit…* (title and a Phosphor icon), and a folder
//! dragged from a file list becomes a place at the insertion line. Files
//! are refused anywhere in the panel. The three titled sections fold with a
//! chevron; their header opens the section's overview (`rick://machine`,
//! `rick://network`, `rick://cloud`) and their rows a root. The Network and
//! Cloud sections list one row per connection of the network and cloud
//! provider plugins; the header's context menu and the *Add…* row of an
//! empty section offer *Add connection…* per plugin, which opens the
//! dialogue the plugin's `Connector` describes, and a connection row's
//! context menu offers *Connect*, *Disconnect* and *Remove connection*.
//! With the panel focused, Up and Down move, Enter opens, Mod+Enter opens
//! in a new tab.

use ext::t;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use std::sync::Arc;

use app::{App, Command, ConnectionOp, Remedy, SuggestedConnection};
use ext::{
    ActionCtx, ConnectionForm, ConnectionSection, Connector, Field, FieldKind, Invocation, Level,
    Value,
};
use model::{
    PaneId, Place, Section, SidePanel, SidePanelChange, UnmountedVolume, Volume, VolumeKind,
    WindowId,
};
use types::{Entry, Location, ProviderId};
use vfs_rick::Virtual;

use crate::dnd::{Dnd, Target, Zone};
use crate::overview::{percent, read_only_bar, utilisation_bar, volume_icon};
use crate::share_dialog::{self, ShareDialog};
use crate::shell::Request;
use crate::suggestion::Answer;
use crate::theme::{self, BAR, ICON, Scheme, TEXT_BODY, TEXT_CAPS, TEXT_SECONDARY};
use crate::{dialog, format, icons, menus, widgets};

/// How far a row sits in from the panel's edges (SPEC.md *Rows*).
const INSET: f32 = 6.0;
/// The gap between a row's icon and its label.
const ICON_GAP: f32 = 12.0;
/// A drive card's corners and the gap between cards (SPEC.md *This
/// Machine*).
const CARD_RADIUS: f32 = 8.0;
const CARD_GAP: f32 = 6.0;
/// A drive card's height in Comfortable and in Compact.
const DRIVE_CARD: f32 = 44.0;
const DRIVE_CARD_COMPACT: f32 = 26.0;
/// The hit area of a drive card's eject button, around its 16 px glyph.
const EJECT_HIT: f32 = 24.0;
/// The hover zone of a read-only drive's 4 px bar.
const READ_ONLY_HIT: f32 = 12.0;
/// The air above and below a section header (SPEC.md *Section headers*).
const SECTION_AIR_ABOVE: f32 = 18.0;
const SECTION_AIR_BELOW: f32 = 6.0;
/// A section header's height.
const SECTION_HEADER: f32 = 20.0;
/// The letter spacing of a section header's capitals.
const CAPS_SPACING: f32 = 0.66;
/// The trash pill's height and side padding.
const PILL_HEIGHT: f32 = 20.0;
const PILL_PAD: f32 = 8.0;

/// What sits at the right end of a row.
enum Right {
    Nothing,
    /// 12 px `text/secondary`, a drive's percentage.
    Text(String),
    /// A tinted pill, the Trash row's size.
    Pill {
        text: String,
        bg: egui::Color32,
        fg: egui::Color32,
    },
}

/// A row's content: a 16 px glyph, its label and what sits at the right.
struct RowContent<'a> {
    glyph: &'a str,
    label: &'a str,
    right: Right,
}

/// The rectangle a row paints: the allocated one inset from the panel's
/// edges.
fn inset(outer: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(outer.left() + INSET, outer.top()),
        egui::pos2(
            (outer.right() - INSET).max(outer.left() + INSET),
            outer.bottom(),
        ),
    )
}

/// One line of `text` at `size`, cut with an ellipsis to `max_width`.
fn truncated(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    colour: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        egui::FontId::proportional(size),
        colour,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(0.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// A row (SPEC.md *Rows*): `sidebar/item-height` tall with `radius/control`
/// corners and `space/row-x` padding, inset from the panel's edges; the
/// glyph, 12 px of gap, the label in 13 px, and the right end's content.
/// Hover is `bg/subtle`. Its accessible name is the label with the right
/// end's text after a dot.
fn row_widget(ui: &mut egui::Ui, content: &RowContent<'_>, sense: egui::Sense) -> egui::Response {
    let metrics = theme::metrics(ui.ctx());
    let scheme = theme::scheme(ui);
    let (outer, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), metrics.sidebar_item_height),
        sense,
    );
    let rect = inset(outer);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, metrics.corner_radius(), scheme.bg_subtle);
    }
    let glyph_x = rect.left() + metrics.space_row_x;
    painter.text(
        egui::pos2(glyph_x + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        content.glyph,
        egui::FontId::proportional(ICON),
        scheme.icon_default,
    );
    let mut right_edge = rect.right() - metrics.space_row_x;
    let mut spoken = content.label.to_owned();
    match &content.right {
        Right::Nothing => {}
        Right::Text(text) => {
            let galley = painter.layout_no_wrap(
                text.clone(),
                egui::FontId::proportional(TEXT_SECONDARY),
                scheme.text_secondary,
            );
            let size = galley.size();
            painter.galley(
                egui::pos2(right_edge - size.x, rect.center().y - size.y / 2.0),
                galley,
                scheme.text_secondary,
            );
            right_edge -= size.x + ICON_GAP;
            spoken = format!("{spoken} · {text}");
        }
        Right::Pill { text, bg, fg } => {
            let galley = painter.layout_no_wrap(
                text.clone(),
                egui::FontId::proportional(TEXT_SECONDARY),
                *fg,
            );
            let size = galley.size();
            let pill = egui::Rect::from_min_max(
                egui::pos2(
                    right_edge - size.x - 2.0 * PILL_PAD,
                    rect.center().y - PILL_HEIGHT / 2.0,
                ),
                egui::pos2(right_edge, rect.center().y + PILL_HEIGHT / 2.0),
            );
            painter.rect_filled(pill, PILL_HEIGHT / 2.0, *bg);
            painter.galley(
                egui::pos2(pill.left() + PILL_PAD, rect.center().y - size.y / 2.0),
                galley,
                *fg,
            );
            right_edge = pill.left() - ICON_GAP;
            spoken = format!("{spoken} · {text}");
        }
    }
    let label_x = glyph_x + ICON + ICON_GAP;
    let galley = truncated(
        ui,
        content.label,
        TEXT_BODY,
        scheme.text_primary,
        right_edge - label_x,
    );
    let size = galley.size();
    ui.painter().galley(
        egui::pos2(label_x, rect.center().y - size.y / 2.0),
        galley,
        scheme.text_primary,
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken.clone()));
    response
}

/// One row the keyboard can land on.
#[derive(Debug, Clone)]
struct Row {
    id: egui::Id,
    /// The row's widget, which Tab stops at.
    widget: egui::Id,
    location: Option<Location>,
    /// The device Enter mounts, for a drive that is not mounted.
    device: Option<String>,
}

/// The Edit… dialogue of a place.
#[derive(Debug, Clone)]
pub struct PlaceEdit {
    /// The row being edited.
    pub index: usize,
    /// The title as typed.
    pub title: String,
    /// The Phosphor icon name picked.
    pub icon: String,
    focus: bool,
}

/// The *Add connection…* and *Edit…* dialogue of a network or cloud
/// provider.
#[derive(Debug, Clone)]
pub struct ConnectionDialog {
    /// The provider the connection is for.
    pub provider: ProviderId,
    /// The provider's name in the title.
    pub title: String,
    /// The connection's name as typed.
    pub name: String,
    /// The fields with their values as typed; a checkbox holds `true` or
    /// `false`, a choice the chosen option's text. The kinds that only
    /// arrange a form are not among them.
    pub values: Vec<(Field, String)>,
    /// What stopped the last OK.
    pub error: Option<String>,
    /// Editing an existing connection: the name is fixed and a secret left
    /// empty keeps the one in the keychain.
    pub editing: bool,
    /// The keys of the fields the user edited by hand, here or, in
    /// *Edit…*, when the connection was saved: what the connector's
    /// reaction does not fill.
    pub edited: BTreeSet<String>,
    /// The connector's notes by field key, from its last reaction.
    pub notes: Vec<(&'static str, String)>,
    /// What the connector's test checks, in order; empty for a connector
    /// without a test, whose dialogue has no *Test* button.
    pub checks: Vec<String>,
    /// Where the connection test stands.
    pub test: TestPhase,
    focus: bool,
    /// The frames the dialogue has been drawn again in, while it finds its
    /// size, and the height it had in the last one.
    frames: u8,
    height: f32,
}

/// Where the connection test of a dialogue stands
/// (specs/s3-connection.md 3.1 and 3.4).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TestPhase {
    /// No test ran on the form as it stands.
    #[default]
    Idle,
    /// The test `request` is running; `saving` when *Add* or *Save*
    /// started it, which saves once it is good.
    Running {
        /// The run's number.
        request: u64,
        /// *Add* or *Save* started it.
        saving: bool,
    },
    /// The test ran. `held` when *Add* or *Save* started it and it is not
    /// good: nothing is saved until the user chooses *Save anyway*.
    Done {
        /// Its result.
        test: ext::ConnectionTest,
        /// A save waits for the user's choice.
        held: bool,
    },
}

/// The number of the next connection test a dialogue starts.
static TEST_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl ConnectionDialog {
    /// The dialogue for `connector`, every field at its default.
    #[must_use]
    pub fn new(connector: &dyn Connector) -> Self {
        let schema = connector.schema();
        Self {
            provider: connector.provider(),
            title: schema.title.get(),
            name: String::new(),
            values: schema
                .fields
                .into_iter()
                .filter(|field| !field.kind.is_layout())
                .map(|field| {
                    let value = match field.kind.default() {
                        Value::Text(text) => text,
                        Value::Integer(number) => number.to_string(),
                        Value::Check(on) => on.to_string(),
                        Value::Choice(index) => {
                            field.kind.options().get(index).cloned().unwrap_or_default()
                        }
                    };
                    (field, value)
                })
                .collect(),
            error: None,
            editing: false,
            edited: BTreeSet::new(),
            notes: Vec::new(),
            checks: connector.checks(),
            test: TestPhase::Idle,
            focus: true,
            frames: 0,
            height: 0.0,
        }
    }

    /// Whether the connector tests a connection: the dialogue then has a
    /// *Test* button, and *Add* and *Save* run the test first.
    #[must_use]
    pub fn has_test(&self) -> bool {
        !self.checks.is_empty()
    }

    /// Starts a test of what is in the form at this moment and returns the
    /// command that runs it; nothing is saved. `saving` when *Add* or
    /// *Save* asked: a good result then saves.
    pub fn begin_test(&mut self, saving: bool) -> Command {
        let request = TEST_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.test = TestPhase::Running { request, saving };
        Command::TestConnection {
            provider: self.provider,
            name: self.editing.then(|| self.name.trim().to_owned()),
            values: self
                .values
                .iter()
                .map(|(field, value)| (field.key.to_owned(), value.trim().to_owned()))
                .filter(|(_, value)| !value.is_empty())
                .collect(),
            request,
        }
    }

    /// Takes the result of the running test from the model's `run`.
    /// Returns `true` when the dialogue saves now: *Add* or *Save* started
    /// the test and it is good. A test that is not good holds the save
    /// until the user chooses; a cancelled one leaves the form as it was.
    pub fn take_test(&mut self, run: Option<&model::ConnectionTestRun>) -> bool {
        let TestPhase::Running { request, saving } = self.test else {
            return false;
        };
        let Some(run) = run.filter(|run| run.request == request) else {
            return false;
        };
        match &run.state {
            model::ConnectionTestState::Running => false,
            model::ConnectionTestState::Cancelled => {
                self.test = TestPhase::Idle;
                false
            }
            model::ConnectionTestState::Done(test) => {
                let save = saving && test.good;
                self.test = TestPhase::Done {
                    test: test.clone(),
                    held: saving && !test.good,
                };
                save
            }
        }
    }

    /// The form changed: a result no longer describes it, and a running
    /// test is of no use. Returns whether a test was running, which the
    /// caller cancels.
    pub fn forget_test(&mut self) -> bool {
        let running = matches!(self.test, TestPhase::Running { .. });
        self.test = TestPhase::Idle;
        running
    }

    /// The *Add connection…* dialogue for `connector` as it opens: every
    /// field at its default, and the connector's first reaction applied.
    #[must_use]
    pub fn open(connector: &dyn Connector) -> Self {
        let mut dialog = Self::new(connector);
        dialog.react(connector, None, true);
        dialog
    }

    /// The note the connector put by the field `key`.
    #[must_use]
    pub fn note(&self, key: &str) -> Option<&str> {
        self.notes
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, note)| note.as_str())
    }

    /// The user edited the field `key` by hand: it counts as typed from
    /// here on, and the connector reacts to the form as it stands.
    /// `settled` says the input is whole (pasted, picked, or the field was
    /// left) rather than being typed.
    pub fn edited(&mut self, connector: &dyn Connector, key: &'static str, settled: bool) {
        self.edited.insert(key.to_owned());
        self.react(connector, Some(key), settled);
    }

    /// The dialogue is about to save: the connector sees the form once
    /// more, whole, so input typed and never left is taken as it is.
    pub fn settle(&mut self, connector: &dyn Connector) {
        self.react(connector, None, true);
    }

    /// Asks the connector what the form does now and applies its answer:
    /// the rewritten fields, the fills of the fields the user has not
    /// edited by hand, and the notes. A secret is not in the form the
    /// connector sees, and a reaction does not set one.
    fn react(&mut self, connector: &dyn Connector, changed: Option<&str>, settled: bool) {
        let secret = |field: &Field| field.kind == FieldKind::Secret;
        let mut values: BTreeMap<String, String> = self
            .values
            .iter()
            .filter(|(field, _)| !secret(field))
            .map(|(field, value)| (field.key.to_owned(), value.clone()))
            .collect();
        let reaction = connector.react(&ConnectionForm {
            values: &values,
            edited: &self.edited,
            changed,
            settled,
        });
        reaction.apply(&mut values, &self.edited);
        for (field, value) in &mut self.values {
            if !secret(field)
                && let Some(new) = values.get(field.key)
            {
                value.clone_from(new);
            }
        }
        self.edited
            .extend(reaction.rewrite.iter().map(|(key, _)| (*key).to_owned()));
        self.notes = reaction.notes;
    }

    /// The *Edit…* dialogue for the connection `entry` of `connector`: the
    /// name fixed, the fields as the settings hold them, the secrets empty
    /// (an empty secret keeps the keychain's).
    #[must_use]
    pub fn edit(connector: &dyn Connector, entry: &model::ConnectionEntry) -> Self {
        let mut dialog = Self::new(connector);
        dialog.name.clone_from(&entry.name);
        dialog.editing = true;
        for (field, value) in &mut dialog.values {
            if field.kind == FieldKind::Secret {
                continue;
            }
            *value = entry.settings.get(field.key).cloned().unwrap_or_default();
            // What was saved counts as typed: a reaction does not replace
            // it. A field saved empty is open to a fill.
            if !value.is_empty() {
                dialog.edited.insert(field.key.to_owned());
            }
        }
        dialog.react(connector, None, true);
        dialog
    }

    /// The command OK sends.
    ///
    /// # Errors
    ///
    /// What stops it, to show in the dialogue: an empty name or one that is
    /// taken, a required field without a value, a number out of its bounds.
    pub fn command(&self, taken: &[String]) -> Result<Command, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(t!("connection-needs-name"));
        }
        if name.contains(['/', '\\']) {
            return Err(t!("connection-name-slash"));
        }
        if !self.editing && taken.iter().any(|t| t == name) {
            return Err(t!("connection-name-taken", name = name));
        }
        let mut values = Vec::with_capacity(self.values.len());
        for (field, value) in &self.values {
            let value = value.trim();
            if value.is_empty() {
                // An edited connection keeps the secret it has.
                if field.required && !(self.editing && field.kind == FieldKind::Secret) {
                    return Err(t!("connection-field-required", field = field.label.get()));
                }
                continue;
            }
            if let FieldKind::Integer { min, max, .. } = field.kind {
                match value.parse::<i64>() {
                    Ok(n) if (min..=max).contains(&n) => {}
                    _ => {
                        return Err(t!(
                            "connection-field-range",
                            field = field.label.get(),
                            min = min,
                            max = max
                        ));
                    }
                }
            }
            values.push((field.key.to_owned(), value.to_owned()));
        }
        if self.editing {
            Ok(Command::EditConnection {
                provider: self.provider,
                name: name.to_owned(),
                values,
            })
        } else {
            Ok(Command::AddConnection {
                provider: self.provider,
                name: name.to_owned(),
                values,
            })
        }
    }
}

/// The panel's dialogues: Edit…, *Add connection…*, *Add network share*.
#[derive(Debug, Default)]
pub struct SidePanelState {
    /// The Edit… dialogue, when open.
    pub edit: Option<PlaceEdit>,
    /// The *Add connection…* dialogue, when open.
    pub connection: Option<ConnectionDialog>,
    /// The *Add network share* dialogue, when open.
    pub share: Option<ShareDialog>,
}

/// Where the keyboard is in the panel of one window, and a reorder there:
/// every window draws rows of its own.
#[derive(Debug, Default)]
pub struct PanelRows {
    /// The row the keyboard is on.
    focus: Option<egui::Id>,
    /// The panel took the last click, so Up, Down and Enter act on it.
    focused: bool,
    /// The rows drawn last frame, top to bottom.
    rows: Vec<Row>,
    /// The keyboard asked for the context menu of the row it is on.
    menu: bool,
    /// A Places row being dragged to reorder: its index.
    reorder: Option<usize>,
}

impl PanelRows {
    /// Whether the panel has the keyboard.
    #[must_use]
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// The row the keyboard is on, for tests: its location.
    #[must_use]
    pub fn focused_location(&self) -> Option<Location> {
        let id = self.focus?;
        self.rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.location.clone())
    }

    /// Up and Down move, Enter opens, Mod+Enter opens in a new tab, Escape
    /// gives the keyboard back to the list. Returns whether a key was taken.
    pub fn handle_keys(
        &mut self,
        ctx: &egui::Context,
        app: &App,
        requests: &mut Vec<Request>,
    ) -> bool {
        if !self.focused || self.rows.is_empty() {
            return false;
        }
        let (up, down, enter, mod_enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        if escape {
            self.focused = false;
            return true;
        }
        let at = self
            .focus
            .and_then(|id| self.rows.iter().position(|r| r.id == id));
        if up || down {
            let next = match (at, up) {
                (None, _) => 0,
                (Some(i), true) => i.saturating_sub(1),
                (Some(i), false) => (i + 1).min(self.rows.len() - 1),
            };
            self.focus = Some(self.rows[next].id);
            // Reached with Tab, the panel has egui's focus too, and it goes
            // along; Tab goes on from the row it is on.
            if ctx.memory(egui::Memory::focused).is_some() {
                crate::focus::take(ctx, self.rows[next].widget);
            }
            return true;
        }
        if enter || mod_enter {
            let row = at.map(|i| &self.rows[i]);
            if let Some(location) = row.and_then(|row| row.location.clone()) {
                open(requests, app.model().focused, location, mod_enter);
            } else if let Some(device) = row.and_then(|row| row.device.clone()) {
                mount(requests, app.model().focused, device);
            }
            return true;
        }
        false
    }

    /// Records a row for the keyboard, in display order. Tab stops at a row
    /// too, and the panel has the keyboard from then on.
    fn row(&mut self, response: &egui::Response, id: egui::Id, location: Option<Location>) {
        self.rows.push(Row {
            id,
            widget: response.id,
            location,
            device: None,
        });
        if response.gained_focus() {
            self.take_focus(id);
        }
        if response.has_focus() {
            crate::focus::shown(response);
        }
        if self.menu && self.focused && self.focus == Some(id) {
            self.menu = false;
            menus::open_for_keyboard(response, false);
        }
    }

    /// Opens the context menu of the row the keyboard is on.
    pub(crate) fn open_menu(&mut self) {
        self.menu = true;
    }

    /// The widget Tab goes on from while the panel has the keyboard: the
    /// row the keyboard is on.
    pub(crate) fn stop(&self) -> Option<egui::Id> {
        let id = self.focus.filter(|_| self.focused)?;
        self.rows.iter().find(|r| r.id == id).map(|r| r.widget)
    }

    /// The focus is on `widget`: one that is no row of the panel has taken
    /// the keyboard from it.
    pub(crate) fn follow(&mut self, widget: egui::Id) {
        self.focused &= self.rows.iter().any(|r| r.widget == widget);
    }

    /// Takes the keyboard for the row that was clicked.
    fn take_focus(&mut self, id: egui::Id) {
        self.focus = Some(id);
        self.focused = true;
    }
}

/// Opens a location in the focused pane, or in a new tab.
fn open(requests: &mut Vec<Request>, pane: PaneId, location: Location, new_tab: bool) {
    if new_tab {
        requests.push(Request::NewTabAt(location));
    } else {
        requests.push(Request::Command(Command::Navigate { pane, to: location }));
    }
}

/// Mounts the drive `device` and opens it in the focused pane.
pub(crate) fn mount(requests: &mut Vec<Request>, pane: PaneId, device: String) {
    requests.push(Request::Command(Command::MountVolume { pane, device }));
}

/// The focused pane of `window`.
fn focused_pane(app: &App, window: WindowId) -> PaneId {
    app.model()
        .window(window)
        .map_or(app.model().focused, model::Window::focused)
}

/// Draws the panel for `window`: navigation goes out as requests, drop
/// zones into `dnd`. `rows` is the window's own.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    app: &App,
    window: WindowId,
    panel: &SidePanel,
    rows: &mut PanelRows,
    state: &mut SidePanelState,
    requests: &mut Vec<Request>,
    dnd: &mut Dnd,
    drawer_room: f32,
) {
    let pane = focused_pane(app, window);
    let rect = ui.max_rect();
    // A click anywhere else takes the keyboard away from the panel.
    if rows.focused
        && ui.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        && !rect.contains(pos)
    {
        rows.focused = false;
    }
    rows.rows.clear();
    // The panel is never a file-operation target: outside the Places list
    // a drop is refused, and the Places list accepts folders only.
    if dnd.active() {
        dnd.zone(Zone {
            key: egui::Id::new(("dnd-side-panel", window.0)),
            rect,
            target: Target::Refused,
        });
    }
    egui::ScrollArea::vertical()
        .id_salt(("side-panel", window.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(4.0);
            places(ui, app, pane, rows, requests, dnd);
            for section in sections_shown(app) {
                titled_section(ui, app, window, pane, panel, section, rows, requests);
            }
            // Room for the operations drawer floating over the lists' end.
            ui.add_space(drawer_room + 8.0);
            crate::focus::reveal(ui);
        });
    // No menu waits for a row that is not there, and with its row gone — a
    // drive that was mounted or ejected — the list has the keyboard again.
    rows.menu = false;
    rows.focused &= rows
        .focus
        .is_none_or(|id| rows.rows.iter().any(|r| r.id == id));
    edit_dialog(ui.ctx(), app, state, requests);
    connection_dialog(ui.ctx(), app, state, requests);
    share_dialog::show(ui.ctx(), pane, &mut state.share, requests);
}

/// A kind of connection a section's *Add…* offers.
pub(crate) enum AddKind {
    /// One of a provider plugin.
    Plugin(Arc<dyn Connector>),
    /// A network share, which the system connects to.
    Share,
}

impl AddKind {
    /// The entry's text: *Add SSH connection…*, *Add network share…*.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Plugin(connector) => {
                let kind = connector.schema().title.to_string();
                t!("panel-add-a-connection", kind = kind.as_str())
            }
            Self::Share => t!("panel-add-share"),
        }
    }

    /// What opens its dialogue.
    pub(crate) fn request(&self) -> Request {
        match self {
            Self::Plugin(connector) => Request::AddConnection(connector.provider()),
            Self::Share => Request::AddShare,
        }
    }
}

/// The kinds of connection `section` offers: the cloud plugins' under
/// Cloud, under Network the network plugins' and, after them, the network
/// share, none under This Machine.
pub(crate) fn kinds_of(app: &App, section: Section) -> Vec<AddKind> {
    let section_of = |provider| app.registry().section_of(provider);
    let mut kinds: Vec<AddKind> = app
        .registry()
        .connectors()
        .iter()
        .filter(|c| match section {
            Section::Machine => false,
            Section::Network => section_of(c.provider()) == Some(ConnectionSection::Network),
            Section::Cloud => section_of(c.provider()) == Some(ConnectionSection::Cloud),
        })
        .cloned()
        .map(AddKind::Plugin)
        .collect();
    if section == Section::Network {
        kinds.push(AddKind::Share);
    }
    kinds
}

/// The kinds of connection the suggested plugins would add to `section`
/// (specs/plugin-distribution.md §8, *Adding a connection*): a plugin of
/// the registry that is not installed, or one that is on the disk and
/// disabled. None under This Machine.
fn suggested_kinds(app: &App, section: Section) -> Vec<SuggestedConnection> {
    match section {
        Section::Machine => Vec::new(),
        Section::Network => app.suggested_connections(ConnectionSection::Network),
        Section::Cloud => app.suggested_connections(ConnectionSection::Cloud),
    }
}

/// Opens the *Add connection…* dialogue of `provider`; the shell calls
/// this for `Request::AddConnection`.
pub fn begin_connection(state: &mut SidePanelState, app: &App, provider: ProviderId) {
    if let Some(connector) = app.registry().connector_of(provider) {
        state.connection = Some(ConnectionDialog::open(&**connector));
    }
}

/// Opens the *Edit…* dialogue of the connection `name` of `provider`; the
/// shell calls this for `Request::EditConnection`.
pub fn begin_edit_connection(
    state: &mut SidePanelState,
    app: &App,
    provider: ProviderId,
    name: &str,
) {
    let Some(connector) = app.registry().connector_of(provider) else {
        return;
    };
    let Some(entry) = app
        .model()
        .settings
        .connections
        .iter()
        .find(|c| c.provider == provider.0 && c.name == name)
    else {
        return;
    };
    state.connection = Some(ConnectionDialog::edit(&**connector, entry));
}

/// Whether the application keeps a connection `name` of `provider` in its
/// settings: those rows can be edited and removed; a row the provider lists
/// from elsewhere (a host of `~/.ssh/config`) cannot.
fn is_rick_connection(app: &App, provider: ProviderId, name: &str) -> bool {
    app.model()
        .settings
        .connections
        .iter()
        .any(|c| c.provider == provider.0 && c.name == name)
}

/// The names of `provider`'s connections, which a new one cannot take.
fn connection_names(app: &App, provider: ProviderId) -> Vec<String> {
    app.model()
        .settings
        .connections
        .iter()
        .filter(|c| c.provider == provider.0)
        .map(|c| c.name.clone())
        .collect()
}

/// What the user asked of the connection dialogue in one frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Primary,
    Test,
    SaveAnyway,
    BackToFields,
    CancelTest,
    Close,
}

/// The *Add connection…* and *Edit…* dialogue (SPEC.md *Connection
/// dialogue*): the header with the section's glyph, the title and the
/// secondary line; the body with the name and the connector's fields in
/// the two-column grid, the reason of a refused save, and for a connector
/// with a test the card of its checks; the footer with *Test*, *Cancel*
/// and *Add* or *Save*. The primary runs the test first and saves when it
/// is good; a test that is not good holds the save, with *Back to the
/// fields* and *Save anyway* (specs/s3-connection.md Part 3). A connector
/// without a test is saved as before.
// One dialogue, drawn and then answered in one place.
#[allow(clippy::too_many_lines)]
fn connection_dialog(
    ctx: &egui::Context,
    app: &App,
    state: &mut SidePanelState,
    requests: &mut Vec<Request>,
) {
    let Some(dialog) = state.connection.as_mut() else {
        return;
    };
    let taken = connection_names(app, dialog.provider);
    let connector = app.registry().connector_of(dialog.provider).cloned();
    let run = app.model().connection_test.as_ref();
    let running_job = run
        .filter(
            |run| matches!(dialog.test, TestPhase::Running { request, .. } if request == run.request),
        )
        .and_then(|run| run.job);
    let before: Vec<String> = dialog.values.iter().map(|(_, v)| v.clone()).collect();
    let mut touched: Option<(&'static str, bool)> = None;
    let mut asked: Option<Asked> = None;
    let cloud = app.model().cloud_providers.contains(&dialog.provider);
    // The section as the side panel titles it.
    let (glyph, section) = if cloud {
        (icons::CLOUD, Virtual::Cloud.title())
    } else {
        (icons::NETWORK, Virtual::Network.title())
    };
    let (title, subtitle) = if dialog.editing {
        (
            t!("connection-edit-title", provider = dialog.title.as_str()),
            dialog.name.clone(),
        )
    } else {
        (
            t!("connection-add-title", provider = dialog.title.as_str()),
            section.to_owned(),
        )
    };
    let modal = dialog::modal(
        ctx,
        egui::Id::new("add-connection"),
        dialog::FORM_WIDTH,
        |ui| {
            if dialog::band(ui, Some(glyph), &title, &subtitle) {
                asked = Some(Asked::Close);
            }
            dialog::body(ui, |ui| {
                connection_fields(ui, dialog, &mut touched);
                if let Some(error) = &dialog.error {
                    status_line(
                        ui,
                        icons::SAVE_REFUSED,
                        error,
                        theme::scheme(ui).status_danger,
                    );
                }
                if let Some(answer) = test_card(ui, dialog) {
                    asked = Some(answer);
                }
            });
            if let Some(answer) = connection_footer(ui, dialog) {
                asked = Some(answer);
            }
        },
    );
    // Escape is *Cancel*, with the focus in a field too.
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if (modal.should_close() || escape) && asked.is_none() {
        asked = Some(Asked::Close);
    }
    // The window finds its height over its first frames, a long form
    // over more of them: while it still changes, the frame is drawn again
    // at once, so it opens where it stays and nothing moves under the
    // pointer. Bounded, so a form that never rests cannot spin.
    let height = modal.response.rect.height();
    if dialog.frames < 12 && (dialog.frames < 2 || (height - dialog.height).abs() > 0.5) {
        dialog.frames += 1;
        ctx.request_discard("the connection dialogue finds its size");
    }
    dialog.height = height;
    if matches!(dialog.test, TestPhase::Running { .. }) {
        ctx.request_repaint();
    }
    let cancel_run = |requests: &mut Vec<Request>| {
        if let Some(job) = running_job {
            requests.push(Request::Command(Command::CancelJob(job)));
        }
    };
    // The connector reacts to the edit before anything else reads the
    // form, a save in the same frame included.
    if let (Some((key, settled)), Some(connector)) = (touched, &connector) {
        dialog.edited(&**connector, key, settled);
    }
    if let (Some(Asked::Primary | Asked::Test), Some(connector)) = (asked, &connector) {
        dialog.settle(&**connector);
    }
    // A test describes the form it ran on: an edit ends it.
    if dialog.values.iter().map(|(_, v)| v).ne(before.iter()) && dialog.forget_test() {
        cancel_run(requests);
    }
    // The running test ended: a good one that the primary started saves.
    let mut save = dialog.take_test(run);
    match asked {
        Some(Asked::Primary) => match dialog.command(&taken) {
            Ok(_) if dialog.has_test() => {
                dialog.error = None;
                requests.push(Request::Command(dialog.begin_test(true)));
            }
            Ok(_) => save = true,
            Err(error) => dialog.error = Some(error),
        },
        Some(Asked::Test) => requests.push(Request::Command(dialog.begin_test(false))),
        Some(Asked::SaveAnyway) => save = true,
        Some(Asked::BackToFields) => {
            if let TestPhase::Done { held, .. } = &mut dialog.test {
                *held = false;
            }
        }
        Some(Asked::CancelTest) => {
            cancel_run(requests);
            dialog.test = TestPhase::Idle;
        }
        Some(Asked::Close) => {
            cancel_run(requests);
            state.connection = None;
            return;
        }
        None => {}
    }
    if save {
        match dialog.command(&taken) {
            Ok(command) => {
                requests.push(Request::Command(command));
                state.connection = None;
            }
            Err(error) => dialog.error = Some(error),
        }
    }
}

/// The field grid of the connection dialogue: the name, focused on open
/// and fixed while editing, then the connector's fields in its order,
/// each with the connector's note under it when it has one.
fn connection_fields(
    ui: &mut egui::Ui,
    dialog: &mut ConnectionDialog,
    touched: &mut Option<(&'static str, bool)>,
) {
    let scheme = theme::scheme(ui);
    let editing = dialog.editing;
    let focus = std::mem::take(&mut dialog.focus);
    dialog::labelled_row(ui, &t!("compare-name"), dialog::FIELD_HEIGHT, |ui| {
        if editing {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&dialog.name)
                        .size(TEXT_BODY)
                        .color(scheme.text_primary),
                )
                .truncate()
                .selectable(false),
            );
        } else {
            dialog::text_field(ui, &mut dialog.name, "", false, None, focus);
        }
    });
    for (field, value) in &mut dialog.values {
        if let Some(settled) = connection_field(ui, field, value, editing) {
            *touched = Some((field.key, settled));
        }
        if let Some((_, note)) = dialog.notes.iter().find(|(key, _)| *key == field.key) {
            dialog::field_note(ui, note);
        }
    }
}

/// One row of the connection dialogue: the label, with ` *` for a
/// required field, then the control its kind asks for, as wide as the
/// column: a text field for a text, a number and, in monospace, a path; a
/// masked one for a secret, which while editing is empty and says so; a
/// checkbox; a dropdown for a choice, whose empty option reads *None*.
/// Returns `None` while the user left the value alone, and otherwise
/// whether the edit is whole: text that was pasted, a field typed in and
/// now left, a box ticked, an option picked. Text being typed is
/// `Some(false)`.
fn connection_field(
    ui: &mut egui::Ui,
    field: &Field,
    value: &mut String,
    editing: bool,
) -> Option<bool> {
    let label = if field.required {
        format!("{} *", field.label)
    } else {
        field.label.get()
    };
    // A text field: typing is not whole, a paste and leaving the field are.
    let typed = |ui: &egui::Ui, response: &egui::Response| {
        let pasted = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        if response.changed() {
            Some(pasted)
        } else if response.lost_focus() {
            Some(true)
        } else {
            None
        }
    };
    dialog::labelled_row(ui, &label, dialog::FIELD_HEIGHT, |ui| match &field.kind {
        FieldKind::Secret => {
            let hint = if editing {
                t!("connection-unchanged")
            } else {
                String::new()
            };
            let response = dialog::secret_field(ui, value, &hint);
            typed(ui, &response)
        }
        FieldKind::Check { .. } => {
            let on = value == "true";
            let response = widgets::checkbox(ui, on, "");
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, field.label.get())
            });
            response.clicked().then(|| {
                *value = (!on).to_string();
                true
            })
        }
        FieldKind::Choice { options, .. } | FieldKind::Segmented { options, .. } => {
            let shown: Vec<String> = options
                .iter()
                .map(|option| {
                    if option.is_empty() {
                        t!("connection-none")
                    } else {
                        option.clone()
                    }
                })
                .collect();
            let selected = options.iter().position(|o| o == value).unwrap_or(0);
            let id = egui::Id::new(("add-connection-choice", field.key));
            let picked = widgets::dropdown(ui, id, ui.available_width(), &shown, selected, false)?;
            value.clone_from(options.get(picked)?);
            Some(true)
        }
        FieldKind::Text { hint, .. } => {
            let response = dialog::text_field(ui, value, hint, field.mono, None, false);
            typed(ui, &response)
        }
        FieldKind::Integer { .. } => {
            let response = dialog::text_field(ui, value, "", field.mono, None, false);
            typed(ui, &response)
        }
        FieldKind::Section { .. } | FieldKind::Disclosure { .. } | FieldKind::Preview => None,
        FieldKind::Folder { .. } | FieldKind::File { .. } => {
            let response = dialog::text_field(ui, value, "", true, None, false);
            typed(ui, &response)
        }
    })
}

/// A glyph in `colour` and, after it, `text` in the same colour, wrapped:
/// the reason of a refused save, the warning of a held one.
pub(crate) fn status_line(ui: &mut egui::Ui, glyph: &str, text: &str, colour: egui::Color32) {
    ui.horizontal_top(|ui| {
        ui.add(
            egui::Label::new(egui::RichText::new(glyph).size(ICON).color(colour)).selectable(false),
        );
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(egui::RichText::new(text).size(TEXT_BODY).color(colour))
                .wrap()
                .selectable(false),
        );
    });
}

/// The connection test in the dialogue's body: a *CONNECTION TEST*
/// heading, with *Cancel test* at its right while the test runs, over a
/// card with one row per check; under it, when the primary started a test
/// that is not good, the warning. Nothing before a test was started.
fn test_card(ui: &mut egui::Ui, dialog: &ConnectionDialog) -> Option<Asked> {
    let scheme = theme::scheme(ui);
    let mut answer = None;
    let (running, held) = match &dialog.test {
        TestPhase::Idle => return None,
        TestPhase::Running { .. } => (true, false),
        TestPhase::Done { held, .. } => (false, *held),
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        widgets::caps_heading(ui, &t!("connection-test-heading"));
        if running {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(t!("connection-test-cancel"))
                                .size(TEXT_SECONDARY)
                                .color(scheme.accent_focus),
                        )
                        .selectable(false)
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    answer = Some(Asked::CancelTest);
                }
            });
        }
    });
    dialog::card_frame(ui, |ui| match &dialog.test {
        TestPhase::Idle => {}
        TestPhase::Running { .. } => {
            for label in &dialog.checks {
                check_row(ui, None, label, "");
            }
        }
        TestPhase::Done { test, .. } => {
            for check in &test.checks {
                check_row(ui, Some(check.outcome), &check.label, &check.detail);
            }
        }
    });
    if held {
        status_line(
            ui,
            icons::FAILED,
            &t!("connection-test-not-good"),
            scheme.status_warning,
        );
    }
    answer
}

/// One check of the connection test: a glyph for how it ended, or a
/// spinner while it runs, then the label and, under it, the reason. The
/// row's accessible name says the outcome in words before the label, so
/// the glyph's colour never carries it alone.
fn check_row(ui: &mut egui::Ui, outcome: Option<ext::CheckOutcome>, label: &str, detail: &str) {
    let scheme = theme::scheme(ui);
    let (glyph, colour, word) = match outcome {
        None => ("", scheme.text_secondary, t!("connection-test-running")),
        Some(ext::CheckOutcome::Passed) => (
            icons::CHECK_PASSED,
            scheme.status_success,
            t!("connection-check-passed"),
        ),
        Some(ext::CheckOutcome::Failed) => (
            icons::CHECK_FAILED,
            scheme.status_danger,
            t!("connection-check-failed"),
        ),
        Some(ext::CheckOutcome::Info) => (
            icons::INFO,
            scheme.accent_focus,
            t!("connection-check-info"),
        ),
        Some(ext::CheckOutcome::NotRun) => (
            icons::CHECK_NOT_RUN,
            scheme.text_secondary,
            t!("connection-check-not-run"),
        ),
    };
    ui.horizontal_top(|ui| {
        if outcome.is_none() {
            ui.add(egui::Spinner::new().size(ICON));
        } else {
            ui.add(
                egui::Label::new(egui::RichText::new(glyph).size(ICON).color(colour))
                    .selectable(false),
            )
            .on_hover_text(&word);
        }
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = ui.add(
                egui::Label::new(
                    egui::RichText::new(label)
                        .size(TEXT_BODY)
                        .color(scheme.text_primary),
                )
                .wrap()
                .selectable(false),
            );
            name.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{word}: {label}"))
            });
            if !detail.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(detail)
                            .size(TEXT_SECONDARY)
                            .color(scheme.text_secondary),
                    )
                    .wrap(),
                );
            }
        });
    });
}

/// The footer of the connection dialogue: *Test* at the left for a
/// connector with a test; at the right *Cancel* and the primary *Add* or
/// *Save*, or, while a test that is not good holds the save, *Back to the
/// fields* and the caution button *Save anyway*. Enter is the primary.
fn connection_footer(ui: &mut egui::Ui, dialog: &ConnectionDialog) -> Option<Asked> {
    let busy = matches!(dialog.test, TestPhase::Running { .. });
    let held = matches!(dialog.test, TestPhase::Done { held: true, .. });
    let asked = std::cell::Cell::new(None);
    dialog::footer(
        ui,
        |left| {
            if dialog.has_test()
                && widgets::button(left, &t!("connection-test"), false, !busy && !held).clicked()
                && !busy
                && !held
            {
                asked.set(Some(Asked::Test));
            }
        },
        |right| {
            if held {
                if widgets::caution_button(right, &t!("connection-save-anyway"), true).clicked() {
                    asked.set(Some(Asked::SaveAnyway));
                }
                if widgets::button(right, &t!("connection-back-to-fields"), false, true).clicked() {
                    asked.set(Some(Asked::BackToFields));
                }
                return;
            }
            let primary = if dialog.editing {
                t!("connection-save")
            } else {
                t!("connection-add")
            };
            let enter = right.input(|i| i.key_pressed(egui::Key::Enter));
            if (widgets::button(right, &primary, true, !busy).clicked() || enter) && !busy {
                asked.set(Some(Asked::Primary));
            }
            if widgets::button(right, &t!("cancel"), false, true).clicked() {
                asked.set(Some(Asked::Close));
            }
        },
    );
    asked.get()
}

/// The menu of a section's header, on the menu card of the file list
/// (SPEC.md *Context menu*): *Open in new tab* for its overview and,
/// under a hairline, *Add … connection…* for each kind of connection of the
/// section, followed by the kinds the suggested plugins would add.
fn header_menu(
    title: &egui::Response,
    requests: &mut Vec<Request>,
    pane: PaneId,
    overview: &Location,
    kinds: &[AddKind],
    suggested: &[SuggestedConnection],
) {
    menus::card(title, |ui| {
        if menus::item(ui, None, &t!("open-in-new-tab")).clicked() {
            open(requests, pane, overview.clone(), true);
            ui.close();
        }
        if !kinds.is_empty() || !suggested.is_empty() {
            menus::divider(ui);
        }
        add_items(ui, requests, kinds, suggested);
    });
}

/// What a section's *Add…* lists: the kinds of connection there are and,
/// after them, those of the suggested plugins.
fn add_items(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    kinds: &[AddKind],
    suggested: &[SuggestedConnection],
) {
    for kind in kinds {
        if menus::item(ui, Some(icons::ADD), &kind.label()).clicked() {
            requests.push(kind.request());
            ui.close();
        }
    }
    if !kinds.is_empty() && !suggested.is_empty() {
        menus::divider(ui);
    }
    suggested_items(ui, requests, suggested);
}

/// The kinds of connection of suggested plugins, as they follow the ones
/// that are there (specs/plugin-distribution.md §8): the kind's title
/// with `DOWNLOAD_SIMPLE` and the size of the plugin's package, and
/// choosing one installs the plugin. A plugin that is on the disk and
/// disabled has `PUZZLE_PIECE` and *Enable* in the size's place, and
/// choosing it switches the plugin on.
fn suggested_items(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    suggested: &[SuggestedConnection],
) {
    for kind in suggested {
        let (glyph, right, answer) = match kind.plugin.remedy {
            Remedy::Install {
                installing: true, ..
            } => {
                let waiting = t!("extensions-installing");
                menus::greyed_item_with(ui, Some(icons::INSTALL), &kind.title, &waiting, &waiting);
                continue;
            }
            Remedy::Install { size, .. } => (
                icons::INSTALL,
                crate::format::size(Some(size)),
                Answer::Install,
            ),
            Remedy::Enable => (icons::PLUGIN, t!("suggest-enable"), Answer::Enable),
        };
        let entry = menus::item_with(ui, Some(glyph), &kind.title, &right);
        // What choosing it does, in the plugin's own words.
        let entry = entry.on_hover_text(crate::suggestion::text(&kind.plugin));
        if entry.clicked() {
            requests.push(answer.request(&kind.plugin.id, crate::suggestion::Place::List));
            ui.close();
        }
    }
}

/// The context-menu entries of a connection row: *Connect* or
/// *Disconnect*, and for a connection the application keeps *Edit…* and
/// *Remove connection*.
fn connection_items(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    connector: &dyn Connector,
    name: &str,
    editable: bool,
) {
    let provider = connector.provider();
    if connector.is_connected(name) {
        if menus::item(ui, Some(icons::UNLINKED), &t!("panel-disconnect")).clicked() {
            requests.push(Request::Command(Command::Connection {
                provider,
                name: name.to_owned(),
                op: ConnectionOp::Disconnect,
            }));
            ui.close();
        }
    } else if menus::item(ui, Some(icons::LINKED), &t!("panel-connect")).clicked() {
        requests.push(Request::Command(Command::Connection {
            provider,
            name: name.to_owned(),
            op: ConnectionOp::Connect,
        }));
        ui.close();
    }
    if !editable {
        return;
    }
    if menus::item(ui, Some(icons::EDIT), &t!("panel-edit")).clicked() {
        requests.push(Request::EditConnection(provider, name.to_owned()));
        ui.close();
    }
    if menus::item(ui, Some(icons::TRASH), &t!("panel-remove-connection")).clicked() {
        requests.push(Request::Command(Command::Connection {
            provider,
            name: name.to_owned(),
            op: ConnectionOp::Remove,
        }));
        ui.close();
    }
}

/// *Always preview* in a connection row's menu, for every source that has
/// connections — an SSH host and a cloud account alike: the size limit of
/// previews on or off for this source, as its connection entry has it.
/// It is where the switch of the size-limit card is taken back.
fn preview_always_item(
    ui: &mut egui::Ui,
    app: &App,
    requests: &mut Vec<Request>,
    connector: &dyn Connector,
    name: &str,
) {
    let provider = connector.provider();
    let on = app
        .model()
        .settings
        .connections
        .iter()
        .find(|c| c.provider == provider.0 && c.name == name)
        .and_then(|c| c.settings.get(app::PREVIEW_ALWAYS))
        .is_some_and(|v| v == "true");
    if menus::check_item(ui, &t!("preview-always-preview"), on).clicked() {
        requests.push(Request::Command(Command::SetPreviewAlways {
            provider,
            name: name.to_owned(),
            on: !on,
        }));
        ui.close();
    }
}

/// The entries of the extension groups whose actions apply to a row's
/// location, as the context menu of a folder would list them: *Open console
/// here* and *Open in external terminal* on an SSH host.
fn row_actions(ui: &mut egui::Ui, app: &App, requests: &mut Vec<Request>, ctx: &ActionCtx) {
    let actions = app.registry().actions();
    for group in menus::extension_groups(actions, &menus::Answers::to(actions, ctx)) {
        menus::divider(ui);
        for action in group.members {
            if menus::item_of(ui, &**action).clicked() {
                requests.push(Request::RunAction {
                    action: action.id(),
                    ctx: ctx.clone(),
                });
                ui.close();
            }
        }
    }
}

/// The connection a row of a provider's root stands for: its name, when
/// the row is a direct child of the root and the provider has a connector.
fn connection_of<'a>(app: &'a App, entry: &Entry) -> Option<(&'a Arc<dyn Connector>, String)> {
    let connector = app.registry().connector_of(entry.id.provider)?;
    let bytes = entry.path.as_bytes();
    let trimmed = bytes
        .strip_prefix(b"/")
        .or_else(|| bytes.strip_prefix(b"\\"))
        .unwrap_or(bytes);
    if trimmed.is_empty() || trimmed.iter().any(|b| matches!(b, b'/' | b'\\')) {
        return None;
    }
    Some((connector, String::from_utf8_lossy(trimmed).into_owned()))
}

/// A row for a connection or an account a provider lists at its root.
#[allow(clippy::too_many_arguments)]
fn provider_row(
    ui: &mut egui::Ui,
    app: &App,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    pane: PaneId,
    section: Section,
    index: usize,
    entry: &Entry,
) {
    let location = Location::new(entry.id.provider, entry.path.clone());
    let glyph = match section {
        Section::Cloud => icons::CLOUD,
        _ => icons::NETWORK,
    };
    let content = RowContent {
        glyph,
        label: &entry.name,
        right: Right::Nothing,
    };
    let connection = connection_of(app, entry);
    let action_ctx = ActionCtx {
        pane,
        location: location.clone(),
        selection: Vec::new(),
        invoked_from: Invocation::ContextMenu,
        other: None,
    };
    let mut extra = |ui: &mut egui::Ui, requests: &mut Vec<Request>| {
        if let Some((connector, name)) = &connection {
            let editable = is_rick_connection(app, connector.provider(), name);
            menus::divider(ui);
            connection_items(ui, requests, &***connector, name, editable);
            preview_always_item(ui, app, requests, &***connector, name);
        }
        row_actions(ui, app, requests, &action_ctx);
    };
    let response = location_row(
        ui,
        state,
        requests,
        pane,
        egui::Id::new(("side-provider-row", section.name(), index)),
        &content,
        egui::Sense::click(),
        &location,
        &mut extra,
    );
    if let Some((connector, name)) = &connection {
        let state_text = if connector.is_connected(name) {
            "connected"
        } else {
            "not connected"
        };
        response.on_hover_text(format!("{} · {state_text}", entry.id.provider));
    }
}

/// Paints the keyboard focus around a row when the panel has it: the 2 px
/// `accent/focus` ring inside the row's rectangle.
fn focus_ring(ui: &egui::Ui, state: &PanelRows, id: egui::Id, rect: egui::Rect) {
    if state.focused && state.focus == Some(id) {
        ui.painter().rect_stroke(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            theme::scheme(ui).focus_ring(),
            egui::StrokeKind::Inside,
        );
    }
}

/// A row that opens a location: click, middle click, Mod+click and the
/// context menu with *Open in new tab* first and `extra` after it. Returns
/// the response for the caller's own handling (a drag, a drop zone).
#[allow(clippy::too_many_arguments)]
fn location_row(
    ui: &mut egui::Ui,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    pane: PaneId,
    id: egui::Id,
    content: &RowContent<'_>,
    sense: egui::Sense,
    location: &Location,
    extra: &mut dyn FnMut(&mut egui::Ui, &mut Vec<Request>),
) -> egui::Response {
    let response = row_widget(ui, content, sense);
    state.row(&response, id, Some(location.clone()));
    focus_ring(ui, state, id, inset(response.rect));
    if response.clicked() {
        state.take_focus(id);
        let new_tab = ui.input(|i| i.modifiers.command);
        open(requests, pane, location.clone(), new_tab);
    }
    if response.middle_clicked() {
        state.take_focus(id);
        open(requests, pane, location.clone(), true);
    }
    if response.secondary_clicked() {
        state.take_focus(id);
    }
    // The menu card of the file list (SPEC.md *Context menu*): *Open in
    // new tab*, then what the row adds, each group under a hairline.
    menus::card(&response, |ui| {
        if menus::item(ui, None, &t!("open-in-new-tab")).clicked() {
            open(requests, pane, location.clone(), true);
            ui.close();
        }
        extra(ui, requests);
    });
    response
}

/// Which gap of the Places list a pointer at `y` points into, given the
/// rows' rectangles top to bottom.
fn gap_at(rects: &[egui::Rect], y: f32) -> usize {
    for (index, rect) in rects.iter().enumerate() {
        if y < rect.center().y {
            return index;
        }
    }
    rects.len()
}

/// The index a row at `from` ends up at when dropped into gap `gap`.
fn target_of(from: usize, gap: usize) -> usize {
    if gap > from { gap - 1 } else { gap }
}

/// Paints the insertion line at `y` across the list.
fn insertion_line(ui: &egui::Ui, x_range: egui::Rangef, y: f32) {
    ui.painter()
        .hline(x_range, y, crate::theme::scheme(ui).focus_ring());
}

/// The Places list.
#[allow(clippy::too_many_lines)]
fn places(
    ui: &mut egui::Ui,
    app: &App,
    pane: PaneId,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    dnd: &mut Dnd,
) {
    let rows: Vec<Place> = app.model().places.rows().to_vec();
    let trash = &app.model().trash;
    let scheme = theme::scheme(ui);
    let mut rects = Vec::with_capacity(rows.len());
    let mut lines: Vec<f32> = Vec::new();
    let list_top = ui.cursor().top();
    for (index, place) in rows.iter().enumerate() {
        let id = egui::Id::new(("side-place", index, &place.location));
        let glyph = icons::named(&place.icon);
        // The Trash pill: the trash's size, tinted by the share of its disk
        // it takes; nothing while the trash is empty.
        let right =
            if !trash.items.is_empty() && Virtual::of(&place.location) == Some(Virtual::Trash) {
                let (bg, fg) = trash_tint(scheme, trash.share);
                Right::Pill {
                    text: format::size(Some(trash.size)),
                    bg,
                    fg,
                }
            } else {
                Right::Nothing
            };
        let content = RowContent {
            glyph,
            label: &place.title,
            right,
        };
        let location = place.location.clone();
        let mut extra = |ui: &mut egui::Ui, requests: &mut Vec<Request>| {
            menus::divider(ui);
            if menus::item(ui, Some(icons::EDIT), &t!("panel-edit")).clicked() {
                state_edit_start(requests, index, place);
                ui.close();
            }
            if menus::item(ui, None, &t!("remove")).clicked() {
                requests.push(Request::Command(Command::PlaceRemove(index)));
                ui.close();
            }
        };
        let response = location_row(
            ui,
            state,
            requests,
            pane,
            id,
            &content,
            egui::Sense::click_and_drag(),
            &location,
            &mut extra,
        );
        rects.push(response.rect);
        // Dragging a row reorders the list; a drag of entries is the
        // shell's drag and never starts here.
        if response.drag_started_by(egui::PointerButton::Primary) && !dnd.active() {
            state.reorder = Some(index);
        }
        // A folder dropped on the upper half goes before the row, on the
        // lower half after it.
        if dnd.active() {
            let (upper, lower) = response.rect.split_top_bottom_at_fraction(0.5);
            if dnd.zone(Zone {
                key: egui::Id::new(("dnd-place-before", index)),
                rect: upper,
                target: Target::Place { at: Some(index) },
            }) {
                lines.push(response.rect.top());
            }
            if dnd.zone(Zone {
                key: egui::Id::new(("dnd-place-after", index)),
                rect: lower,
                target: Target::Place {
                    at: Some(index + 1),
                },
            }) {
                lines.push(response.rect.bottom());
            }
        }
    }
    // The empty strip under the list: a drop there appends.
    let (strip, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), egui::Sense::hover());
    if dnd.active()
        && dnd.zone(Zone {
            key: egui::Id::new("dnd-place-end"),
            rect: strip,
            target: Target::Place { at: None },
        })
    {
        lines.push(rects.last().map_or(list_top, egui::Rect::bottom));
    }
    let x_range = egui::Rangef::new(ui.max_rect().left(), ui.max_rect().right());
    for y in lines {
        insertion_line(ui, x_range, y);
    }
    // The reorder in progress: the line where the row would land, and the
    // move on release.
    if let Some(from) = state.reorder {
        let pointer = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.pointer.any_down(),
            )
        });
        let gap = pointer.0.map(|p| gap_at(&rects, p.y));
        if let Some(gap) = gap {
            let y = if gap == rects.len() {
                rects.last().map_or(list_top, egui::Rect::bottom)
            } else {
                rects[gap].top()
            };
            insertion_line(ui, x_range, y);
        }
        if pointer.1 || !pointer.2 {
            state.reorder = None;
            if let Some(gap) = gap {
                let to = target_of(from, gap);
                if to != from {
                    requests.push(Request::Command(Command::PlaceMove { from, to }));
                }
            }
        }
        ui.ctx().request_repaint();
    }
    if rows.is_empty() {
        ui.weak(t!("panel-drop-a-folder-here-to"));
    }
}

/// The Trash pill's colours for the share of its disk the trash takes
/// (SPEC.md *Trash pill*): `trash/low-*` under 1 %, `trash/mid-*` to 5 %,
/// `trash/high-*` over; low while the share is unknown.
fn trash_tint(scheme: &Scheme, share: Option<f32>) -> (egui::Color32, egui::Color32) {
    match share {
        Some(share) if share >= 0.05 => (scheme.trash_high_bg, scheme.trash_high_text),
        Some(share) if share >= 0.01 => (scheme.trash_mid_bg, scheme.trash_mid_text),
        _ => (scheme.trash_low_bg, scheme.trash_low_text),
    }
}

/// Opens the Edit… dialogue for a place through the request queue, so the
/// borrow of the list ends first.
fn state_edit_start(requests: &mut Vec<Request>, index: usize, place: &Place) {
    requests.push(Request::EditPlace {
        index,
        title: place.title.clone(),
        icon: place.icon.clone(),
    });
}

/// Begins editing a place; the shell calls this for `Request::EditPlace`.
pub fn begin_edit(state: &mut SidePanelState, index: usize, title: String, icon: String) {
    state.edit = Some(PlaceEdit {
        index,
        title,
        icon,
        focus: true,
    });
}

/// The Edit… dialogue: the title, the Phosphor icon picked from a grid,
/// OK and Cancel.
fn edit_dialog(
    ctx: &egui::Context,
    app: &App,
    state: &mut SidePanelState,
    requests: &mut Vec<Request>,
) {
    let Some(edit) = state.edit.as_mut() else {
        return;
    };
    if app.model().places.rows().get(edit.index).is_none() {
        state.edit = None;
        return;
    }
    let mut open = true;
    let mut done: Option<bool> = None;
    egui::Window::new(t!("panel-edit-place"))
        .id(egui::Id::new("edit-place"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(t!("panel-title"));
            let title = ui.text_edit_singleline(&mut edit.title);
            if edit.focus {
                title.request_focus();
                edit.focus = false;
            }
            ui.add_space(6.0);
            ui.label(t!("panel-icon"));
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (name, glyph) in icons::PICKABLE {
                            let selected = edit.icon == *name;
                            if ui
                                .add(egui::Button::selectable(selected, *glyph))
                                .on_hover_text(*name)
                                .clicked()
                            {
                                (*name).clone_into(&mut edit.icon);
                            }
                        }
                    });
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let enter = title.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(t!("ok")).clicked() || enter {
                    done = Some(true);
                }
                if ui.button(t!("cancel")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    done = Some(false);
                }
            });
        });
    if !open {
        done = Some(false);
    }
    if let Some(ok) = done {
        if ok {
            requests.push(Request::Command(Command::PlaceEdit {
                index: edit.index,
                title: edit.title.clone(),
                icon: edit.icon.clone(),
            }));
        }
        state.edit = None;
    }
}

/// The volumes of `section` as the panel lists them (SPEC.md *System
/// volumes*): the drives under This Machine and the mounted shares under
/// Network, never a system volume, each under the name that tells it from
/// the others listed with it.
fn panel_volumes(volumes: &[Volume], section: Section) -> Vec<Volume> {
    let mut listed: Vec<Volume> = volumes
        .iter()
        .filter(|v| (v.kind == VolumeKind::Network) == (section == Section::Network))
        .filter(|v| !v.system)
        .cloned()
        .collect();
    let names = Volume::names_among(&listed);
    for (volume, name) in listed.iter_mut().zip(names) {
        volume.name = name;
    }
    listed
}

/// A titled section (SPEC.md *Section headers*): the header with its caret
/// and small capitals, itself the row of the section's overview, then the
/// rows — drive cards under This Machine, network volumes and connections
/// under Network, accounts under Cloud — or the *Add…* row of an empty
/// section. Nothing is indented.
#[allow(clippy::too_many_arguments)]
fn titled_section(
    ui: &mut egui::Ui,
    app: &App,
    window: WindowId,
    pane: PaneId,
    panel: &SidePanel,
    section: Section,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
) {
    let folded = panel.folded.contains(&section);
    let overview = match section {
        Section::Machine => Virtual::Machine,
        Section::Network => Virtual::Network,
        Section::Cloud => Virtual::Cloud,
    }
    .location();
    section_header(
        ui, app, window, pane, section, folded, &overview, state, requests,
    );
    if folded {
        return;
    }
    let mut any = false;
    // The panel lists drives and never the system volumes, whatever the
    // settings and the hidden-files toggle say (SPEC.md *System volumes*).
    let volumes = panel_volumes(&app.model().volumes, section);
    let density = app.model().settings.density;
    let format_tool = app.model().format_tool;
    match section {
        Section::Machine => {
            for volume in &volumes {
                any = true;
                drive_card(ui, state, requests, pane, volume, density, format_tool);
            }
            for drive in &app.model().unmounted {
                any = true;
                unmounted_card(ui, state, requests, pane, drive, density);
            }
        }
        Section::Network => {
            for volume in &volumes {
                any = true;
                network_volume_row(ui, state, requests, pane, volume);
            }
        }
        Section::Cloud => {}
    }
    let rows: &[Entry] = match section {
        Section::Machine => &[],
        Section::Network => &app.model().network,
        Section::Cloud => &app.model().cloud,
    };
    for (index, entry) in rows.iter().enumerate() {
        any = true;
        provider_row(ui, app, state, requests, pane, section, index, entry);
    }
    if !any {
        add_row(ui, app, state, requests, section);
    }
}

/// The header of a titled section: 18 px of air, a `CARET_DOWN` at 60 %
/// (`CARET_RIGHT` when folded) that folds the section, and the title in
/// 11 px letter-spaced capitals, which opens the section's overview like a
/// row; 6 px of air below.
#[allow(clippy::too_many_arguments)]
fn section_header(
    ui: &mut egui::Ui,
    app: &App,
    window: WindowId,
    pane: PaneId,
    section: Section,
    folded: bool,
    overview: &Location,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
) {
    let metrics = theme::metrics(ui.ctx());
    let scheme = theme::scheme(ui);
    ui.add_space(SECTION_AIR_ABOVE);
    let (outer, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), SECTION_HEADER),
        egui::Sense::hover(),
    );
    let rect = inset(outer);
    // Salted with the window: every window draws its own header.
    let id = egui::Id::new(("side-section", window.0, section.name()));
    // The caret.
    let caret_rect = egui::Rect::from_center_size(
        egui::pos2(
            rect.left() + metrics.space_row_x + ICON / 2.0,
            rect.center().y,
        ),
        egui::vec2(ICON + 4.0, SECTION_HEADER),
    );
    let caret = ui.interact(caret_rect, id.with("caret"), egui::Sense::click());
    ui.painter().text(
        caret_rect.center(),
        egui::Align2::CENTER_CENTER,
        if folded {
            icons::TREE_CLOSED
        } else {
            icons::TREE_OPEN
        },
        egui::FontId::proportional(ICON),
        scheme.icon_default.gamma_multiply(0.6),
    );
    let fold_text = if folded {
        t!("panel-unfold-section", section = section.title())
    } else {
        t!("panel-fold-section", section = section.title())
    };
    caret.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, fold_text.clone())
    });
    if caret.on_hover_text(fold_text).clicked() {
        requests.push(Request::Command(Command::SidePanel {
            window,
            change: SidePanelChange::Fold {
                section,
                folded: !folded,
            },
        }));
    }
    // The title, the overview's row.
    let title_rect =
        egui::Rect::from_min_max(egui::pos2(caret_rect.right() + 6.0, rect.top()), rect.max);
    let title = ui.interact(title_rect, id, egui::Sense::click());
    if title.hovered() {
        ui.painter()
            .rect_filled(title_rect, metrics.corner_radius(), scheme.bg_subtle);
    }
    let caps = egui::WidgetText::from(
        egui::RichText::new(section.title().to_uppercase())
            .size(TEXT_CAPS)
            .color(scheme.text_secondary)
            .extra_letter_spacing(CAPS_SPACING),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        title_rect.width() - 2.0 * metrics.space_row_x,
        egui::TextStyle::Body,
    );
    let size = caps.size();
    ui.painter().galley(
        egui::pos2(
            title_rect.left() + metrics.space_row_x,
            title_rect.center().y - size.y / 2.0,
        ),
        caps,
        scheme.text_secondary,
    );
    state.row(&title, id, Some(overview.clone()));
    focus_ring(ui, state, id, title_rect);
    title
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, section.title()));
    if title.clicked() {
        state.take_focus(id);
        let new_tab = ui.input(|i| i.modifiers.command);
        open(requests, pane, overview.clone(), new_tab);
    }
    if title.middle_clicked() {
        state.take_focus(id);
        open(requests, pane, overview.clone(), true);
    }
    if title.secondary_clicked() {
        state.take_focus(id);
    }
    let title = title.on_hover_text(t!("panel-open-overview", section = section.title()));
    header_menu(
        &title,
        requests,
        pane,
        overview,
        &kinds_of(app, section),
        &suggested_kinds(app, section),
    );
    ui.add_space(SECTION_AIR_BELOW);
}

/// A drive card (SPEC.md *This Machine*): a `bg/subtle` card with 8 px
/// corners, 44 px tall in Comfortable — the drive's icon at the left, the
/// name on one line with the utilisation percentage at the right end of
/// the line, a 4 px usage bar under them coloured by how full the drive is
/// — and 26 px in Compact, one line: icon, name, bar, percentage. A
/// read-only drive shows a full bar in `text/placeholder` and no
/// percentage, the bar's tooltip and accessible description *Read-only*.
/// A removable drive carries the eject button at the card's right edge,
/// vertically centred and always visible, and the rest of the row ends
/// before it. A click opens the drive's root; Eject is in the context menu
/// of removable media too.
#[allow(clippy::too_many_lines)]
fn drive_card(
    ui: &mut egui::Ui,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    pane: PaneId,
    volume: &Volume,
    density: model::Density,
    format_tool: bool,
) {
    let metrics = theme::metrics(ui.ctx());
    let scheme = theme::scheme(ui);
    let compact = density == model::Density::Compact;
    let height = if compact {
        DRIVE_CARD_COMPACT
    } else {
        DRIVE_CARD
    };
    let (outer, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    ui.add_space(CARD_GAP);
    let rect = inset(outer);
    ui.painter()
        .rect_filled(rect, CARD_RADIUS, scheme.bg_subtle);
    // The eject button first, over the card and before the painter the
    // rest of the row draws with; the row's content ends before it.
    let mut right = rect.right() - metrics.space_row_x;
    let removable = volume.is_removable();
    let eject = removable.then(|| eject_button(ui, rect, right, &volume.name));
    if removable {
        right -= ICON + ICON_GAP;
    }
    let painter = ui.painter();
    let glyph_x = rect.left() + metrics.space_row_x;
    painter.text(
        egui::pos2(glyph_x + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        volume_icon(volume.kind),
        egui::FontId::proportional(ICON),
        scheme.icon_default,
    );
    let label_x = glyph_x + ICON + ICON_GAP;
    // A read-only drive shows no percentage: the bar says it all.
    let read_only = volume.read_only;
    let percent_text = if read_only {
        t!("panel-read-only")
    } else {
        percent(volume)
    };
    let percent_galley = painter.layout_no_wrap(
        percent_text.clone(),
        egui::FontId::proportional(TEXT_SECONDARY),
        scheme.text_secondary,
    );
    let percent_size = if read_only {
        egui::Vec2::ZERO
    } else {
        percent_galley.size()
    };
    // The room the percentage takes before the bar, in Compact.
    let percent_gap = if read_only { 0.0 } else { ICON_GAP };
    let fraction = volume.utilisation().unwrap_or(0.0);
    let bar;
    if compact {
        // One line: name, the bar, the percentage.
        let bar_width = 48.0;
        if !read_only {
            painter.galley(
                egui::pos2(
                    right - percent_size.x,
                    rect.center().y - percent_size.y / 2.0,
                ),
                percent_galley,
                scheme.text_secondary,
            );
        }
        bar = egui::Rect::from_min_size(
            egui::pos2(
                right - percent_size.x - percent_gap - bar_width,
                rect.center().y - BAR / 2.0,
            ),
            egui::vec2(bar_width, BAR),
        );
        if read_only {
            read_only_bar(ui, bar);
        } else {
            utilisation_bar(ui, bar, fraction);
        }
        let name = truncated(
            ui,
            &volume.name,
            TEXT_BODY,
            scheme.text_primary,
            bar.left() - ICON_GAP - label_x,
        );
        let size = name.size();
        ui.painter().galley(
            egui::pos2(label_x, rect.center().y - size.y / 2.0),
            name,
            scheme.text_primary,
        );
    } else {
        let line_y = rect.top() + 15.0;
        if !read_only {
            painter.galley(
                egui::pos2(right - percent_size.x, line_y - percent_size.y / 2.0),
                percent_galley,
                scheme.text_secondary,
            );
        }
        let name = truncated(
            ui,
            &volume.name,
            TEXT_BODY,
            scheme.text_primary,
            right - percent_size.x - percent_gap - label_x,
        );
        let size = name.size();
        ui.painter().galley(
            egui::pos2(label_x, line_y - size.y / 2.0),
            name,
            scheme.text_primary,
        );
        bar = egui::Rect::from_min_size(
            egui::pos2(label_x, rect.top() + 30.0),
            egui::vec2((right - label_x).max(0.0), BAR),
        );
        if read_only {
            read_only_bar(ui, bar);
        } else {
            utilisation_bar(ui, bar, fraction);
        }
    }
    if read_only {
        read_only_hint(ui, bar, &volume.mount_point);
    }
    let location = Location::new(
        vfs_local::PROVIDER_ID,
        platform::paths::from_path(&volume.mount_point),
    );
    let id = egui::Id::new(("side-volume", &volume.mount_point));
    state.row(&response, id, Some(location.clone()));
    // The ring follows the card's corners.
    if state.focused && state.focus == Some(id) {
        ui.painter().rect_stroke(
            rect,
            CARD_RADIUS,
            scheme.focus_ring(),
            egui::StrokeKind::Inside,
        );
    }
    let spoken = format!("{} · {percent_text}", volume.name);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken.clone()));
    if response.clicked() {
        state.take_focus(id);
        let new_tab = ui.input(|i| i.modifiers.command);
        open(requests, pane, location.clone(), new_tab);
    }
    if response.middle_clicked() {
        state.take_focus(id);
        open(requests, pane, location.clone(), true);
    }
    if response.secondary_clicked() {
        state.take_focus(id);
    }
    let mount_point = volume.mount_point.clone();
    if eject.is_some_and(|eject| eject.clicked()) {
        state.take_focus(id);
        requests.push(Request::Command(Command::Eject(mount_point.clone())));
    }
    let response = response.on_hover_text(volume_hint(volume));
    menus::card(&response, |ui| {
        if menus::item(ui, None, &t!("open-in-new-tab")).clicked() {
            open(requests, pane, location.clone(), true);
            ui.close();
        }
        menus::drive_items(ui, volume, format_tool, requests);
    });
}

/// The card of a plugged-in drive that is not mounted, after the drives
/// that are: the icon and the name of a [`drive_card`] in
/// `text/secondary`, its size where the percentage is, and *Not mounted*
/// in the place of the bar; in Compact the one line has *Not mounted* at
/// the right. A click, or Enter, mounts it through the system and opens it.
fn unmounted_card(
    ui: &mut egui::Ui,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    pane: PaneId,
    drive: &UnmountedVolume,
    density: model::Density,
) {
    let metrics = theme::metrics(ui.ctx());
    let scheme = theme::scheme(ui);
    let compact = density == model::Density::Compact;
    let height = if compact {
        DRIVE_CARD_COMPACT
    } else {
        DRIVE_CARD
    };
    let (outer, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    ui.add_space(CARD_GAP);
    let rect = inset(outer);
    let painter = ui.painter();
    painter.rect_filled(rect, CARD_RADIUS, scheme.bg_subtle);
    let glyph_x = rect.left() + metrics.space_row_x;
    let label_x = glyph_x + ICON + ICON_GAP;
    let right = rect.right() - metrics.space_row_x;
    painter.text(
        egui::pos2(glyph_x + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        volume_icon(drive.kind),
        egui::FontId::proportional(ICON),
        scheme.icon_default,
    );
    let not_mounted = t!("panel-not-mounted");
    let small = egui::FontId::proportional(TEXT_SECONDARY);
    let (line_y, at_the_right) = if compact {
        (rect.center().y, not_mounted.clone())
    } else {
        painter.text(
            egui::pos2(label_x, rect.top() + 32.0),
            egui::Align2::LEFT_CENTER,
            &not_mounted,
            small.clone(),
            scheme.text_secondary,
        );
        (
            rect.top() + 15.0,
            drive.size.map_or_default(|size| format::size(Some(size))),
        )
    };
    let taken = painter.text(
        egui::pos2(right, line_y),
        egui::Align2::RIGHT_CENTER,
        at_the_right,
        small,
        scheme.text_secondary,
    );
    let name = truncated(
        ui,
        &drive.name,
        TEXT_BODY,
        scheme.text_secondary,
        taken.left() - ICON_GAP - label_x,
    );
    let size = name.size();
    ui.painter().galley(
        egui::pos2(label_x, line_y - size.y / 2.0),
        name,
        scheme.text_secondary,
    );
    let id = egui::Id::new(("side-unmounted", &drive.device));
    state.row(&response, id, None);
    if let Some(row) = state.rows.last_mut() {
        row.device = Some(drive.device.clone());
    }
    if state.focused && state.focus == Some(id) {
        ui.painter().rect_stroke(
            rect,
            CARD_RADIUS,
            scheme.focus_ring(),
            egui::StrokeKind::Inside,
        );
    }
    let spoken = format!("{} · {not_mounted}", drive.name);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken.clone()));
    if response.clicked() || response.secondary_clicked() {
        state.take_focus(id);
    }
    if response.clicked() {
        mount(requests, pane, drive.device.clone());
    }
    let response = response.on_hover_text(format!(
        "{} · {}\n{}",
        drive.device,
        drive.fs_type,
        t!("panel-mount-hint")
    ));
    menus::card(&response, |ui| {
        if menus::item(ui, None, &t!("panel-mount")).clicked() {
            mount(requests, pane, drive.device.clone());
            ui.close();
        }
    });
}

/// The hover zone of a read-only drive's bar, a little taller than the 4 px
/// bar: the tooltip *Read-only*, which is also the zone's accessible name
/// and description (SPEC.md *Accessibility*).
fn read_only_hint(ui: &mut egui::Ui, bar: egui::Rect, mount_point: &Path) {
    let zone = bar.expand2(egui::vec2(0.0, (READ_ONLY_HIT - BAR) / 2.0));
    let response = ui.interact(
        zone,
        egui::Id::new(("side-read-only", mount_point)),
        egui::Sense::hover(),
    );
    let text = t!("panel-read-only");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, text.clone())
    });
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_description(text.clone());
    });
    response.on_hover_text(text);
}

/// The eject button of a removable drive's card: `EJECT` at the card's
/// right edge (`right` is where the row's content ends), vertically
/// centred, always visible; `bg/control` while hovered. Named *Eject
/// <drive>* for the tooltip and the screen reader.
fn eject_button(ui: &mut egui::Ui, card: egui::Rect, right: f32, name: &str) -> egui::Response {
    let scheme = theme::scheme(ui);
    let rect = egui::Rect::from_center_size(
        egui::pos2(right - ICON / 2.0, card.center().y),
        egui::vec2(EJECT_HIT, EJECT_HIT),
    );
    let response = ui.interact(
        rect,
        egui::Id::new(("side-eject", name)),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            scheme.bg_control,
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::EJECT,
        egui::FontId::proportional(ICON),
        scheme.icon_default,
    );
    let label = t!("panel-eject", name = name);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.clone()));
    response.on_hover_text(label)
}

/// The hover text of a drive: mount point, file system, free of total;
/// without the last where the system does not say it.
fn volume_hint(volume: &Volume) -> String {
    if volume.total.is_none() {
        return format!("{}\n{}", volume.mount_point.display(), volume.fs_type);
    }
    format!(
        "{}\n{} · {} free of {}",
        volume.mount_point.display(),
        volume.fs_type,
        format::size(volume.free),
        format::size(volume.total)
    )
}

/// A mounted network file system under Network: a row with the network
/// icon, the share's name and its utilisation percentage at the right,
/// where the system says it. *Disconnect* is in the context menu of a share
/// the system can let go of.
fn network_volume_row(
    ui: &mut egui::Ui,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    pane: PaneId,
    volume: &Volume,
) {
    let location = Location::new(
        vfs_local::PROVIDER_ID,
        platform::paths::from_path(&volume.mount_point),
    );
    let id = egui::Id::new(("side-volume", &volume.mount_point));
    let right = if volume.total.is_some() {
        Right::Text(percent(volume))
    } else {
        Right::Nothing
    };
    let content = RowContent {
        glyph: volume_icon(volume.kind),
        label: &volume.name,
        right,
    };
    let mount_point = volume.mount_point.clone();
    let connected = volume.can_disconnect();
    let mut extra = |ui: &mut egui::Ui, requests: &mut Vec<Request>| {
        if connected {
            menus::divider(ui);
            if menus::item(ui, Some(icons::UNLINKED), &t!("panel-disconnect")).clicked() {
                requests.push(Request::Command(Command::Eject(mount_point.clone())));
                ui.close();
            }
        }
    };
    location_row(
        ui,
        state,
        requests,
        pane,
        id,
        &content,
        egui::Sense::click(),
        &location,
        &mut extra,
    )
    .on_hover_text(volume_hint(volume));
}

/// The *Add…* row of an empty section (`PLUS_CIRCLE`): how connections and
/// accounts are created. With one kind of connection in the section it
/// opens that kind's dialogue, with several it offers one entry per kind,
/// and without any it says what would create them.
/// Where a plugin that is not there would add a kind of connection, the
/// row lists the kinds: those of the loaded plugins, then the suggested
/// ones, each with the size of its plugin.
fn add_row(
    ui: &mut egui::Ui,
    app: &App,
    state: &mut PanelRows,
    requests: &mut Vec<Request>,
    section: Section,
) {
    let id = egui::Id::new(("side-add", section.name()));
    let kinds = kinds_of(app, section);
    let suggested = suggested_kinds(app, section);
    let label = if kinds.len() == 1 && suggested.is_empty() {
        t!("panel-add-connection")
    } else {
        t!("panel-add")
    };
    let content = RowContent {
        glyph: icons::ADD,
        label: &label,
        right: Right::Nothing,
    };
    let response = row_widget(ui, &content, egui::Sense::click());
    state.row(&response, id, None);
    focus_ring(ui, state, id, inset(response.rect));
    // One loaded kind and nothing suggested opens its dialogue at once;
    // anything else is a list to choose from. A suggested kind is never
    // chosen by the click on *Add…* itself: choosing it installs.
    if kinds.len() > 1 || !suggested.is_empty() {
        menus::card_under(&response, |ui| {
            add_items(ui, requests, &kinds, &suggested);
        });
    }
    if response.clicked() {
        state.take_focus(id);
        match kinds.as_slice() {
            _ if !suggested.is_empty() => {}
            [one] => requests.push(one.request()),
            [] => {
                let text = match section {
                    Section::Machine => "Drives appear here as the system mounts them.",
                    Section::Network | Section::Cloud => {
                        "Accounts are created by a cloud provider plugin; none is installed."
                    }
                };
                requests.push(Request::Toast(Level::Info, text.to_owned()));
            }
            _ => {}
        }
    }
}

/// The sections drawn, in display order. Cloud is absent while no cloud
/// provider plugin is loaded and none is suggested: it shows, with
/// *Add…*, while the registry offers one (SPEC.md *Cloud*,
/// specs/plugin-distribution.md §8).
#[must_use]
pub fn sections_shown(app: &App) -> Vec<Section> {
    Section::ALL
        .into_iter()
        .filter(|section| {
            *section != Section::Cloud
                || !app.model().cloud_providers.is_empty()
                || !suggested_kinds(app, Section::Cloud).is_empty()
        })
        .collect()
}

/// The folded sections of a window, for tests.
#[must_use]
pub fn folded(app: &App, window: WindowId) -> BTreeSet<Section> {
    app.model()
        .window(window)
        .map_or_default(|w| w.side_panel.folded.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connector that reacts as the worked example of `ext::connection`
    /// does: it settles the port of a host it recognises and says so, and
    /// takes a port typed onto the host into the port field.
    struct Reacting;

    #[ext::async_trait]
    impl Connector for Reacting {
        fn provider(&self) -> ProviderId {
            ProviderId("reacting")
        }
        fn schema(&self) -> ext::ConnectionSchema {
            let text =
                |key, default: &str| Field::text(key, ext::Text(key), default.to_owned(), "");
            ext::ConnectionSchema {
                title: ext::Text("reacting"),
                fields: vec![
                    text("host", ""),
                    text("port", "22"),
                    Field::secret("token", ext::Text("token")),
                ],
            }
        }
        fn update(&self, _connections: Vec<ext::Connection>) {}
        async fn connect(&self, _name: &str) -> Result<(), types::Error> {
            Ok(())
        }
        fn disconnect(&self, _name: &str) {}
        fn is_connected(&self, _name: &str) -> bool {
            false
        }
        fn react(&self, form: &ConnectionForm<'_>) -> ext::ConnectionReaction {
            assert!(
                !form.values.contains_key("token"),
                "a secret reached a reaction"
            );
            let mut reaction = ext::ConnectionReaction::default();
            let host = form.get("host");
            if let Some((name, port)) = host.split_once(':').filter(|_| form.settled) {
                reaction.rewrite.push(("host", name.to_owned()));
                reaction.rewrite.push(("port", port.to_owned()));
            } else if host.ends_with(".example.org") {
                reaction.fill.push(("port", "8443".to_owned()));
                reaction.fill.push(("token", "never".to_owned()));
                reaction.notes.push(("host", "Example Cloud".to_owned()));
            }
            reaction
        }
    }

    fn value<'a>(dialog: &'a ConnectionDialog, key: &str) -> &'a str {
        dialog
            .values
            .iter()
            .find(|(field, _)| field.key == key)
            .map_or("", |(_, value)| value.as_str())
    }

    fn type_into(dialog: &mut ConnectionDialog, key: &'static str, text: &str) {
        for (field, value) in &mut dialog.values {
            if field.key == key {
                text.clone_into(value);
            }
        }
        dialog.edited(&Reacting, key, true);
    }

    #[test]
    fn the_connection_dialogue_fills_what_the_user_has_not_typed_and_shows_the_note() {
        let mut dialog = ConnectionDialog::open(&Reacting);
        assert_eq!(value(&dialog, "port"), "22");
        assert_eq!(dialog.note("host"), None);
        type_into(&mut dialog, "host", "eu.example.org");
        assert_eq!(value(&dialog, "port"), "8443");
        assert_eq!(dialog.note("host"), Some("Example Cloud"));
        assert_eq!(value(&dialog, "token"), "", "a reaction set a secret");
        // A filled field stays open to the next reaction, and the note goes
        // with what it described.
        type_into(&mut dialog, "host", "elsewhere.test");
        assert_eq!(value(&dialog, "port"), "8443");
        assert_eq!(dialog.note("host"), None);
    }

    #[test]
    fn the_connection_dialogue_never_overwrites_a_value_typed_by_hand() {
        let mut dialog = ConnectionDialog::open(&Reacting);
        type_into(&mut dialog, "port", "2222");
        type_into(&mut dialog, "host", "eu.example.org");
        assert_eq!(value(&dialog, "port"), "2222");
        assert_eq!(dialog.note("host"), Some("Example Cloud"));
    }

    #[test]
    fn the_connection_dialogue_takes_rewritten_input_into_its_fields() {
        let mut dialog = ConnectionDialog::open(&Reacting);
        type_into(&mut dialog, "port", "2222");
        type_into(&mut dialog, "host", "eu.example.org:9000");
        assert_eq!(value(&dialog, "host"), "eu.example.org");
        assert_eq!(value(&dialog, "port"), "9000");
        // Half-typed input is left where the cursor is, and taken when the
        // dialogue saves.
        for (field, value) in &mut dialog.values {
            if field.key == "host" {
                "eu.example.org:70".clone_into(value);
            }
        }
        dialog.edited(&Reacting, "host", false);
        assert_eq!(value(&dialog, "host"), "eu.example.org:70");
        assert_eq!(value(&dialog, "port"), "9000");
        dialog.settle(&Reacting);
        assert_eq!(value(&dialog, "host"), "eu.example.org");
        assert_eq!(value(&dialog, "port"), "70");
        // What was rewritten is the user's own input: a later fill leaves it.
        type_into(&mut dialog, "host", "us.example.org");
        assert_eq!(value(&dialog, "port"), "70");
    }

    /// The dialogue takes every kind of field that holds a value, as text;
    /// a choice by its option.
    #[test]
    fn the_connection_dialogue_takes_every_kind_of_field_as_text() {
        struct Every;
        #[ext::async_trait]
        impl Connector for Every {
            fn provider(&self) -> ProviderId {
                ProviderId("every")
            }
            fn schema(&self) -> ext::ConnectionSchema {
                let two = || vec!["a".to_owned(), "b".to_owned()];
                ext::ConnectionSchema {
                    title: ext::Text("every"),
                    fields: vec![
                        Field::section(Some("Left out".to_owned()), true),
                        Field::text("text", "Text", "words", "a hint"),
                        Field::integer("number", "Number", 5, 1, 10),
                        Field::check("check", "Check", true),
                        Field::choice("choice", "Choice", two(), 1),
                        Field::segmented("side", "Side", two(), 7),
                        Field::secret("secret", "Secret"),
                        Field::disclosure("more", "Left out", "", true),
                        Field::folder("folder", "Folder", "/srv"),
                        Field::file("file", "File", "/srv/key", Vec::new()).required(),
                        Field::preview_here(),
                    ],
                }
            }
            fn update(&self, _connections: Vec<ext::Connection>) {}
            async fn connect(&self, _name: &str) -> Result<(), types::Error> {
                Ok(())
            }
            fn disconnect(&self, _name: &str) {}
            fn is_connected(&self, _name: &str) -> bool {
                false
            }
        }
        let mut dialog = ConnectionDialog::open(&Every);
        "mine".clone_into(&mut dialog.name);
        let held: Vec<(&str, &str)> = dialog
            .values
            .iter()
            .map(|(field, value)| (field.key, value.as_str()))
            .collect();
        assert_eq!(
            held,
            [
                ("text", "words"),
                ("number", "5"),
                ("check", "true"),
                ("choice", "b"),
                // Past the options: the first.
                ("side", "a"),
                ("secret", ""),
                ("folder", "/srv"),
                ("file", "/srv/key"),
            ]
        );
        assert!(dialog.command(&[]).is_ok());
        let set = |dialog: &mut ConnectionDialog, key: &str, text: &str| {
            for (field, value) in &mut dialog.values {
                if field.key == key {
                    text.clone_into(value);
                }
            }
        };
        set(&mut dialog, "number", "11");
        assert!(dialog.command(&[]).is_err(), "out of its bounds");
        set(&mut dialog, "number", "10");
        set(&mut dialog, "file", " ");
        assert!(dialog.command(&[]).is_err(), "required");
    }

    /// A run of the model's, as the application leaves it.
    fn run(request: u64, state: model::ConnectionTestState) -> model::ConnectionTestRun {
        model::ConnectionTestRun {
            request,
            job: None,
            state,
        }
    }

    fn result(good: bool) -> ext::ConnectionTest {
        ext::ConnectionTest {
            checks: vec![ext::ConnectionCheck {
                label: "The host is reachable".to_owned(),
                outcome: if good {
                    ext::CheckOutcome::Passed
                } else {
                    ext::CheckOutcome::Failed
                },
                detail: String::new(),
            }],
            good,
        }
    }

    fn request_of(dialog: &ConnectionDialog) -> u64 {
        match dialog.test {
            TestPhase::Running { request, .. } => request,
            _ => panic!("no test is running: {:?}", dialog.test),
        }
    }

    /// specs/s3-connection.md 3.1 and 3.4: the test runs on what is in the
    /// form, the secret included, and OK saves only when it is good.
    #[test]
    fn ok_saves_after_a_good_test_and_holds_after_one_that_is_not_good() {
        let mut dialog = ConnectionDialog::open(&Reacting);
        assert!(!dialog.has_test(), "a connector without checks has no test");
        dialog.checks = vec!["The host is reachable".to_owned()];
        assert!(dialog.has_test());
        type_into(&mut dialog, "host", "eu.example.org");
        type_into(&mut dialog, "token", "s3cret");
        let Command::TestConnection {
            name,
            values,
            request,
            ..
        } = dialog.begin_test(true)
        else {
            panic!("not a test");
        };
        assert_eq!(name, None, "Add connection tests no saved connection");
        assert!(values.contains(&("token".to_owned(), "s3cret".to_owned())));
        assert_eq!(request_of(&dialog), request);

        // Another run's result, and this one while it runs, change nothing.
        let done = model::ConnectionTestState::Done;
        assert!(!dialog.take_test(Some(&run(request + 1, done(result(true))))));
        assert!(!dialog.take_test(Some(&run(request, model::ConnectionTestState::Running))));
        assert_eq!(request_of(&dialog), request);

        // Not good: the save is held for the user's choice.
        assert!(!dialog.take_test(Some(&run(request, done(result(false))))));
        assert!(matches!(dialog.test, TestPhase::Done { held: true, .. }));

        // Good: OK saves.
        let Command::TestConnection { request, .. } = dialog.begin_test(true) else {
            panic!("not a test");
        };
        assert!(dialog.take_test(Some(&run(request, done(result(true))))));
        assert!(matches!(dialog.test, TestPhase::Done { held: false, .. }));

        // The Test button never saves, good or not.
        let Command::TestConnection { request, .. } = dialog.begin_test(false) else {
            panic!("not a test");
        };
        assert!(!dialog.take_test(Some(&run(request, done(result(true))))));
        let Command::TestConnection { request, .. } = dialog.begin_test(false) else {
            panic!("not a test");
        };
        assert!(!dialog.take_test(Some(&run(request, done(result(false))))));
        assert!(matches!(dialog.test, TestPhase::Done { held: false, .. }));
    }

    #[test]
    fn a_cancelled_or_outdated_test_leaves_the_form_as_it_was() {
        let mut dialog = ConnectionDialog::open(&Reacting);
        let Command::TestConnection { request, .. } = dialog.begin_test(true) else {
            panic!("not a test");
        };
        assert!(!dialog.take_test(Some(&run(request, model::ConnectionTestState::Cancelled))));
        assert_eq!(dialog.test, TestPhase::Idle);
        // An edit ends a running test and forgets a result.
        let _ = dialog.begin_test(false);
        assert!(dialog.forget_test());
        assert_eq!(dialog.test, TestPhase::Idle);
        assert!(!dialog.forget_test());
    }

    /// In *Edit…* the test names the saved connection, whose keychain
    /// secret stands for the field left empty.
    #[test]
    fn the_edit_dialogue_tests_the_saved_connection_with_its_secret_left_out() {
        let entry = model::ConnectionEntry {
            provider: "reacting".to_owned(),
            name: "work".to_owned(),
            settings: BTreeMap::from([("host".to_owned(), "eu.example.org".to_owned())]),
        };
        let mut dialog = ConnectionDialog::edit(&Reacting, &entry);
        let Command::TestConnection { name, values, .. } = dialog.begin_test(false) else {
            panic!("not a test");
        };
        assert_eq!(name.as_deref(), Some("work"));
        assert!(values.iter().all(|(key, _)| key != "token"), "{values:?}");
    }

    #[test]
    fn a_saved_value_counts_as_typed_in_the_edit_dialogue() {
        let entry = model::ConnectionEntry {
            provider: "reacting".to_owned(),
            name: "work".to_owned(),
            settings: BTreeMap::from([
                ("host".to_owned(), "eu.example.org".to_owned()),
                ("port".to_owned(), "2222".to_owned()),
            ]),
        };
        let dialog = ConnectionDialog::edit(&Reacting, &entry);
        assert_eq!(value(&dialog, "port"), "2222");
        assert_eq!(dialog.note("host"), Some("Example Cloud"));
    }

    #[test]
    fn gaps_and_targets_follow_the_pointer() {
        let rects: Vec<egui::Rect> = (0..3)
            .map(|i| {
                egui::Rect::from_min_size(egui::pos2(0.0, i as f32 * 20.0), egui::vec2(100.0, 20.0))
            })
            .collect();
        assert_eq!(gap_at(&rects, 5.0), 0);
        assert_eq!(gap_at(&rects, 15.0), 1);
        assert_eq!(gap_at(&rects, 45.0), 2);
        assert_eq!(gap_at(&rects, 99.0), 3);
        assert_eq!(target_of(0, 3), 2, "the first row dropped at the end");
        assert_eq!(target_of(2, 0), 0, "the last row dropped at the top");
        assert_eq!(target_of(1, 1), 1, "dropped where it is");
        assert_eq!(target_of(1, 2), 1, "dropped right after itself");
    }
}
