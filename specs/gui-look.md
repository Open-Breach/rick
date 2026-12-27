# GUI

Related: specs/gui-title-row.md, specs/gui-dialogues.md

A side panel on the left gives one-click access to the places that matter; the main area holds the workspaces — each a layout of panes — and the preview. The look follows GNOME and libadwaita (Linux first): calm, friendly and accessible, on a 6 px grid with rounded controls, in place of the Visual Studio Code-like chrome of 0.1 and 0.2. The design file is the Figma page *Main view* of *Rick — FileExplorer* (issue 60); this chapter records its decisions, and where the file and this document disagree the question goes into the pull request, never to the code. The look after 0.6.2 is newer than the file: filled folders, the breadcrumb bar and the selection pill as focus cues, the current place in the side panel, headers in sentence case, a column header without a tint, drive rows without a card and the filter as an icon are as this document says, not as the frames draw them.

Default layout: the side panel on the left; one workspace tab holding one explorer pane with the preview pane to its right; the side panel is collapsible and can dock right, the preview is a pane like any other and can sit below or in its own window, and every pane's footer holds its status and its filter.

## Look and feel

**Scheme tokens.** Every colour the interface draws comes from a named token set, the *scheme*; no widget hard-codes a colour, and the egui `Visuals` are derived from the tokens, never the other way round. The token names and values are the Figma variable collection *Rick*, one to one, and its two modes are the two schemes Rick ships, *Light* and *Dark*. A scheme is a swappable value, so further schemes can follow without touching a widget; which schemes beyond these two, and whether a user may define one, is not designed yet.

| Token | Light | Dark | Use |
| --- | --- | --- | --- |
| `bg/window` | `#ededed` | `#2b2b2b` | The window background behind the panes |
| `bg/titlebar` | `#ece0db` | `#332c2c` | The band of the title row. The values are the *Dusty rose* preset; the *Title bar colour* setting, unless it is *Follow system*, which it can be only while *Follow system colours* is on (*System colours*), writes the chosen pair into the token (see *Title row*) |
| `bg/panel` | `#f7f7f7` | `#262626` | The side panel, and the header band of the tables in previews |
| `bg/pane` | `#fafafa` | `#1e1e1e` | Panes, the active workspace tab, text fields |
| `bg/card` | `#ffffff` | `#2e2e2e` | Cards, menus, the operations drawer, the tables in dialogues |
| `bg/subtle` | `#ececec` | `#333333` | The surface of the breadcrumb bar in the focused pane, hovered rows and buttons, the tracks of the drawer's bars |
| `bg/control` | `#e4e4e4` | `#3a3a3a` | Resting controls: segmented backgrounds, the icon-size group, the round cancel button, secondary buttons; a hovered segment and the hovered Up button on the breadcrumb bar |
| `bg/selected` | `#90d1ff` | `#2e5e8f` | Strong selection, reserved; the lists use the soft one |
| `bg/selected-soft` | `#cfe6ff` | `#24456a` | Selected rows in the focused pane, the active menu entry, the active settings category, active toggles, the selection pill of the focused pane |
| `bg/selected-inactive` | `#e4e4e4` | `#3a3a3a` | Selected rows and the selection pill in a pane without focus, the current place in the side panel |
| `bg/active` | `#90d1ff` | `#2e5e8f` | A tool button while pressed |
| `bg/track` | `#e0e0e0` | `#3d3d3d` | The track of a drive's usage bar |
| `bg/switch-off` | `#8e8e8e` | `#7a7a7a` | A switch that is off |
| `text/primary` | `#2b2b2b` | `#ededed` | Body text |
| `text/secondary` | `#646464` | `#a6a6a6` | Column headers, section headers, footer statistics, the Size, Type and Modified columns, inactive tabs, detail lines, shortcuts in menus |
| `text/placeholder` | `#737373` | `#979797` | Placeholder text in fields |
| `text/on-selected` | `#1f528c` | `#a9d2ff` | Text on `bg/selected-soft` |
| `icon/default` | `#4a4a4a` | `#cfcfcf` | Icons at rest |
| `border/default` | `#d6d6d6` | `#3d3d3d` | Hairlines, dividers, field and card borders, the window border |
| `border/strong` | `#8c8c8c` | `#777777` | Checkbox borders and other small controls that need more contrast; on the breadcrumb bar, the divider after the Up button and the border of the hovered bar |
| `accent/focus` | `#2873c0` | `#4ea1ff` | Blue text, focus rings, the icon of an active toggle, the icon of the current place in the side panel, a switch that is on, progress bars, the portal animations, the filter-active dot |
| `accent/button` | `#2a77c6` | `#2975c7` | The background of a primary button, with white text on it |
| `accent/usage` | `#3c84c2` | `#5ab0ff` | The fill of a drive's usage bar, folder icons (*Icons*, below) |
| `status/success` | `#1d7943` | `#6fd49a` | A hash that matches: field border, pill text, row label; the tick of a copy button that has copied |
| `status/success-bg` | `#d9f2e0` | `#1e3b2a` | The *Matches* pill |
| `status/success-row` | `#edfaf0` | `#1b2e22` | The matching hash row |
| `status/warning` | `#8c5c00` | `#f2c46b` | Warning text, such as the missing version in the installer |
| `status/warning-border` | `#c27d0b` | `#d98c0d` | The border of a field with a warning |
| `status/danger` | `#b3261a` | `#ff8a80` | Destructive menu entries (*Move to trash*, *Delete permanently*), a hash that does not match, errors |
| `trash/low-bg`, `trash/low-text` | `#e2e2e2`, `#5c5c5c` | `#3a3a3a`, `#bdbdbd` | The Trash pill under 1 % |
| `trash/mid-bg`, `trash/mid-text` | `#fce8b2`, `#8a5a00` | `#4a3a12`, `#f2c46b` | The Trash pill from 1 % to 5 % |
| `trash/high-bg`, `trash/high-text` | `#f9d3d0`, `#a61b12` | `#4d2220`, `#ff9c93` | The Trash pill over 5 % |
| `dialog/bg` | `#fafafa` | `#2a2a2a` | The background of dialogues and of the settings window |

`accent/focus` and `accent/button` stay separate: the first is for blue text, focus and active states, the second only for the filled primary button. Every text-on-background and control pair in both schemes meets WCAG contrast — 4.5:1 for text, 3:1 for controls and icons — and a unit test holds the shipped pairs to it; a pair added later is checked the same way before it ships. The scheme follows the system by default, light or dark, with a manual override (the `theme` setting: `system`, `light`, `dark`); the syntax highlighting of previews follows the scheme, and so does everything else that asks for light or dark (thumbnails included): they go by the scheme the window shows, never by the setting. Where the answer comes from: on macOS and Windows from the window system; on Linux, where the window system gives none, from the settings portal's `org.freedesktop.appearance` `color-scheme` and its change signal, or, where there is no portal, from GNOME's `org.gnome.desktop.interface color-scheme`. A change while Rick runs is followed without a restart. Where the desktop gives no answer, or says it has no preference, the window system decides as before. While a desktop theme is followed (*System colours*, below), light or dark comes from the theme instead, not from the `theme` setting and not from the portal. The accent-colour setting of 0.1 and 0.2 stays withdrawn: there is no picker for a free accent, and the old `accent` key is read and dropped. Instead Rick follows the **system's accent colour**, experimentally and on by default, where the desktop reports one: on Linux, in this order, the first that has an accent: the settings portal's `org.freedesktop.appearance` `accent-color`; the `accent` key of Omarchy's `omarchy/current/theme/colors.toml`, where an Omarchy theme folder exists, in the state folder (`$XDG_STATE_HOME`, by default `~/.local/state`) or in `~/.config` where an older Omarchy keeps it there, whichever exists, which Rick only reads (a missing file or key, or one that does not read, is no accent); GNOME's `accent-color`, read only where `XDG_CURRENT_DESKTOP` names GNOME, so that its default left behind on another desktop does not count; on macOS and Windows the system settings' accent. A change while Rick runs is followed on Linux, an Omarchy theme switch included. From the one colour come the three accent tokens of both schemes: `accent/button` is the colour itself; `accent/focus` is the same hue made darker in the light scheme and lighter in the dark one until it reaches 4.5:1 on `bg/pane`; `accent/usage` the same until it reaches 3:1 on `bg/track`. Text and icons on `accent/button` (and on a filled `accent/focus`) are chosen by contrast with it, white or `text/primary` of the light scheme, as on the title band. The accent is what every desktop can give; on Omarchy the whole scheme is taken from the desktop's theme, in layers (*System colours*, below). A system accent or a followed theme may break the checked pairs, which is accepted: it is why the feature is experimental. The switch *Follow system colours (experimental)* in *Appearance* (`system_accent`, default `true`) turns both off; off, or where the desktop reports neither a theme nor an accent, Rick uses its own scheme exactly. The contrast rule and its test hold Rick's own *Light* and *Dark* schemes and the presets of *Title bar colour*, and nothing that comes from the desktop. `bg/titlebar` is the one token a setting writes: the scheme stays a swappable set, the *Title bar colour* setting replaces the token's two values unless it is *Follow system*, and what is drawn on the band is chosen by contrast with it (*On the band* under *Title row*), so the rule holds for every preset and for a colour the user picks.

**System colours.** The colours of the window come in layers, lowest first; a layer covers the one below only where it has something to say.

1. **Rick's own scheme**, *Light* or *Dark*, as above.
2. **The desktop's colours** (experimental). On Omarchy the whole scheme is taken from the current theme, the `colors.toml` the accent is read from, by the table below. Where the desktop has no theme Rick reads, the accent alone is followed, from the portal or GNOME, or from the system settings on macOS and Windows, as above. Where the desktop reports no accent either, this layer is empty.
3. **The user's own colour choices.** *Title bar colour*, when it is a preset or *Custom*, replaces the band and nothing else, whatever lies below it (*Title row*).

The switch *Follow system colours (experimental)* in *Appearance* is the master switch of the second layer; its key stays `system_accent`, the name of the switch it began as, default `true`. Off, the whole application uses Rick's own scheme exactly and nothing comes from the desktop, neither a theme nor an accent. On, Rick takes what each desktop gives: the whole theme on Omarchy, just the accent elsewhere, and Rick's own scheme where there is neither. The theme folder is only read, never written; following a theme writes nothing to the user's settings either; and a theme switch while Rick runs is followed, the whole scheme at once.

The switch takes the *Follow system* choice of *Title bar colour* with it, since that choice means something only while the second layer is there. Turned on, it sets *Title bar colour* to *Follow system*, whatever the choice was, so that the band follows the desktop at once; the user can pick another band afterwards. Turned off, a *Follow system* choice becomes *Dusty rose*, Rick's own band, and a preset or *Custom* stays; *Follow system* is then no choice at all, and the settings do not show its tile (*Settings window*, Appearance). A `rick.toml` with the switch off that names *Follow system* or no band is read as *Dusty rose*.

While a theme is followed, light or dark comes from the theme, not from the `theme` setting and not from the portal: from its `mode` key, `light` or `dark`, or from `theme_type`, the key's older name; in a theme without either, light where the theme folder holds a file `light.mode`, or where the red, green and blue of `background` add up to more than 382, which is Omarchy's own rule, and dark otherwise. The *Theme* control keeps its value and decides again as soon as no theme is followed. Everything that asks for light or dark gets the theme's answer.

A followed theme is drawn as it is: the contrast rule above is not applied to it. In the table, bg is the theme's `background`, fg its `foreground`, accent the accent Rick follows (on Omarchy the theme's own `accent`), and mix(a, b, t) is a moved towards b by the share t, each sRGB channel on its own.

| Token | From the theme |
| --- | --- |
| `bg/pane`, `dialog/bg` | bg |
| `bg/window` | mix(bg, fg, 0.04) |
| `bg/titlebar` | mix(bg, fg, 0.12), unless the user chose a band |
| `bg/panel` | mix(bg, fg, 0.03) |
| `bg/card` | mix(bg, fg, 0.02) |
| `bg/subtle` | mix(bg, fg, 0.07) |
| `bg/control`, `bg/track` | mix(bg, fg, 0.11) |
| `bg/switch-off` | mix(bg, fg, 0.45) |
| `bg/selected-soft` | mix(`selection`, accent, 0.25) |
| `bg/selected-inactive` | `selection` |
| `bg/selected`, `bg/active` | mix(bg, accent, 0.45) |
| `text/primary` | fg |
| `text/secondary` | mix(fg, bg, 0.35) |
| `text/placeholder` | mix(fg, bg, 0.45) |
| `text/on-selected` | `selection_foreground` where an older theme has it, else fg |
| `icon/default` | mix(fg, bg, 0.2) |
| `border/default` | mix(bg, fg, 0.13) |
| `border/strong` | mix(bg, fg, 0.4) |
| `accent/button`, `accent/focus`, `accent/usage` | From accent as above, on the `bg/pane` and `bg/track` of this table |
| `status/danger` | `red` |
| `status/success`, `status/success-bg`, `status/success-row` | `green`, mix(bg, `green`, 0.2), mix(bg, `green`, 0.1) |
| `status/warning`, `status/warning-border` | `yellow`, mix(bg, `yellow`, 0.8) |
| `trash/low-bg`, `trash/low-text` | As `bg/control`, as `text/secondary` |
| `trash/mid-bg`, `trash/mid-text` | mix(bg, `yellow`, 0.2), `yellow` |
| `trash/high-bg`, `trash/high-text` | mix(bg, `red`, 0.2), `red` |

The keys are those of the `colors.toml` Omarchy ships: `mode`, `background`, `foreground`, `accent`, `selection`, `red`, `green`, `yellow`. An older theme names some of them differently, and its names are read where the newer one is missing, as Omarchy's own applications read them: `theme_type` for `mode`, `selection_background` for `selection`, and `color1`, `color2` and `color3` for `red`, `green` and `yellow`; `selection_foreground` exists only there. The band is the strongest of the surfaces, three times the step of `bg/window`, so that the active workspace tab, which is `bg/pane`, lifts out of it about as far as it does out of *Dusty rose* in Rick's own schemes: 1.3:1 for the middle one of the themes Omarchy ships, against 1.2:1 there; at half that share the tab can hardly be told from the band. The selection of the focused pane is not the theme's `selection` as it is: that grey lies one step from the background, no further from a hovered row than from the selection of the pane without focus, so it is the selection of the pane without focus, and the focused pane's is the same grey moved a quarter of the way to the accent.

A colour the theme lacks, or one that does not read, is the same token of Rick's own scheme of the theme's lightness: `bg/pane` for `background`, `text/primary` for `foreground`, and for any other colour the tokens of its rows. Without `selection`, `bg/selected-soft` is mix(bg, accent, 0.25) and `bg/selected-inactive` is as `bg/control`. With no accent from anywhere, the accent tokens, `bg/selected` and `bg/active` are Rick's own, `bg/selected-soft` is `selection` as it is, or Rick's own without one, and `bg/selected-inactive` is as `bg/control`.

**Density.** Spacing comes from a second token set, the Figma collection *Density*, with two modes the user chooses in Settings → Appearance: *Comfortable*, the default, and *Compact*. The row-density setting of 0.1 and 0.2 with its three levels is replaced by these two. Everything on the 6 px grid derives from them; no widget hard-codes a size.

| Token | Comfortable | Compact | Use |
| --- | --- | --- | --- |
| `titlebar/height` | 40 | 34 | The title row |
| `tab/height` | 34 | 28 | A workspace tab, sitting on the bottom edge of the title row |
| `button/size` | 34 | 28 | A square tool button; a toolbar and a footer are `button/size` plus twice `space/toolbar-y` tall |
| `search/height` | 28 | 22 | The search box in the title row |
| `row/height` | 32 | 24 | A row of the file list |
| `sidebar/item-height` | 34 | 22 | A row of the side panel |
| `space/row-x` | 12 | 6 | Horizontal padding of list rows and side-panel rows |
| `space/toolbar-x` | 12 | 8 | Horizontal padding of toolbars and footers |
| `space/toolbar-y` | 6 | 4 | Vertical padding of toolbars and footers |
| `radius/control` | 6 | 4 | Corner radius of buttons, fields, chips and side-panel rows |

Fixed whatever the density: 16 px icons; a 34 px column header; 220 px workspace tabs with 10 px top corners; a 320 px search box; 4 px progress and usage bars; 30 px entries in the context menus and 32 px in the View options menu and the application menu; 8 px corners on cards, drive cards and menus; 12 px on dialogues and the operations drawer; fully round pills.

**Typography.** The system UI font — the one the desktop uses for its own windows — at 13 px for body text, 12 px for secondary text (column headers, footer statistics, detail lines, shortcuts in menus) 12 px medium in `text/secondary`, in sentence case, for the section headers of the side panel, the category list of the settings, the operations drawer and the titled groups of a menu, and 11 px medium for pills and, as letter-spaced capitals, for the headings inside dialogues; Ubuntu in the Figma file is a stand-in, not a choice. Hashes, paths in dialogues and tables, and code are set in the system monospace font. The font-size setting stays and scales the whole interface. A character the UI font lacks is drawn with a font of the system that has it, looked for off the UI thread the first time such a character is shown; nothing is loaded before that, nothing is bundled or downloaded for it, and a character no font has is looked for once.

**Icons.** Phosphor is the icon set, through the `egui-phosphor` crate, regular weight at 16 px in `icon/default`. The one exception is a **folder that is content**: in the views of the file list, in the results of a search and on the active workspace tab it is `FOLDER` in the fill weight and `accent/usage`, on a selected row too, so that folders and files are told apart at a glance; files stay outlines in `icon/default`, `text/on-selected` on a selected row of the focused pane. A folder icon that stands for a place or an action — in the side panel, in menus, in dialogues, on an inactive tab — is an outline as every other icon. The icons in the Figma file are stand-ins drawn in Phosphor style; the app uses the real glyphs. Every glyph in the application comes from the set — tool buttons, tab icons, file-type icons, badges, menu entries, the empty-folder illustration — and no Unicode symbol character is ever used as an icon, so no glyph can fall back to a box. Back and Forward are `ARROW_LEFT` and `ARROW_RIGHT`, the Up button of the breadcrumb bar `ARROW_UP`, refresh `ARROW_CLOCKWISE`, copy `COPY` and `CHECK` once it has copied, the view options `SLIDERS_HORIZONTAL`, the pane handle `DOTS_SIX_VERTICAL`, the hidden-files toggle `EYE` and `EYE_SLASH`, a waiting job `HOURGLASS`, the hash dialogue `HASH`.

**Controls.** Tool buttons are ghost buttons, `button/size` square with `radius/control` corners: no frame at rest, `bg/subtle` on hover, `bg/active` while pressed; an active toggle keeps a tint, `bg/selected-soft` behind an icon in `accent/focus` — the fill weight no longer marks an active toggle. This holds for Back and Forward too, which show no fill at rest whether they can be used or not. On the breadcrumb bar, whose surface can be `bg/subtle` itself, the hover is `bg/control` (*Path bar* under Main area). A primary button is filled `accent/button` with white text; a secondary button is `bg/control` with `text/primary`; a caution button, for a choice that overwrites something, is `trash/mid-bg` with `trash/mid-text` — the amber of the Trash pill's middle level, not the red of a destructive entry; a disabled button fades to 50 %. A text field is `bg/pane` with a 1 px `border/default` border and `radius/control` corners, the border `accent/focus` while it has focus; a leading icon sits inside it. A switch is a 32 × 18 pill, `accent/focus` when on, `bg/switch-off` when off, with a white knob. A segmented control is a `bg/control` track with the chosen segment raised as a `bg/card` tile. A checkbox is 16 px with a `border/strong` border, filled `accent/focus` with a white check when ticked. A pill is fully round with 11 px medium text and 8 px horizontal padding. A card is `bg/card` with a 1 px `border/default` border and 8 px corners; rows inside it are separated by hairlines. A menu is a `bg/card` card with a soft shadow; its entries are 30 px tall with a 16 px icon slot, a 13 px label, and the shortcut in 12 px `text/secondary` at the right edge; the hovered or active entry is `bg/selected-soft`; groups are separated by hairlines and, where the menu has titled groups, headed by 12 px medium in `text/secondary`, in sentence case. A menu is as wide as its longest entry needs, label, gap and shortcut together, and never under the width given for it: no label of Rick's own is cut. Only a name from outside, a file's or a plugin's, is cut with an ellipsis, where the menu would grow past 400 px.

**Copy buttons.** Every copy button — the breadcrumb's, the path rows of the properties dialogue, the rows of the File info card, the hash rows, the summary rows of a form's dialogue, *Copy* in the preview pane's toolbar, the extensions dialogue, *Copy details* in About — answers a click in the same way, so that the user sees it worked: the glyph changes from `COPY` to `CHECK` in `status/success`, the tooltip reads *Copied* while the tick shows, and after about 1.5 s the button is as it was. The box keeps its size and nothing moves; the glyphs fade into each other, and with reduced motion they swap without a fade. A button with a label keeps the label and swaps the glyph. Where a copy raises a toast (*Details copied*, *Copied n characters*), the toast stays as it is. They are one widget, so a copy button added later answers alike.

## Loading animations

Rick's own loading animations are the **portal family**: an abstract portal in `accent/focus`, built in code with the egui painter — the Figma frames under *Loading indicators* only approximate the motion. The reduce-motion setting of the system turns both into a still portal: the rings stop and nothing flies.

**Portal spinner.** Three arc rings around a softly pulsing glow, rotating at one, two (reverse) and three times the base speed, one loop about a second; 18 px as the icon of a running copy or move job in the operations drawer (waiting jobs keep the hourglass), 24 px as its base size elsewhere.

**Portal burst.** 96 px: the spinner's rings and glow with solid folder and file glyphs spiralling out of the portal, tumbling in different directions and fading as they go. It is shown centred in the content area wherever the file list or the preview pane is loading or busy, with one status line under it (*Reading folder… N items so far*, *Loading preview…*), and in the hash dialogue while hashing. It replaces every skeleton-row placeholder.

## Accessibility

Every icon-only control — tool buttons, the toggles, the pane handle, the round cancel buttons, the per-row copy icons, the close buttons, a drive card's eject button — carries an accessible name through AccessKit, the same text its tooltip shows, so a screen reader can announce it; a read-only drive's bar carries *Read-only* as its accessible description, the text of its tooltip. The controls 0.4 adds are held to the same rule: the preview pane's info button and the pin of its card, the copy button of every row in the File info card and in the dialogues (*Copy Location*), the reset button of a shortcut (*Reset to default: Ctrl+F2*), the remove button of an ACL entry, the open-folder button of a missing library's *Destination* row (*Open folder*), the swatch tiles of *Title bar colour* (the preset's name), the column dividers of a table in a preview (*Resize column Name*) and the close button of a toast. Keyboard focus is always visible as the 2 px `accent/focus` ring. Tab goes through the title row, the side panel, the toolbar, the list, the footer and the preview; the list is one stop. A control with the focus keeps only the keys it uses itself, a text field and a console keep all of them, and every other key goes to the list. Escape on a control returns the keyboard to the list. Colour never carries a meaning alone: a match has its pill, a destructive entry its label, a filter its dot beside the icon. Every colour pair in both schemes meets the contrast rule under *Look and feel*.
