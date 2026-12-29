# ui-egui

`ui-egui` is the only crate that knows egui. Every text it shows goes
through the `t!` lookup with a key of `locales/en.ftl`, which
`.github/scripts/check-strings.py` enforces in CI. Every colour and size it
draws comes from the scheme and density tokens of `theme` (the Figma
collections *Rick* and *Density*, one to one; Light and Dark, Comfortable
and Compact), from which egui's visuals and spacing are derived; its type
is the system's UI and monospace fonts (`fonts`, through the platform's
`SystemFonts`), the UI font's medium weight for headings and what is
current, egui's bundled fonts behind them, the Phosphor icons, and
for a character none of these has the system's fonts that do, looked up
once text with it has been drawn (`fallback.rs`). It renders every window from
the `model` the `app` owns, the first as eframe's root viewport and the
others as viewports of their own drawn in the same frame: the window frame
where the system draws none (`frame`: the shadow frame, a transparent margin
with a shadow and the resize grips, around a transparent window, and the
plain frame, a one-pixel border at the window's edge with the grips on it,
around one that cannot be transparent; `surface` finds out which, once, from
the alpha modes the first window's surface offers, except on X11, where that
answer says nothing without a compositing manager and the plain frame is the
default; `frame` in the `[window]` table of `rick.toml` overrides either),
the title row
on its band (`theme::band`: `bg/titlebar` with the pair the *Title bar
colour* setting wrote into it, the active tab lifting out of it in
`bg/pane`, and everything else in the row — inactive titles, icons, the
divider, hovers, the search box — chosen by contrast with the band, so a
dark band in Light turns the row to light text)
with the burger menu (the application menu, `menus.rs`: a card in the form of
the other menus, 280 px at least, 6 px under its button — New window, the
Layouts submenu and the extensions' submenus; Settings, Keyboard shortcuts
and Extensions; About Rick with the version — every entry with its icon and
the chord the keymap binds to it, spelled *Ctrl* or *Cmd*), the workspace tabs
(one per workspace, titled after the folder in its focused pane, 220 px wide while they fit, all shrinking together down to 100 px when the row is full and, past that, as many as fit with the active one among them and a dropdown button that lists every tab — the rule is `tab_row.rs` — reordered
by drag with the neighbours sliding apart for the gap where it will land, the dragged tab its own ghost lifted with a shadow, a tab of one pane docking into the shown layout on the side targets of the pane under it, the tabs spring-loading under a dragged pane, tab or entries, Escape cancelling the drag of a tab or a pane, a tab dragged outside every window opening a new one, a tab or a pane dragged onto another window landing in its tab row or on its dock targets) and the
search box, the `egui_dock` tree of the shown workspace's split panes, whose
divider positions it reports back for the session,
each pane's toolbar (Back and Forward, the breadcrumb bar — one rounded `bg/subtle` surface with the Up button, the segments and the copy button on it, a border under the pointer, and a menu on a right-click with *Paste from clipboard*, *Copy path* and *Edit path* — the view options menu with the per-type filter, the grab handle that docks the pane on another's dock tiles, the pane's ghost — its own snapshot at a quarter, anchored to the grab point, `drag.rs` — following the cursor), path bar (breadcrumbs per provider: a `rick://` view's
title, the folders above an archive as local segments and the archive and
its contents on the archive provider), file list (the 34 px header band over the columns the tab shows, sorted by a click, moved by a drag and chosen in the header's menu — `columns.rs` —, the collapsible groups of the details list — `groups.rs` —, the rectangle a drag from empty space selects with — `marquee.rs` —, rows with inset rounded hover and selection backgrounds and the cursor ring, the empty-folder message, the portal burst while a folder is read; details, tree, list or
icon view, only the visible rows laid out, names edited in place for
Rename, New file and New folder) and footer (the toolbar's height under a
hairline: the hidden-files toggle, the folder and file counts and the
files' size — *12 of 340* while a filter narrows the list — the selection
pill, and the filter field, 200 px wide where there is room, less beside
a full footer and then only its icon, with the include-subfolders toggle
inside its right end), the Preview tab (toolbar with the media transport, *Copy* and
the info button, content, status bar; one per window, following the focused
explorer, docked and torn out like any tab; Rick's only viewer, laying out
every kind of content a previewer returns itself in `content.rs`: a file
list and a grid as the one table of `table.rs` (a header band whose
dividers resize the columns, rows striped from the second, widths
remembered per previewer), a rendered document; one File info
card for every file (`info_card.rs`: the icon, name, type and size, rows
with a copy button each and *Show all n fields*) — hanging under the info
button while the pointer is on it, pinned above the content per previewer,
and centred with its buttons where there is nothing to show: no previewer
(*Open with…*, and **Install …** or **Enable …** where a plugin that is
not there would show the file), a missing third-party library (*Download*,
*Browse…*, *Retry*, *Where Rick looked*) or a failed preview; the
suggestion bar of `suggestion.rs` under the toolbar where the hex view
shows a file a plugin that is not there claims — one line on `bg/subtle`
with the plugin's name and description, **Install** or **Enable**, **Not
now** and **Don't suggest again**, taking no focus and no key, its buttons
going under the text in a pane too narrow for one line, and the same bar
between an explorer pane's toolbar and its list while the folder holds
the marker of a plugin that is not there, one to a pane; after **Install**
the bar and the card's button go, since the plugin is loaded; after
**Enable**, and after an install that waits for the next start, the bar
that offered the plugin reads *Git is installed.
Restart Rick to use it.* with **Restart now** until the pane leaves the
file or the folder, the card has **Restart now** in the button's place,
and a kind chosen in the menu of *Connect…* is followed by a notice; on a
Rick a package manager installed, **Install** opens the Extensions dialogue on the
plugin; the Portal
burst while a preview loads and a glyph with *No file selected* when
there is none), the side panel (rows
`sidebar/item-height` tall inset from the panel's edges; the editable
Places list, whose rows lift out and slide apart while one is dragged, its
Edit… dialogue and keyboard, Favorites,
Recent and the Trash view among the places, the Trash row's pill with the
trash's size tinted by its disk share; the row the focused pane is in
marked; the This Machine section, and Network and Cloud while they hold
something, under headers with a folding caret, the drives with a usage bar
and Eject, or *Not mounted* for one that is not mounted yet, nothing
indented; and the *Connect…* row, whose menu lists the network share with
the dialogue of `share_dialog.rs`, the kinds of connection the loaded
plugins add and the kinds of the suggested plugins — the title with
`DOWNLOAD_SIMPLE` and the size of the plugin's package, which choosing it
installs, or *Enable* for a plugin that is on the disk and disabled;
the section overviews drawn as drive tables in the pane) with the
operations drawer floating over its foot — along the window's foot while
the panel is hidden — (a `bg/card` card with its summary *2 running ·
2 waiting*, the overall percentage and bar, collapsible to that line; a
block per running job with its icon, title, pause and cancel, a thin bar
and the bytes or items done of total with throughput and time left; the
waiting jobs with why they wait; finished jobs as compact rows; rows that
scroll beyond a cap), the dialogue frame in `dialog.rs` (a `dialog/bg`
modal with 12 px corners and a shadow: the header with an icon, title and
secondary line, a scrolling body, the footer with the note and the
buttons; a form's fields — those with a clipboard rule opening with what
the rule takes from the clipboard, read once as the dialogue opens — in a
label-left grid with cards, disclosure
cards, segmented controls, switches, file pickers and the preview as a
card of effects — the install dialogue's shape — taken by every form,
prompt and confirmation an action asks), the shared controls in
`widgets.rs`, the one row every setting, form field and described switch
is (`row.rs`: 4 px between the title and its description, the two centred
on the row's control, and the controls of a card or page in one column),
the one copy button every copy control is
(`copy_button.rs`: after a click the tick in `status/success` and
*Copied* for 1.5 s, then the button as it was), the paste-conflict dialogue (`conflict.rs`: *Replace file?* with its
place among the job's conflicts, the existing and the arriving entry as two
cards, Skip, Replace or Merge, and Keep both as the default, 520 px wide
whatever the name; the same frame names an item that failed, with its
path and the reason, and has Retry, Skip and Skip all), the question dialogue an extension asks through, the
Properties dialogue (`properties.rs`, on the shared shell at 560 px: the
entry's icon, name, type and size in the header and two tabs — *General*,
groups of rows for where it is, what a link resolves to, its size, a
folder's contents as the application counts them, its dates and whether it
is hidden, with a copy button on every path and *Open target folder* for a
link; *Permissions*, for a local entry, its owner and group as dropdowns,
the mode bits as a grid with the octal field, the ACL opened in place as a
table that moves with the grid, and *Apply to enclosed items*; and its
drive variant, `properties/drive.rs`, opened by *Properties* on a drive
card or on a row of the drive table: one page with the volume, its
capacity with the drive card's usage bar and its flags, *Eject* and
*Format…* in the footer, following the drive as the model's volumes have
it), the Hash
dialogue (620 px in the dialogue frame: *File
hashes* with the file's name and size and a close button; the *VERIFY*
field on top, prefilled from the clipboard when it holds a hash and
compared live against every row — a `status/success` border, the
*Matches SHA-256* pill and the tinted row on a match, `status/danger` and
*No match* otherwise; a card per file with the MD5, SHA-1, SHA-256 and
BLAKE3 rows, each with its monospace value and a copy icon; the *Format*
segmented control; *Copy all* and *Done* in the footer; the portal burst
with the progress line and bar while the job runs, when *Cancel* stops it
and closes the dialogue), the integration dialog in `integration.rs`
(*Set up Rick on this system*, 560 px in the dialogue frame, opened once
when the check the shell asks for after its first frame finds an item
missing or reset: the app icon, the title and the line naming the system
and the desktop; *Install for* with *All users* shown and not yet to be
chosen; a card with a row per item — icon, title, the line that says what
is written where, a *Best effort* pill, a switch that starts on, and for
a file of another origin in the item's way a notice with *Replace*; the
line about passwords; *Don't ask again*, *Not now* and *Apply N items*,
with the progress line in the footer while the rows are set up), the
keyboard focus (`focus.rs`: the file list as one stop on Tab's way through
the controls, and the one ring painted around whatever has the focus), the
Menu key, which egui does not know (`menu_key.rs` runs eframe's application
behind a handler that sees it first), the context menu (a 260 px card of the spec's groups — Open, Edit with the *Copy as* submenu, Change with the destructive pair in `status/danger`, the extension groups as submenus or single entries, Info — each entry with an icon slot, its label and its shortcut, hidden when it does not apply; on the empty area New folder and New file, Paste, Select all, Open terminal here, Refresh and Folder properties; a card with more entries than the window has room for is as tall as fits, 8 px clear of the window's top and bottom edges, and scrolls, its submenus and the application menu alike; the menus that are not built from a selection — of the side panel's rows, headers and drive cards, of an overview's rows, and the address bar's folded ancestors — are the same card, through `menus::card` and its entries) and command palette
built from the action registry, the keyboard shortcut table, the Settings
window in `settings_ui.rs` (880 × 640, a viewport of its own where the
backend has them and an area over the main window otherwise: the
`bg/panel` column with the title, the search field that narrows the
categories and rows to those whose label or description match, and the
category list — General, View, Appearance, Integration, then *PLUGINS*
with a row per plugin that declares settings; the page at the right with
its title, a round close button and grouped cards, one row per setting
with its label, description and control: a switch, a dropdown, a
segmented control or a text field; the Integration page starts with the
line naming the system, the desktop and the last check beside *Check
again*, lists every integration item with the line its state words and
its pill — *Set up*, *Reset by system* with *Restore*, *Skipped* or *Not
set up* with *Add*, *Unsupported* — and has the switches for shell
integration and the check at startup and *Reset choices*) and the Keyboard
shortcuts dialogue (`shortcuts`: the categories with one per plugin that
contributes actions, the search field that takes a name or a pressed
chord, key caps, recording in the shortcut cell, the reset button of a
changed row and the *also:* chip of a chord bound twice) and the Extensions
dialogue (`extensions`: the plugins grouped by what they contribute, each
with its enable switch and an amber dot when it needs attention; the
chosen plugin's details with the manifest's description, the attention
card and an info card whose rows copy; *Settings*, *Open folder*, *Remove*
for a user's plugin and *Install from file…*; the *Installed · Available*
control over the list, the plugins the registry offers with their sizes,
the details of one with **Install**, the line that says why there is no
list with *Check now* where checking can help, *Restart now* while
anything waits for the next start, and for a plugin with an update the
card that reads the host's reason with **Update**, the header's count and
**Update all** in the footer and in the notice of the start that found
them — a notice can carry one button, and then stays until it is pressed
or dismissed; *Install from URL…* with its prompt for an `https://`
address, and in a Rick a package manager installed the command with its
copy button in place of **Install**; *Not suggested* with **Suggest
again** in the details of a plugin whose suggestions were silenced), and drag and drop of entries: rows are drag
sources, folders, pane space, breadcrumb segments and tab headers are drop
zones with the ghost, the live indicator and spring-loading in between (a
pane at the Trash view trashes what lands in it); the side panel is never a
file-operation target, a dragged folder becomes a place at the insertion
line and files are refused with the not-allowed indicator; a drag that
leaves the window is handed to the platform's drag source one frame later,
once the ghost is gone, and followed until the platform says it ended; a
drop from outside lands where the platform says the cursor is, or in the
focused pane's folder where it cannot say. When an integration apply
ends with Rick installed to the standard location, the shell saves the
session and hands the installed binary to the `Relaunch` hook the binary
gave it. It never mutates
the model: everything the user does becomes a `Command` handed to `app`,
and it re-renders from the model. It depends on `types`, `runtime`,
`platform`, `ext`, `vfs-local` (the local provider's id, for dropped
paths), `vfs-rick` (the virtual locations' titles and ids), `model` and
`app`; only `rick` and
`tests` may depend on it.
