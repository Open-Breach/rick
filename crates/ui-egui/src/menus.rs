//! Menus: the burger menu and the context menu built from the action
//! registry. A card that would be taller than the window has room for is
//! as tall as fits and its entries scroll ([`context_popup`], SPEC.md *A
//! menu that does not fit*).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use app::{App, Command};
use ext::t;
use ext::{Action, ActionCtx, ActionGroup, ActionId, Availability, Invocation, MenuPlace, Text};
use types::{Entry, EntryId};

use egui::Align;
use egui::containers::menu::{MenuConfig, MenuState, SubMenu};

use crate::icons;
use crate::keys::{Intent, KeyMap};
use crate::shell::{PaneCx, Request};
use crate::theme::{self, ICON, Scheme, TEXT_BODY, TEXT_SECONDARY};
use crate::widgets;

/// The application menu's least width (SPEC.md *Menu*); the card grows
/// when an entry needs more.
pub const APP_MENU_WIDTH: f32 = 280.0;
/// The gap between the menu button and the card that opens under it.
const APP_MENU_GAP: f32 = 6.0;
/// The padding of the application menu's card inside its 1 px border, so
/// that an entry starts 7 px from the card's edge.
const APP_MENU_PAD: f32 = 6.0;
/// The least content width of a submenu of the application menu.
const SUBMENU_WIDTH: f32 = 200.0;
/// How far a menu card stays from the window's top and bottom edges
/// (SPEC.md *A menu that does not fit*).
pub const CLEAR: f32 = 8.0;

/// The window being drawn, inside the frame Rick draws around it.
#[derive(Clone, Copy)]
struct Window(egui::Rect);

fn window_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::new(("menu-window", ctx.viewport_id()))
}

/// Tells the menus where the window is whose content is drawn next: the
/// rectangle inside Rick's own window frame, whose edges the cards keep
/// clear of. The shell calls it for every window, every frame.
pub fn set_window(ctx: &egui::Context, window: egui::Rect) {
    let id = window_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, Window(window)));
}

/// The room a menu card has: the window less [`CLEAR`] at its top and at
/// its bottom.
fn room(ctx: &egui::Context) -> egui::Rect {
    let id = window_id(ctx);
    ctx.data(|d| d.get_temp::<Window>(id))
        .map_or_else(|| ctx.content_rect(), |window| window.0)
        .shrink2(egui::vec2(0.0, CLEAR))
}

/// The top a card `height` tall gets when it is held within `within`, the
/// way egui holds an area on the screen: moved up from beyond the bottom
/// edge, then down from beyond the top one.
fn held(top: f32, height: f32, within: egui::Rangef) -> f32 {
    let over = (height - within.span()).max(0.0);
    top.min(within.max + over - height).max(within.min - over)
}

/// How far the anchor of a card has to move, down when positive, for the
/// card to lie within its [`room`]. `placed` is where egui puts the card
/// by its anchor, before it holds it on the screen: a card egui would
/// leave within 8 px of the window's edge, or push against it, ends 8 px
/// clear of it instead. Where the card is placed does not change
/// otherwise.
fn lift(ctx: &egui::Context, placed: egui::Rect) -> f32 {
    let on_screen = held(placed.top(), placed.height(), ctx.content_rect().y_range());
    held(on_screen, placed.height(), room(ctx).y_range()) - placed.top()
}

/// An entry the keyboard can be on, as it was drawn.
#[derive(Clone, Copy)]
struct Line {
    id: egui::Id,
    /// The card it is on.
    card: egui::Id,
    /// The submenu it opens.
    opens: Option<egui::Id>,
    /// Whether what it folds away in place is unfolded, for an entry that
    /// has such a thing.
    unfolded: Option<bool>,
    /// The pointer is over it.
    hovered: bool,
}

/// The entry the keyboard asked to fold or to unfold.
#[derive(Clone, Copy)]
struct Folding(egui::Id);

/// The entries of the menu that is open, in the order they were drawn: a
/// submenu's stand after the row that opens it. They are those of one
/// pass, the one in which the first was drawn.
#[derive(Clone, Default)]
struct Lines {
    pass: u64,
    lines: Vec<Line>,
}

/// The context menu the keyboard asked for in a tab, until it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAt {
    /// The folder's.
    Folder,
    /// The selection's, on the row of this entry of it.
    Row {
        /// The entry.
        id: EntryId,
        /// How many more frames it is scrolled to before the menu is given
        /// up.
        tries: u8,
    },
}

/// The card whose first entry takes the keyboard once it is drawn.
#[derive(Clone, Copy)]
struct Entering(egui::Id);

/// A context menu the keyboard opened, and where: there is no pointer to
/// open it at.
#[derive(Clone, Copy)]
struct Keyed {
    popup: egui::Id,
    at: egui::Pos2,
}

fn lines_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::new(("menu-lines", ctx.viewport_id()))
}

/// Notes an entry of a menu for the keyboard, which moves between those
/// that can be used.
pub(crate) fn line(ui: &egui::Ui, entry: &egui::Response) {
    note(ui, entry, entry.hovered(), None, None);
}

/// [`line`] for an entry with rows folded away under it, `unfolded` or
/// not: Right unfolds them and Left folds them. The keyboard goes on from
/// it while `on` it, which the pointer is on the caret in the entry too.
/// Returns whether the keyboard asked for either.
pub(crate) fn folding_line(
    ui: &egui::Ui,
    entry: &egui::Response,
    on: bool,
    unfolded: bool,
) -> bool {
    note(ui, entry, on, None, Some(unfolded));
    let id = lines_id(ui.ctx());
    ui.data_mut(|d| {
        let asked = d
            .get_temp::<Folding>(id)
            .is_some_and(|asked| asked.0 == entry.id);
        if asked {
            d.remove::<Folding>(id);
        }
        asked
    })
}

fn note(
    ui: &egui::Ui,
    entry: &egui::Response,
    hovered: bool,
    opens: Option<egui::Id>,
    unfolded: Option<bool>,
) {
    if !entry.enabled() {
        return;
    }
    let ctx = ui.ctx();
    let line = Line {
        id: entry.id,
        card: egui::containers::menu::find_menu_root(ui).id,
        opens,
        unfolded,
        hovered,
    };
    let pass = ctx.cumulative_pass_nr();
    let id = lines_id(ctx);
    ctx.data_mut(|d| {
        let lines = d.get_temp_mut_or_default::<Lines>(id);
        if lines.pass != pass {
            lines.pass = pass;
            lines.lines.clear();
        }
        lines.lines.push(line);
    });
}

/// How far into a row, or into the empty space, the keyboard's context
/// menu opens.
const KEYED_IN: f32 = 24.0;

/// Opens the context menu of `response` for the keyboard, its first entry
/// with the focus: under a row, `inside` the empty space of a folder.
/// [`context_popup`] shows it from then on.
pub(crate) fn open_for_keyboard(response: &egui::Response, inside: bool) {
    let ctx = &response.ctx;
    let shown = response.interact_rect;
    let at = if inside {
        shown.left_top() + egui::vec2(KEYED_IN, KEYED_IN)
    } else {
        shown.left_bottom() + egui::vec2(KEYED_IN, 0.0)
    };
    let popup = egui::Popup::default_response_id(response);
    egui::Popup::open_id(ctx, popup);
    let id = lines_id(ctx);
    ctx.data_mut(|d| {
        d.insert_temp(id, Keyed { popup, at });
        d.insert_temp(id, Entering(popup));
    });
}

/// The keys of an open menu: Up and Down go through the entries of a card
/// and around its ends, Home and End to them, Right and Enter open a
/// submenu, Left goes back to its row; an entry that folds rows away
/// under it unfolds them with Right and folds them with Left
/// ([`folding_line`]). Enter on another entry is egui's
/// click on the widget with the focus, and Escape closes the menu.
pub(crate) fn keys(ctx: &egui::Context) {
    use egui::Key;
    let id = lines_id(ctx);
    // Of the frame before: a menu that is none of these cards has no keys
    // here.
    let pass = ctx.cumulative_pass_nr();
    let lines = ctx
        .data(|d| d.get_temp::<Lines>(id))
        .filter(|lines| lines.pass + 1 >= pass)
        .unwrap_or_default()
        .lines;
    if let Some(Entering(card)) = ctx.data(|d| d.get_temp(id)) {
        if let Some(first) = lines.iter().find(|line| line.card == card) {
            ctx.data_mut(|d| d.remove::<Entering>(id));
            crate::focus::take(ctx, first.id);
            hold_open(ctx, &lines, card);
        } else if lines.iter().any(|line| line.opens == Some(card)) {
            hold_open(ctx, &lines, card);
        }
        return;
    }
    let focus = ctx.memory(egui::Memory::focused);
    let focused = lines.iter().find(|line| Some(line.id) == focus);
    // The pointer takes over once it moves.
    if focused.is_some() && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
        crate::focus::release(ctx);
        return;
    }
    let marked = focused.or_else(|| lines.iter().rfind(|line| line.hovered));
    let Some(on) = marked.or(lines.first()).copied() else {
        return;
    };
    if focused.is_some() {
        hold_open(ctx, &lines, on.card);
        crate::focus::hold(ctx);
    }
    let pressed = |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
    if marked.is_some()
        && let Some(unfolded) = on.unfolded
        && pressed(if unfolded {
            Key::ArrowLeft
        } else {
            Key::ArrowRight
        })
    {
        ctx.data_mut(|d| d.insert_temp(id, Folding(on.id)));
        ctx.request_repaint();
        return;
    }
    // Enter on a submenu's row would only open it, or close it again.
    let enter =
        focused.is_some() && on.opens.is_some() && (pressed(Key::Enter) || pressed(Key::Space));
    if pressed(Key::ArrowRight) || enter {
        if let Some(submenu) = on.opens.filter(|_| marked.is_some()) {
            ctx.data_mut(|d| d.insert_temp(id, Entering(submenu)));
            hold_open(ctx, &lines, submenu);
            ctx.request_repaint();
        }
        return;
    }
    if pressed(Key::ArrowLeft) {
        if let Some(row) = lines.iter().find(|line| line.opens == Some(on.card)) {
            MenuState::from_id(ctx, row.card, |menu| menu.open_item = None);
            crate::focus::take(ctx, row.id);
        }
        return;
    }
    let card: Vec<egui::Id> = lines
        .iter()
        .filter(|line| line.card == on.card)
        .map(|line| line.id)
        .collect();
    let at = marked.and_then(|on| card.iter().position(|id| *id == on.id));
    let last = card.len().saturating_sub(1);
    let to = if pressed(Key::ArrowDown) {
        at.map_or(0, |at| if at == last { 0 } else { at + 1 })
    } else if pressed(Key::ArrowUp) {
        at.map_or(last, |at| at.checked_sub(1).unwrap_or(last))
    } else if pressed(Key::Home) {
        0
    } else if pressed(Key::End) {
        last
    } else {
        return;
    };
    MenuState::from_id(ctx, on.card, |menu| menu.open_item = None);
    if let Some(entry) = card.get(to) {
        crate::focus::take(ctx, *entry);
    }
}

/// Keeps the submenu `card` open, and those it hangs on: egui closes one
/// while the pointer rests on another entry of the menu, which it does
/// where the pointer opened the menu and the keyboard went on.
fn hold_open(ctx: &egui::Context, lines: &[Line], card: egui::Id) {
    let mut card = card;
    // One step for each menu on the way up; never more than there are
    // entries.
    for _ in lines {
        let Some(row) = lines.iter().find(|line| line.opens == Some(card)) else {
            return;
        };
        // Marked as shown, or egui takes it for one that has gone.
        MenuState::mark_shown(ctx, card);
        MenuState::from_id(ctx, row.card, |menu| menu.open_item = Some(card));
        card = row.card;
    }
}

/// A menu's popup, kept in the window (SPEC.md *A menu that does not
/// fit*): its card stays [`CLEAR`] from the window's top and bottom
/// edges. `gap` is the popup's own. The entries go in [`scrolling`], which
/// keeps the card no taller than that room.
fn fitted<'a>(ctx: &egui::Context, popup: egui::Popup<'a>, gap: f32) -> egui::Popup<'a> {
    // Its first frame only measures it, and has to remember where the
    // pointer was; from the second on the size is known.
    if ctx.read_response(popup.get_id()).is_none() {
        return popup;
    }
    let (Some(size), Some(anchor)) = (popup.get_expected_size(), popup.get_anchor_rect()) else {
        return popup;
    };
    let align = popup.get_best_align();
    let lift = lift(ctx, align.align_rect(&anchor, size, gap));
    if lift.abs() < 0.5 {
        return popup;
    }
    popup
        .anchor(anchor.translate(egui::vec2(0.0, lift)))
        .align(align)
        .align_alternatives(&[])
}

/// The popup of a context menu on `response`: the card of [`menu_style`],
/// kept in the window. Its content is [`context_menu`].
pub fn context_popup(response: &egui::Response) -> egui::Popup<'_> {
    let ctx = &response.ctx;
    let mut popup = egui::Popup::context_menu(response).style(menu_style);
    let id = lines_id(ctx);
    if response.secondary_clicked() {
        ctx.data_mut(|d| {
            d.remove::<Keyed>(id);
            d.remove::<Entering>(id);
        });
    } else if let Some(keyed) = ctx.data(|d| d.get_temp::<Keyed>(id))
        && keyed.popup == popup.get_id()
    {
        popup = popup.at_position(keyed.at);
    }
    fitted(ctx, popup, 0.0)
}

/// The menu card on a right-click of `response`, for a menu that is not
/// built from a pane's selection: a row, a section header or a drive card
/// of the side panel, a row of an overview. It is the card of the file
/// list's context menu (SPEC.md *Context menu*) — at least 260 px wide,
/// its entries 30 px high with an icon slot before the label, its groups
/// set apart by hairlines — kept in the window and scrolling where it does not fit.
/// `entries` adds them with [`item`], [`greyed_item`], [`check_item`],
/// [`item_of`] and [`divider`].
pub fn card(response: &egui::Response, entries: impl FnOnce(&mut egui::Ui)) {
    context_popup(response).show(|ui| card_contents(ui, entries));
}

/// What stands in a [`card`]: `entries` at the width they need, scrolling
/// where they are more than the window has room for. For a menu that is
/// opened by something else than [`card`] and [`card_under`] — a menu
/// button — and styled with [`menu_style`].
pub fn card_contents(ui: &mut egui::Ui, entries: impl FnOnce(&mut egui::Ui)) {
    scrolling(ui, |ui| as_wide_as_needed(ui, CONTEXT.least, entries));
}

/// [`card`] hanging under `button`, which opens it with a click.
pub fn card_under(button: &egui::Response, entries: impl FnOnce(&mut egui::Ui)) {
    fitted(
        &button.ctx,
        egui::Popup::menu(button).style(menu_style),
        0.0,
    )
    .show(|ui| card_contents(ui, entries));
}

/// [`card_under`] for a menu with switches and ticks, which stays open
/// until an entry closes it or the click is elsewhere.
pub(crate) fn staying_card_under(button: &egui::Response, entries: impl FnOnce(&mut egui::Ui)) {
    let popup = egui::Popup::menu(button)
        .style(menu_style)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    fitted(&button.ctx, popup, 0.0).show(|ui| card_contents(ui, entries));
}

/// [`card`] over the row `anchor` that is `button`, which opens it with a
/// click, or under it where there is no room above.
pub(crate) fn card_over(
    button: &egui::Response,
    anchor: egui::Rect,
    entries: impl FnOnce(&mut egui::Ui),
) {
    let popup = egui::Popup::menu(button)
        .style(menu_style)
        .anchor(anchor)
        .align(egui::RectAlign::TOP_START)
        .align_alternatives(&[egui::RectAlign::BOTTOM_START]);
    fitted(&button.ctx, popup, 0.0).show(|ui| card_contents(ui, entries));
}

/// Opens the menu `popup` of a button for the keyboard, its first entry
/// with the focus.
pub(crate) fn enter(ctx: &egui::Context, popup: egui::Id) {
    egui::Popup::open_id(ctx, popup);
    let id = lines_id(ctx);
    ctx.data_mut(|d| d.insert_temp(id, Entering(popup)));
}

/// The label of an entry, a `&str` for one of Rick's own. A name from
/// outside, a file's or a plugin's, is [`outside`].
#[derive(Debug, Clone, Copy)]
pub struct Label<'a> {
    text: &'a str,
    outside: bool,
}

impl<'a> From<&'a str> for Label<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            outside: false,
        }
    }
}

impl<'a> From<&'a String> for Label<'a> {
    fn from(text: &'a String) -> Self {
        text.as_str().into()
    }
}

/// The label of an entry that is a name from outside: it widens the menu
/// up to 400 px and is cut with an ellipsis there, where a label of Rick's
/// own is never cut (SPEC.md *Controls*).
#[must_use]
pub fn outside(name: &str) -> Label<'_> {
    Label {
        text: name,
        outside: true,
    }
}

/// An entry of a [`card`]: `icon` in its slot — the slot stays where the
/// entry has none — and `label`.
pub fn item<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
) -> egui::Response {
    entry(ui, icon, label, None, false)
}

/// An entry of a [`card`] that is there and cannot be used now, in
/// `text/placeholder`, with `reason` as its tooltip.
pub fn greyed_item<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    reason: &str,
) {
    greyed_entry(ui, icon, label, None, reason);
}

/// [`item`] with a short text at its right, where a shortcut stands: the
/// size of what choosing it fetches. Its accessible name is the label and
/// that text, *S3, 3.6 MiB*.
pub fn item_with<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    right: &str,
) -> egui::Response {
    let label = label.into();
    let row = entry_button(
        ui,
        icon,
        label,
        Some(right.to_owned()),
        Tone::Plain,
        None,
        CONTEXT,
    );
    labelled(ui, true, row, &format!("{}, {right}", label.text))
}

/// [`greyed_item`] with a short text at its right, as [`item_with`] has
/// it: what the entry is waiting for.
pub fn greyed_item_with<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    right: &str,
    reason: &str,
) {
    greyed_entry(ui, icon, label, Some(right.to_owned()), reason);
}

/// An entry of a [`card`] that is on or off: the tick in its icon slot
/// while it is `on`, and a checkbox to a screen reader.
pub fn check_item<'a>(ui: &mut egui::Ui, label: impl Into<Label<'a>>, on: bool) -> egui::Response {
    let label = label.into();
    let row = entry_button(
        ui,
        on.then_some(icons::DONE),
        label,
        None,
        Tone::Plain,
        None,
        CONTEXT,
    );
    let response = ui.add(row);
    line(ui, &response);
    let spoken = label.text.to_owned();
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, spoken.clone())
    });
    response
}

/// An entry of a [`card`] for `action`, with the icon, the label and the
/// tone the file list's menu gives it.
pub fn item_of(ui: &mut egui::Ui, action: &dyn ext::Action) -> egui::Response {
    let text = menu_label(action);
    entry(
        ui,
        action_icon(action),
        label_of(action, &text),
        None,
        is_destructive(action.id().0),
    )
}

/// The hairline between two groups of a [`card`].
pub fn divider(ui: &mut egui::Ui) {
    separator(ui);
}

/// The entries a drive has in its card's menu and in its row of an
/// overview (SPEC.md *This Machine*), after the ones that open it: under
/// a hairline *Eject*, for a drive that can be taken out, *Disconnect*,
/// for a share the system can let go of, and *Format…*, for a removable or
/// a local one — greyed, with the reason as its
/// tooltip, where no disk utility is installed; then, under another,
/// *Properties*.
pub fn drive_items(
    ui: &mut egui::Ui,
    volume: &model::Volume,
    format_tool: bool,
    requests: &mut Vec<Request>,
) {
    let mount_point = &volume.mount_point;
    let formattable = matches!(
        volume.kind,
        model::VolumeKind::Removable | model::VolumeKind::Fixed
    );
    if volume.is_removable() || volume.can_disconnect() || formattable {
        divider(ui);
    }
    if volume.is_removable() && item(ui, Some(icons::EJECT), &t!("panel-eject-drive")).clicked() {
        requests.push(Request::Command(Command::Eject(mount_point.clone())));
        ui.close();
    }
    if volume.can_disconnect() && item(ui, Some(icons::UNLINKED), &t!("panel-disconnect")).clicked()
    {
        requests.push(Request::Command(Command::Eject(mount_point.clone())));
        ui.close();
    }
    if formattable {
        let label = t!("panel-format");
        if !format_tool {
            greyed_item(
                ui,
                Some(icons::FORMAT),
                &label,
                &t!("panel-no-disk-utility"),
            );
        } else if item(ui, Some(icons::FORMAT), &label).clicked() {
            requests.push(Request::Command(Command::Format(mount_point.clone())));
            ui.close();
        }
    }
    divider(ui);
    if item(ui, Some(icons::INFO), &t!("properties")).clicked() {
        requests.push(Request::DriveProperties(mount_point.clone()));
        ui.close();
    }
}

/// What an entry of the breadcrumb bar's menu asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarPick {
    /// Go where this text leads, as if it had been typed and confirmed.
    Paste(String),
    /// Copy the folder's path.
    CopyPath,
    /// Edit the path.
    Edit,
}

/// The menu of the breadcrumb bar (SPEC.md *The bar's menu*), on `bar`:
/// **Paste from clipboard**, greyed with the reason as its tooltip while
/// `clipboard` holds no text, **Copy path** and **Edit path**. `opened`
/// is a right-click anywhere on the bar this frame, which opens it at the
/// pointer. Returns the entry that was clicked.
pub fn path_bar_menu(
    bar: &egui::Response,
    opened: bool,
    clipboard: Option<&str>,
    keys: &KeyMap,
) -> Option<BarPick> {
    let popup = egui::Popup::context_menu(bar)
        .style(menu_style)
        .open_memory(opened.then_some(egui::SetOpenCommand::Bool(true)));
    let mut pick = None;
    fitted(&bar.ctx, popup, 0.0).show(|ui| {
        card_contents(ui, |ui| {
            let paste = t!("pane-paste-from-clipboard");
            match clipboard.map(str::trim).filter(|text| !text.is_empty()) {
                Some(text) => {
                    if entry(ui, Some(icons::PASTE), &paste, None, false).clicked() {
                        pick = Some(BarPick::Paste(text.to_owned()));
                        ui.close();
                    }
                }
                None => greyed_entry(
                    ui,
                    Some(icons::PASTE),
                    &paste,
                    None,
                    &t!("pane-clipboard-no-text"),
                ),
            }
            if entry(ui, Some(icons::COPY), &t!("pane-copy-path"), None, false).clicked() {
                pick = Some(BarPick::CopyPath);
                ui.close();
            }
            let edit = entry(
                ui,
                Some(icons::EDIT),
                &t!("pane-edit-path"),
                keys.text_for(Intent::FocusPath),
                false,
            );
            if edit.clicked() {
                pick = Some(BarPick::Edit);
                ui.close();
            }
        });
    });
    pick
}

/// What stands around a workspace tab, for its menu ([`tab_menu`]).
#[derive(Debug, Clone, Copy)]
// Four things that are there or not.
#[allow(clippy::struct_excessive_bools)]
pub struct TabsAround {
    /// There are tabs to its left.
    pub left: bool,
    /// There are tabs to its right.
    pub right: bool,
    /// It can be closed.
    pub closable: bool,
    /// A tab was closed that can be opened again.
    pub closed: bool,
}

/// The menu on a right-click of a workspace tab: the commands on tabs of
/// SPEC.md *Functions*, about `tab`. One that has nothing to do — no tab on
/// that side, none that was closed — is left out, as in the file list's
/// menu. Returns the one that was clicked.
#[must_use]
pub fn tab_menu(tab: &egui::Response, keys: &KeyMap, around: TabsAround) -> Option<Intent> {
    let copies = [
        Some((
            Some(icons::DUPLICATE),
            t!("menu-duplicate-tab"),
            Intent::DuplicateTab,
        )),
        Some((
            Some(icons::NEW_WINDOW),
            t!("menu-duplicate-tab-to-window"),
            Intent::DuplicateTabToWindow,
        )),
    ];
    let closes = [
        around
            .closable
            .then(|| (Some(icons::CLOSE), t!("shell-close-tab"), Intent::CloseTab)),
        (around.left || around.right).then(|| {
            (
                Some(icons::CLOSE_OTHERS),
                t!("menu-close-other-tabs"),
                Intent::CloseOtherTabs,
            )
        }),
        around.left.then(|| {
            (
                Some(icons::CLOSE_LEFT),
                t!("menu-close-tabs-left"),
                Intent::CloseTabsLeft,
            )
        }),
        around.right.then(|| {
            (
                Some(icons::CLOSE_RIGHT),
                t!("menu-close-tabs-right"),
                Intent::CloseTabsRight,
            )
        }),
        Some((
            Some(icons::CLOSE_ALL),
            t!("menu-close-all-tabs"),
            Intent::CloseAllTabs,
        )),
    ];
    let reopens = [around.closed.then(|| {
        (
            Some(icons::UNDO),
            t!("menu-reopen-closed-tab"),
            Intent::ReopenTab,
        )
    })];
    let mut pick = None;
    card(tab, |ui| {
        for (at, group) in [&copies[..], &closes, &reopens].into_iter().enumerate() {
            let mut entries = group.iter().flatten().peekable();
            if at > 0 && entries.peek().is_some() {
                separator(ui);
            }
            for (icon, label, intent) in entries {
                if entry(ui, *icon, label, keys.text_for(*intent), false).clicked() {
                    pick = Some(*intent);
                    ui.close();
                }
            }
        }
    });
    pick
}

/// One workspace tab in the list of all of them ([`all_tabs`]).
#[derive(Debug, Clone, Copy)]
pub struct TabEntry<'a> {
    /// The tab's icon.
    pub icon: &'a str,
    /// The tab's title.
    pub title: &'a str,
    /// Whether it is the tab the window shows.
    pub active: bool,
}

/// The list of every workspace tab of a window (SPEC.md *Tabs that
/// outgrow the row*), hanging from the dropdown `button` that stands after
/// the tabs the row has room for: a 260 px card with one row per tab in
/// their order — the icon and the title, cut with an ellipsis — the active
/// one marked as the active entry. A list longer than the window scrolls.
/// Returns the index of the tab that was chosen.
pub fn all_tabs(button: &egui::Response, tabs: &[TabEntry<'_>]) -> Option<usize> {
    let mut chosen = None;
    fitted(
        &button.ctx,
        egui::Popup::menu(button).style(menu_style),
        0.0,
    )
    .show(|ui| {
        let width = CONTEXT.least;
        ui.set_min_width(width);
        ui.set_max_width(width);
        scrolling(ui, |ui| {
            for (at, tab) in tabs.iter().enumerate() {
                if tab_entry(ui, tab).clicked() {
                    chosen = Some(at);
                    ui.close();
                }
            }
        });
    });
    chosen
}

/// One row of [`all_tabs`]: the icon in its slot and the title on one
/// line, on `bg/selected-soft` in `text/on-selected` for the active tab —
/// the active entry of a menu — and on the same fill under the pointer.
fn tab_entry(ui: &mut egui::Ui, tab: &TabEntry<'_>) -> egui::Response {
    let scheme = theme::scheme(ui);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), CONTEXT.height),
        egui::Sense::click(),
    );
    let (title, active) = (tab.title.to_owned(), tab.active);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, title.clone())
    });
    line(ui, &response);
    if tab.active || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            theme::metrics(ui.ctx()).corner_radius(),
            scheme.bg_selected_soft,
        );
    }
    let (colour, icon_colour) = if tab.active {
        (scheme.text_on_selected, scheme.text_on_selected)
    } else {
        (scheme.text_primary, scheme.icon_default)
    };
    ui.painter().text(
        egui::pos2(rect.left() + ENTRY_PAD_X + ICON / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        tab.icon,
        egui::FontId::proportional(ICON),
        icon_colour,
    );
    // One line: a long title is cut with an ellipsis at the card's edge.
    let left = rect.left() + ENTRY_PAD_X + ICON + ICON_GAP;
    let mut job = egui::text::LayoutJob::simple_singleline(
        tab.title.to_owned(),
        egui::FontId::proportional(TEXT_BODY),
        colour,
    );
    job.wrap.max_width = (rect.right() - ENTRY_PAD_X - left).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        egui::pos2(left, rect.center().y - galley.size().y / 2.0),
        galley,
        colour,
    );
    response
}

/// A menu card's entries. They scroll where the card would be taller
/// than its [`room`]: the card is then as tall as fits (SPEC.md *A menu
/// that does not fit*).
fn scrolling(ui: &mut egui::Ui, entries: impl FnOnce(&mut egui::Ui)) {
    // What the card has around its entries: its padding and its border.
    let around = ui.spacing().menu_margin.sum().y + 2.0 * ui.visuals().window_stroke.width;
    let most = (room(ui.ctx()).height() - around).max(0.0);
    // The room is the card's whole measure. An area does not know its
    // content before it has drawn it once and offers 400 px meanwhile,
    // which is what a scroll area would settle for: asked for at least
    // the room where it has to scroll, it takes the room, and a menu
    // that fits in it is as tall as its entries.
    egui::ScrollArea::vertical()
        .max_height(most)
        .min_scrolled_height(most)
        .show(ui, |ui| {
            entries(ui);
            crate::focus::reveal(ui);
        });
}

/// The burger menu at the top of the window, the application menu
/// (SPEC.md *Menu*): the menu button, a tool button, and under it — left
/// edges aligned, 6 px below — a card in the form of the other menus. Three
/// groups: New window, the Layouts submenu and one submenu per extension
/// that put actions in the application menu ([`Action::app_menu`]);
/// Settings, Keyboard shortcuts and Extensions; About Rick with `version`
/// at its right, and above it, while a newer Rick is available, Update
/// available with that release's version. Every entry has an icon, and
/// its hint is the chord the keymap binds to it, nothing when it is
/// unbound. The button carries the attention dot while the update is
/// there. `about` is what the open menu is about, kept between frames.
pub(crate) fn burger(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    pane: model::PaneId,
    app: &App,
    keys: &KeyMap,
    version: &str,
    about: &mut Option<MenuContext>,
) {
    let scheme = theme::scheme(ui);
    // The button sits on the title row's band and is drawn in its colours.
    let band = theme::band(ui);
    let metrics = theme::metrics(ui.ctx());
    let size = metrics.button_size;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let name = t!("menu-application-menu");
    let spoken = name.clone();
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken.clone()));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if !open {
        *about = None;
    }
    // A tool button: no frame at rest, `bg/subtle` under the pointer,
    // `bg/active` while pressed and while its menu is open. On a band
    // that does not agree with the scheme both are the band's own hover,
    // on which its icon reads.
    let fill = if open || response.is_pointer_button_down_on() {
        Some(if band.contrary {
            band.hover
        } else {
            scheme.bg_active
        })
    } else if response.hovered() {
        Some(band.hover)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter()
            .rect_filled(rect, metrics.corner_radius(), fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            metrics.corner_radius(),
            scheme.focus_ring(),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icons::MENU,
        egui::FontId::proportional(ICON),
        band.icon,
    );
    // A newer Rick is available: the attention dot at the icon's top
    // right corner, for as long as it is (SPEC.md *Menu*).
    if app.rick_update().is_some() {
        widgets::attention_dot(
            ui,
            rect.center() + egui::vec2(ICON / 2.0, -ICON / 2.0),
            response.id.with("update"),
            &t!("update-entry"),
        );
    }
    let response = if open {
        response
    } else {
        response.on_hover_text(name)
    };
    fitted(
        ui.ctx(),
        egui::Popup::menu(&response)
            .gap(APP_MENU_GAP)
            .style(app_menu_style(theme::scheme(ui))),
        APP_MENU_GAP,
    )
    .show(|ui| {
        scrolling(ui, |ui| {
            let least = APP_MENU_WIDTH - 2.0 * (APP_MENU_PAD + 1.0);
            as_wide_as_needed(ui, least, |ui| {
                app_menu(ui, requests, pane, app, keys, version, about);
            });
        });
    });
}

/// One group of the application menu's extension actions: the core ones
/// (`None`) or an extension's, by its label and the name of its icon.
type AppMenuGroup = (Option<(Text, &'static str)>, Vec<Arc<dyn Action>>);
/// The extension actions of the application menu with the context they
/// run on, as [`app_menu_actions`] gives them.
type AppMenuActions = (Arc<ActionCtx>, Vec<AppMenuGroup>);

/// The card of the application menu: its three groups.
fn app_menu(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    pane: model::PaneId,
    app: &App,
    keys: &KeyMap,
    version: &str,
    about: &mut Option<MenuContext>,
) {
    let extensions = app_menu_actions(app, pane, about);
    let update = app.rick_update();

    // Window and tools.
    intent_item(
        ui,
        requests,
        pane,
        keys,
        Some(icons::NEW_WINDOW),
        &t!("menu-new-window"),
        Intent::NewWindow,
    );
    submenu_in(ui, Some(icons::LAYOUTS), &t!("menu-layouts"), APP, |ui| {
        layouts_menu(ui, requests, pane, app, keys);
    });
    if let Some(extensions) = extensions {
        extension_items(ui, requests, extensions);
    }

    // Configuration.
    separator(ui);
    for (icon, label, intent) in [
        (icons::SETTINGS, t!("settings"), Intent::Settings),
        (
            icons::SHORTCUTS,
            t!("keyboard-shortcuts"),
            Intent::Shortcuts,
        ),
        (icons::PLUGIN, t!("extensions"), Intent::Extensions),
    ] {
        intent_item(ui, requests, pane, keys, Some(icon), &label, intent);
    }

    // About: the newer release while there is one, and About Rick, each
    // with its version where a shortcut would be.
    separator(ui);
    if let Some(update) = update {
        let label = t!("update-entry");
        let entry = entry_button(
            ui,
            Some(icons::UPDATE),
            &label,
            Some(update.version),
            Tone::Plain,
            None,
            APP,
        );
        if labelled(ui, true, entry, &label).clicked() {
            requests.push(Request::RickUpdate);
            ui.close();
        }
    }
    let label = t!("about-rick");
    let about = entry_button(
        ui,
        Some(icons::INFO),
        &label,
        Some(version.to_owned()),
        Tone::Plain,
        None,
        APP,
    );
    if labelled(ui, true, about, &label).clicked() {
        requests.push(Request::About);
        ui.close();
    }
}

/// The extensions' part of the application menu: the core-grouped actions
/// as entries, then one submenu per extension with its group's icon.
fn extension_items(ui: &mut egui::Ui, requests: &mut Vec<Request>, extensions: AppMenuActions) {
    let (ctx, groups) = extensions;
    for (group, members) in groups {
        let Some((label, icon)) = group else {
            for action in members {
                action_item(ui, requests, action.as_ref(), &ctx);
            }
            continue;
        };
        let label = label.get();
        submenu_in(
            ui,
            Some(icons::declared(icon)),
            outside(&label),
            APP,
            |ui| {
                for action in &members {
                    action_item(ui, requests, action.as_ref(), &ctx);
                }
            },
        );
    }
}

/// One entry of the application menu that queues an intent: its icon, its
/// label and the chord the keymap binds to it.
fn intent_item(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    pane: model::PaneId,
    keys: &KeyMap,
    icon: Option<&str>,
    label: &str,
    intent: Intent,
) {
    let row = entry_button(
        ui,
        icon,
        label,
        keys.text_for(intent),
        Tone::Plain,
        None,
        APP,
    );
    if labelled(ui, true, row, label).clicked() {
        requests.push(Request::Intent { intent, pane });
        ui.close();
    }
}

/// The actions that asked for the application menu and apply to the
/// focused pane, with the context they run on: the core ones first, then
/// one group per extension, by name. `None` when the pane shows no
/// entries (a console, a comparison) or nothing applies.
fn app_menu_actions(
    app: &App,
    pane: model::PaneId,
    open: &mut Option<MenuContext>,
) -> Option<AppMenuActions> {
    let open = MenuContext::of_pane(open, app, pane, Invocation::Menu)?;
    let mut groups: Vec<AppMenuGroup> = Vec::new();
    let asked: Vec<_> = app
        .registry()
        .actions()
        .iter()
        .filter(|action| action.app_menu())
        .cloned()
        .collect();
    let answers = open.answers(&asked);
    for action in &asked {
        if !answers.enabled(&**action) {
            continue;
        }
        let group = match action.group() {
            ActionGroup::Core => None,
            ActionGroup::Extension { label, icon } => Some((label, icon)),
        };
        let key = group.map(|(label, _)| label);
        match groups
            .iter_mut()
            .find(|(g, _)| g.map(|(label, _)| label) == key)
        {
            Some((_, members)) => members.push(Arc::clone(action)),
            None => groups.push((group, vec![Arc::clone(action)])),
        }
    }
    groups.sort_by_key(|(group, _)| group.map(|(label, _)| label.key()));
    (!groups.is_empty()).then(|| (Arc::clone(&open.ctx), groups))
}

/// One action as a menu item, run on `ctx` from the application menu.
fn action_item(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    action: &dyn Action,
    ctx: &ActionCtx,
) {
    let label = action.label().get();
    let row = entry_button(
        ui,
        action_icon(action),
        label_of(action, &label),
        None,
        Tone::Plain,
        None,
        APP,
    );
    if labelled(ui, true, row, &label).clicked() {
        requests.push(Request::RunAction {
            action: action.id(),
            ctx: ctx.clone(),
        });
        ui.close();
    }
}

/// The Layouts submenu: "Continue where I left off" first, then one
/// submenu per saved layout with Switch, Set as start layout, Rename and
/// Delete, then Save layout as…. Its rows have the form of the menu's.
fn layouts_menu(
    ui: &mut egui::Ui,
    requests: &mut Vec<Request>,
    pane: model::PaneId,
    app: &App,
    keys: &KeyMap,
) {
    let start = app.model().settings.session.start_layout();
    let titles: Vec<String> = app
        .layouts()
        .iter()
        .map(|name| {
            if start == Some(name.as_str()) {
                t!("menu-start-layout", name = name.as_str())
            } else {
                name.clone()
            }
        })
        .collect();
    let last_session = t!("continue-where-i-left-off");
    let save_as = t!("menu-save-layout-as");
    intent_item(
        ui,
        requests,
        pane,
        keys,
        Some(icons::RECENT),
        &last_session,
        Intent::LastSession,
    );
    for (index, (name, title)) in app.layouts().iter().zip(&titles).enumerate() {
        let Ok(index) = u16::try_from(index) else {
            break;
        };
        submenu_in(ui, Some(icons::LAYOUTS), outside(title), APP, |ui| {
            intent_item(
                ui,
                requests,
                pane,
                keys,
                Some(icons::LAYOUT_SWITCH),
                &t!("menu-switch"),
                Intent::Layout(index),
            );
            let is_start = start == Some(name.as_str());
            let label = t!("menu-set-as-start-layout");
            let row = entry_button(
                ui,
                Some(icons::LAYOUT_START),
                &label,
                None,
                Tone::Plain,
                None,
                APP,
            );
            if labelled(ui, !is_start, row, &label).clicked() {
                requests.push(Request::Command(Command::Settings(
                    model::SettingsChange::StartLayout(Some(name.clone())),
                )));
                ui.close();
            }
            let label = t!("rename-ellipsis");
            let row = entry_button(
                ui,
                Some(icons::RENAME),
                &label,
                None,
                Tone::Plain,
                None,
                APP,
            );
            if labelled(ui, true, row, &label).clicked() {
                requests.push(Request::RenameLayout(name.clone()));
                ui.close();
            }
            let label = t!("delete");
            let row = entry_button(ui, Some(icons::TRASH), &label, None, Tone::Plain, None, APP);
            if labelled(ui, true, row, &label).clicked() {
                requests.push(Request::Command(Command::DeleteLayout(name.clone())));
                ui.close();
            }
        });
    }
    separator(ui);
    intent_item(
        ui,
        requests,
        pane,
        keys,
        Some(icons::LAYOUT_SAVE),
        &save_as,
        Intent::SaveLayout,
    );
}

/// The action context a menu in the pane acts on, `selection` being what it
/// was opened on.
#[must_use]
pub fn context_for(cx: &PaneCx<'_>, selection: Vec<Entry>) -> ActionCtx {
    ActionCtx {
        pane: cx.pane,
        location: cx.tab.location.clone(),
        selection,
        invoked_from: Invocation::ContextMenu,
        other: cx.app.other_location(cx.pane),
    }
}

/// What an open menu is about, kept while it is open: the context holds
/// every selected entry, and a menu is drawn in every frame. With it goes
/// what the plugins behind the C interface answered, since each question
/// takes them the whole selection.
#[derive(Debug, Clone)]
pub(crate) struct MenuContext {
    /// The row the menu is on; `None` for one that is not on a row.
    row: Option<EntryId>,
    /// The selected rows it was built from; `None` where the menu is not
    /// about the selection.
    from: Option<Arc<model::SelectedRows>>,
    ctx: Arc<ActionCtx>,
    /// The answers of the actions that are answered
    /// [together](Action::together).
    kept: HashMap<ActionId, Availability>,
}

impl MenuContext {
    /// Whether a menu on `row` of `tab` with the selected rows `from` is
    /// about the same as this one.
    fn holds(
        &self,
        row: Option<EntryId>,
        from: Option<&Arc<model::SelectedRows>>,
        app: &App,
        pane: model::PaneId,
        tab: &model::Tab,
    ) -> bool {
        self.row == row
            && match (&self.from, from) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.ctx.pane == pane
            && self.ctx.location == tab.location
            && self.ctx.other == app.other_location(pane)
    }

    /// What a menu that is about the selection of `pane` is about, as
    /// [`App::action_ctx`] gives it: what `open` holds, built when the menu
    /// opens and again when the selection, the rows or the folder change
    /// under it.
    pub(crate) fn of_pane<'a>(
        open: &'a mut Option<Self>,
        app: &App,
        pane: model::PaneId,
        invoked_from: Invocation,
    ) -> Option<&'a mut Self> {
        let (_, tab) = app.model().active_tab(pane)?;
        let from = tab.selected_rows();
        if !open
            .as_ref()
            .is_some_and(|open| open.holds(None, Some(&from), app, pane, tab))
        {
            *open = None;
        }
        if open.is_none() {
            *open = Some(Self {
                row: None,
                from: Some(from),
                ctx: Arc::new(app.action_ctx(pane, invoked_from)?),
                kept: HashMap::new(),
            });
        }
        open.as_mut()
    }

    /// Whether each of `actions` applies to what the menu is about.
    pub(crate) fn answers(&mut self, actions: &[Arc<dyn Action>]) -> Answers {
        Answers::keeping(actions, &self.ctx, &mut self.kept)
    }
}

/// What the context menu on `entry` is about and whether the actions apply:
/// the selection when the entry is in it, the entry alone otherwise, and
/// nothing selected on the empty area, which is `None`. Built when the menu
/// opens, and again when the folder changes under it or, for a menu about
/// the selection, the selection or the rows.
fn menu_context(cx: &mut PaneCx<'_>, entry: Option<&Entry>) -> (Arc<ActionCtx>, Answers) {
    let row = entry.map(|entry| entry.id);
    let from = row
        .is_some_and(|id| cx.tab.selection.contains(&id))
        .then(|| cx.tab.selected_rows());
    let kept = cx.tab_ui.menu_ctx.take();
    let kept = kept.filter(|open| open.holds(row, from.as_ref(), cx.app, cx.pane, cx.tab));
    let mut open = kept.unwrap_or_else(|| {
        let selection = if from.is_some() {
            cx.tab.selected().cloned().collect()
        } else {
            entry.cloned().into_iter().collect()
        };
        MenuContext {
            row,
            from,
            ctx: Arc::new(context_for(cx, selection)),
            kept: HashMap::new(),
        }
    });
    let answers = open.answers(cx.app.registry().actions());
    let ctx = Arc::clone(&open.ctx);
    cx.tab_ui.menu_ctx = Some(open);
    (ctx, answers)
}

/// The context menu's least width (SPEC.md *Context menu*); the card grows
/// when an entry needs more.
pub const CONTEXT_MENU_WIDTH: f32 = 260.0;
/// An entry's height.
const ENTRY_HEIGHT: f32 = 30.0;
/// The padding of the menu card and of an entry.
const MENU_PAD: f32 = 7.0;
const ENTRY_PAD_X: f32 = 10.0;
/// The gap between an entry's icon slot and its label.
const ICON_GAP: f32 = 10.0;
/// The least room between a label and the hint or caret at its right.
pub(crate) const HINT_GAP: f32 = 24.0;
/// How wide a card gets for a name from outside (SPEC.md *Controls*).
const MOST_WIDTH: f32 = 400.0;

/// The form of a menu's rows: the context menus' or the application
/// menu's.
#[derive(Clone, Copy)]
struct Rows {
    /// An entry's height.
    height: f32,
    /// The least content width of a submenu, and of a context menu.
    least: f32,
    /// Whether they are the application menu's, in the style of its card.
    app: bool,
}

/// The context menus: 30 px entries in a card at least 260 px wide.
const CONTEXT: Rows = Rows {
    height: ENTRY_HEIGHT,
    least: CONTEXT_MENU_WIDTH - 2.0 * MENU_PAD,
    app: false,
};
/// The application menu: 32 px entries, as the View options menu has, in
/// a card that is at least [`APP_MENU_WIDTH`] wide.
const APP: Rows = Rows {
    height: 32.0,
    least: SUBMENU_WIDTH,
    app: true,
};

/// The content width the entries of a card have asked for, as they are
/// drawn: the card's own, then the one of the frame before.
#[derive(Clone, Copy, Default)]
struct Needed(f32);

fn needed_id() -> egui::Id {
    egui::Id::new("menu-needed")
}

/// Draws `entries` in a card as wide as the widest of them needs, `least`
/// at least (SPEC.md *Controls*): each says what it needs with [`need`],
/// and the card has the width the ones of the frame before asked for. The
/// frame a menu opens in only measures it and is not shown.
fn as_wide_as_needed(ui: &mut egui::Ui, least: f32, entries: impl FnOnce(&mut egui::Ui)) {
    let id = egui::containers::menu::find_menu_root(ui).id;
    let measuring = ui.is_sizing_pass();
    let before = ui.data(|d| d.get_temp::<Needed>(id)).unwrap_or_default().0;
    let width = if measuring { least } else { before.max(least) };
    ui.set_min_width(width);
    ui.set_max_width(width);
    // A submenu is drawn among the entries of the card it hangs on.
    let around = ui.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Needed>(needed_id())));
    entries(ui);
    let needed = ui.data_mut(|d| {
        let needed = d.get_temp::<Needed>(needed_id()).unwrap_or_default();
        d.insert_temp(needed_id(), around);
        d.insert_temp(id, needed);
        needed.0
    });
    if measuring {
        ui.set_min_width(needed.max(least));
    } else if (needed.max(least) - width).abs() > 0.5 {
        ui.ctx().request_repaint();
    }
}

/// Asks the card for room for an entry: the padding, the icon slot, the
/// `label` and what stands at its right, `right` with the gap before it.
pub(crate) fn need<'a>(ui: &egui::Ui, label: impl Into<Label<'a>>, right: f32) {
    let label = label.into();
    let text = measured(ui, label.text, TEXT_BODY);
    let mut width = (2.0 * ENTRY_PAD_X + ICON + ICON_GAP + text + right).ceil();
    if label.outside {
        // And no wider than the window has room for.
        let most = MOST_WIDTH.min(room(ui.ctx()).width());
        width = width.min(most - 2.0 * MENU_PAD);
    }
    ui.data_mut(|d| {
        let needed = d.get_temp_mut_or_default::<Needed>(needed_id());
        needed.0 = needed.0.max(width);
    });
}

/// How wide `text` is on one line at `size`.
pub(crate) fn measured(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(size),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x
}

/// The style of a menu card: `bg/card` with the rows padding themselves,
/// the hovered entry `bg/selected-soft`.
pub fn menu_style(style: &mut egui::Style) {
    style.spacing.menu_margin = egui::Margin::same(MENU_PAD as i8);
    style.spacing.menu_width = CONTEXT_MENU_WIDTH - 2.0 * MENU_PAD;
    style.spacing.item_spacing = egui::Vec2::ZERO;
    style.spacing.button_padding = egui::vec2(ENTRY_PAD_X, 0.0);
}

/// The style of the application menu's card and of its submenus under
/// `scheme`, the one the window draws with: a `bg/card` card whose rows
/// pad themselves, the entry under the pointer and the row of an open
/// submenu `bg/selected-soft` with no outline.
#[must_use]
pub fn app_menu_style(scheme: &'static Scheme) -> egui::style::StyleModifier {
    (move |style: &mut egui::Style| {
        style.spacing.menu_margin = egui::Margin::same(APP_MENU_PAD as i8);
        style.spacing.item_spacing = egui::Vec2::ZERO;
        style.spacing.button_padding = egui::vec2(ENTRY_PAD_X, 0.0);
        style.visuals.window_fill = scheme.bg_card;
        let widgets = &mut style.visuals.widgets;
        for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.weak_bg_fill = scheme.bg_selected_soft;
            state.bg_fill = scheme.bg_selected_soft;
            state.bg_stroke = egui::Stroke::NONE;
            state.expansion = 0.0;
        }
    })
    .into()
}

/// Adds an entry's row with its accessible name: the label alone, without
/// the hint at its right. The keyboard can go to it.
fn labelled(
    ui: &mut egui::Ui,
    enabled: bool,
    row: egui::Button<'_>,
    label: &str,
) -> egui::Response {
    let response = ui.add_enabled(enabled, row);
    line(ui, &response);
    let spoken = label.to_owned();
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken.clone()));
    response
}

/// The icon of an action's entry: the one Rick gives its own, by id, else the
/// one the action declares; `None` leaves the slot empty.
fn action_icon(action: &dyn ext::Action) -> Option<&'static str> {
    Some(match action.id().0 {
        "core.open_default" => icons::FOLDER_OPEN,
        "core.open_with" => icons::OPEN_WITH,
        "core.open_in_editor" => icons::EDIT,
        "core.browse_contents" => icons::ARCHIVE,
        "core.set_desktop_background" => icons::MONITOR,
        "core.mount" => icons::MOUNT,
        "core.open_containing" | "core.open_containing_tab" | "core.copy_path" => icons::FOLDER,
        "core.reveal" => icons::REVEAL,
        "core.pin" => icons::STAR,
        "core.unpin" => icons::UNPIN,
        "core.cut" => icons::CUT,
        "core.copy" => icons::COPY,
        "core.paste" => icons::PASTE,
        "core.paste_link" | "core.create_link" => icons::LINK,
        "core.duplicate" => icons::DUPLICATE,
        "core.rename" => icons::RENAME,
        "core.trash" => icons::TRASH,
        "core.delete" => icons::CLOSE,
        "core.new_folder" => icons::NEW_FOLDER,
        "core.new_file" => icons::NEW_FILE,
        "core.hash" => icons::HASH,
        "core.select_pattern" => icons::SELECT_PATTERN,
        "core.copy_name" => icons::COPY_NAME,
        "core.copy_path_and_name" => icons::FILE,
        // `DOWNLOAD_SIMPLE`: what comes down to the machine.
        "core.download" => icons::INSTALL,
        _ => return icons::in_menu(action.icon()),
    })
}

/// The destructive entries, drawn in `status/danger`.
fn is_destructive(id: &str) -> bool {
    matches!(id, "core.trash" | "core.delete")
}

/// The places in the menu that an extension's action can declare, as
/// [`FILE_GROUPS`] and [`EMPTY_GROUPS`] list them among the ids of Rick's own
/// actions.
const PLACES: &[(&str, MenuPlace)] = &[
    ("menu.place_folder", MenuPlace::Folder),
    ("menu.place_open", MenuPlace::Open),
    ("menu.place_change", MenuPlace::Change),
];

/// The actions an entry of the groups' lists stands for: the one of that id,
/// or every one that declares the place.
fn listed<'a>(actions: &'a [Arc<dyn ext::Action>], id: &str) -> Vec<&'a Arc<dyn ext::Action>> {
    let place = PLACES
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, place)| *place);
    match place {
        Some(place) => actions
            .iter()
            .filter(|a| a.group() == ActionGroup::Core && a.menu_place() == Some(place))
            .collect(),
        None => actions
            .iter()
            .find(|a| a.id().0 == id)
            .into_iter()
            .collect(),
    }
}

/// The spec's groups of a file's menu, as action ids in order: Open, Edit
/// and Change, with the [`PLACES`] extensions fill. The *Copy as* submenu
/// sits in Edit after *Paste as link*; the extension groups and Info follow.
const FILE_GROUPS: &[&[&str]] = &[
    &[
        "core.open_default",
        "core.open_with",
        "core.open_in_editor",
        "core.browse_contents",
        "core.download",
        "core.open_containing",
        "core.open_containing_tab",
        "menu.place_folder",
        "core.mount",
        "menu.place_open",
        "core.reveal",
        "core.pin",
        "core.unpin",
        "core.set_desktop_background",
    ],
    &[
        "core.cut",
        "core.copy",
        "core.paste",
        "core.paste_link",
        "core.create_link",
        "menu.copy_as",
        "core.duplicate",
        "core.select_pattern",
    ],
    &[
        "core.rename",
        "menu.place_change",
        "core.trash",
        "core.delete",
    ],
];

/// The *Copy as* submenu: the three copy actions.
const COPY_AS: &[&str] = &[
    "core.copy_name",
    "core.copy_path",
    "core.copy_path_and_name",
];

/// The empty area's groups (SPEC.md *Context menu*, *Entries on empty
/// space*): New folder and New file; Paste, Paste as link and Select all;
/// what opens the folder elsewhere (the console), Open in system file manager
/// and Refresh; Folder properties. Select all, Refresh and Folder properties
/// are intents, not actions.
const EMPTY_GROUPS: &[&[&str]] = &[
    &["core.new_folder", "core.new_file"],
    &["core.paste", "core.paste_link", "menu.select_all"],
    &["menu.place_folder", "core.reveal", "menu.refresh"],
];

/// The entries a location's capabilities can rule out (SPEC.md *Context
/// menu*): the one kind of entry that is greyed in the menu, with the
/// reason as its tooltip, and not hidden.
const CAPABILITY_ENTRIES: &[&str] = &["core.new_folder", "core.new_file", "core.download"];

/// How an entry is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// `text/primary` with the icon in `icon/default`.
    Plain,
    /// `status/danger`: a destructive entry.
    Destructive,
    /// `text/placeholder`: an entry the location rules out.
    Greyed,
}

/// One entry of the menu: a 16 px icon slot, the label and the shortcut at
/// the right; `destructive` draws it in `status/danger`. Its accessible
/// name is the label alone.
fn entry<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    shortcut: Option<String>,
    destructive: bool,
) -> egui::Response {
    let label = label.into();
    let tone = if destructive {
        Tone::Destructive
    } else {
        Tone::Plain
    };
    let row = entry_button(ui, icon, label, shortcut, tone, None, CONTEXT);
    labelled(ui, true, row, label.text)
}

/// An entry that is there and cannot be used now — one the location's
/// capabilities rule out, or *Paste* with nothing to paste: drawn in
/// `text/placeholder`, doing nothing, with `reason` as its tooltip, so that
/// the user learns why it is not there to use.
fn greyed_entry<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    shortcut: Option<String>,
    reason: &str,
) {
    let label = label.into();
    let row = entry_button(ui, icon, label, shortcut, Tone::Greyed, None, CONTEXT);
    let response = ui
        .scope(|ui| {
            // The colours say it; egui's own fade on top would take the
            // text below the placeholder tone.
            ui.visuals_mut().disabled_alpha = 1.0;
            ui.add_enabled(false, row)
        })
        .inner;
    let spoken = label.text.to_owned();
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, false, spoken.clone()));
    response.on_disabled_hover_text(reason);
}

/// The button of an entry, for [`entry`] and for a submenu's row. It asks
/// the card for the width it needs.
fn entry_button<'a, 'l>(
    ui: &egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'l>>,
    shortcut: Option<String>,
    tone: Tone,
    right: Option<&str>,
    rows: Rows,
) -> egui::Button<'a> {
    let label = label.into();
    let beside = match (&shortcut, right) {
        (Some(text), _) => HINT_GAP + measured(ui, text, TEXT_SECONDARY),
        (None, Some(_)) => HINT_GAP + ICON,
        (None, None) => 0.0,
    };
    need(ui, label, beside);
    let scheme = theme::scheme(ui);
    let (colour, icon_colour) = match tone {
        Tone::Plain => (scheme.text_primary, scheme.icon_default),
        Tone::Destructive => (scheme.status_danger, scheme.status_danger),
        Tone::Greyed => (scheme.text_placeholder, scheme.text_placeholder),
    };
    let mut job = egui::text::LayoutJob::default();
    let mut icon_format = egui::TextFormat {
        font_id: egui::FontId::proportional(ICON),
        color: icon_colour,
        valign: Align::Center,
        ..Default::default()
    };
    if icon.is_none() {
        icon_format.color = egui::Color32::TRANSPARENT;
    }
    // The slot keeps its width without an icon: a transparent glyph.
    job.append(icon.unwrap_or(icons::FOLDER), 0.0, icon_format);
    job.append(
        label.text,
        ICON_GAP,
        egui::TextFormat {
            font_id: egui::FontId::proportional(TEXT_BODY),
            color: colour,
            valign: Align::Center,
            ..Default::default()
        },
    );
    // One line: a name too long for the widest card is cut with an
    // ellipsis before the shortcut.
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let mut button = egui::Button::new(job)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .frame_when_inactive(false)
        .min_size(egui::vec2(0.0, rows.height));
    if let Some(text) = shortcut {
        button = button.shortcut_text(
            egui::RichText::new(text)
                .size(TEXT_SECONDARY)
                .color(scheme.text_secondary),
        );
    }
    if let Some(right) = right {
        button = button.right_text(
            egui::RichText::new(right)
                .size(ICON)
                .color(scheme.icon_default),
        );
    }
    button
}

/// A submenu row: the entry with a caret at its right, opening `content`
/// to the right on hover. Its accessible name is the label with egui's
/// arrow, as every submenu's.
pub(crate) fn submenu<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    content: impl FnOnce(&mut egui::Ui),
) {
    submenu_in(ui, icon, label, CONTEXT, content);
}

/// [`submenu`] in the given row form: the context menus' or the
/// application menu's.
fn submenu_in<'a>(
    ui: &mut egui::Ui,
    icon: Option<&str>,
    label: impl Into<Label<'a>>,
    rows: Rows,
    content: impl FnOnce(&mut egui::Ui),
) {
    let label = label.into();
    let caret = Some(icons::TREE_CLOSED);
    let button = entry_button(ui, icon, label, None, Tone::Plain, caret, rows);
    // egui's `SubMenuButton`, taken apart so that the card can be kept in
    // the window: the row, lit like an open entry while its submenu is
    // open, and the submenu hung on it.
    let open = submenu_open(ui, ui.next_auto_id());
    let inactive = ui.style().visuals.widgets.inactive;
    if open {
        ui.style_mut().visuals.widgets.inactive = ui.style().visuals.widgets.open;
    }
    let response = ui.add(button);
    ui.style_mut().visuals.widgets.inactive = inactive;
    let style: egui::style::StyleModifier = if rows.app {
        app_menu_style(theme::scheme(ui))
    } else {
        menu_style.into()
    };
    hang(
        ui,
        &response,
        MenuConfig::new().style(style),
        rows.least,
        content,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, submenu_name(label.text))
    });
}

/// The accessible name of a submenu's row: `label` with egui's arrow.
pub(crate) fn submenu_name(label: &str) -> String {
    let arrow = egui::containers::menu::SubMenuButton::RIGHT_ARROW;
    format!("{label} {arrow}")
}

/// Whether the submenu of the entry `row` is open.
pub(crate) fn submenu_open(ui: &egui::Ui, row: egui::Id) -> bool {
    let id = SubMenu::id_from_widget_id(row);
    MenuState::from_ui(ui, |state, _| state.open_item == Some(id))
}

/// Hangs a submenu on `row`, an entry a menu has drawn itself, in the
/// form of a [`card`]. A click in it leaves it open: what closes the menu
/// says so.
pub(crate) fn staying_submenu(
    ui: &mut egui::Ui,
    row: &egui::Response,
    content: impl FnOnce(&mut egui::Ui),
) {
    let config = MenuConfig::new()
        .style(menu_style)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    hang(ui, row, config, CONTEXT.least, content);
}

/// The submenu of `row`, kept in the window, scrolling and as wide as its
/// entries need.
fn hang(
    ui: &mut egui::Ui,
    row: &egui::Response,
    config: MenuConfig,
    least: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    note(
        ui,
        row,
        row.hovered(),
        Some(SubMenu::id_from_widget_id(row.id)),
        None,
    );
    SubMenu::default()
        .config(config)
        .show(ui, &submenu_anchor(ui, row), |ui| {
            scrolling(ui, |ui| as_wide_as_needed(ui, least, content));
        });
}

/// The response a submenu hangs on: the row's, with the rectangle egui
/// anchors the card to moved so that the card lies within its [`room`].
/// The row keeps its own rectangle for everything else.
fn submenu_anchor(ui: &egui::Ui, row: &egui::Response) -> egui::Response {
    let mut anchor = row.clone();
    let id = SubMenu::id_from_widget_id(row.id);
    let Some(size) = egui::AreaState::load(ui.ctx(), id).and_then(|area| area.size) else {
        return anchor;
    };
    // Where `SubMenu::show` puts the card: beside the row, the first
    // entry on the row's line, or the first of egui's other places in
    // which it fits the screen.
    let margin = egui::Frame::menu(ui.style()).total_margin().sum();
    let gap = margin.x / 2.0 + 2.0;
    let hung_on = row.interact_rect.expand2(egui::vec2(0.0, margin.y / 2.0));
    let beside = egui::RectAlign::RIGHT_START;
    let align = egui::RectAlign::find_best_align(
        std::iter::once(beside)
            .chain(beside.symmetries())
            .chain(egui::RectAlign::MENU_ALIGNS),
        ui.ctx().content_rect(),
        hung_on,
        gap,
        size,
    )
    .unwrap_or(beside);
    let lift = lift(ui.ctx(), align.align_rect(&hung_on, size, gap));
    anchor.interact_rect = anchor.interact_rect.translate(egui::vec2(0.0, lift));
    anchor
}

/// A hairline between two groups, with 4 px of air on each side.
fn separator(ui: &mut egui::Ui) {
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

/// The menu's own wording of an action, where the spec's entry is shorter
/// than the action's label: *Open* for the system default, and *Name*,
/// *Path* and *Path and name* in the *Copy as* submenu.
fn menu_label(action: &dyn ext::Action) -> String {
    match action.id().0 {
        "core.open_default" => t!("open"),
        "core.copy_name" => t!("menu-copy-as-name"),
        "core.copy_path" => t!("menu-copy-as-path"),
        "core.copy_path_and_name" => t!("menu-copy-as-path-and-name"),
        _ => action.label().get(),
    }
}

/// The label `text` of `action`: a plugin's is a name from outside.
fn label_of<'a>(action: &dyn ext::Action, text: &'a str) -> Label<'a> {
    Label {
        text,
        outside: !action.id().0.starts_with("core."),
    }
}

/// The entry of an action the menu lists by name, when it has one: the
/// row of an action that is available, or, for one of the
/// [`CAPABILITY_ENTRIES`] the location rules out, the greyed row with the
/// reason. `false` when the action has no entry here.
fn listed_entry(
    ui: &mut egui::Ui,
    cx: &mut PaneCx<'_>,
    action_ctx: &ActionCtx,
    answers: &Answers,
    action: &dyn ext::Action,
    before: impl FnOnce(&mut egui::Ui),
) -> bool {
    match answers.of(action.id()) {
        Availability::Enabled => {
            before(ui);
            action_entry(ui, cx, action_ctx, action);
            true
        }
        Availability::Disabled(reason) if CAPABILITY_ENTRIES.contains(&action.id().0) => {
            before(ui);
            let icon = action_icon(action);
            greyed_entry(ui, icon, &menu_label(action), None, reason);
            true
        }
        _ => false,
    }
}

/// Runs an action's entry: the row, and the request when clicked.
fn action_entry(
    ui: &mut egui::Ui,
    cx: &mut PaneCx<'_>,
    action_ctx: &ActionCtx,
    action: &dyn ext::Action,
) {
    let id = action.id();
    // Open takes Enter's spelling: that is how a file opens from the list.
    let shortcut = if id.0 == "core.open_default" {
        cx.keys.text_for(Intent::Open)
    } else {
        cx.keys.text_for(Intent::Action(id))
    };
    let text = menu_label(action);
    if entry(
        ui,
        action_icon(action),
        label_of(action, &text),
        shortcut,
        is_destructive(id.0),
    )
    .clicked()
    {
        cx.requests.push(Request::RunAction {
            action: id,
            ctx: action_ctx.clone(),
        });
        ui.close();
    }
}

/// An intent's entry: the row with the intent's shortcut, queued when
/// clicked.
fn intent_entry(
    ui: &mut egui::Ui,
    cx: &mut PaneCx<'_>,
    icon: Option<&str>,
    label: &str,
    intent: Intent,
) {
    if entry(ui, icon, label, cx.keys.text_for(intent), false).clicked() {
        cx.requests.push(Request::Intent {
            intent,
            pane: cx.pane,
        });
        ui.close();
    }
}

/// Whether each action applies to what a menu is about: asked for all of
/// them at once ([`ext::availabilities`]), since a plugin behind the C
/// interface is handed the whole selection with every question.
#[derive(Debug)]
pub struct Answers(HashMap<ActionId, Availability>);

impl Answers {
    /// Asks all `actions` about `ctx`.
    #[must_use]
    pub fn to(actions: &[Arc<dyn ext::Action>], ctx: &ActionCtx) -> Self {
        let answers = ext::availabilities(actions, ctx);
        Self(actions.iter().map(|a| a.id()).zip(answers).collect())
    }

    /// Asks `actions` about `ctx`, but for those `kept` has the answer of.
    /// The answers of the actions that are answered
    /// [together](Action::together) go there, for the next frame of the
    /// same menu; Rick's own cost nothing to ask and stay as they are now.
    fn keeping(
        actions: &[Arc<dyn Action>],
        ctx: &ActionCtx,
        kept: &mut HashMap<ActionId, Availability>,
    ) -> Self {
        let (once, always): (Vec<_>, Vec<_>) = actions
            .iter()
            .filter(|action| !kept.contains_key(&action.id()))
            .cloned()
            .partition(|action| action.together().is_some());
        kept.extend(Self::to(&once, ctx).0);
        let mut answers = Self::to(&always, ctx);
        answers
            .0
            .extend(kept.iter().map(|(id, a)| (*id, a.clone())));
        answers
    }

    /// The answer of the action `id`.
    pub(crate) fn of(&self, id: ActionId) -> &Availability {
        self.0.get(&id).unwrap_or(&Availability::Hidden)
    }

    fn enabled(&self, action: &dyn ext::Action) -> bool {
        *self.of(action.id()) == Availability::Enabled
    }
}

/// The available actions among `ids`, in that order.
fn available<'a>(
    actions: &'a [Arc<dyn ext::Action>],
    ids: &[&str],
    answers: &Answers,
) -> Vec<&'a Arc<dyn ext::Action>> {
    ids.iter()
        .filter_map(|id| actions.iter().find(|a| a.id().0 == *id))
        .filter(|a| answers.enabled(&***a))
        .collect()
}

/// Where a paste from the menu on `target` goes: into the folder the menu
/// was opened on, when that one folder is what the menu is about; into the
/// pane's folder on a file, on several entries and on the empty area.
fn paste_ctx<'a>(
    cx: &PaneCx<'_>,
    action_ctx: &'a ActionCtx,
    target: Option<&Entry>,
) -> Cow<'a, ActionCtx> {
    match target {
        Some(folder)
            if folder.kind == types::EntryKind::Dir
                && matches!(action_ctx.selection.as_slice(), [one] if one.id == folder.id) =>
        {
            Cow::Owned(ActionCtx {
                location: cx.tab.location_of(folder),
                selection: Vec::new(),
                ..action_ctx.clone()
            })
        }
        _ => Cow::Borrowed(action_ctx),
    }
}

/// The *Paste* and *Paste as link* entries (issue 176). *Paste* is always
/// there where the folder can be written to: greyed, with the reason as its
/// tooltip, while there is nothing to paste. *Paste as link* is hidden
/// when it does not apply, as every other entry. Returns whether a row was
/// drawn.
fn paste_entry(
    ui: &mut egui::Ui,
    cx: &mut PaneCx<'_>,
    into: &ActionCtx,
    action: &dyn ext::Action,
    start: impl FnOnce(&mut egui::Ui),
) {
    match action.availability(into) {
        Availability::Enabled => {
            start(ui);
            action_entry(ui, cx, into, action);
        }
        Availability::Disabled(why) if action.id().0 == "core.paste" => {
            start(ui);
            let shortcut = cx.keys.text_for(Intent::Action(action.id()));
            greyed_entry(ui, action_icon(action), &menu_label(action), shortcut, &why);
        }
        Availability::Disabled(_) | Availability::Hidden => {}
    }
}

/// A submenu of an extension's own, with the actions it has to show.
pub struct ExtensionGroup<'a> {
    /// What it reads.
    pub label: Text,
    /// The name of its icon; empty for none.
    pub icon: &'static str,
    /// Its actions that are enabled, in the order they were registered;
    /// never empty.
    pub members: Vec<&'a Arc<dyn ext::Action>>,
}

/// The extensions' groups with an action that `answers` says is enabled, in
/// the order of their keys.
#[must_use]
pub fn extension_groups<'a>(
    actions: &'a [Arc<dyn ext::Action>],
    answers: &Answers,
) -> Vec<ExtensionGroup<'a>> {
    let mut groups: Vec<ExtensionGroup<'a>> = Vec::new();
    for action in actions {
        let ActionGroup::Extension { label, icon } = action.group() else {
            continue;
        };
        if !answers.enabled(&**action) {
            continue;
        }
        match groups.iter_mut().find(|group| group.label == label) {
            Some(group) => group.members.push(action),
            None => groups.push(ExtensionGroup {
                label,
                icon,
                members: vec![action],
            }),
        }
    }
    groups.sort_by_key(|group| group.label.key());
    groups
}

/// The context menu (SPEC.md *Context menu*): a card of groups at least 260 px wide
/// separated by hairlines, each entry with an icon slot, its label and its
/// shortcut, destructive entries in `status/danger`, submenus opening to
/// the right. On `entry` the file's menu — Open, Edit, Change, the
/// extension groups and Info — on `None` the empty area's. Entries that
/// do not apply are hidden. Two kinds are greyed with the reason as the
/// tooltip instead: *Paste* while the clipboard is empty — on a folder it
/// pastes into that folder — and an entry the location's capabilities rule
/// out (New folder, New file and Download…).
pub fn context_menu(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, entry_of: Option<&Entry>) {
    card_contents(ui, |ui| context_entries(ui, cx, entry_of));
}

/// The entries of [`context_menu`].
#[allow(clippy::too_many_lines)]
fn context_entries(ui: &mut egui::Ui, cx: &mut PaneCx<'_>, entry_of: Option<&Entry>) {
    let actions = cx.app.registry().actions();
    let (action_ctx, answers) = menu_context(cx, entry_of);
    let action_ctx = &*action_ctx;
    let mut any = false;
    let group_start = |ui: &mut egui::Ui, any: &mut bool, shown: &mut bool| {
        if !*shown && *any {
            separator(ui);
        }
        *shown = true;
        *any = true;
    };

    if let Some(target) = entry_of {
        // Open: a folder's Open and Open in new tab first.
        let mut shown = false;
        if target.kind == types::EntryKind::Dir {
            group_start(ui, &mut any, &mut shown);
            if entry(
                ui,
                Some(icons::FOLDER_OPEN),
                &t!("open"),
                cx.keys.text_for(Intent::Open),
                false,
            )
            .clicked()
            {
                cx.requests.push(Request::OpenEntry {
                    pane: cx.pane,
                    id: target.id,
                });
                ui.close();
            }
            if entry(ui, Some(icons::TAB), &t!("open-in-new-tab"), None, false).clicked() {
                cx.requests
                    .push(Request::NewTabAt(cx.tab.location_of(target)));
                ui.close();
            }
        }
        for (index, ids) in FILE_GROUPS.iter().enumerate() {
            if index > 0 {
                shown = false;
            }
            for id in *ids {
                if *id == "menu.copy_as" {
                    let copies = available(actions, COPY_AS, &answers);
                    if copies.is_empty() {
                        continue;
                    }
                    group_start(ui, &mut any, &mut shown);
                    submenu(ui, Some(icons::COPY_AS), &t!("menu-copy-as"), |ui| {
                        for action in copies {
                            action_entry(ui, cx, action_ctx, &**action);
                        }
                    });
                    continue;
                }
                for action in listed(actions, id) {
                    if matches!(*id, "core.paste" | "core.paste_link") {
                        let into = paste_ctx(cx, action_ctx, entry_of);
                        paste_entry(ui, cx, &into, &**action, |ui| {
                            group_start(ui, &mut any, &mut shown);
                        });
                        continue;
                    }
                    listed_entry(ui, cx, action_ctx, &answers, &**action, |ui| {
                        group_start(ui, &mut any, &mut shown);
                    });
                }
            }
        }
    } else {
        for ids in EMPTY_GROUPS {
            let mut shown = false;
            for id in *ids {
                match *id {
                    "menu.select_all" => {
                        group_start(ui, &mut any, &mut shown);
                        intent_entry(
                            ui,
                            cx,
                            Some(icons::SELECT_ALL),
                            &t!("menu-select-all"),
                            Intent::SelectAll,
                        );
                    }
                    "menu.refresh" => {
                        group_start(ui, &mut any, &mut shown);
                        intent_entry(
                            ui,
                            cx,
                            Some(icons::REFRESH),
                            &t!("menu-refresh"),
                            Intent::Refresh,
                        );
                    }
                    id => {
                        for action in listed(actions, id) {
                            if id == "core.paste" {
                                paste_entry(ui, cx, action_ctx, &**action, |ui| {
                                    group_start(ui, &mut any, &mut shown);
                                });
                                continue;
                            }
                            listed_entry(ui, cx, action_ctx, &answers, &**action, |ui| {
                                group_start(ui, &mut any, &mut shown);
                            });
                        }
                    }
                }
            }
        }
    }

    // Extensions: a submenu for each group, or the one entry of a group with
    // one; then Compute hash….
    let mut shown = false;
    for group in extension_groups(actions, &answers) {
        group_start(ui, &mut any, &mut shown);
        if let [one] = group.members.as_slice() {
            let icon = action_icon(&***one).or_else(|| icons::in_menu(group.icon));
            let shortcut = cx.keys.text_for(Intent::Action(one.id()));
            if entry(ui, icon, outside(&one.label().get()), shortcut, false).clicked() {
                cx.requests.push(Request::RunAction {
                    action: one.id(),
                    ctx: action_ctx.clone(),
                });
                ui.close();
            }
            continue;
        }
        let label = group.label.get();
        submenu(ui, icons::in_menu(group.icon), outside(&label), |ui| {
            for action in group.members {
                action_entry(ui, cx, action_ctx, &**action);
            }
        });
    }
    if let Some(hash) = available(actions, &["core.hash"], &answers).first() {
        group_start(ui, &mut any, &mut shown);
        action_entry(ui, cx, action_ctx, &***hash);
    }

    // Info: Calculate size on folders, Properties on a selection, Folder
    // properties on the empty area.
    let mut shown = false;
    group_start(ui, &mut any, &mut shown);
    if action_ctx.selection.iter().any(app::has_contents) {
        intent_entry(
            ui,
            cx,
            Some(icons::CALCULATE),
            &t!("menu-calculate-size"),
            Intent::CalculateSize,
        );
    }
    let label = if entry_of.is_some() {
        t!("properties")
    } else {
        t!("menu-folder-properties")
    };
    intent_entry(ui, cx, Some(icons::INFO), &label, Intent::Inspect);
}

#[cfg(test)]
mod tests {
    use super::{COPY_AS, EMPTY_GROUPS, FILE_GROUPS, action_icon, held};

    /// SPEC.md *Context menu*: every entry of Rick's own has an icon.
    #[test]
    fn every_action_of_ricks_own_in_the_menu_has_an_icon() {
        let fake = std::sync::Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let app = app::App::new(app::Config {
            platform: fake.clone(),
            ui: std::sync::Arc::new(crate::EguiHost::new()),
            extensions: Vec::new(),
            config_dir: Some(platform::ConfigDir::config_dir(fake.as_ref())),
            start: None,
        });
        let listed = || {
            let groups = FILE_GROUPS.iter().chain(EMPTY_GROUPS);
            groups.chain([&COPY_AS]).copied().flatten().copied()
        };
        let mut seen = 0;
        for action in app.registry().actions() {
            if listed().any(|id| id == action.id().0) {
                seen += 1;
                assert!(action_icon(&**action).is_some(), "{}", action.id().0);
            }
        }
        assert!(seen > 15, "{seen} actions of the menu's lists");
    }

    /// SPEC.md *A menu that does not fit*: a card is held in its room the
    /// way egui holds an area on the screen, so that a card that fits
    /// stays where it is placed and one that does not ends inside.
    #[test]
    fn a_card_is_held_within_its_room() {
        let room = egui::Rangef::new(8.0, 392.0);
        // It fits where it is placed: it stays.
        assert!((held(100.0, 200.0, room) - 100.0).abs() < f32::EPSILON);
        // It would run past the bottom: it ends on the room's bottom.
        assert!((held(300.0, 200.0, room) - 192.0).abs() < f32::EPSILON);
        // It would start above the top: it starts on the room's top.
        assert!((held(-20.0, 200.0, room) - 8.0).abs() < f32::EPSILON);
        // As tall as the room: it fills it, wherever it was placed.
        assert!((held(150.0, 384.0, room) - 8.0).abs() < f32::EPSILON);
        assert!((held(0.0, 384.0, room) - 8.0).abs() < f32::EPSILON);
    }
}
