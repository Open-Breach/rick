//! The scheme and density tokens of SPEC.md's *Look and feel*, and the egui
//! style derived from them.
//!
//! A [`Scheme`] is the colour token set: one field per variable of the Figma
//! collection *Rick*, with the variable's name and value, and the
//! collection's two modes as the two schemes Rick ships, [`Scheme::LIGHT`]
//! and [`Scheme::DARK`]. [`Metrics`] is the *Density* collection the same
//! way, [`Metrics::COMFORTABLE`] and [`Metrics::COMPACT`]. [`apply`]
//! installs a density on a context: egui's `Visuals` and `Spacing` are
//! derived from the tokens for both of egui's themes, never the other way
//! round, and the active sets are kept in the context so a widget that
//! needs a token egui has no field for reads it through [`scheme`] and
//! [`metrics`]. No widget hard-codes a colour or a size: what is not a
//! token here is one of the fixed constants below.
//!
//! The scheme is a value, not a palette baked into the widgets, so a
//! further scheme is one more constant and a setting, not a change to a
//! widget.
//!
//! What a window draws with is Rick's own scheme with up to three layers
//! over it ([`Layers`], specs/gui-look.md): the desktop's theme where one
//! is followed ([`Scheme::from_omarchy`]), the system's accent
//! ([`Scheme::with_accent`]), and the band the user chose for the title
//! row.

use egui::style::{HandleShape, Selection, TextCursorStyle, WidgetVisuals, Widgets};
use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2, Visuals};
use model::Density;
use platform::ThemeColours;

/// A `#rrggbb` literal as a colour, at compile time.
const fn hex(text: &str) -> Color32 {
    const fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => panic!("not a hex digit"),
        }
    }
    const fn byte(high: u8, low: u8) -> u8 {
        nibble(high) * 16 + nibble(low)
    }
    let b = text.as_bytes();
    assert!(b.len() == 7 && b[0] == b'#', "a colour is #rrggbb");
    Color32::from_rgb(byte(b[1], b[2]), byte(b[3], b[4]), byte(b[5], b[6]))
}

macro_rules! scheme {
    ($( $(#[$doc:meta])* $field:ident => $name:literal, $light:literal, $dark:literal; )*) => {
        /// The colour tokens of one scheme: the Figma collection *Rick*,
        /// one field per variable, named as the variable is.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Scheme {
            /// The scheme's name, as Settings shows it.
            pub name: &'static str,
            /// Dark backgrounds with light text.
            pub dark: bool,
            $( $(#[$doc])* pub $field: Color32, )*
        }

        impl Scheme {
            /// The *Light* mode of the collection.
            pub const LIGHT: Self = Self {
                name: "Light",
                dark: false,
                $( $field: hex($light), )*
            };

            /// The *Dark* mode of the collection.
            pub const DARK: Self = Self {
                name: "Dark",
                dark: true,
                $( $field: hex($dark), )*
            };

            /// The variables' names, in the collection's order.
            pub const NAMES: &'static [&'static str] = &[$($name,)*];

            /// Every token with its Figma name, in the collection's order.
            #[must_use]
            pub fn tokens(&self) -> Vec<(&'static str, Color32)> {
                vec![$(($name, self.$field),)*]
            }

            /// The token with a Figma name, `bg/window` and so on.
            #[must_use]
            pub fn token(&self, name: &str) -> Option<Color32> {
                match name {
                    $( $name => Some(self.$field), )*
                    _ => None,
                }
            }
        }
    };
}

scheme! {
    /// The title row and the window background behind the panes.
    bg_window => "bg/window", "#ededed", "#2b2b2b";
    /// The side panel.
    bg_panel => "bg/panel", "#f7f7f7", "#262626";
    /// Panes, the active workspace tab, text fields.
    bg_pane => "bg/pane", "#fafafa", "#1e1e1e";
    /// Resting controls: segmented backgrounds, the round cancel button,
    /// secondary buttons.
    bg_control => "bg/control", "#e4e4e4", "#3a3a3a";
    /// Strong selection, reserved; the lists use the soft one.
    bg_selected => "bg/selected", "#90d1ff", "#2e5e8f";
    /// A tool button while pressed.
    bg_active => "bg/active", "#90d1ff", "#2e5e8f";
    /// Body text.
    text_primary => "text/primary", "#2b2b2b", "#ededed";
    /// Column headers, section headers, footer statistics, the secondary
    /// columns, inactive tabs, detail lines, shortcuts in menus.
    text_secondary => "text/secondary", "#646464", "#a6a6a6";
    /// Icons at rest.
    icon_default => "icon/default", "#4a4a4a", "#cfcfcf";
    /// Hairlines, dividers, field and card borders, the window border.
    border_default => "border/default", "#d6d6d6", "#3d3d3d";
    /// The fill of a drive's usage bar.
    accent_usage => "accent/usage", "#3c84c2", "#5ab0ff";
    /// Selected rows in the focused pane, the active menu entry, the active
    /// settings category, active toggles, the selection pill.
    bg_selected_soft => "bg/selected-soft", "#cfe6ff", "#24456a";
    /// Selected rows in a pane without focus.
    bg_selected_inactive => "bg/selected-inactive", "#e4e4e4", "#3a3a3a";
    /// Blue text, focus rings, the icon of an active toggle, a switch that
    /// is on, progress bars, the portal animations, the filter-active dot.
    accent_focus => "accent/focus", "#2873c0", "#4ea1ff";
    /// The track of a drive's usage bar.
    bg_track => "bg/track", "#e0e0e0", "#3d3d3d";
    /// The Trash pill under 1 %.
    trash_low_bg => "trash/low-bg", "#e2e2e2", "#3a3a3a";
    /// The text of the Trash pill under 1 %.
    trash_low_text => "trash/low-text", "#5c5c5c", "#bdbdbd";
    /// The Trash pill from 1 % to 5 %.
    trash_mid_bg => "trash/mid-bg", "#fce8b2", "#4a3a12";
    /// The text of the Trash pill from 1 % to 5 %.
    trash_mid_text => "trash/mid-text", "#8a5a00", "#f2c46b";
    /// The Trash pill over 5 %.
    trash_high_bg => "trash/high-bg", "#f9d3d0", "#4d2220";
    /// The text of the Trash pill over 5 %.
    trash_high_text => "trash/high-text", "#a61b12", "#ff9c93";
    /// Cards, menus, the operations drawer, the tables in dialogues.
    bg_card => "bg/card", "#ffffff", "#2e2e2e";
    /// The breadcrumb bar of the focused pane, hovered rows and buttons,
    /// the tracks of the drawer's bars.
    bg_subtle => "bg/subtle", "#ececec", "#333333";
    /// Text on `bg/selected-soft`.
    text_on_selected => "text/on-selected", "#1f528c", "#a9d2ff";
    /// Placeholder text in fields.
    text_placeholder => "text/placeholder", "#737373", "#979797";
    /// A switch that is off.
    bg_switch_off => "bg/switch-off", "#8e8e8e", "#7a7a7a";
    /// Checkbox borders and other small controls that need more contrast.
    border_strong => "border/strong", "#8c8c8c", "#777777";
    /// A hash that matches: field border, pill text, row label.
    status_success => "status/success", "#1d7943", "#6fd49a";
    /// The *Matches* pill.
    status_success_bg => "status/success-bg", "#d9f2e0", "#1e3b2a";
    /// The matching hash row.
    status_success_row => "status/success-row", "#edfaf0", "#1b2e22";
    /// Warning text, such as the missing version in the installer.
    status_warning => "status/warning", "#8c5c00", "#f2c46b";
    /// The border of a field with a warning.
    status_warning_border => "status/warning-border", "#c27d0b", "#d98c0d";
    /// Destructive menu entries, a hash that does not match, errors.
    status_danger => "status/danger", "#b3261a", "#ff8a80";
    /// The background of dialogues and of the settings window.
    dialog_bg => "dialog/bg", "#fafafa", "#2a2a2a";
    /// The background of a primary button, with white text on it.
    accent_button => "accent/button", "#2a77c6", "#2975c7";
    /// The band of the title row. The values are the *Dusty rose* preset;
    /// the *Title bar colour* setting puts the chosen pair in their place
    /// ([`apply`]), so read the band through [`band`], not from here.
    bg_titlebar => "bg/titlebar", "#ece0db", "#332c2c";
}

impl Scheme {
    /// The text on a primary button of Rick's own palette;
    /// [`on_button`](Self::on_button) is what a button is drawn with.
    pub const ON_BUTTON: Color32 = Color32::WHITE;

    /// The text and icons on `accent/button`, chosen by contrast with it
    /// as on the title band ([`Band::is_dark`]): white on a dark accent,
    /// [`Band::INK`] on a pale one. White for Rick's own blues.
    #[must_use]
    pub fn on_button(&self) -> Color32 {
        on_fill(self.accent_button)
    }

    /// This scheme with the three accent tokens derived from the system's
    /// accent colour `accent` (issue 339): `accent/button` is the colour
    /// itself; `accent/focus` the same hue made darker in the light scheme
    /// and lighter in the dark one until it reaches 4.5:1 on `bg/pane`, as
    /// text must; `accent/usage` the same until it reaches 3:1 on
    /// `bg/track`, as a control must. A colour that reaches its mark
    /// already stays as it is.
    #[must_use]
    pub fn with_accent(&self, accent: Color32) -> Self {
        let mut scheme = *self;
        scheme.accent_button = accent;
        scheme.accent_focus = reach(accent, self.bg_pane, 4.5, self.dark);
        scheme.accent_usage = reach(accent, self.bg_track, 3.0, self.dark);
        scheme
    }

    /// The scheme of an Omarchy theme (issue 362), named *Omarchy*: every
    /// token from the theme's colours by the table of specs/gui-look.md,
    /// with `accent` the accent Rick follows, the theme's own on Omarchy.
    ///
    /// The surfaces are the theme's `background` moved towards its
    /// `foreground`, the texts its `foreground` moved towards its
    /// `background`; the selection of the focused pane is its `selection`
    /// moved towards the accent, that of the other pane its `selection`;
    /// danger, success and warning are its `red`, `green` and `yellow`;
    /// the accent tokens are derived as
    /// [`with_accent`](Self::with_accent) derives them, on the theme's
    /// surfaces. A colour the theme lacks is the same token
    /// of Rick's own scheme of the theme's lightness: `bg/pane` for the
    /// background, `text/primary` for the foreground, and the token
    /// itself where it comes from one colour. The theme is drawn as it
    /// is: nothing here is held to Rick's contrast rule.
    #[must_use]
    pub fn from_omarchy(theme: &ThemeColours, accent: Option<Color32>) -> Self {
        let own = if theme.light { Self::LIGHT } else { Self::DARK };
        let colour = |rgb: [u8; 3]| Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        let bg = theme.background.map_or(own.bg_pane, colour);
        let fg = theme.foreground.map_or(own.text_primary, colour);
        let control = mix(bg, fg, 0.11);
        let secondary = mix(fg, bg, 0.35);
        let mut scheme = Self {
            name: "Omarchy",
            dark: !theme.light,
            bg_pane: bg,
            dialog_bg: bg,
            bg_window: mix(bg, fg, 0.04),
            // Twice the step of the proposal: the active tab, which is
            // `bg/pane`, has to lift out of the band, as it does out of
            // Dusty rose.
            bg_titlebar: mix(bg, fg, 0.12),
            bg_panel: mix(bg, fg, 0.03),
            bg_card: mix(bg, fg, 0.02),
            bg_subtle: mix(bg, fg, 0.07),
            bg_control: control,
            bg_selected_inactive: control,
            bg_track: control,
            bg_switch_off: mix(bg, fg, 0.45),
            text_primary: fg,
            text_secondary: secondary,
            text_placeholder: mix(fg, bg, 0.45),
            text_on_selected: theme.selection_foreground.map_or(fg, colour),
            icon_default: mix(fg, bg, 0.2),
            border_default: mix(bg, fg, 0.13),
            border_strong: mix(bg, fg, 0.4),
            trash_low_bg: control,
            trash_low_text: secondary,
            ..own
        };
        if let Some(red) = theme.red.map(colour) {
            scheme.status_danger = red;
            scheme.trash_high_text = red;
            scheme.trash_high_bg = mix(bg, red, 0.2);
        }
        if let Some(green) = theme.green.map(colour) {
            scheme.status_success = green;
            scheme.status_success_bg = mix(bg, green, 0.2);
            scheme.status_success_row = mix(bg, green, 0.1);
        }
        if let Some(yellow) = theme.yellow.map(colour) {
            scheme.status_warning = yellow;
            scheme.status_warning_border = mix(bg, yellow, 0.8);
            scheme.trash_mid_text = yellow;
            scheme.trash_mid_bg = mix(bg, yellow, 0.2);
        }
        // The selection. The theme's own `selection` is a grey a step
        // from its background, which beside a hovered row and beside the
        // pane without focus reads as neither: it is the selection of the
        // pane without focus, and the focused pane's is the same grey
        // moved towards the accent.
        let selection = theme.selection.map(colour);
        if let Some(accent) = accent {
            let strong = mix(bg, accent, 0.45);
            scheme.bg_selected = strong;
            scheme.bg_active = strong;
            scheme.bg_selected_soft = mix(selection.unwrap_or(bg), accent, 0.25);
            scheme.bg_selected_inactive = selection.unwrap_or(control);
            scheme = scheme.with_accent(accent);
        } else if let Some(selection) = selection {
            scheme.bg_selected_soft = selection;
        }
        scheme
    }

    /// A hairline in `border/default`.
    #[must_use]
    pub fn hairline(&self) -> Stroke {
        Stroke::new(1.0, self.border_default)
    }

    /// The 2 px keyboard focus ring.
    #[must_use]
    pub fn focus_ring(&self) -> Stroke {
        Stroke::new(2.0, self.accent_focus)
    }

    /// The shadow colour under cards and dialogues: a translucent black,
    /// deeper on dark backgrounds.
    #[must_use]
    pub fn shadow(&self) -> Color32 {
        Color32::from_black_alpha(if self.dark { 120 } else { 40 })
    }
}

/// The size tokens of one density: the Figma collection *Density*, one
/// field per variable, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The density's name, as Settings shows it.
    pub name: &'static str,
    /// `titlebar/height`: the title row.
    pub titlebar_height: f32,
    /// `tab/height`: a workspace tab.
    pub tab_height: f32,
    /// `button/size`: a square tool button.
    pub button_size: f32,
    /// `search/height`: the search box in the title row.
    pub search_height: f32,
    /// `row/height`: a row of the file list.
    pub row_height: f32,
    /// `sidebar/item-height`: a row of the side panel.
    pub sidebar_item_height: f32,
    /// `space/row-x`: horizontal padding of list and side-panel rows.
    pub space_row_x: f32,
    /// `space/toolbar-x`: horizontal padding of toolbars and footers.
    pub space_toolbar_x: f32,
    /// `space/toolbar-y`: vertical padding of toolbars and footers; the
    /// gap between items on the 6 px grid.
    pub space_toolbar_y: f32,
    /// `radius/control`: the corner radius of buttons, fields, chips and
    /// side-panel rows.
    pub radius_control: f32,
}

impl Metrics {
    /// The *Comfortable* mode, the default.
    pub const COMFORTABLE: Self = Self {
        name: "Comfortable",
        titlebar_height: 40.0,
        tab_height: 34.0,
        button_size: 34.0,
        search_height: 28.0,
        row_height: 32.0,
        sidebar_item_height: 34.0,
        space_row_x: 12.0,
        space_toolbar_x: 12.0,
        space_toolbar_y: 6.0,
        radius_control: 6.0,
    };

    /// The *Compact* mode.
    pub const COMPACT: Self = Self {
        name: "Compact",
        titlebar_height: 34.0,
        tab_height: 28.0,
        button_size: 28.0,
        search_height: 22.0,
        row_height: 24.0,
        sidebar_item_height: 22.0,
        space_row_x: 6.0,
        space_toolbar_x: 8.0,
        space_toolbar_y: 4.0,
        radius_control: 4.0,
    };

    /// The metrics of a density setting.
    #[must_use]
    pub const fn of(density: Density) -> &'static Self {
        match density {
            Density::Compact => &Self::COMPACT,
            Density::Comfortable => &Self::COMFORTABLE,
        }
    }

    /// Every token with its Figma name.
    #[must_use]
    pub fn tokens(&self) -> Vec<(&'static str, f32)> {
        vec![
            ("row/height", self.row_height),
            ("sidebar/item-height", self.sidebar_item_height),
            ("button/size", self.button_size),
            ("titlebar/height", self.titlebar_height),
            ("tab/height", self.tab_height),
            ("space/row-x", self.space_row_x),
            ("space/toolbar-y", self.space_toolbar_y),
            ("space/toolbar-x", self.space_toolbar_x),
            ("radius/control", self.radius_control),
            ("search/height", self.search_height),
        ]
    }

    /// A toolbar's height: a tool button with the vertical padding above
    /// and below it.
    #[must_use]
    pub fn toolbar_height(&self) -> f32 {
        self.button_size + 2.0 * self.space_toolbar_y
    }

    /// A footer's height, the Figma status bar's: the hairline over it,
    /// then the 26 px filter field with the toolbar padding above and
    /// below it — 39 px Comfortable, 35 px Compact (QUESTIONS.md 254).
    #[must_use]
    pub fn footer_height(&self) -> f32 {
        HAIRLINE + FOOTER_CONTROL + 2.0 * self.space_toolbar_y
    }

    /// `radius/control` as egui spells a corner radius.
    #[must_use]
    pub fn corner_radius(&self) -> CornerRadius {
        // The radius is a few pixels; the conversion cannot lose anything.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        CornerRadius::same(self.radius_control.round() as u8)
    }
}

/// An icon, whatever the density.
pub const ICON: f32 = 16.0;
/// The column header band.
pub const COLUMN_HEADER: f32 = 34.0;
/// A workspace tab's width.
pub const TAB_WIDTH: f32 = 220.0;
/// The search box's width.
pub const SEARCH_WIDTH: f32 = 320.0;
/// A progress or usage bar.
pub const BAR: f32 = 4.0;
/// A hairline.
pub const HAIRLINE: f32 = 1.0;
/// The footer's filter field and its hidden-files toggle, whatever the
/// density (SPEC.md *Footer*).
pub const FOOTER_CONTROL: f32 = 26.0;
/// A menu entry.
pub const MENU_ENTRY: f32 = 30.0;
/// The top corners of a workspace tab.
pub const TAB_CORNER: u8 = 10;
/// The corners of cards, drive cards and menus.
pub const CARD_RADIUS: u8 = 8;
/// The corners of dialogues and of the operations drawer.
pub const DIALOG_RADIUS: u8 = 12;
/// A fully round pill: egui clamps the radius to half the height.
pub const PILL_RADIUS: u8 = u8::MAX;
/// Body text.
pub const TEXT_BODY: f32 = 13.0;
/// Secondary text: column headers, footer statistics, detail lines,
/// shortcuts in menus.
pub const TEXT_SECONDARY: f32 = 12.0;
/// Letter-spaced capitals: section headers and pills.
pub const TEXT_CAPS: f32 = 11.0;
/// A page title.
pub const TEXT_HEADING: f32 = 18.0;

/// White or [`Band::INK`], whichever contrasts more with `fill`: what is
/// drawn on a filled accent.
#[must_use]
pub fn on_fill(fill: Color32) -> Color32 {
    if Band::is_dark(fill) {
        Color32::WHITE
    } else {
        Band::INK
    }
}

/// `colour` moved in lightness, darker (`lighter` false) or lighter,
/// keeping its hue and saturation, until it reaches `ratio` against `bg`;
/// as far as black or white go where it never does.
fn reach(colour: Color32, bg: Color32, ratio: f64, lighter: bool) -> Color32 {
    if contrast(colour, bg) >= ratio {
        return colour;
    }
    let hsla = egui::ecolor::Hsva::from(colour);
    let mut step = colour;
    for i in 1..=50 {
        let t = i as f32 / 50.0;
        let mut v = hsla;
        if lighter {
            // Towards white: less saturation, more value.
            v.s = hsla.s * (1.0 - t);
            v.v = hsla.v + (1.0 - hsla.v) * t;
        } else {
            v.v = hsla.v * (1.0 - t);
        }
        step = Color32::from(v);
        if contrast(step, bg) >= ratio {
            break;
        }
    }
    step
}

/// The layers over Rick's own scheme, lowest first (specs/gui-look.md):
/// the desktop's theme where one is followed, the system's accent where
/// Rick follows one, and the user's own choice of the title row's band.
/// The default has none: Rick's own scheme with its *Dusty rose* band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Layers {
    /// The colours of the desktop's theme (issue 362): the whole scheme
    /// comes from them, in egui's light theme and in its dark one alike,
    /// since the theme is one or the other.
    pub theme: Option<ThemeColours>,
    /// The system's accent colour (issue 339): the accent tokens are
    /// derived from it.
    pub accent: Option<Color32>,
    /// The band the *Title bar colour* setting chose, in the light scheme
    /// and in the dark one: it replaces `bg/titlebar` and nothing else.
    /// `None` for *Follow system*: the scheme's own `bg/titlebar`.
    pub titlebar: Option<(Color32, Color32)>,
}

/// The schemes for egui's light and dark theme under a theme and an
/// accent, made once per pair and kept: a scheme is drawn with by
/// reference, and either changes rarely.
fn layered(
    theme: Option<ThemeColours>,
    accent: Option<Color32>,
) -> (&'static Scheme, &'static Scheme) {
    type Made = (
        Option<ThemeColours>,
        Option<Color32>,
        &'static Scheme,
        &'static Scheme,
    );
    static MADE: std::sync::Mutex<Vec<Made>> = std::sync::Mutex::new(Vec::new());
    if theme.is_none() && accent.is_none() {
        return (&Scheme::LIGHT, &Scheme::DARK);
    }
    let mut made = MADE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((.., light, dark)) = made.iter().find(|(t, a, ..)| *t == theme && *a == accent) {
        return (light, dark);
    }
    let keep = |scheme: Scheme| -> &'static Scheme { Box::leak(Box::new(scheme)) };
    let (light, dark) = match (theme, accent) {
        (Some(theme), _) => {
            let scheme = keep(Scheme::from_omarchy(&theme, accent));
            (scheme, scheme)
        }
        (None, Some(accent)) => (
            keep(Scheme::LIGHT.with_accent(accent)),
            keep(Scheme::DARK.with_accent(accent)),
        ),
        (None, None) => (&Scheme::LIGHT, &Scheme::DARK),
    };
    made.push((theme, accent, light, dark));
    (light, dark)
}

/// What a context shows: a scheme for each of egui's themes, and the
/// metrics.
#[derive(Debug, Clone, Copy)]
struct Active {
    light: &'static Scheme,
    dark: &'static Scheme,
    metrics: &'static Metrics,
    /// The band in the light scheme and in the dark one: what the *Title
    /// bar colour* setting chose, or each scheme's own `bg/titlebar`.
    titlebar: (Color32, Color32),
}

impl Default for Active {
    fn default() -> Self {
        Self {
            light: &Scheme::LIGHT,
            dark: &Scheme::DARK,
            metrics: &Metrics::COMFORTABLE,
            titlebar: (Scheme::LIGHT.bg_titlebar, Scheme::DARK.bg_titlebar),
        }
    }
}

fn active_id() -> egui::Id {
    egui::Id::new("rick-theme")
}

fn active(ctx: &egui::Context) -> Active {
    ctx.data(|d| d.get_temp::<Active>(active_id()))
        .unwrap_or_default()
}

/// Installs Rick's own tokens on a context: the light scheme on egui's
/// light theme, the dark one on its dark theme, and the metrics of
/// `density` on both, so following the system keeps working; `titlebar`
/// is the pair the *Title bar colour* setting chose, written into
/// `bg/titlebar` for the light and for the dark scheme. Call it when the
/// settings change; it is cheap enough to call every frame.
pub fn apply(ctx: &egui::Context, density: Density, titlebar: (Color32, Color32)) {
    let layers = Layers {
        titlebar: Some(titlebar),
        ..Layers::default()
    };
    apply_layers(ctx, density, &layers);
}

/// [`apply`] with the layers over Rick's own scheme ([`Layers`]): a
/// followed theme gives the whole scheme ([`Scheme::from_omarchy`]) on
/// both of egui's themes; without one the system's accent gives the
/// accent tokens of both schemes ([`Scheme::with_accent`]); and the band
/// the user chose goes over either. No layer at all is Rick's own scheme
/// exactly.
pub fn apply_layers(ctx: &egui::Context, density: Density, layers: &Layers) {
    let (light, dark) = layered(layers.theme, layers.accent);
    let active = Active {
        light,
        dark,
        metrics: Metrics::of(density),
        titlebar: layers
            .titlebar
            .unwrap_or((light.bg_titlebar, dark.bg_titlebar)),
    };
    ctx.data_mut(|d| d.insert_temp(active_id(), active));
    for (theme, scheme) in [
        (egui::Theme::Light, active.light),
        (egui::Theme::Dark, active.dark),
    ] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals(scheme, active.metrics);
            spacing(&mut style.spacing, active.metrics);
            style.text_styles = text_styles();
        });
    }
}

/// The scheme of the theme a context shows now.
#[must_use]
pub fn scheme_of(ctx: &egui::Context) -> &'static Scheme {
    let active = active(ctx);
    match ctx.theme() {
        egui::Theme::Dark => active.dark,
        egui::Theme::Light => active.light,
    }
}

/// The scheme the `ui` draws with.
#[must_use]
pub fn scheme(ui: &egui::Ui) -> &'static Scheme {
    let active = active(ui.ctx());
    if ui.visuals().dark_mode {
        active.dark
    } else {
        active.light
    }
}

/// The metrics a context draws with.
#[must_use]
pub fn metrics(ctx: &egui::Context) -> &'static Metrics {
    active(ctx).metrics
}

/// The title row's band as the `ui` draws it: `bg/titlebar` with what the
/// *Title bar colour* setting wrote into it, and everything that sits on
/// the band.
#[must_use]
pub fn band(ui: &egui::Ui) -> Band {
    let active = active(ui.ctx());
    if ui.visuals().dark_mode {
        Band::on(active.dark, active.titlebar.1)
    } else {
        Band::on(active.light, active.titlebar.0)
    }
}

/// The band *Follow system* gives in the light scheme a context draws
/// with and in the dark one: each scheme's own `bg/titlebar`, the followed
/// theme's or Rick's *Dusty rose*, whatever the user chose.
#[must_use]
pub fn followed_band(ctx: &egui::Context) -> (Color32, Color32) {
    let active = active(ctx);
    (active.light.bg_titlebar, active.dark.bg_titlebar)
}

/// The title row's band in the theme a context shows now.
#[must_use]
pub fn band_of(ctx: &egui::Context) -> Band {
    let active = active(ctx);
    let scheme = scheme_of(ctx);
    // By the scheme's own lightness, as [`band`] goes by the visuals': a
    // followed theme is one scheme on both of egui's themes.
    let fill = if scheme.dark {
        active.titlebar.1
    } else {
        active.titlebar.0
    };
    Band::on(scheme, fill)
}

/// A colour of the settings as egui's.
#[must_use]
pub fn rgb(colour: model::Rgb) -> Color32 {
    let [r, g, b] = colour.0;
    Color32::from_rgb(r, g, b)
}

/// `from` moved towards `to` by `share`, 0 to 1: how a followed theme's
/// colours become Rick's tokens (specs/gui-look.md).
#[must_use]
pub fn mix(from: Color32, to: Color32, share: f32) -> Color32 {
    over(to, share, from)
}

/// `top` at `share` of its strength over `under`, as one opaque colour:
/// the mix a translucent fill gives, so its contrast can be measured.
#[must_use]
pub fn over(top: Color32, share: f32, under: Color32) -> Color32 {
    let mix = |t: u8, u: u8| {
        let value = f32::from(t) * share + f32::from(u) * (1.0 - share);
        // The channels are bytes: the mix is one too.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let byte = value.round().clamp(0.0, 255.0) as u8;
        byte
    };
    Color32::from_rgb(
        mix(top.r(), under.r()),
        mix(top.g(), under.g()),
        mix(top.b(), under.b()),
    )
}

/// What is drawn on the title row's band, chosen by contrast with it
/// (SPEC.md *Title bar colour*, *On the band*). The active tab is not
/// here: it is `bg/pane` with the scheme's own colours whatever the band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// The band itself.
    pub fill: Color32,
    /// The band does not agree with the scheme — dark in Light, light in
    /// Dark — so the row is drawn in the band's own text colour.
    pub contrary: bool,
    /// The titles of the inactive tabs.
    pub title: Color32,
    /// The icons: the menu button, the tab icons and close buttons, the
    /// new-tab button, the layout toggles and the window controls.
    pub icon: Color32,
    /// The divider of the window group.
    pub divider: Color32,
    /// A tool button under the pointer.
    pub hover: Color32,
    /// An inactive tab under the pointer.
    pub tab_hover: Color32,
    /// The search box at rest.
    pub search_fill: Color32,
    /// The text typed into the search box.
    pub search_text: Color32,
    /// The search box's icon and placeholder.
    pub search_placeholder: Color32,
}

impl Band {
    /// The text colour of a light band: `text/primary` of the light
    /// scheme.
    pub const INK: Color32 = Scheme::LIGHT.text_primary;

    /// Whether a band is dark: white contrasts with it more than
    /// [`INK`](Self::INK) does.
    #[must_use]
    pub fn is_dark(fill: Color32) -> bool {
        contrast(Color32::WHITE, fill) > contrast(Self::INK, fill)
    }

    /// The colours on a band of `fill` under `scheme`.
    ///
    /// A band that agrees with the scheme is drawn from the scheme: icons
    /// in `icon/default`, inactive titles in `text/secondary` — or, where
    /// that does not reach 4.5:1 on the band, in the band's own text
    /// colour at 78 %, and at full strength should that fall short too —
    /// a hovered tab `bg/pane` at 50 % over the band, the search box a
    /// `bg/pane` field. A band that does not agree switches the row to its
    /// own text colour, white on a dark band and [`INK`](Self::INK) on a
    /// light one: titles at 78 %, icons at 90 %, the divider at 25 %, a
    /// hovered button or tab at 12 %, the search box at 14 % with its
    /// placeholder at 70 % and its text at 90 %.
    #[must_use]
    pub fn on(scheme: &Scheme, fill: Color32) -> Self {
        let dark = Self::is_dark(fill);
        let own = if dark { Color32::WHITE } else { Self::INK };
        let readable = |candidates: &[Color32]| {
            candidates
                .iter()
                .copied()
                .find(|colour| contrast(*colour, fill) >= 4.5)
                .unwrap_or(own)
        };
        if dark == scheme.dark {
            Self {
                fill,
                contrary: false,
                title: readable(&[scheme.text_secondary, over(own, 0.78, fill)]),
                icon: scheme.icon_default,
                divider: scheme.border_default,
                hover: scheme.bg_subtle,
                tab_hover: over(scheme.bg_pane, 0.5, fill),
                search_fill: scheme.bg_pane,
                search_text: scheme.text_primary,
                search_placeholder: scheme.text_placeholder,
            }
        } else {
            let search_fill = over(own, 0.14, fill);
            Self {
                fill,
                contrary: true,
                title: readable(&[over(own, 0.78, fill)]),
                icon: over(own, 0.90, fill),
                divider: over(own, 0.25, fill),
                hover: over(own, 0.12, fill),
                tab_hover: over(own, 0.12, fill),
                search_fill,
                search_text: over(own, 0.90, search_fill),
                search_placeholder: over(own, 0.70, search_fill),
            }
        }
    }
}

/// egui's visuals derived from a scheme.
#[must_use]
pub fn visuals(s: &Scheme, m: &Metrics) -> Visuals {
    let base = if s.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let text = Stroke::new(1.0, s.text_primary);
    let radius = m.corner_radius();
    let widgets = Widgets {
        // Labels, separators, frames: the hairline is the separator.
        noninteractive: WidgetVisuals {
            weak_bg_fill: s.bg_pane,
            bg_fill: s.bg_pane,
            bg_stroke: s.hairline(),
            fg_stroke: text,
            corner_radius: radius,
            expansion: 0.0,
        },
        // A button at rest: a secondary button's fill.
        inactive: WidgetVisuals {
            weak_bg_fill: s.bg_control,
            bg_fill: s.bg_control,
            bg_stroke: Stroke::NONE,
            fg_stroke: text,
            corner_radius: radius,
            expansion: 0.0,
        },
        hovered: WidgetVisuals {
            weak_bg_fill: s.bg_subtle,
            bg_fill: s.bg_subtle,
            bg_stroke: s.hairline(),
            fg_stroke: text,
            corner_radius: radius,
            expansion: 0.0,
        },
        active: WidgetVisuals {
            weak_bg_fill: s.bg_active,
            bg_fill: s.bg_active,
            bg_stroke: Stroke::new(1.0, s.accent_focus),
            fg_stroke: text,
            corner_radius: radius,
            expansion: 0.0,
        },
        open: WidgetVisuals {
            weak_bg_fill: s.bg_subtle,
            bg_fill: s.bg_subtle,
            bg_stroke: s.hairline(),
            fg_stroke: text,
            corner_radius: radius,
            expansion: 0.0,
        },
    };
    Visuals {
        dark_mode: s.dark,
        override_text_color: None,
        weak_text_alpha: 1.0,
        weak_text_color: Some(s.text_secondary),
        widgets,
        selection: Selection {
            bg_fill: s.bg_selected_soft,
            stroke: Stroke::new(1.0, s.text_on_selected),
        },
        hyperlink_color: s.accent_focus,
        faint_bg_color: s.bg_subtle,
        extreme_bg_color: s.bg_pane,
        text_edit_bg_color: Some(s.bg_pane),
        code_bg_color: s.bg_subtle,
        warn_fg_color: s.status_warning,
        error_fg_color: s.status_danger,
        window_corner_radius: CornerRadius::same(DIALOG_RADIUS),
        window_shadow: egui::epaint::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: s.shadow(),
        },
        window_fill: s.dialog_bg,
        window_stroke: s.hairline(),
        menu_corner_radius: CornerRadius::same(CARD_RADIUS),
        panel_fill: s.bg_window,
        popup_shadow: egui::epaint::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: s.shadow(),
        },
        text_cursor: TextCursorStyle {
            stroke: Stroke::new(2.0, s.accent_focus),
            ..TextCursorStyle::default()
        },
        indent_has_left_vline: false,
        striped: false,
        slider_trailing_fill: true,
        handle_shape: HandleShape::Circle,
        ..base
    }
}

/// egui's spacing derived from the metrics; what the metrics do not name
/// keeps egui's value.
pub fn spacing(spacing: &mut egui::style::Spacing, m: &Metrics) {
    spacing.item_spacing = Vec2::splat(m.space_toolbar_y);
    // A text button is its text plus this padding: 30 px menu entries in
    // Comfortable. Tool buttons size themselves to `button/size`; the
    // minimum interactive height stays egui's, so menus and rows do not
    // grow with it.
    spacing.button_padding = Vec2::new(m.space_toolbar_x, m.space_toolbar_y);
    spacing.menu_margin = Margin::same(6);
    spacing.window_margin = Margin::same(12);
    spacing.icon_width = ICON;
    spacing.icon_width_inner = 10.0;
    spacing.icon_spacing = 6.0;
    spacing.slider_rail_height = BAR;
}

/// The text styles: body and buttons at 13 px, secondary text at 12 px,
/// headings at 18 px, the monospace at the body size.
#[must_use]
pub fn text_styles() -> std::collections::BTreeMap<TextStyle, FontId> {
    [
        (
            TextStyle::Small,
            FontId::new(TEXT_SECONDARY, FontFamily::Proportional),
        ),
        (
            TextStyle::Body,
            FontId::new(TEXT_BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Button,
            FontId::new(TEXT_BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Heading,
            FontId::new(TEXT_HEADING, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(TEXT_BODY, FontFamily::Monospace),
        ),
    ]
    .into()
}

/// The WCAG 2 relative luminance of a colour, from its sRGB channels.
#[must_use]
pub fn luminance(color: Color32) -> f64 {
    fn channel(byte: u8) -> f64 {
        let c = f64::from(byte) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// The WCAG 2 contrast ratio of two colours, 1 to 21.
#[must_use]
pub fn contrast(a: Color32, b: Color32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
// The tokens are exact literals, so the tests compare them exactly.
#[allow(clippy::float_cmp, clippy::assertions_on_constants)]
mod tests {
    use super::*;

    /// The collection *Rick* as the Figma file holds it: name, Light,
    /// Dark. Read through the connector, not retyped from a screenshot.
    const FIGMA_RICK: &[(&str, &str, &str)] = &[
        ("bg/window", "#ededed", "#2b2b2b"),
        ("bg/panel", "#f7f7f7", "#262626"),
        ("bg/pane", "#fafafa", "#1e1e1e"),
        ("bg/control", "#e4e4e4", "#3a3a3a"),
        ("bg/selected", "#90d1ff", "#2e5e8f"),
        ("bg/active", "#90d1ff", "#2e5e8f"),
        ("text/primary", "#2b2b2b", "#ededed"),
        ("text/secondary", "#646464", "#a6a6a6"),
        ("icon/default", "#4a4a4a", "#cfcfcf"),
        ("border/default", "#d6d6d6", "#3d3d3d"),
        ("accent/usage", "#3c84c2", "#5ab0ff"),
        ("bg/selected-soft", "#cfe6ff", "#24456a"),
        ("bg/selected-inactive", "#e4e4e4", "#3a3a3a"),
        ("accent/focus", "#2873c0", "#4ea1ff"),
        ("bg/track", "#e0e0e0", "#3d3d3d"),
        ("trash/low-bg", "#e2e2e2", "#3a3a3a"),
        ("trash/low-text", "#5c5c5c", "#bdbdbd"),
        ("trash/mid-bg", "#fce8b2", "#4a3a12"),
        ("trash/mid-text", "#8a5a00", "#f2c46b"),
        ("trash/high-bg", "#f9d3d0", "#4d2220"),
        ("trash/high-text", "#a61b12", "#ff9c93"),
        ("bg/card", "#ffffff", "#2e2e2e"),
        ("bg/subtle", "#ececec", "#333333"),
        ("text/on-selected", "#1f528c", "#a9d2ff"),
        ("text/placeholder", "#737373", "#979797"),
        ("bg/switch-off", "#8e8e8e", "#7a7a7a"),
        ("border/strong", "#8c8c8c", "#777777"),
        ("status/success", "#1d7943", "#6fd49a"),
        ("status/success-bg", "#d9f2e0", "#1e3b2a"),
        ("status/success-row", "#edfaf0", "#1b2e22"),
        ("status/warning", "#8c5c00", "#f2c46b"),
        ("status/warning-border", "#c27d0b", "#d98c0d"),
        ("status/danger", "#b3261a", "#ff8a80"),
        ("dialog/bg", "#fafafa", "#2a2a2a"),
        ("accent/button", "#2a77c6", "#2975c7"),
        ("bg/titlebar", "#ece0db", "#332c2c"),
    ];

    /// The collection *Density*: name, Comfortable, Compact.
    const FIGMA_DENSITY: &[(&str, f32, f32)] = &[
        ("row/height", 32.0, 24.0),
        ("sidebar/item-height", 34.0, 22.0),
        ("button/size", 34.0, 28.0),
        ("titlebar/height", 40.0, 34.0),
        ("tab/height", 34.0, 28.0),
        ("space/row-x", 12.0, 6.0),
        ("space/toolbar-y", 6.0, 4.0),
        ("space/toolbar-x", 12.0, 8.0),
        ("radius/control", 6.0, 4.0),
        ("search/height", 28.0, 22.0),
    ];

    /// The default band: the token's own pair.
    const ROSE: (Color32, Color32) = (Scheme::LIGHT.bg_titlebar, Scheme::DARK.bg_titlebar);

    fn hex_text(color: Color32) -> String {
        format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
    }

    #[test]
    fn the_schemes_are_the_figma_collection_one_to_one() {
        let light = Scheme::LIGHT.tokens();
        let dark = Scheme::DARK.tokens();
        assert_eq!(light.len(), FIGMA_RICK.len());
        assert_eq!(Scheme::NAMES.len(), FIGMA_RICK.len());
        for (i, (name, l, d)) in FIGMA_RICK.iter().enumerate() {
            assert_eq!(light[i].0, *name);
            assert_eq!(Scheme::NAMES[i], *name);
            assert_eq!(hex_text(light[i].1), *l, "{name} light");
            assert_eq!(hex_text(dark[i].1), *d, "{name} dark");
            assert_eq!(Scheme::LIGHT.token(name), Some(light[i].1));
            assert_eq!(Scheme::DARK.token(name), Some(dark[i].1));
        }
        assert_eq!(Scheme::LIGHT.token("bg/nothing"), None);
        assert!(!Scheme::LIGHT.dark);
        assert!(Scheme::DARK.dark);
    }

    #[test]
    fn the_metrics_are_the_figma_collection_one_to_one() {
        let comfortable = Metrics::COMFORTABLE.tokens();
        let compact = Metrics::COMPACT.tokens();
        assert_eq!(comfortable.len(), FIGMA_DENSITY.len());
        for (i, (name, a, b)) in FIGMA_DENSITY.iter().enumerate() {
            assert_eq!(comfortable[i].0, *name);
            assert_eq!(comfortable[i].1, *a, "{name} comfortable");
            assert_eq!(compact[i].1, *b, "{name} compact");
        }
        assert_eq!(Metrics::COMFORTABLE.toolbar_height(), 46.0);
        assert_eq!(Metrics::COMPACT.toolbar_height(), 36.0);
        // The Figma status bar: 39 and 35, the hairline included.
        assert_eq!(Metrics::COMFORTABLE.footer_height(), 39.0);
        assert_eq!(Metrics::COMPACT.footer_height(), 35.0);
        assert_eq!(Metrics::of(Density::Comfortable), &Metrics::COMFORTABLE);
        assert_eq!(Metrics::of(Density::Compact), &Metrics::COMPACT);
        assert_eq!(Metrics::of(Density::default()), &Metrics::COMFORTABLE);
    }

    /// The text pairs the design puts together, at 4.5:1, and the control
    /// and icon pairs, at 3:1, in both schemes. Every pair is here: the
    /// three that fell short until the Figma variables changed
    /// (specs/decisions.md Q242) are held like the rest — `text/secondary`
    /// on `bg/control` and `bg/selected-inactive`, `border/strong` on
    /// `bg/pane`, and the warning border on `bg/pane` and `dialog/bg`.
    #[test]
    fn the_pairs_meet_wcag_contrast() {
        for scheme in [&Scheme::LIGHT, &Scheme::DARK] {
            let s = scheme;
            let text_pairs: [(&str, Color32, Color32); 30] = [
                ("primary on window", s.text_primary, s.bg_window),
                ("primary on panel", s.text_primary, s.bg_panel),
                ("primary on pane", s.text_primary, s.bg_pane),
                ("primary on card", s.text_primary, s.bg_card),
                ("primary on subtle", s.text_primary, s.bg_subtle),
                ("primary on control", s.text_primary, s.bg_control),
                (
                    "primary on inactive",
                    s.text_primary,
                    s.bg_selected_inactive,
                ),
                ("primary on dialog", s.text_primary, s.dialog_bg),
                (
                    "primary on success row",
                    s.text_primary,
                    s.status_success_row,
                ),
                ("secondary on window", s.text_secondary, s.bg_window),
                ("secondary on panel", s.text_secondary, s.bg_panel),
                ("secondary on pane", s.text_secondary, s.bg_pane),
                ("secondary on card", s.text_secondary, s.bg_card),
                ("secondary on subtle", s.text_secondary, s.bg_subtle),
                ("secondary on control", s.text_secondary, s.bg_control),
                (
                    "secondary on inactive",
                    s.text_secondary,
                    s.bg_selected_inactive,
                ),
                ("secondary on dialog", s.text_secondary, s.dialog_bg),
                ("placeholder on pane", s.text_placeholder, s.bg_pane),
                ("placeholder on card", s.text_placeholder, s.bg_card),
                (
                    "on-selected on soft",
                    s.text_on_selected,
                    s.bg_selected_soft,
                ),
                ("focus text on pane", s.accent_focus, s.bg_pane),
                ("focus text on card", s.accent_focus, s.bg_card),
                ("success on pane", s.status_success, s.bg_pane),
                ("success on its pill", s.status_success, s.status_success_bg),
                ("success on its row", s.status_success, s.status_success_row),
                ("warning on dialog", s.status_warning, s.dialog_bg),
                ("danger on card", s.status_danger, s.bg_card),
                ("trash pills", s.trash_low_text, s.trash_low_bg),
                (
                    "trash pill on the current place",
                    s.trash_low_text,
                    s.bg_pane,
                ),
                ("button text", Scheme::ON_BUTTON, s.accent_button),
            ];
            for (what, fg, bg) in text_pairs {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{}: {what} {ratio:.2}", s.name);
            }
            assert!(contrast(s.trash_mid_text, s.trash_mid_bg) >= 4.5);
            assert!(contrast(s.trash_high_text, s.trash_high_bg) >= 4.5);
            let control_pairs: [(&str, Color32, Color32); 22] = [
                ("icon on window", s.icon_default, s.bg_window),
                ("icon on panel", s.icon_default, s.bg_panel),
                ("icon on pane", s.icon_default, s.bg_pane),
                ("icon on card", s.icon_default, s.bg_card),
                ("icon on subtle", s.icon_default, s.bg_subtle),
                ("icon on control", s.icon_default, s.bg_control),
                ("icon on soft", s.icon_default, s.bg_selected_soft),
                ("focus on pane", s.accent_focus, s.bg_pane),
                ("focus on subtle", s.accent_focus, s.bg_subtle),
                ("focus on soft", s.accent_focus, s.bg_selected_soft),
                ("focus on inactive", s.accent_focus, s.bg_selected_inactive),
                ("strong border on card", s.border_strong, s.bg_card),
                ("strong border on pane", s.border_strong, s.bg_pane),
                ("warning border on pane", s.status_warning_border, s.bg_pane),
                (
                    "warning border on dialog",
                    s.status_warning_border,
                    s.dialog_bg,
                ),
                ("switch off on pane", s.bg_switch_off, s.bg_pane),
                ("usage on track", s.accent_usage, s.bg_track),
                ("folder on pane", s.accent_usage, s.bg_pane),
                ("folder on subtle", s.accent_usage, s.bg_subtle),
                ("folder on soft", s.accent_usage, s.bg_selected_soft),
                ("folder on inactive", s.accent_usage, s.bg_selected_inactive),
                ("button on dialog", s.accent_button, s.dialog_bg),
            ];
            for (what, fg, bg) in control_pairs {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 3.0, "{}: {what} {ratio:.2}", s.name);
            }
        }
    }

    /// On the fill of the current place in the side panel the greys of a
    /// drive's track and of the small Trash pill can hardly be seen, and
    /// `bg/pane` can (specs/gui-side-panel.md *Current place*).
    #[test]
    fn the_ground_on_the_current_place_stands_out_from_it() {
        for s in [&Scheme::LIGHT, &Scheme::DARK] {
            let marked = s.bg_selected_inactive;
            for grey in [s.bg_track, s.trash_low_bg] {
                assert!(contrast(grey, marked) < 1.1, "{}", s.name);
            }
            assert!(contrast(s.bg_pane, marked) >= 1.2, "{}", s.name);
            for usage in [s.accent_usage, s.status_warning, s.status_danger] {
                assert!(contrast(usage, s.bg_pane) >= 3.0, "{}", s.name);
            }
        }
    }

    /// Every preset of *Title bar colour*, in both schemes: the titles of
    /// the inactive tabs and the search box's text at 4.5:1, the icons at
    /// 3:1, at rest and on hover (SPEC.md *On the band*).
    #[test]
    fn every_title_bar_preset_holds_its_contrast_in_both_schemes() {
        use model::TitlebarColour;
        let mut presets = 0;
        for preset in TitlebarColour::ALL {
            let Some((light, dark)) = preset.preset() else {
                assert!(
                    matches!(
                        preset,
                        TitlebarColour::FollowSystem | TitlebarColour::Custom
                    ),
                    "{preset:?}"
                );
                continue;
            };
            presets += 1;
            for (scheme, fill) in [(&Scheme::LIGHT, rgb(light)), (&Scheme::DARK, rgb(dark))] {
                let band = Band::on(scheme, fill);
                let at = format!("{preset:?} in {}", scheme.name);
                assert_eq!(band.fill, fill);
                // Light in Light and dark in Dark, but for the Dark band.
                let dark_band = Band::is_dark(fill);
                assert_eq!(
                    dark_band,
                    scheme.dark || preset == TitlebarColour::DarkBand,
                    "{at}"
                );
                assert_eq!(band.contrary, dark_band != scheme.dark, "{at}");
                let text = [
                    ("title", band.title, band.fill),
                    ("title on a hovered tab", band.title, band.tab_hover),
                    ("search text", band.search_text, band.search_fill),
                    (
                        "search placeholder",
                        band.search_placeholder,
                        band.search_fill,
                    ),
                ];
                for (what, fg, bg) in text {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 4.5, "{at}: {what} {ratio:.2}");
                }
                let icons = [
                    ("icon", band.icon, band.fill),
                    ("icon on a hovered tab", band.icon, band.tab_hover),
                    ("icon on a hovered button", band.icon, band.hover),
                    ("search icon", band.search_placeholder, band.search_fill),
                ];
                for (what, fg, bg) in icons {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 3.0, "{at}: {what} {ratio:.2}");
                }
            }
        }
        assert_eq!(presets, 6);

        // *Follow system*, the default, has no pair of its own: where no
        // theme is followed its band is the token, which is Dusty rose.
        assert_eq!(TitlebarColour::default(), TitlebarColour::FollowSystem);
        assert_eq!(TitlebarColour::default().preset(), None);
        assert_eq!(
            TitlebarColour::DustyRose
                .preset()
                .map(|(l, d)| (rgb(l), rgb(d))),
            Some((Scheme::LIGHT.bg_titlebar, Scheme::DARK.bg_titlebar))
        );
        // On four of the five light presets in Light `text/secondary`
        // holds and stays; on Plum it falls short, and the titles are the
        // band's text colour at 78 %. In Dark it holds on every preset.
        let rose = Band::on(&Scheme::LIGHT, Scheme::LIGHT.bg_titlebar);
        assert_eq!(rose.title, Scheme::LIGHT.text_secondary);
        assert_eq!(rose.icon, Scheme::LIGHT.icon_default);
        assert_eq!(rose.search_fill, Scheme::LIGHT.bg_pane);
        let plum = Band::on(&Scheme::LIGHT, hex("#e4dcea"));
        assert!(contrast(Scheme::LIGHT.text_secondary, plum.fill) < 4.5);
        assert_eq!(plum.title, over(Band::INK, 0.78, plum.fill));
        let charcoal = Band::on(&Scheme::DARK, Scheme::DARK.bg_titlebar);
        assert_eq!(charcoal.title, Scheme::DARK.text_secondary);
        // The Dark band in Light: the row in white, as frame 167:5261
        // draws it.
        let fill = hex("#2f3237");
        let dark = Band::on(&Scheme::LIGHT, fill);
        assert!(dark.contrary);
        assert_eq!(dark.title, over(Color32::WHITE, 0.78, fill));
        assert_eq!(dark.icon, over(Color32::WHITE, 0.90, fill));
        assert_eq!(dark.divider, over(Color32::WHITE, 0.25, fill));
        assert_eq!(dark.hover, over(Color32::WHITE, 0.12, fill));
        assert_eq!(dark.tab_hover, dark.hover);
        assert_eq!(dark.search_fill, over(Color32::WHITE, 0.14, fill));
        // A light custom colour in Dark is the mirror image.
        let light = Band::on(&Scheme::DARK, hex("#e6e2dc"));
        assert!(light.contrary);
        assert_eq!(light.icon, over(Band::INK, 0.90, light.fill));
        // A mid grey no 78 % reads on takes the text colour whole.
        let grey = hex("#808080");
        let mid = Band::on(&Scheme::LIGHT, grey);
        assert!(contrast(mid.title, grey) >= contrast(over(Color32::WHITE, 0.78, grey), grey));
    }

    /// Issue 339: one system colour gives the three accent tokens of both
    /// schemes, and nothing else changes.
    #[test]
    fn a_system_accent_derives_the_three_tokens_in_both_schemes() {
        let orange = Color32::from_rgb(0xed, 0x5b, 0x00);
        for base in [Scheme::LIGHT, Scheme::DARK] {
            let accented = base.with_accent(orange);
            assert_eq!(accented.accent_button, orange, "{}", base.name);
            assert_ne!(accented.accent_focus, base.accent_focus, "{}", base.name);
            assert_ne!(accented.accent_usage, base.accent_usage, "{}", base.name);
            // Focus is text: 4.5:1 on the pane; usage a control: 3:1.
            assert!(
                contrast(accented.accent_focus, base.bg_pane) >= 4.5,
                "{}",
                base.name
            );
            assert!(
                contrast(accented.accent_usage, base.bg_track) >= 3.0,
                "{}",
                base.name
            );
            // The hue is kept.
            let hue = |c: Color32| egui::ecolor::Hsva::from(c).h;
            assert!(
                (hue(accented.accent_focus) - hue(orange)).abs() < 0.03,
                "{}",
                base.name
            );
            // Only the accent.
            let mut back = accented;
            back.accent_button = base.accent_button;
            back.accent_focus = base.accent_focus;
            back.accent_usage = base.accent_usage;
            assert_eq!(back, base, "nothing else moves");
        }
    }

    /// Issue 339: what is drawn on a button is chosen by contrast with it,
    /// so a pale accent gets dark text and a dark one white; Rick's own
    /// blues keep their white.
    #[test]
    fn the_text_on_a_button_stays_readable_for_a_pale_and_a_dark_accent() {
        let pale = Scheme::LIGHT.with_accent(Color32::from_rgb(0xf0, 0xe6, 0x8c));
        assert_eq!(pale.on_button(), Band::INK);
        assert!(contrast(pale.on_button(), pale.accent_button) >= 4.5);
        let dark = Scheme::DARK.with_accent(Color32::from_rgb(0x1e, 0x1e, 0x5a));
        assert_eq!(dark.on_button(), Color32::WHITE);
        assert!(contrast(dark.on_button(), dark.accent_button) >= 4.5);
        assert_eq!(Scheme::LIGHT.on_button(), Scheme::ON_BUTTON);
        assert_eq!(Scheme::DARK.on_button(), Scheme::ON_BUTTON);
    }

    /// Issue 339: with no accent the context draws with Rick's own
    /// palette exactly; with one, with its tokens; and back.
    #[test]
    fn no_accent_keeps_the_own_palette_and_an_accent_replaces_it() {
        let ctx = egui::Context::default();
        let band = (Scheme::LIGHT.bg_titlebar, Scheme::DARK.bg_titlebar);
        apply_layers(&ctx, Density::Comfortable, &Layers::default());
        ctx.set_theme(egui::Theme::Light);
        assert_eq!(*scheme_of(&ctx), Scheme::LIGHT);
        let green = Color32::from_rgb(0x3a, 0x94, 0x4a);
        let accented = Layers {
            accent: Some(green),
            ..Layers::default()
        };
        apply_layers(&ctx, Density::Comfortable, &accented);
        assert_eq!(scheme_of(&ctx).accent_button, green);
        ctx.set_theme(egui::Theme::Dark);
        assert_eq!(scheme_of(&ctx).accent_button, green);
        assert_eq!(*scheme_of(&ctx), Scheme::DARK.with_accent(green));
        apply(&ctx, Density::Comfortable, band);
        assert_eq!(*scheme_of(&ctx), Scheme::DARK);
    }

    /// Matte Black as Omarchy ships it: a dark theme, whose `green` is
    /// an amber and whose `yellow` is a red.
    const MATTE_BLACK: &str = r##"mode = "dark"

accent = "#e68e0d"
selection = "#2a2a2a"
muted = "#333333"

background = "#121212"
dark_background = "#0d0d0d"
darker_background = "#090909"
lighter_background = "#1e1e1e"

foreground = "#bebebe"
dark_foreground = "#555555"
light_foreground = "#8a8a8d"
bright_foreground = "#bebebe"

red = "#D35F5F"
yellow = "#b91c1c"
orange = "#c63d3d"
green = "#FFC107"
cyan = "#bebebe"
blue = "#e68e0d"
magenta = "#D35F5F"
brown = "#631e1e"
"##;

    /// Flexoki Light as Omarchy ships it: a light theme.
    const FLEXOKI_LIGHT: &str = r##"mode = "light"

accent = "#205EA6"
selection = "#CECDC3"
muted = "#B7B5AC"

background = "#FFFCF0"
dark_background = "#f2efe4"
darker_background = "#e5e2d8"
lighter_background = "#E6E4D9"

foreground = "#100F0F"
dark_foreground = "#878580"
light_foreground = "#403E3C"
bright_foreground = "#100F0F"

red = "#D14D41"
yellow = "#D0A215"
orange = "#d0772b"
green = "#879A39"
cyan = "#3AA99F"
blue = "#205EA6"
magenta = "#CE5D97"
brown = "#683b15"
"##;

    /// A fixture `colors.toml` as the platform reads it, and its accent.
    fn theme_of(text: &str) -> (ThemeColours, Option<Color32>) {
        let theme = platform::appearance::theme_of_omarchy(text, false)
            .unwrap_or_else(|| panic!("the fixture reads"));
        let accent = theme.accent.map(|[r, g, b]| Color32::from_rgb(r, g, b));
        (theme, accent)
    }

    /// Issue 362: every token of a dark and of a light theme, by the
    /// table of specs/gui-look.md.
    #[test]
    fn an_omarchy_theme_gives_every_token_by_the_table() {
        let fixtures = [
            (
                MATTE_BLACK,
                true,
                ["#121212", "#bebebe", "#e68e0d", "#2a2a2a"],
                ["#d35f5f", "#ffc107", "#b91c1c"],
            ),
            (
                FLEXOKI_LIGHT,
                false,
                ["#fffcf0", "#100f0f", "#205ea6", "#cecdc3"],
                ["#d14d41", "#879a39", "#d0a215"],
            ),
        ];
        for (text, dark, [bg, fg, accent, selection], [red, green, yellow]) in fixtures {
            let (theme, followed) = theme_of(text);
            let (bg, fg, accent, selection) = (hex(bg), hex(fg), hex(accent), hex(selection));
            let (red, green, yellow) = (hex(red), hex(green), hex(yellow));
            assert_eq!(followed, Some(accent));
            let s = Scheme::from_omarchy(&theme, followed);
            assert_eq!(s.name, "Omarchy");
            assert_eq!(s.dark, dark);
            let control = mix(bg, fg, 0.11);
            let table = [
                ("bg/pane", bg),
                ("dialog/bg", bg),
                ("bg/window", mix(bg, fg, 0.04)),
                ("bg/titlebar", mix(bg, fg, 0.12)),
                ("bg/panel", mix(bg, fg, 0.03)),
                ("bg/card", mix(bg, fg, 0.02)),
                ("bg/subtle", mix(bg, fg, 0.07)),
                ("bg/control", control),
                ("bg/track", control),
                ("bg/switch-off", mix(bg, fg, 0.45)),
                ("text/primary", fg),
                ("text/secondary", mix(fg, bg, 0.35)),
                ("text/placeholder", mix(fg, bg, 0.45)),
                ("text/on-selected", fg),
                ("icon/default", mix(fg, bg, 0.2)),
                ("border/default", mix(bg, fg, 0.13)),
                ("border/strong", mix(bg, fg, 0.4)),
                ("bg/selected-soft", mix(selection, accent, 0.25)),
                ("bg/selected-inactive", selection),
                ("bg/selected", mix(bg, accent, 0.45)),
                ("bg/active", mix(bg, accent, 0.45)),
                ("accent/button", accent),
                ("accent/focus", reach(accent, bg, 4.5, dark)),
                ("accent/usage", reach(accent, control, 3.0, dark)),
                ("status/danger", red),
                ("trash/high-text", red),
                ("trash/high-bg", mix(bg, red, 0.2)),
                ("status/success", green),
                ("status/success-bg", mix(bg, green, 0.2)),
                ("status/success-row", mix(bg, green, 0.1)),
                ("status/warning", yellow),
                ("status/warning-border", mix(bg, yellow, 0.8)),
                ("trash/mid-text", yellow),
                ("trash/mid-bg", mix(bg, yellow, 0.2)),
                ("trash/low-bg", control),
                ("trash/low-text", mix(fg, bg, 0.35)),
            ];
            // The table names every token, each once.
            let mut named: Vec<_> = table.iter().map(|row| row.0).collect();
            named.sort_unstable();
            let mut all = Scheme::NAMES.to_vec();
            all.sort_unstable();
            assert_eq!(named, all);
            for (name, colour) in table {
                assert_eq!(s.token(name), Some(colour), "{name} of {}", theme.light);
            }
            // The accent tokens are the ones `with_accent` derives.
            assert_eq!(s, s.with_accent(accent));
        }
    }

    /// A colour the theme lacks is Rick's own token of the theme's
    /// lightness; what the theme has is still taken.
    #[test]
    fn a_colour_the_theme_lacks_is_ricks_own_token_of_its_lightness() {
        // Nothing but the lightness, and no accent from anywhere.
        for (light, own) in [(true, Scheme::LIGHT), (false, Scheme::DARK)] {
            let bare = ThemeColours {
                light,
                ..ThemeColours::default()
            };
            let s = Scheme::from_omarchy(&bare, None);
            assert_eq!(s.dark, !light);
            assert_eq!(s.bg_pane, own.bg_pane);
            assert_eq!(s.text_primary, own.text_primary);
            for name in [
                "accent/button",
                "accent/focus",
                "accent/usage",
                "bg/selected",
                "bg/active",
                "bg/selected-soft",
                "status/danger",
                "status/success",
                "status/success-bg",
                "status/success-row",
                "status/warning",
                "status/warning-border",
                "trash/mid-bg",
                "trash/mid-text",
                "trash/high-bg",
                "trash/high-text",
            ] {
                assert_eq!(s.token(name), own.token(name), "{name}, light {light}");
            }
        }

        // One key missing at a time: its tokens are Rick's own, the rest
        // the theme's.
        let (full, accent) = theme_of(MATTE_BLACK);
        let whole = Scheme::from_omarchy(&full, accent);
        let own = Scheme::DARK;
        let no_red = Scheme::from_omarchy(&ThemeColours { red: None, ..full }, accent);
        assert_eq!(no_red.status_danger, own.status_danger);
        assert_eq!(no_red.trash_high_bg, own.trash_high_bg);
        assert_eq!(no_red.status_success, whole.status_success);
        let no_green = Scheme::from_omarchy(
            &ThemeColours {
                green: None,
                ..full
            },
            accent,
        );
        assert_eq!(no_green.status_success, own.status_success);
        assert_eq!(no_green.status_success_row, own.status_success_row);
        assert_eq!(no_green.status_danger, whole.status_danger);
        let no_yellow = Scheme::from_omarchy(
            &ThemeColours {
                yellow: None,
                ..full
            },
            accent,
        );
        assert_eq!(no_yellow.status_warning, own.status_warning);
        assert_eq!(no_yellow.trash_mid_bg, own.trash_mid_bg);
        let no_background = Scheme::from_omarchy(
            &ThemeColours {
                background: None,
                ..full
            },
            accent,
        );
        assert_eq!(no_background.bg_pane, own.bg_pane);
        assert_eq!(no_background.text_primary, whole.text_primary);
        let no_foreground = Scheme::from_omarchy(
            &ThemeColours {
                foreground: None,
                ..full
            },
            accent,
        );
        assert_eq!(no_foreground.text_primary, own.text_primary);
        assert_eq!(no_foreground.bg_pane, whole.bg_pane);

        // No `selection`: the focused pane's is the background moved
        // towards the accent, the other pane's the control grey.
        let accent_colour = accent.unwrap_or_else(|| panic!("the fixture has an accent"));
        let no_selection = Scheme::from_omarchy(
            &ThemeColours {
                selection: None,
                ..full
            },
            accent,
        );
        assert_eq!(
            no_selection.bg_selected_soft,
            mix(whole.bg_pane, accent_colour, 0.25)
        );
        assert_eq!(no_selection.bg_selected_inactive, whole.bg_control);
        // No accent: the theme's `selection` as it is, and Rick's blues.
        let no_accent = Scheme::from_omarchy(&full, None);
        assert_eq!(no_accent.bg_selected_soft, hex("#2a2a2a"));
        assert_eq!(no_accent.bg_selected_inactive, whole.bg_control);
        assert_eq!(no_accent.accent_focus, own.accent_focus);
        // An older theme's text on the selection.
        let older = Scheme::from_omarchy(
            &ThemeColours {
                selection_foreground: Some([1, 2, 3]),
                ..full
            },
            accent,
        );
        assert_eq!(older.text_on_selected, Color32::from_rgb(1, 2, 3));
    }

    /// The layers: a followed theme is the scheme on both of egui's
    /// themes, its lightness its own; a band the user chose goes over it
    /// and changes nothing else; and with no layer the context is back on
    /// Rick's own scheme exactly.
    #[test]
    fn a_theme_is_one_scheme_a_band_goes_over_it_and_no_layer_is_ricks_own() {
        let ctx = egui::Context::default();
        let sage = (hex("#dfe6d8"), hex("#283027"));
        for (text, half) in [(MATTE_BLACK, sage.1), (FLEXOKI_LIGHT, sage.0)] {
            let (theme, accent) = theme_of(text);
            let want = Scheme::from_omarchy(&theme, accent);
            let followed = Layers {
                theme: Some(theme),
                accent,
                titlebar: None,
            };
            apply_layers(&ctx, Density::Comfortable, &followed);
            for shown in [egui::Theme::Light, egui::Theme::Dark] {
                ctx.set_theme(shown);
                assert_eq!(*scheme_of(&ctx), want);
                assert_eq!(ctx.style_of(shown).visuals.dark_mode, want.dark);
                // *Follow system*: the theme's own band.
                assert_eq!(band_of(&ctx).fill, want.bg_titlebar);
            }
            assert_eq!(followed_band(&ctx), (want.bg_titlebar, want.bg_titlebar));

            // A preset: its half of the theme's lightness on the band, and
            // every token as it was.
            let picked = Layers {
                titlebar: Some(sage),
                ..followed
            };
            apply_layers(&ctx, Density::Comfortable, &picked);
            for shown in [egui::Theme::Light, egui::Theme::Dark] {
                ctx.set_theme(shown);
                assert_eq!(*scheme_of(&ctx), want);
                assert_eq!(band_of(&ctx).fill, half);
            }
        }

        // No layer: Rick's own schemes, and Dusty rose on the band.
        apply_layers(&ctx, Density::Comfortable, &Layers::default());
        ctx.set_theme(egui::Theme::Light);
        assert_eq!(*scheme_of(&ctx), Scheme::LIGHT);
        assert_eq!(band_of(&ctx).fill, Scheme::LIGHT.bg_titlebar);
        ctx.set_theme(egui::Theme::Dark);
        assert_eq!(*scheme_of(&ctx), Scheme::DARK);
        assert_eq!(band_of(&ctx).fill, Scheme::DARK.bg_titlebar);
        assert_eq!(
            followed_band(&ctx),
            (Scheme::LIGHT.bg_titlebar, Scheme::DARK.bg_titlebar)
        );
    }

    #[test]
    fn contrast_is_wcag() {
        assert!((contrast(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 1e-9);
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 1e-9);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn apply_derives_both_themes_and_keeps_the_sets() {
        let ctx = egui::Context::default();
        apply(&ctx, Density::Compact, ROSE);
        let light = ctx.style_of(egui::Theme::Light);
        let dark = ctx.style_of(egui::Theme::Dark);
        assert_eq!(light.visuals.panel_fill, Scheme::LIGHT.bg_window);
        assert_eq!(dark.visuals.panel_fill, Scheme::DARK.bg_window);
        assert!(!light.visuals.dark_mode);
        assert!(dark.visuals.dark_mode);
        assert_eq!(
            light.visuals.selection.bg_fill,
            Scheme::LIGHT.bg_selected_soft
        );
        assert_eq!(dark.visuals.error_fg_color, Scheme::DARK.status_danger);
        assert_eq!(
            light.visuals.weak_text_color,
            Some(Scheme::LIGHT.text_secondary)
        );
        assert_eq!(
            light.spacing.button_padding.y,
            Metrics::COMPACT.space_toolbar_y
        );
        assert_eq!(
            dark.spacing.item_spacing.y,
            Metrics::COMPACT.space_toolbar_y
        );
        assert_eq!(metrics(&ctx), &Metrics::COMPACT);
        ctx.set_theme(egui::Theme::Dark);
        assert_eq!(scheme_of(&ctx), &Scheme::DARK);
        ctx.set_theme(egui::Theme::Light);
        assert_eq!(scheme_of(&ctx), &Scheme::LIGHT);
        apply(&ctx, Density::Comfortable, ROSE);
        assert_eq!(metrics(&ctx), &Metrics::COMFORTABLE);
        assert_eq!(
            ctx.style_of(egui::Theme::Light).spacing.button_padding.y,
            Metrics::COMFORTABLE.space_toolbar_y
        );
    }

    #[test]
    fn a_context_without_apply_reads_the_defaults() {
        let ctx = egui::Context::default();
        assert_eq!(metrics(&ctx), &Metrics::COMFORTABLE);
        assert_eq!(scheme_of(&ctx), &Scheme::DARK);
        let text = text_styles();
        assert_eq!(text[&TextStyle::Body].size, TEXT_BODY);
        assert_eq!(text[&TextStyle::Small].size, TEXT_SECONDARY);
    }
}
