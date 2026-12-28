//! The Settings window; the Keyboard shortcuts dialogue is
//! [`crate::shortcuts`], the Extensions dialogue [`crate::extensions`] and
//! the About dialog [`crate::about`].

use app::{App, Command, IntegrationCommand};
use egui::{Align, Align2, FontId, Rect, Sense, pos2, vec2};
use ext::t;
use model::{
    AfterDrag, Column, DateFormat, Density, OnOpen, PanelSide, Rgb, SettingsChange,
    SidePanelChange, SortDir, Theme, TitlebarColour, WindowControls, WindowId,
};
use platform::integration::Item;

use crate::row::{self, Slot};
use crate::shell::Request;
use crate::{dialog, icons, integration, theme, widgets};

/// The window's size, as the spec gives it.
const SIZE: egui::Vec2 = vec2(880.0, 640.0);
/// The smallest the window goes, as a viewport of its own.
const MIN_SIZE: [f32; 2] = [720.0, 480.0];
/// The left column's width.
const COLUMN: f32 = 220.0;
/// The inset of the column's title, search field and section header.
const COLUMN_INSET: f32 = 20.0;
/// The inset of the column's rows from its edges, as the side panel's.
const ROW_INSET: f32 = 6.0;
/// The search field's height.
const SEARCH_HEIGHT: f32 = 30.0;
/// The page's padding.
const PAGE_PAD: f32 = 32.0;
/// A setting row without a description, and with one.
const ROW: f32 = 44.0;
const ROW_DESCRIBED: f32 = 58.0;
/// The least air over and under a row's text, for a description of more
/// than one line.
const ROW_PAD: f32 = 11.0;
/// The width of a page's control column, which its dropdowns, text fields
/// and segmented controls fill, where their options need no more: in
/// Inter at the default font size the longest option of the built-in
/// dropdowns needs 247 px. A page with an option that needs more has a
/// wider column, for every control of the page: a saved layout's name, a
/// plugin's choice, or a built-in option in a wider system font or a
/// larger font size.
const CONTROLS: f32 = 250.0;
/// The insets of a row's text and of its control from the card's edges.
const ROW_LEFT: f32 = 16.0;
const ROW_RIGHT: f32 = 14.0;
/// The height of a segmented control in a row.
const SEGMENT_HEIGHT: f32 = 28.0;
/// The least a segment keeps around its option's text: the track's 2 px
/// and 8 px, at each side. What a segmented control needs of the column.
const SEGMENT_PAD: f32 = 20.0;
/// The round close button.
const CLOSE_BUTTON: f32 = 28.0;
/// The spring-loading delays the General page offers, in milliseconds.
const DELAYS: [u64; 7] = [200, 500, 750, 1000, 1500, 2000, 3000];
/// The font sizes the Appearance page offers, in points.
const FONT_SIZES: std::ops::RangeInclusive<u8> = 9..=24;

/// The Settings window (SPEC.md *Settings window*): 880 × 640,
/// GNOME-style. The left column, `bg/panel`, holds the *Settings* title,
/// a search field that filters the categories and rows to those whose
/// label or description match, and the category list — *General*,
/// *View*, *Appearance*, then *PLUGINS* with a row per loaded plugin that
/// declares settings. The right column shows the chosen page: its title,
/// a round close button, and grouped cards, one row per setting with the
/// label and its description at the left and the control at the right.
/// A window of its own where the backend has viewports; embedded over
/// the main window otherwise.
#[derive(Debug, Default)]
pub struct SettingsWindow {
    open: bool,
    /// The window whose side panel the View page changes.
    window: Option<WindowId>,
    page: Page,
    search: String,
}

/// A page of the settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Page {
    #[default]
    General,
    View,
    Appearance,
    /// How Rick behaves on a click and on opening a file (SPEC.md
    /// *Settings window*).
    Behaviour,
    /// The integration items and their preferences
    /// (specs/system-integration.md §6.1).
    Integration,
    /// A plugin's page, by the extension's id.
    Plugin(String),
}

/// What a page's rows need: the app and the window the View page's side
/// panel row changes.
struct PageCx<'a> {
    app: &'a App,
    window: Option<WindowId>,
    requests: &'a mut Vec<Request>,
}

impl PageCx<'_> {
    fn change(&mut self, change: SettingsChange) {
        self.requests
            .push(Request::Command(Command::Settings(change)));
    }

    fn panel(&mut self, change: SidePanelChange) {
        if let Some(window) = self.window {
            self.requests
                .push(Request::Command(Command::SidePanel { window, change }));
        }
    }
}

/// A setting's label and description, for the search and the row.
#[derive(Debug, Clone)]
struct Spec {
    label: String,
    description: Option<String>,
}

impl Spec {
    fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: None,
        }
    }

    fn described(label: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: Some(description.into()),
        }
    }

    /// Whether `query` is in the label or the description, case aside.
    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || self.label.to_lowercase().contains(&query)
            || self
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&query))
    }
}

/// A group of settings: its title and the rows' specs, in order.
struct Group {
    title: String,
    rows: Vec<Spec>,
}

impl SettingsWindow {
    /// Opens the window on the View page's `window`, keeping the page and
    /// the search of the last time.
    pub fn open(&mut self, window: WindowId) {
        self.open = true;
        self.window = Some(window);
    }

    /// Opens the window on the settings page of the plugin `id`, as
    /// *Settings* of the Extensions dialogue asks.
    pub fn open_plugin(&mut self, window: WindowId, id: &str) {
        self.open(window);
        self.page = Page::Plugin(id.to_owned());
        self.search.clear();
    }

    /// Whether the window is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Draws the window, when open.
    pub fn show(&mut self, ctx: &egui::Context, app: &App, requests: &mut Vec<Request>) {
        if !self.open {
            return;
        }
        let scheme = theme::scheme_of(ctx);
        if ctx.embed_viewports() {
            // No viewports (the tests, a web backend): the window over the
            // main one, in the dialogue frame.
            let frame = egui::Frame::new()
                .fill(scheme.dialog_bg)
                .corner_radius(theme::DIALOG_RADIUS)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 32,
                    spread: 0,
                    color: scheme.shadow(),
                })
                .inner_margin(0);
            egui::Area::new(egui::Id::new("settings-window"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.set_min_size(SIZE);
                        ui.set_max_size(SIZE);
                        let rect = Rect::from_min_size(ui.max_rect().min, SIZE);
                        self.content(ui, rect, true, app, requests);
                    });
                });
        } else {
            let id = egui::ViewportId::from_hash_of("rick-settings");
            let builder = egui::ViewportBuilder::default()
                .with_title(t!("settings"))
                .with_inner_size(SIZE)
                .with_min_inner_size(MIN_SIZE);
            let mut close = false;
            ctx.show_viewport_immediate(id, builder, |ctx, _class| {
                if ctx.input(|i| i.viewport().close_requested()) {
                    close = true;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(scheme.dialog_bg))
                    .show(ctx, |ui| {
                        let rect = ui.max_rect();
                        self.content(ui, rect, false, app, requests);
                    });
            });
            if close {
                self.open = false;
            }
        }
    }

    /// The two columns in `rect`; `rounded` says the settings are embedded
    /// in the main window: the column's corners are rounded, as the
    /// frame's are, and the page has the close button. A window of its own
    /// passes `false`: it has its own close control.
    pub fn content(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        rounded: bool,
        app: &App,
        requests: &mut Vec<Request>,
    ) {
        let scheme = theme::scheme(ui);
        let column = Rect::from_min_size(rect.min, vec2(COLUMN, rect.height()));
        let page = Rect::from_min_max(pos2(rect.left() + COLUMN, rect.top()), rect.max);
        let radius = if rounded {
            egui::CornerRadius {
                nw: theme::DIALOG_RADIUS,
                sw: theme::DIALOG_RADIUS,
                ne: 0,
                se: 0,
            }
        } else {
            egui::CornerRadius::ZERO
        };
        ui.painter().rect_filled(column, radius, scheme.bg_panel);
        ui.painter()
            .vline(column.right() - 0.5, column.y_range(), scheme.hairline());
        // The pages a search leaves: the current one when it still has a
        // row, else the first that has.
        let pages = Self::pages(app);
        let shown: Vec<&Page> = pages
            .iter()
            .filter(|page| self.page_matches(page, app))
            .collect();
        if !shown.is_empty() && !shown.contains(&&self.page) {
            self.page = shown[0].clone();
        }
        let mut column_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(column)
                .layout(egui::Layout::top_down(Align::Min)),
        );
        self.column(&mut column_ui, app, &pages);
        let mut page_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(page)
                .layout(egui::Layout::top_down(Align::Min)),
        );
        if self.page_ui(&mut page_ui, rounded, app, requests) {
            self.open = false;
        }
        ui.allocate_rect(rect, Sense::hover());
    }

    /// The pages, in the list's order: the five of Rick's own — General,
    /// View, Appearance and Behaviour in that order (SPEC.md *Settings
    /// window*), Integration right after Appearance
    /// (specs/system-integration.md §6.1) — then one per plugin that
    /// declares settings.
    fn pages(app: &App) -> Vec<Page> {
        let mut pages = vec![
            Page::General,
            Page::View,
            Page::Appearance,
            Page::Integration,
            Page::Behaviour,
        ];
        for schema in app.registry().settings_schemas() {
            if !schema.fields.is_empty() {
                pages.push(Page::Plugin(schema.ext.0.to_owned()));
            }
        }
        pages
    }

    /// Whether a page has a row the search leaves.
    fn page_matches(&self, page: &Page, app: &App) -> bool {
        groups_of(page, app)
            .iter()
            .any(|group| group.rows.iter().any(|row| row.matches(&self.search)))
    }

    /// The left column: the title, the search field and the category list.
    fn column(&mut self, ui: &mut egui::Ui, app: &App, pages: &[Page]) {
        let scheme = theme::scheme(ui);
        let metrics = theme::metrics(ui.ctx());
        ui.add_space(COLUMN_INSET);
        let mut title = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    pos2(ui.max_rect().left() + COLUMN_INSET, ui.cursor().top()),
                    vec2(COLUMN - 2.0 * COLUMN_INSET, 24.0),
                ))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        title.add(
            egui::Label::new(
                egui::RichText::new(t!("settings"))
                    .size(theme::TEXT_HEADING)
                    .strong()
                    .color(scheme.text_primary),
            )
            .selectable(false),
        );
        ui.add_space(24.0 + 10.0);
        self.search_field(ui);
        ui.add_space(12.0);
        let mut plugins_header = false;
        for page in pages {
            if !self.page_matches(page, app) {
                continue;
            }
            if matches!(page, Page::Plugin(_)) && !plugins_header {
                plugins_header = true;
                plugins_header_row(ui);
            }
            let (row, response) =
                ui.allocate_exact_size(vec2(COLUMN, metrics.sidebar_item_height), Sense::click());
            let inner = Rect::from_min_max(
                pos2(row.left() + ROW_INSET, row.top()),
                pos2(row.right() - ROW_INSET, row.bottom()),
            );
            let active = *page == self.page;
            if active {
                ui.painter()
                    .rect_filled(inner, metrics.corner_radius(), scheme.bg_selected_soft);
            } else if response.hovered() {
                ui.painter()
                    .rect_filled(inner, metrics.corner_radius(), scheme.bg_subtle);
            }
            let fg = if active {
                scheme.text_on_selected
            } else {
                scheme.text_primary
            };
            ui.painter().text(
                pos2(
                    inner.left() + metrics.space_row_x + theme::ICON / 2.0,
                    inner.center().y,
                ),
                Align2::CENTER_CENTER,
                page_icon(page, app),
                FontId::proportional(theme::ICON),
                if active {
                    scheme.text_on_selected
                } else {
                    scheme.icon_default
                },
            );
            let name = page_name(page, app);
            ui.painter().text(
                pos2(
                    inner.left() + metrics.space_row_x + theme::ICON + 12.0,
                    inner.center().y,
                ),
                Align2::LEFT_CENTER,
                &name,
                FontId::proportional(theme::TEXT_BODY),
                fg,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::RadioButton,
                    true,
                    active,
                    name.clone(),
                )
            });
            if response.clicked() {
                self.page = page.clone();
            }
        }
    }

    /// The search field: a `bg/pane` field with the `SEARCH` glyph and the
    /// *Search settings* placeholder.
    fn search_field(&mut self, ui: &mut egui::Ui) {
        let scheme = theme::scheme(ui);
        let radius = theme::metrics(ui.ctx()).corner_radius();
        let rect = Rect::from_min_size(
            pos2(ui.max_rect().left() + COLUMN_INSET, ui.cursor().top()),
            vec2(COLUMN - 2.0 * COLUMN_INSET, SEARCH_HEIGHT),
        );
        ui.painter().rect(
            rect,
            radius,
            scheme.bg_pane,
            egui::Stroke::new(1.0, scheme.border_default),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            pos2(rect.left() + 10.0 + 7.0, rect.center().y),
            Align2::CENTER_CENTER,
            icons::SEARCH,
            FontId::proportional(14.0),
            scheme.icon_default,
        );
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.left() + 10.0 + 14.0 + 8.0, rect.top()),
                    pos2(rect.right() - 8.0, rect.bottom()),
                ))
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        let font = FontId::proportional(theme::TEXT_BODY);
        egui::TextEdit::singleline(&mut self.search)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(font.clone())
            .text_color(scheme.text_primary)
            .hint_text(
                egui::RichText::new(t!("settings-search-placeholder"))
                    .font(font)
                    .color(scheme.text_placeholder),
            )
            .desired_width(f32::INFINITY)
            .vertical_align(Align::Center)
            .show(&mut inner);
        ui.allocate_rect(rect, Sense::hover());
    }

    /// The right column: the page's title, then its groups as cards in a
    /// scroll area. A window of its own is closed with its own close
    /// control, so the page draws no second one; only `embedded`, drawn
    /// inside the main window, does the page keep its round close button,
    /// being the only one there. Returns whether that button was clicked.
    fn page_ui(
        &mut self,
        ui: &mut egui::Ui,
        embedded: bool,
        app: &App,
        requests: &mut Vec<Request>,
    ) -> bool {
        let scheme = theme::scheme(ui);
        let (head, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), PAGE_PAD + CLOSE_BUTTON + 12.0),
            Sense::hover(),
        );
        let title_y = head.top() + PAGE_PAD + CLOSE_BUTTON / 2.0;
        let name = page_name(&self.page, app);
        ui.painter().text(
            pos2(head.left() + PAGE_PAD, title_y),
            Align2::LEFT_CENTER,
            &name,
            FontId::proportional(theme::TEXT_HEADING),
            scheme.text_primary,
        );
        let heading = Rect::from_min_max(
            pos2(head.left() + PAGE_PAD, title_y - 12.0),
            pos2(
                head.right() - PAGE_PAD - CLOSE_BUTTON - 12.0,
                title_y + 12.0,
            ),
        );
        ui.interact(heading, ui.id().with("settings-page-title"), Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name.clone()));
        let close = embedded
            && close_button(
                ui,
                pos2(head.right() - PAGE_PAD - CLOSE_BUTTON / 2.0, title_y),
            );
        let groups = groups_of(&self.page, app);
        let search = self.search.clone();
        let page = self.page.clone();
        let mut cx = PageCx {
            app,
            window: self.window,
            requests,
        };
        egui::ScrollArea::vertical()
            .id_salt("settings-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: PAGE_PAD as i8,
                        right: PAGE_PAD as i8,
                        top: 4,
                        bottom: PAGE_PAD as i8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        if page == Page::Integration {
                            integration_status(ui, &mut cx);
                            ui.add_space(20.0);
                        }
                        let shown: Vec<Vec<bool>> = groups
                            .iter()
                            .map(|group| {
                                group.rows.iter().map(|row| row.matches(&search)).collect()
                            })
                            .collect();
                        // The page's control column: as wide as the widest
                        // of its controls needs, found before any is drawn.
                        let mut column = CONTROLS;
                        for (index, (group, visible)) in groups.iter().zip(&shown).enumerate() {
                            let mut card = Card {
                                ui,
                                rows: &group.rows,
                                visible,
                                drawn: 0,
                                column: Controls::Measured(CONTROLS),
                            };
                            rows_of(&page, index, &mut card, &mut cx);
                            column = column.max(card.column.width());
                        }
                        for (index, (group, visible)) in groups.iter().zip(&shown).enumerate() {
                            if !visible.iter().any(|v| *v) {
                                continue;
                            }
                            group_ui(ui, group, visible, column, |card| {
                                rows_of(&page, index, card, &mut cx);
                            });
                            ui.add_space(20.0);
                        }
                    });
                crate::focus::reveal(ui);
            });
        close
    }
}

/// The round close button at `center`: `bg/control`, `bg/active` under the
/// pointer, the `CLOSE` glyph; named *Close*.
fn close_button(ui: &mut egui::Ui, center: egui::Pos2) -> bool {
    let scheme = theme::scheme(ui);
    let rect = Rect::from_center_size(center, vec2(CLOSE_BUTTON, CLOSE_BUTTON));
    let response = ui.interact(rect, ui.id().with("settings-close"), Sense::click());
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

/// The category list's glyph for a page.
fn page_icon(page: &Page, app: &App) -> &'static str {
    match page {
        Page::General => icons::GEAR,
        Page::View => icons::VIEW_LIST,
        Page::Appearance => icons::HIDDEN_SHOWN,
        Page::Behaviour => icons::BEHAVIOUR,
        Page::Integration => icons::LINK,
        Page::Plugin(id) => icons::declared(manifest_of(id, app).map_or("", |m| m.icon)),
    }
}

/// A page's title: Rick's own pages' names, a plugin's own.
fn page_name(page: &Page, app: &App) -> String {
    match page {
        Page::General => t!("settings-general"),
        Page::View => t!("settings-view"),
        Page::Appearance => t!("settings-appearance"),
        Page::Behaviour => t!("settings-behaviour"),
        Page::Integration => t!("settings-integration"),
        Page::Plugin(id) => manifest_of(id, app)
            .map_or_else(|| id.clone(), |m| crate::plugin_text::name(id, m.name)),
    }
}

/// The manifest of the loaded plugin `id`.
fn manifest_of<'a>(id: &str, app: &'a App) -> Option<&'a ext::Manifest> {
    app.registry().manifests().iter().find(|m| m.id.0 == id)
}

/// The groups of a page with their rows' labels and descriptions, in the
/// order the page draws them (QUESTIONS.md 234).
#[allow(clippy::too_many_lines)]
fn groups_of(page: &Page, app: &App) -> Vec<Group> {
    match page {
        Page::General => vec![
            Group {
                title: t!("settings-group-interface"),
                rows: vec![Spec::described(
                    t!("settings-language"),
                    t!("settings-language-desc"),
                )],
            },
            Group {
                title: t!("settings-group-session"),
                rows: vec![Spec::described(
                    t!("settings-start-with"),
                    t!("settings-start-with-desc"),
                )],
            },
            Group {
                title: t!("settings-group-archives"),
                rows: vec![Spec::new(t!("settings-opening-an-archive"))],
            },
            Group {
                title: t!("settings-group-drag"),
                rows: vec![
                    Spec::new(t!("settings-after-a-drag")),
                    Spec::described(
                        t!("settings-spring-loading-delay"),
                        t!("settings-spring-loading-delay-desc"),
                    ),
                ],
            },
            Group {
                title: t!("settings-group-search"),
                rows: vec![Spec::described(
                    t!("settings-search-ignore"),
                    t!("settings-search-ignore-desc"),
                )],
            },
        ],
        Page::View => vec![
            Group {
                title: t!("settings-group-files"),
                rows: vec![
                    Spec::described(
                        t!("settings-folders-first"),
                        t!("settings-folders-first-desc"),
                    ),
                    Spec::new(t!("settings-show-hidden-files")),
                    Spec::new(t!("settings-show-system-files")),
                    Spec::new(t!("settings-show-file-extensions")),
                    Spec::described(
                        t!("settings-zebra-stripes"),
                        t!("settings-zebra-stripes-desc"),
                    ),
                ],
            },
            Group {
                title: t!("settings-group-sorting"),
                rows: vec![
                    Spec::new(t!("settings-sort-by")),
                    Spec::new(t!("settings-order")),
                ],
            },
            Group {
                title: t!("settings-side-panel"),
                rows: vec![
                    Spec::new(t!("settings-show-side-panel")),
                    Spec::new(t!("settings-position")),
                ],
            },
        ],
        Page::Appearance => vec![
            Group {
                title: t!("settings-group-colours"),
                rows: vec![
                    Spec::described(t!("settings-theme"), t!("settings-theme-desc")),
                    Spec::described(
                        t!("settings-system-accent"),
                        t!("settings-system-accent-desc"),
                    ),
                ],
            },
            Group {
                title: t!("settings-group-type"),
                rows: vec![
                    Spec::described(t!("settings-density"), t!("settings-density-desc")),
                    Spec::new(t!("settings-font-size")),
                    Spec::described(t!("settings-date-format"), t!("settings-date-format-desc")),
                ],
            },
            // A card with its title inside, as its frame draws it.
            Group {
                title: String::new(),
                rows: vec![Spec::described(
                    t!("settings-titlebar-colour"),
                    t!("settings-titlebar-colour-desc"),
                )],
            },
            Group {
                title: t!("settings-group-window"),
                rows: vec![Spec::described(
                    t!("settings-window-controls"),
                    t!("settings-window-controls-desc"),
                )],
            },
        ],
        Page::Behaviour => vec![
            Group {
                title: t!("settings-group-files"),
                rows: vec![Spec::described(
                    t!("settings-rename-on-click"),
                    t!("settings-rename-on-click-desc"),
                )],
            },
            Group {
                title: t!("settings-group-opening"),
                rows: vec![Spec::described(
                    t!("settings-editor"),
                    t!("settings-editor-desc"),
                )],
            },
            // The plugin registry (specs/plugin-distribution.md §6) and
            // the suggestions (§8).
            Group {
                title: t!("settings-plugins"),
                rows: vec![
                    Spec::described(
                        t!("settings-registry-check"),
                        t!("settings-registry-check-desc"),
                    ),
                    Spec::described(
                        t!("settings-suggest-plugins"),
                        t!("settings-suggest-plugins-desc"),
                    ),
                ],
            },
        ],
        Page::Integration => integration_groups(app),
        Page::Plugin(id) => app
            .registry()
            .settings_schemas()
            .iter()
            .find(|schema| schema.ext.0 == id)
            .map_or_default(|schema| {
                vec![Group {
                    title: page_name(page, app),
                    rows: schema
                        .fields
                        .iter()
                        .map(|field| Spec::new(field.label.get()))
                        .collect(),
                }]
            }),
    }
}

/// The header over the plugins' rows of the category list: 12 px
/// medium `text/secondary` in sentence case.
fn plugins_header_row(ui: &mut egui::Ui) {
    let scheme = theme::scheme(ui);
    ui.add_space(14.0);
    let mut header = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(
                pos2(ui.max_rect().left() + COLUMN_INSET, ui.cursor().top()),
                vec2(COLUMN - 2.0 * COLUMN_INSET, 18.0),
            ))
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    header.add(
        egui::Label::new(
            egui::RichText::new(t!("settings-plugins"))
                .font(crate::fonts::medium(theme::TEXT_SECONDARY))
                .color(scheme.text_secondary),
        )
        .selectable(false),
    );
    ui.add_space(18.0 + 6.0);
}

/// A group: its title in `text/secondary` over a `bg/card` card whose rows
/// are separated by hairlines; `draw` adds the rows through the card.
fn group_ui(
    ui: &mut egui::Ui,
    group: &Group,
    visible: &[bool],
    column: f32,
    draw: impl FnOnce(&mut Card<'_>),
) {
    let scheme = theme::scheme(ui);
    // A group without a title is a card that carries its own inside.
    if !group.title.is_empty() {
        let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        ui.painter().text(
            pos2(title.left(), title.center().y),
            Align2::LEFT_CENTER,
            &group.title,
            FontId::proportional(theme::TEXT_BODY),
            scheme.text_secondary,
        );
        ui.interact(
            title,
            ui.id().with(("settings-group", &group.title)),
            Sense::hover(),
        )
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, group.title.clone())
        });
        ui.add_space(8.0);
    }
    egui::Frame::new()
        .fill(scheme.bg_card)
        .stroke(egui::Stroke::new(1.0, scheme.border_default))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let mut card = Card {
                ui,
                rows: &group.rows,
                visible,
                drawn: 0,
                column: Controls::Drawn(column),
            };
            draw(&mut card);
        });
}

/// The control column of a page's rows.
#[derive(Debug, Clone, Copy)]
enum Controls {
    /// The page is being measured: nothing is drawn, and the width grows
    /// to what the widest control of the rows the search left needs.
    Measured(f32),
    /// The page is drawn with a column this wide.
    Drawn(f32),
}

impl Controls {
    fn width(self) -> f32 {
        match self {
            Self::Measured(width) | Self::Drawn(width) => width,
        }
    }
}

/// A card being filled: `row` draws a setting's row when the search left
/// it, with the label, the description and the control at the right.
struct Card<'a> {
    ui: &'a mut egui::Ui,
    rows: &'a [Spec],
    visible: &'a [bool],
    drawn: usize,
    column: Controls,
}

impl Card<'_> {
    /// Row `index` of the group as a block of its own: the label, under
    /// it the description over the card's width, then whatever `content`
    /// lays out — the *Title bar colour* card.
    fn block(&mut self, index: usize, content: impl FnOnce(&mut egui::Ui)) {
        if matches!(self.column, Controls::Measured(_))
            || !self.visible.get(index).copied().unwrap_or(false)
        {
            return;
        }
        let Some(spec) = self.rows.get(index) else {
            return;
        };
        self.drawn += 1;
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(19, 17))
            .show(self.ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let text =
                    row::Text::new(&spec.label, spec.description.as_deref()).wrapped_description();
                let width = ui.available_width();
                let (rect, _) =
                    ui.allocate_exact_size(vec2(width, text.height(ui, width)), Sense::hover());
                text.show(ui, rect);
                ui.add_space(12.0);
                content(ui);
            });
    }

    /// Row `index` of the group with a control that stands at the row's
    /// right edge, as wide as it is: a switch, a button, a pill. `control`
    /// draws it in a right-to-left child, the first widget at the edge.
    fn row(&mut self, index: usize, control: impl FnOnce(&mut egui::Ui)) {
        self.row_in(index, Slot::End, control);
    }

    /// Row `index` of the group with a control that fills the page's
    /// column, a dropdown, a text field or a segmented control: all of a
    /// page's have one left edge and one width. `need` is the width this
    /// one needs to show its options whole.
    fn column_row(&mut self, index: usize, need: f32, control: impl FnOnce(&mut egui::Ui)) {
        match self.column {
            Controls::Measured(width) => {
                if self.visible.get(index).copied().unwrap_or(false) {
                    self.column = Controls::Measured(width.max(need));
                }
            }
            Controls::Drawn(width) => self.row_in(index, Slot::Column(width), control),
        }
    }

    /// Row `index` of the group, drawn when the search left it: a hairline
    /// over it unless it is the card's first, then the shared row.
    fn row_in(&mut self, index: usize, slot: Slot, control: impl FnOnce(&mut egui::Ui)) {
        if matches!(self.column, Controls::Measured(_))
            || !self.visible.get(index).copied().unwrap_or(false)
        {
            return;
        }
        let Some(spec) = self.rows.get(index) else {
            return;
        };
        let scheme = theme::scheme(self.ui);
        let text = row::Text::new(&spec.label, spec.description.as_deref()).wrapped_description();
        let width = self.ui.available_width();
        // The description wraps beside the control, whose width is known
        // once it is drawn: the row is as tall as the width of the frame
        // before asks for.
        let id = self.ui.id().with(("settings-row", &spec.label));
        let before = self.ui.data(|d| d.get_temp::<f32>(id));
        let height = if spec.description.is_some() {
            let inner = width - ROW_LEFT - ROW_RIGHT;
            let room = slot.text_width(inner, before.unwrap_or_default());
            ROW_DESCRIBED.max(text.height(self.ui, room) + 2.0 * ROW_PAD)
        } else {
            ROW
        };
        let (rect, _) = self
            .ui
            .allocate_exact_size(vec2(width, height), Sense::hover());
        if self.drawn > 0 {
            self.ui.painter().hline(
                (rect.left() + 1.0)..=(rect.right() - 1.0),
                rect.top() + 0.5,
                scheme.hairline(),
            );
        }
        self.drawn += 1;
        let ((), control) = row::trailing(
            self.ui,
            Rect::from_min_max(
                pos2(rect.left() + ROW_LEFT, rect.top()),
                pos2(rect.right() - ROW_RIGHT, rect.bottom()),
            ),
            &text,
            slot,
            control,
        );
        if slot == Slot::End
            && spec.description.is_some()
            && before.is_none_or(|before| (before - control).abs() > 0.5)
        {
            self.ui.data_mut(|d| d.insert_temp(id, control));
            self.ui.ctx().request_discard("the control's width");
        }
    }
}

/// A switch in a row: toggled on a click, named after the row.
fn switch_row(card: &mut Card<'_>, index: usize, on: bool, set: impl FnOnce(bool)) {
    let label = card.rows.get(index).map_or_default(|s| s.label.clone());
    card.row(index, |ui| {
        if widgets::toggle(ui, on, &label).clicked() {
            set(!on);
        }
    });
}

/// A dropdown in a row, as wide as the page's column, which is as wide as
/// its options need: every option shows whole while the dropdown is
/// closed, up to the room the row gives its control.
fn dropdown_row(
    card: &mut Card<'_>,
    index: usize,
    id: egui::Id,
    options: &[String],
    selected: usize,
    set: impl FnOnce(usize),
) {
    let need = widgets::dropdown_width(card.ui, options, false);
    card.column_row(index, need, |ui| {
        let width = ui.available_width();
        if let Some(picked) = widgets::dropdown(ui, id, width, options, selected, false) {
            set(picked);
        }
    });
}

/// A segmented control in a row, as wide as the page's column, which is
/// as wide as its options need.
fn segmented_row(
    card: &mut Card<'_>,
    index: usize,
    id: egui::Id,
    options: &[String],
    selected: usize,
    set: impl FnOnce(usize),
) {
    let font = FontId::proportional(theme::TEXT_BODY);
    let widest = options
        .iter()
        .map(|o| {
            card.ui
                .painter()
                .layout_no_wrap(o.clone(), font.clone(), egui::Color32::BLACK)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    #[allow(clippy::cast_precision_loss)]
    let need = (widest + SEGMENT_PAD) * options.len() as f32;
    card.column_row(index, need, |ui| {
        let (rect, _) = ui.allocate_exact_size(row::fill(ui, SEGMENT_HEIGHT), Sense::hover());
        if let Some(picked) = widgets::segmented(ui, rect, id, options, selected) {
            set(picked);
        }
    });
}

/// A text field in a row; `set` gets the text when it changed.
fn field_row(
    card: &mut Card<'_>,
    index: usize,
    id: egui::Id,
    text: &str,
    set: impl FnOnce(String),
) {
    hinted_field_row(card, index, id, text, "", set);
}

/// [`field_row`] with `hint` shown while the field is empty. The field
/// is as wide as the page's column.
fn hinted_field_row(
    card: &mut Card<'_>,
    index: usize,
    id: egui::Id,
    text: &str,
    hint: &str,
    set: impl FnOnce(String),
) {
    card.column_row(index, CONTROLS, |ui| {
        let (slot, _) =
            ui.allocate_exact_size(row::fill(ui, widgets::FIELD_HEIGHT), Sense::hover());
        let mut field_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(slot)
                .layout(egui::Layout::top_down(Align::Min))
                .id_salt(id),
        );
        let mut edited = text.to_owned();
        let response = dialog::text_field(&mut field_ui, &mut edited, hint, false, None, false);
        if response.changed() {
            set(edited);
        }
    });
}

/// The rows of group `index` of `page`, through `card`.
#[allow(clippy::too_many_lines)]
fn rows_of(page: &Page, index: usize, card: &mut Card<'_>, cx: &mut PageCx<'_>) {
    let settings = &cx.app.model().settings;
    match (page, index) {
        (Page::General, 0) => {
            let mut options = vec![t!("settings-language-system")];
            let tags = ext::i18n::available();
            options.extend(tags.iter().map(|tag| ext::i18n::language_name(tag)));
            let selected = settings
                .language
                .as_ref()
                .and_then(|tag| tags.iter().position(|t| t == tag))
                .map_or(0, |i| i + 1);
            dropdown_row(
                card,
                0,
                egui::Id::new("settings-language"),
                &options,
                selected,
                |i| {
                    cx.change(SettingsChange::Language(
                        i.checked_sub(1).and_then(|i| tags.get(i).cloned()),
                    ));
                },
            );
        }
        (Page::General, 1) => {
            let layouts = cx.app.layouts();
            let mut options = vec![t!("continue-where-i-left-off")];
            options.extend(layouts.iter().cloned());
            let start = settings.session.start_layout();
            let selected = start
                .and_then(|name| layouts.iter().position(|l| l == name))
                .map_or(0, |i| i + 1);
            dropdown_row(
                card,
                0,
                egui::Id::new("settings-start"),
                &options,
                selected,
                |i| {
                    cx.change(SettingsChange::StartLayout(
                        i.checked_sub(1).and_then(|i| layouts.get(i).cloned()),
                    ));
                },
            );
        }
        (Page::General, 2) => {
            let options = vec![
                t!("settings-archives-enter"),
                t!("settings-archives-system"),
            ];
            let selected = usize::from(settings.archives.on_open == OnOpen::System);
            dropdown_row(
                card,
                0,
                egui::Id::new("settings-archives"),
                &options,
                selected,
                |i| {
                    cx.change(SettingsChange::ArchivesOnOpen(if i == 1 {
                        OnOpen::System
                    } else {
                        OnOpen::Enter
                    }));
                },
            );
        }
        (Page::General, 3) => {
            let options = vec![
                after_drag_name(AfterDrag::Stay),
                after_drag_name(AfterDrag::Return),
            ];
            let selected = usize::from(settings.drag.after == AfterDrag::Return);
            dropdown_row(
                card,
                0,
                egui::Id::new("settings-after-drag"),
                &options,
                selected,
                |i| {
                    cx.change(SettingsChange::AfterDrag(if i == 1 {
                        AfterDrag::Return
                    } else {
                        AfterDrag::Stay
                    }));
                },
            );
            let current = settings.drag.spring_delay_ms;
            let mut delays: Vec<u64> = DELAYS.to_vec();
            if !delays.contains(&current) {
                delays.push(current);
                delays.sort_unstable();
            }
            let options: Vec<String> = delays
                .iter()
                .map(|ms| t!("settings-milliseconds", value = *ms))
                .collect();
            let selected = delays.iter().position(|d| *d == current).unwrap_or(0);
            dropdown_row(
                card,
                1,
                egui::Id::new("settings-spring"),
                &options,
                selected,
                |i| {
                    if let Some(ms) = delays.get(i) {
                        cx.change(SettingsChange::SpringDelay(*ms));
                    }
                },
            );
        }
        (Page::General, 4) => {
            let text = settings.search.ignore.join(", ");
            field_row(
                card,
                0,
                egui::Id::new("settings-search-ignore"),
                &text,
                |edited| {
                    let names = edited
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    cx.change(SettingsChange::SearchIgnore(names));
                },
            );
        }
        (Page::View, 0) => {
            let flags: [(bool, Flag); 5] = [
                (settings.folders_first, SettingsChange::FoldersFirst),
                (settings.show_hidden, SettingsChange::ShowHidden),
                (settings.show_system, SettingsChange::ShowSystem),
                (settings.show_extensions, SettingsChange::ShowExtensions),
                (settings.zebra_stripes, SettingsChange::ZebraStripes),
            ];
            for (i, (on, make)) in flags.into_iter().enumerate() {
                switch_row(card, i, on, |v| cx.change(make(v)));
            }
        }
        (Page::View, 1) => {
            let options: Vec<String> = Column::ALL.into_iter().map(column_name).collect();
            let selected = Column::ALL
                .iter()
                .position(|c| *c == settings.sort_by)
                .unwrap_or(0);
            let dir = settings.sort_dir;
            dropdown_row(
                card,
                0,
                egui::Id::new("settings-sort-by"),
                &options,
                selected,
                |i| {
                    if let Some(column) = Column::ALL.get(i) {
                        cx.change(SettingsChange::Sort(*column, dir));
                    }
                },
            );
            let by = settings.sort_by;
            let options = vec![t!("settings-ascending"), t!("settings-descending")];
            segmented_row(
                card,
                1,
                egui::Id::new("settings-order"),
                &options,
                usize::from(dir == SortDir::Descending),
                |i| {
                    cx.change(SettingsChange::Sort(
                        by,
                        if i == 1 {
                            SortDir::Descending
                        } else {
                            SortDir::Ascending
                        },
                    ));
                },
            );
        }
        (Page::View, 2) => {
            let side_panel = cx
                .window
                .and_then(|w| cx.app.model().window(w).map(|w| w.side_panel.clone()))
                .unwrap_or_default();
            switch_row(card, 0, side_panel.visible, |v| {
                cx.panel(SidePanelChange::Visible(v));
            });
            let options = vec![t!("compare-left"), t!("compare-right")];
            segmented_row(
                card,
                1,
                egui::Id::new("settings-side"),
                &options,
                usize::from(side_panel.side == PanelSide::Right),
                |i| {
                    cx.panel(SidePanelChange::Side(if i == 1 {
                        PanelSide::Right
                    } else {
                        PanelSide::Left
                    }));
                },
            );
        }
        (Page::Appearance, 0) => {
            let themes = [Theme::System, Theme::Light, Theme::Dark];
            let options: Vec<String> = themes.into_iter().map(theme_name).collect();
            let selected = themes
                .iter()
                .position(|t| *t == settings.theme)
                .unwrap_or(0);
            segmented_row(
                card,
                0,
                egui::Id::new("settings-theme"),
                &options,
                selected,
                |i| {
                    if let Some(theme) = themes.get(i) {
                        cx.change(SettingsChange::Theme(*theme));
                    }
                },
            );
            // *Follow system colours*, experimental: the desktop's theme
            // and accent (issues 339 and 362). The change takes *Title bar
            // colour* with it (issue 386, `Settings::apply`).
            switch_row(card, 1, settings.system_accent, |v| {
                cx.change(SettingsChange::SystemAccent(v));
            });
        }
        (Page::Appearance, 1) => {
            let densities = [Density::Comfortable, Density::Compact];
            let options: Vec<String> = densities.into_iter().map(density_name).collect();
            let selected = densities
                .iter()
                .position(|d| *d == settings.density)
                .unwrap_or(0);
            segmented_row(
                card,
                0,
                egui::Id::new("settings-density"),
                &options,
                selected,
                |i| {
                    if let Some(density) = densities.get(i) {
                        cx.change(SettingsChange::Density(*density));
                    }
                },
            );
            let sizes: Vec<u8> = FONT_SIZES.collect();
            let options: Vec<String> = sizes
                .iter()
                .map(|pt| t!("settings-points", value = *pt))
                .collect();
            let selected = sizes
                .iter()
                .position(|s| *s == settings.font_size)
                .unwrap_or(0);
            dropdown_row(
                card,
                1,
                egui::Id::new("settings-font-size"),
                &options,
                selected,
                |i| {
                    if let Some(size) = sizes.get(i) {
                        cx.change(SettingsChange::FontSize(*size));
                    }
                },
            );
            let options: Vec<String> = DateFormat::ALL.into_iter().map(date_format_name).collect();
            let selected = DateFormat::ALL
                .iter()
                .position(|f| *f == settings.date_format)
                .unwrap_or(0);
            dropdown_row(
                card,
                2,
                egui::Id::new("settings-date-format"),
                &options,
                selected,
                |i| {
                    if let Some(format) = DateFormat::ALL.get(i) {
                        cx.change(SettingsChange::DateFormat(*format));
                    }
                },
            );
        }
        (Page::Appearance, 2) => card.block(0, |ui| titlebar_colour(ui, cx)),
        (Page::Appearance, 3) => {
            // Rick's own window buttons (issue 337).
            let values = [
                WindowControls::Auto,
                WindowControls::Shown,
                WindowControls::Hidden,
            ];
            let options = [
                t!("settings-window-controls-auto"),
                t!("settings-window-controls-shown"),
                t!("settings-window-controls-hidden"),
            ];
            let selected = values
                .iter()
                .position(|v| *v == settings.window.controls)
                .unwrap_or(0);
            segmented_row(
                card,
                0,
                egui::Id::new("settings-window-controls"),
                &options,
                selected,
                |i| {
                    if let Some(value) = values.get(i) {
                        cx.change(SettingsChange::WindowControls(*value));
                    }
                },
            );
        }
        (Page::Behaviour, 0) => {
            switch_row(card, 0, settings.rename_on_click, |v| {
                cx.change(SettingsChange::RenameOnClick(v));
            });
        }
        (Page::Behaviour, 1) => {
            // The command of Open in editor; empty is the system's own.
            hinted_field_row(
                card,
                0,
                egui::Id::new("settings-editor"),
                &settings.editor,
                &t!("settings-editor-hint"),
                |text| cx.change(SettingsChange::Editor(text)),
            );
        }
        (Page::Behaviour, 2) => {
            // Off, Rick fetches the plugin list only on Check now.
            switch_row(card, 0, settings.registry.check, |v| {
                cx.change(SettingsChange::RegistryCheck(v));
            });
            // Off, no plugin that is not there is suggested anywhere.
            switch_row(card, 1, settings.plugins.suggest, |v| {
                cx.change(SettingsChange::SuggestPlugins(v));
            });
        }
        (Page::Integration, group) => integration_rows(group, card, cx),
        (Page::Plugin(id), 0) => plugin_rows(id, card, cx),
        _ => {}
    }
}

/// The groups of the settings' Integration page (specs/system-integration.md
/// §6.1): the items of *This system* and the `rick` command under
/// *Terminal and links*, each with the line its state words, then the
/// preferences. A platform that lists no item has no row of the first
/// kind, and a group without rows is not drawn.
fn integration_groups(app: &App) -> Vec<Group> {
    let integration = &app.model().integration;
    let records = &app.model().settings.integration;
    let home = app.platform().home_dir();
    let specs = |terminal: bool| -> Vec<Spec> {
        integration::settings_rows(integration, terminal)
            .into_iter()
            .map(|row| {
                Spec::described(
                    integration::item_name(row.item),
                    integration::settings_line(
                        row,
                        integration.desktop,
                        records.record(row.item),
                        &home,
                    ),
                )
            })
            .collect()
    };
    let mut terminal = specs(true);
    terminal.push(Spec::described(
        t!("integration-shell-integration"),
        t!("integration-shell-integration-desc"),
    ));
    vec![
        Group {
            title: t!("integration-group-system"),
            rows: specs(false),
        },
        Group {
            title: t!("integration-group-terminal"),
            rows: terminal,
        },
        Group {
            title: t!("integration-group-startup"),
            rows: vec![
                Spec::described(
                    t!("integration-check-at-startup"),
                    t!("integration-check-at-startup-desc"),
                ),
                Spec::described(
                    t!("integration-skipped-items"),
                    t!("integration-skipped-items-desc"),
                ),
            ],
        },
    ]
}

/// The line over the groups of the settings' Integration page: the system, the
/// desktop and the last check at the left, *Check again* at the right. A
/// page opened before any check asks for one.
fn integration_status(ui: &mut egui::Ui, cx: &mut PageCx<'_>) {
    let scheme = theme::scheme(ui);
    let found = &cx.app.model().integration;
    let busy = found.checking || found.applying.is_some();
    if found.checked_at.is_none() && !busy {
        cx.requests.push(Request::Command(Command::Integration(
            IntegrationCommand::Check { startup: false },
        )));
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let mut side = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    let again = widgets::icon_button(
        &mut side,
        Some(icons::REFRESH),
        &t!("integration-check-again"),
        false,
        !busy,
    );
    if again.clicked() && !busy {
        cx.requests.push(Request::Command(Command::Integration(
            IntegrationCommand::Check { startup: false },
        )));
    }
    let mut text = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                rect.min,
                pos2(side.min_rect().left() - 12.0, rect.bottom()),
            ))
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    text.add(
        egui::Label::new(
            egui::RichText::new(integration::checked_line(found))
                .size(theme::TEXT_SECONDARY)
                .color(scheme.text_secondary),
        )
        .truncate()
        .selectable(false),
    );
}

/// The rows of group `group` of the settings' Integration page: an item's pill
/// and, where its state has one, its button; the switches for shell
/// integration and the check at startup; *Reset choices*.
fn integration_rows(group: usize, card: &mut Card<'_>, cx: &mut PageCx<'_>) {
    let app = cx.app;
    let found = &app.model().integration;
    let settings = &app.model().settings.integration;
    let busy = found.checking || found.applying.is_some();
    if group == 2 {
        switch_row(card, 0, settings.check_at_startup, |on| {
            cx.change(SettingsChange::IntegrationCheckAtStartup(on));
        });
        // Something to ask again about: a row switched off, or the whole
        // dialog silenced.
        let choices = !settings.ask || Item::ALL.iter().any(|item| settings.declined(*item));
        card.row(1, |ui| {
            let reset = widgets::button(ui, &t!("integration-reset-choices"), false, choices);
            if reset.clicked() && choices && !busy {
                cx.requests.push(Request::Command(Command::Integration(
                    IntegrationCommand::Reset,
                )));
            }
        });
        return;
    }
    let rows = integration::settings_rows(found, group == 1);
    for (index, row) in rows.iter().enumerate() {
        card.row(index, |ui| {
            let scheme = theme::scheme(ui);
            if let Some((label, primary, command)) = integration::status_action(row) {
                let button = widgets::button(ui, &label, primary, !busy);
                // Read aloud with its row's name: several rows have an
                // *Add*.
                let spoken = t!(
                    "integration-action-of",
                    action = label.as_str(),
                    item = integration::item_name(row.item)
                );
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, !busy, spoken.clone())
                });
                if button.clicked() && !busy {
                    cx.requests
                        .push(Request::Command(Command::Integration(command)));
                }
            }
            let (text, bg, fg) = integration::status_pill(&row.status, scheme);
            widgets::pill(ui, &text, bg, fg);
        });
    }
    if group == 1 {
        switch_row(card, rows.len(), settings.shell_integration, |on| {
            cx.change(SettingsChange::ShellIntegration(on));
        });
    }
}

/// A switch's setting change, by its new value.
type Flag = fn(bool) -> SettingsChange;

/// A plugin's rows: its schema's fields, each control by its kind, every
/// change written to the plugin's own file.
fn plugin_rows(id: &str, card: &mut Card<'_>, cx: &mut PageCx<'_>) {
    let Some(schema) = cx
        .app
        .registry()
        .settings_schemas()
        .iter()
        .find(|schema| schema.ext.0 == id)
        .cloned()
    else {
        return;
    };
    for (i, field) in schema.fields.iter().enumerate() {
        let current = cx
            .app
            .ext_settings()
            .get(schema.ext.0, field.key)
            .unwrap_or_else(|| field.kind.default());
        let mut set = |value: ext::Value| {
            cx.requests.push(Request::Command(Command::ExtSetting {
                ext: schema.ext.0.to_owned(),
                key: field.key.to_owned(),
                value,
            }));
        };
        let salt = egui::Id::new(("settings-plugin", schema.ext.0, field.key));
        match (&field.kind, &current) {
            (ext::FieldKind::Check { .. }, ext::Value::Check(on)) => {
                switch_row(card, i, *on, |v| set(ext::Value::Check(v)));
            }
            (ext::FieldKind::Text { .. }, ext::Value::Text(text)) => {
                field_row(card, i, salt, text, |edited| {
                    set(ext::Value::Text(edited));
                });
            }
            (ext::FieldKind::Integer { min, max, .. }, ext::Value::Integer(value)) => {
                let (min, max) = (*min, *max);
                field_row(card, i, salt, &value.to_string(), |edited| {
                    if let Ok(number) = edited.trim().parse::<i64>()
                        && (min..=max).contains(&number)
                    {
                        set(ext::Value::Integer(number));
                    }
                });
            }
            (ext::FieldKind::Choice { options, .. }, ext::Value::Choice(chosen)) => {
                let options: Vec<String> = options
                    .iter()
                    .map(|option| option_name(field.label.source(), option))
                    .collect();
                dropdown_row(card, i, salt, &options, *chosen, |picked| {
                    set(ext::Value::Choice(picked));
                });
            }
            // The registry takes no setting of another kind.
            _ => {}
        }
    }
}

/// An option of a plugin's choice as its drop-down names it: the message
/// `<label key>-<option>`, or the option as it is stored.
fn option_name(label: &str, option: &str) -> String {
    let key = format!("{label}-{option}");
    let said = t!(&key);
    if said == key { option.to_owned() } else { said }
}

fn column_name(column: Column) -> String {
    match column {
        Column::Name => t!("column-name"),
        Column::Type => t!("column-type"),
        Column::Modified => t!("column-date-modified"),
        Column::Created => t!("column-date-created"),
        Column::Accessed => t!("column-date-accessed"),
        Column::Size => t!("column-size"),
        Column::Items => t!("column-items"),
    }
}

fn theme_name(theme: Theme) -> String {
    match theme {
        Theme::System => t!("settings-theme-system"),
        Theme::Light => t!("settings-theme-light"),
        Theme::Dark => t!("settings-theme-dark"),
    }
}

fn after_drag_name(after: AfterDrag) -> String {
    match after {
        AfterDrag::Stay => t!("settings-after-drag-stay"),
        AfterDrag::Return => t!("settings-after-drag-return"),
    }
}

/// A choice of *Title bar colour* as its tile names it.
fn titlebar_name(colour: TitlebarColour) -> String {
    match colour {
        TitlebarColour::FollowSystem => t!("settings-titlebar-follow-system"),
        TitlebarColour::DustyRose => t!("settings-titlebar-dusty-rose"),
        TitlebarColour::WarmGrey => t!("settings-titlebar-warm-grey"),
        TitlebarColour::SlateTeal => t!("settings-titlebar-slate-teal"),
        TitlebarColour::Sage => t!("settings-titlebar-sage"),
        TitlebarColour::Plum => t!("settings-titlebar-plum"),
        TitlebarColour::DarkBand => t!("settings-titlebar-dark-band"),
        TitlebarColour::Custom => t!("settings-titlebar-custom"),
    }
}

/// The swatch of a tile.
const SWATCH: egui::Vec2 = vec2(64.0, 40.0);
/// A tile: the swatch with 4 px around it, over the name.
const TILE: egui::Vec2 = vec2(72.0, 67.0);

/// The choices of *Title bar colour* (SPEC.md *Settings window*): *Follow
/// system*, a tile per preset, in the order of the table, then *Custom…*
/// — a swatch split into the choice's light half and its dark half over
/// its name, the chosen one in a 2 px `accent/focus` ring — and, with
/// *Custom* chosen, the two colour fields under the tiles. A click is the
/// choice, which shows in the title row at once. *Follow system* shows
/// the band it gives now, and its tooltip says where that comes from; it
/// is a tile only while *Follow system colours* is on (issue 386).
fn titlebar_colour(ui: &mut egui::Ui, cx: &mut PageCx<'_>) {
    let scheme = theme::scheme(ui);
    let model = cx.app.model();
    let settings = &model.settings;
    let chosen = settings.titlebar_choice();
    let custom = (
        settings.titlebar_custom_light,
        settings.titlebar_custom_dark,
    );
    // What *Follow system* gives now, and why.
    let followed = {
        let (light, dark) = theme::followed_band(ui.ctx());
        let rgb = |c: egui::Color32| Rgb([c.r(), c.g(), c.b()]);
        (rgb(light), rgb(dark))
    };
    let follows = if model.followed_theme().is_some() {
        t!("settings-titlebar-follow-system-tip")
    } else {
        t!("settings-titlebar-follow-system-none")
    };
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for &colour in TitlebarColour::shown(settings.system_accent) {
            let name = titlebar_name(colour);
            let (tile, response) = ui.allocate_exact_size(TILE, Sense::click());
            let is_chosen = colour == chosen;
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::RadioButton,
                    true,
                    is_chosen,
                    name.clone(),
                )
            });
            let swatch = Rect::from_min_size(tile.min + vec2(4.0, 4.0), SWATCH);
            // A preset's pair; the custom pair once Custom is the choice;
            // for Follow system, the band the scheme holds.
            let pair = match colour {
                TitlebarColour::FollowSystem => Some(followed),
                _ => colour.preset().or(is_chosen.then_some(custom)),
            };
            swatch_ui(ui, swatch, pair);
            let response = if colour == TitlebarColour::FollowSystem {
                response.on_hover_text(&follows)
            } else {
                response
            };
            ui.painter().text(
                pos2(tile.center().x, tile.top() + 56.5),
                Align2::CENTER_CENTER,
                &name,
                if is_chosen {
                    crate::fonts::medium(theme::TEXT_CAPS)
                } else {
                    FontId::proportional(theme::TEXT_CAPS)
                },
                if is_chosen {
                    scheme.text_primary
                } else {
                    scheme.text_secondary
                },
            );
            if is_chosen {
                ui.painter().rect_stroke(
                    tile.expand(2.0),
                    f32::from(theme::CARD_RADIUS) + 2.0,
                    scheme.focus_ring(),
                    egui::StrokeKind::Inside,
                );
            } else if response.hovered() {
                ui.painter().rect_stroke(
                    tile.expand(2.0),
                    f32::from(theme::CARD_RADIUS) + 2.0,
                    scheme.hairline(),
                    egui::StrokeKind::Inside,
                );
            }
            if response.clicked() {
                picked = Some(colour);
            }
        }
    });
    if let Some(colour) = picked {
        cx.change(SettingsChange::TitlebarColour(colour));
    }
    if chosen == TitlebarColour::Custom {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            for (dark, label, value) in [
                (false, t!("settings-theme-light"), custom.0),
                (true, t!("settings-theme-dark"), custom.1),
            ] {
                custom_field(ui, cx, dark, &label, value);
                ui.add_space(16.0);
            }
        });
    }
}

/// A tile's swatch: split into the pair's light half and its dark half,
/// or, for *Custom* before it is chosen, a dashed outline reading *L / D*.
fn swatch_ui(ui: &egui::Ui, swatch: Rect, pair: Option<(Rgb, Rgb)>) {
    let scheme = theme::scheme(ui);
    let Some((light, dark)) = pair else {
        let outline = dashed_outline(swatch.shrink(0.5), f32::from(theme::CARD_RADIUS));
        ui.painter().extend(egui::Shape::dashed_line(
            &outline,
            egui::Stroke::new(1.0, scheme.border_strong),
            4.0,
            3.0,
        ));
        ui.painter().text(
            swatch.center(),
            Align2::CENTER_CENTER,
            t!("settings-titlebar-light-dark"),
            FontId::proportional(theme::TEXT_CAPS),
            scheme.text_secondary,
        );
        return;
    };
    let half = swatch.center().x;
    let corners = |left: bool| egui::CornerRadius {
        nw: if left { theme::CARD_RADIUS } else { 0 },
        sw: if left { theme::CARD_RADIUS } else { 0 },
        ne: if left { 0 } else { theme::CARD_RADIUS },
        se: if left { 0 } else { theme::CARD_RADIUS },
    };
    ui.painter().rect_filled(
        Rect::from_min_max(swatch.min, pos2(half, swatch.bottom())),
        corners(true),
        theme::rgb(light),
    );
    ui.painter().rect_filled(
        Rect::from_min_max(pos2(half, swatch.top()), swatch.max),
        corners(false),
        theme::rgb(dark),
    );
    ui.painter().rect_stroke(
        swatch,
        theme::CARD_RADIUS,
        scheme.hairline(),
        egui::StrokeKind::Inside,
    );
}

/// One field of the custom pair: its name, a swatch of the colour it
/// holds and a `#rrggbb` text field. What is typed is taken as soon as it
/// is a colour; until then the field has its warning border and the band
/// keeps the colour it had.
fn custom_field(ui: &mut egui::Ui, cx: &mut PageCx<'_>, dark: bool, label: &str, value: Rgb) {
    let scheme = theme::scheme(ui);
    let id = ui.id().with(("titlebar-custom", dark));
    let mut text = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_default();
    // The field shows the setting unless something else is being typed.
    let typed = Rgb::parse(&text);
    let focused = ui
        .data(|d| d.get_temp::<bool>(id.with("focus")))
        .unwrap_or(false);
    if !focused && typed != Some(value) {
        text = value.text();
    }
    ui.add(
        egui::Label::new(
            egui::RichText::new(label)
                .size(theme::TEXT_SECONDARY)
                .color(scheme.text_secondary),
        )
        .selectable(false),
    );
    let (swatch, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    ui.painter().rect(
        swatch,
        theme::metrics(ui.ctx()).corner_radius(),
        theme::rgb(value),
        scheme.hairline(),
        egui::StrokeKind::Inside,
    );
    let invalid = Rgb::parse(&text).is_none();
    let border = invalid.then_some(scheme.status_warning_border);
    let name = t!("settings-titlebar-custom-field", scheme = label);
    let response = ui
        .scope(|ui| {
            ui.set_width(104.0);
            dialog::text_field(ui, &mut text, "#rrggbb", true, border, false)
        })
        .inner;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::text_edit(true, String::new(), text.clone(), "#rrggbb");
        info.label = Some(name.clone());
        info
    });
    if response.changed()
        && let Some(colour) = Rgb::parse(&text)
        && colour != value
    {
        cx.change(SettingsChange::TitlebarCustom { dark, colour });
    }
    // Asked before the data is locked: the focus is behind the same lock.
    let has_focus = response.has_focus();
    ui.data_mut(|d| {
        d.insert_temp(id, text);
        d.insert_temp(id.with("focus"), has_focus);
    });
}

/// The outline of a rectangle with rounded corners as a closed run of
/// points, for a dashed stroke.
fn dashed_outline(rect: Rect, radius: f32) -> Vec<egui::Pos2> {
    use std::f32::consts::FRAC_PI_2;
    let centres = [
        (pos2(rect.right() - radius, rect.top() + radius), -FRAC_PI_2),
        (pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (
            pos2(rect.left() + radius, rect.bottom() - radius),
            FRAC_PI_2,
        ),
        (
            pos2(rect.left() + radius, rect.top() + radius),
            2.0 * FRAC_PI_2,
        ),
    ];
    let mut points = Vec::new();
    for (centre, start) in centres {
        for step in 0_u8..=6 {
            let angle = start + FRAC_PI_2 * f32::from(step) / 6.0;
            points.push(centre + radius * vec2(angle.cos(), angle.sin()));
        }
    }
    points.extend(points.first().copied());
    points
}

/// A date format's name in the *Date format* dropdown.
fn date_format_name(format: DateFormat) -> String {
    match format {
        DateFormat::SmartTime => t!("settings-date-smart-time"),
        DateFormat::Smart => t!("settings-date-smart"),
        DateFormat::Iso => t!("settings-date-iso"),
        DateFormat::System => t!("settings-date-system"),
    }
}

fn density_name(density: Density) -> String {
    match density {
        Density::Compact => t!("settings-density-compact"),
        Density::Comfortable => t!("settings-density-comfortable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin's option is named by its message; one without a message is
    /// shown as it is stored.
    #[test]
    fn a_plugin_s_option_is_named_in_german() {
        if !crate::german("settings_ui::tests::a_plugin_s_option_is_named_in_german") {
            return;
        }
        let name = |option| option_name("terminal-open-console-in", option);
        assert_eq!(name("system"), "Terminal des Systems");
        assert_eq!(name("embedded"), "Tab in Rick");
        assert_eq!(name("elsewhere"), "elsewhere");
    }
}
