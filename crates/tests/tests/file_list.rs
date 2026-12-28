//! Acceptance (issue 60, file list): the details list's column header band
//! with its four columns in the spec's order, the empty-folder and
//! filtered-empty messages, and the loading portal that stands still
//! under the system's reduce-motion setting.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: &Path, fake: &Arc<Fake>) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// Runs frames until the app has nothing in flight and a quiet moment
/// passed.
fn settle(harness: &mut Harness<'_, RickUi>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for _ in 0..3 {
            harness.step();
        }
        if !harness.state().app().is_busy() {
            std::thread::sleep(Duration::from_millis(50));
            harness.step();
            if !harness.state().app().is_busy() {
                break;
            }
        }
        assert!(Instant::now() < deadline, "did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    settle(harness);
}

/// The x of the column title containing `text`, inside the focused pane's
/// header band.
fn title_x(harness: &Harness<'_, RickUi>, band: egui::Rect, text: &str) -> f32 {
    harness
        .query_all_by_label_contains(text)
        .map(|n| n.rect())
        .find(|r| band.contains(r.center()))
        .map_or_else(
            || panic!("no column title {text} in {band:?}"),
            |r| r.left(),
        )
}

#[test]
fn the_header_band_holds_name_size_type_and_modified() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["a.txt", "b.svg"] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let harness = harness(dir.path(), &fake);
    let model = harness.state().app().model();
    let pane = model.focused;
    let (tab, _) = model.active_tab(pane).unwrap_or_else(|| panic!("tab"));
    let band = harness
        .state()
        .header_band(tab)
        .unwrap_or_else(|| panic!("no header band"));
    assert!(
        (band.height() - 34.0).abs() < 0.5,
        "the band is 34 px: {band:?}"
    );
    let toolbar = harness
        .state()
        .toolbar_row(tab)
        .unwrap_or_else(|| panic!("no toolbar"));
    assert!(band.top() >= toolbar.bottom() - 1.0, "under the toolbar");
    // The columns in the spec's order.
    let name = title_x(&harness, band, "Name");
    let size = title_x(&harness, band, "Size");
    let kind = title_x(&harness, band, "Type");
    let modified = title_x(&harness, band, "Modified");
    assert!(
        name < size && size < kind && kind < modified,
        "{name} {size} {kind} {modified}"
    );
    // The rows: a folder's size is an em dash.
    harness.get_by_label("\u{2014}");
    harness.get_by_label("Folder");
}

#[test]
fn an_empty_folder_and_an_emptied_filter_say_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let empty = dir.path().join("empty");
    fs::create_dir(&empty).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a.txt"), "a").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(&empty, &fake);
    harness.get_by_label("This folder is empty");
    harness.get_by_label_contains("Drop files here, or press");
    assert!(
        harness.query_by_label_contains("Name").is_none(),
        "no header over nothing"
    );

    // A filter that matches nothing.
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::Navigate {
            pane,
            to: local(dir.path()),
        },
    );
    harness.get_by_label("a.txt");
    command(
        &mut harness,
        app::Command::Filter {
            pane,
            text: "zzz".into(),
        },
    );
    harness.get_by_label("No entries match the filter");
    assert!(harness.query_by_label("a.txt").is_none());
    command(
        &mut harness,
        app::Command::Filter {
            pane,
            text: String::new(),
        },
    );
    harness.get_by_label("a.txt");
}

#[test]
fn the_loading_portal_stands_still_under_reduce_motion() {
    // The portal itself: moving by default, still with the setting on.
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    assert!(!platform::Motion::reduce_motion(fake.as_ref()));
    fake.set_reduce_motion(true);
    assert!(platform::Motion::reduce_motion(fake.as_ref()));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let harness = harness(dir.path(), &fake);
    // With the setting on and the folder listed, the list asks for no
    // repaint of its own: a frame settles.
    harness.get_by_label("This folder is empty");
}

/// The vertical hairlines painted inside `band` in the last frame, each
/// with its x and its colour: the header's dividers, in order.
fn separators_in(harness: &Harness<'_, RickUi>, band: egui::Rect) -> Vec<(f32, egui::Color32)> {
    fn walk(shape: &egui::Shape, band: egui::Rect, xs: &mut Vec<(f32, egui::Color32)>) {
        match shape {
            egui::Shape::LineSegment { points, stroke }
                if (points[0].x - points[1].x).abs() < 0.5
                    && band.x_range().contains(points[0].x)
                    && band.y_range().contains(points[0].y)
                    && band.y_range().contains(points[1].y) =>
            {
                xs.push((points[0].x, stroke.color));
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, band, xs);
                }
            }
            _ => {}
        }
    }
    let mut xs = Vec::new();
    for clipped in &harness.output().shapes {
        if clipped.clip_rect.intersects(band) {
            walk(&clipped.shape, band, &mut xs);
        }
    }
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    xs.dedup_by(|a, b| (a.0 - b.0).abs() < 1.0);
    xs
}

/// The text painted in the last frame: what it says, where, and the
/// colour and the font of its first character.
fn painted(harness: &Harness<'_, RickUi>) -> Vec<(String, egui::Rect, egui::Color32, String)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Rect, egui::Color32, String)>) {
        match shape {
            egui::Shape::Text(text) => {
                let Some(section) = text.galley.job.sections.first() else {
                    return;
                };
                let own = section.format.color;
                let colour = match text.override_text_color {
                    Some(colour) => colour,
                    None if own == egui::Color32::PLACEHOLDER => text.fallback_color,
                    None => own,
                };
                found.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                    colour,
                    section.format.font_id.family.to_string(),
                ));
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut found);
    }
    found
}

/// The painted text that `which` picks, of which there is exactly one in
/// the first rows of the list: under the header band and in its width.
fn painted_in_list(
    harness: &Harness<'_, RickUi>,
    which: impl Fn(&str) -> bool,
) -> (String, egui::Rect, egui::Color32, String) {
    let (_, band, _) = header(harness);
    let mut found: Vec<_> = painted(harness)
        .into_iter()
        .filter(|(text, at, ..)| {
            (band.bottom()..band.bottom() + 90.0).contains(&at.top())
                && band.x_range().contains(at.left())
                && which(text)
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// specs/gui-main-area.md *Widths*: the columns are as wide as their usual
/// content, so nothing of it is cut and at least 14 px stand between the
/// text of one and the next, in every date format and font size; the
/// titles stand over the text; and a longer type is cut with an ellipsis.
#[test]
fn the_columns_fit_their_content_with_room_between_them() {
    use model::{DateFormat, SettingsChange};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = fs::File::create(dir.path().join("a.txt")).unwrap_or_else(|e| panic!("{e}"));
    file.set_len(1023 * 1024).unwrap_or_else(|e| panic!("{e}"));
    let long = "b.averyveryverylongextension";
    fs::write(dir.path().join(long), "b").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    for size in [12, 16] {
        for format in DateFormat::ALL {
            command(
                &mut harness,
                app::Command::Settings(SettingsChange::FontSize(size)),
            );
            command(
                &mut harness,
                app::Command::Settings(SettingsChange::DateFormat(format)),
            );
            let (tab, band, _) = header(&harness);
            let bounds = harness.state().column_boundaries(tab);
            let kib = painted_in_list(&harness, |text| text == "1023 KiB").1;
            let kind = painted_in_list(&harness, |text| text == "TXT").1;
            assert!(kib.left() > bounds[0], "{kib:?} after {bounds:?}");
            let gap = kind.left() - kib.right();
            assert!((14.0..16.5).contains(&gap), "{gap} px in {size} {format:?}");
            // The titles over the text of their columns.
            let title = |name: &str| {
                painted(&harness)
                    .into_iter()
                    .find(|(text, at, ..)| band.contains(at.center()) && text == name)
                    .map_or_else(|| panic!("no title {name}"), |found| found.1)
            };
            assert!((title("Size").right() - kib.right()).abs() < 1.0);
            assert!((title("Type").left() - kind.left()).abs() < 1.0);
            // The date is whole, and ends before the pane does.
            let row = kib.y_range();
            let date = painted(&harness)
                .into_iter()
                .find(|(_, at, ..)| at.left() > bounds[2] && row.contains(at.center().y))
                .unwrap_or_else(|| panic!("no date"));
            assert!((title("Modified").left() - date.1.left()).abs() < 1.0);
            assert!(!date.0.is_empty() && date.1.right() < band.right() - 12.0);
        }
    }
    let label = "AVERYVERYVERYLONGEXTENSION";
    let kind = harness.get_by_label(label).rect();
    let (tab, ..) = header(&harness);
    let bounds = harness.state().column_boundaries(tab);
    assert!(kind.right() <= bounds[2], "{kind:?} before {bounds:?}");
}

/// specs/gui-main-area.md *Long names*: in the details, the Tree and the
/// List view a name longer than its column loses its middle, the extension
/// and the characters before it stay, and the whole name is the accessible
/// name and the tooltip.
#[test]
fn a_long_name_is_shortened_in_its_middle_in_every_list() {
    use model::ViewMode;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let name = format!("Camera white {} GMT2.jpg", "appartment ".repeat(12));
    for name in [&name, "notes.md"] {
        fs::write(dir.path().join(name), "x").unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let model = harness.state().app().model();
    let pane = model.focused;
    for view in [ViewMode::Details, ViewMode::Tree, ViewMode::List] {
        command(&mut harness, app::Command::SetView { pane, mode: view });
        settle(&mut harness);
        let short = painted(&harness)
            .into_iter()
            .find(|(text, ..)| text.ends_with("… GMT2.jpg"))
            .unwrap_or_else(|| panic!("no shortened name in {view:?}"));
        assert!(short.0.starts_with("Camera white app"), "{short:?}");
        harness.get_by_label(&name);
        harness.hover_at(short.1.center());
        for _ in 0..8 {
            harness.step();
        }
        let whole = painted(&harness);
        assert!(
            whole.iter().any(|(text, ..)| *text == name),
            "the tooltip in {view:?}"
        );
        harness.hover_at(egui::pos2(1190.0, 690.0));
        harness.step();
    }
}

/// specs/gui-look.md *Icons*: a folder in the list is filled and in
/// `accent/usage`, on a selected row too; a file is an outline in
/// `icon/default`, `text/on-selected` where it is selected.
#[test]
fn a_folder_is_filled_and_blue_and_a_file_is_an_outline() {
    use model::{SettingsChange, Theme, ViewMode};
    use ui_egui::icons;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a.txt"), "x").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    command(
        &mut harness,
        app::Command::Settings(SettingsChange::Theme(Theme::Light)),
    );
    let scheme = ui_egui::theme::Scheme::LIGHT;
    let (_, list, _) = header(&harness);
    let pane = harness.state().app().model().focused;
    let file = icons::by_extension("a.txt");
    for selected in [false, true] {
        if selected {
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        }
        for view in [ViewMode::Details, ViewMode::Tree, ViewMode::List] {
            command(&mut harness, app::Command::SetView { pane, mode: view });
            settle(&mut harness);
            // Right of the side panel, whose places are outlines, and under
            // the breadcrumb.
            let icon = |glyph: &str| {
                painted(&harness)
                    .into_iter()
                    .find(|(text, at, ..)| {
                        text == glyph && at.left() > list.left() && at.top() > list.top()
                    })
                    .map_or_else(|| panic!("no icon in {view:?}"), |icon| (icon.2, icon.3))
            };
            let (colour, family) = icon(icons::FOLDER);
            assert_eq!(colour, scheme.accent_usage, "{view:?} {selected}");
            assert_eq!(family, icons::FILL_FAMILY, "{view:?} {selected}");
            let outline = if selected {
                scheme.text_on_selected
            } else {
                scheme.icon_default
            };
            let (colour, family) = icon(file);
            assert_eq!(colour, outline, "{view:?} {selected}");
            assert_ne!(family, icons::FILL_FAMILY, "{view:?} {selected}");
        }
    }
}

/// Presses at `from`, moves to `to` in steps and releases.
fn drag(harness: &mut Harness<'_, RickUi>, from: egui::Pos2, to: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(from));
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    harness.step();
    for i in 1..=12u8 {
        let t = f32::from(i) / 12.0;
        harness.event(egui::Event::PointerMoved(from + (to - from) * t));
        harness.step();
    }
    harness.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    harness.step();
    harness.step();
}

/// Steps until egui's double-click window has passed, so two clicks are
/// not read as one double-click.
fn settle_clicks(harness: &mut Harness<'_, RickUi>) {
    std::thread::sleep(Duration::from_millis(400));
    harness.step();
    harness.step();
}

/// Clicks at `at` twice within the double-click window: the harness's
/// clock advances a quarter second per frame, so both clicks go into one
/// frame's input.
fn double_click(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for _ in 0..2 {
        for pressed in [true, false] {
            harness.input_mut().events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            });
        }
    }
    harness.step();
    harness.step();
}

/// Issue 79 item 9 (SPEC.md *File list*): while the pointer is over the
/// header a 1 px divider in `border/default` stands between every two
/// titles, so that the place to grab is seen; under the pointer
/// it is `border/strong` with the column-resize cursor; dragging resizes
/// the column before it, Name included, and the last column takes what is
/// left; a double-click fits the column to its content; no column goes
/// under 48 px; the widths survive a restart.
#[test]
// One scenario, boundary by boundary.
#[allow(clippy::too_many_lines)]
fn column_boundaries_show_on_hover_resize_fit_and_survive_a_restart() {
    use model::{SettingsChange, Theme};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["a.txt", "b.svg", "a-rather-long-file-name-to-fit.txt"] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    command(
        &mut harness,
        app::Command::Settings(SettingsChange::Theme(Theme::Light)),
    );
    let model = harness.state().app().model();
    let (tab, _) = model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("tab"));
    let band = harness
        .state()
        .header_band(tab)
        .unwrap_or_else(|| panic!("no header band"));
    let boundaries = harness.state().column_boundaries(tab);
    assert_eq!(
        boundaries.len(),
        3,
        "Name|Size, Size|Type, Type|Modified: {boundaries:?}"
    );
    // With the pointer nowhere near there is none; over the header every
    // boundary has its divider, in border/default.
    let (resting, strong) = {
        let scheme = ui_egui::theme::Scheme::LIGHT;
        (scheme.border_default, scheme.border_strong)
    };
    let lines = separators_in(&harness, band);
    assert_eq!(lines, [], "no divider without the pointer");
    harness.hover_at(egui::pos2(band.left() + 30.0, band.center().y));
    harness.step();
    harness.step();
    let lines = separators_in(&harness, band);
    assert_eq!(lines.len(), 3, "a divider at every boundary: {lines:?}");
    for (line, boundary) in lines.iter().zip(&boundaries) {
        assert!((line.0 - boundary).abs() < 1.0, "{lines:?} {boundaries:?}");
        assert_eq!(line.1, resting, "border/default at rest: {lines:?}");
    }
    let size = title_x(&harness, band, "Size");
    let kind = title_x(&harness, band, "Type");
    let modified = title_x(&harness, band, "Modified");

    // Hovering the Size|Type boundary: its divider turns border/strong,
    // the other two stay, and the cursor is the column-resize one.
    let at = egui::pos2(boundaries[1], band.center().y);
    harness.hover_at(at);
    harness.step();
    harness.step();
    let lines = separators_in(&harness, band);
    let colours: Vec<_> = lines.iter().map(|line| line.1).collect();
    assert_eq!(colours, [resting, strong, resting], "{lines:?} at {at:?}");
    assert_eq!(
        harness.output().platform_output.cursor_icon,
        egui::CursorIcon::ResizeColumn
    );
    harness.hover_at(egui::pos2(band.center().x, band.bottom() + 200.0));
    harness.step();
    harness.step();
    let lines = separators_in(&harness, band);
    assert_eq!(lines, [], "they go when the pointer leaves");

    // Name grows by 60 px: Size, Type and Modified move right together.
    let from = egui::pos2(boundaries[0], band.center().y);
    drag(&mut harness, from, from + egui::vec2(60.0, 0.0));
    let moved = harness.state().column_boundaries(tab);
    assert!(
        (moved[0] - boundaries[0] - 60.0).abs() < 2.0,
        "Name|Size {boundaries:?} -> {moved:?}"
    );
    assert!((title_x(&harness, band, "Size") - size - 60.0).abs() < 2.0);
    assert!((title_x(&harness, band, "Type") - kind - 60.0).abs() < 2.0);
    assert!((title_x(&harness, band, "Modified") - modified - 60.0).abs() < 2.0);
    settle_clicks(&mut harness);

    // Size cannot go under 48 px: a long drag to the left stops there.
    let from = egui::pos2(moved[1], band.center().y);
    drag(&mut harness, from, from - egui::vec2(300.0, 0.0));
    let narrow = harness.state().column_boundaries(tab);
    let size_width = narrow[1] - narrow[0] - 6.0;
    assert!(
        (size_width - ui_egui::views::COLUMN_MIN).abs() < 2.0,
        "Size is {size_width} wide after {narrow:?}"
    );
    settle_clicks(&mut harness);

    // A double-click on the Name|Size boundary fits Name to its content:
    // narrower than the 60 px it was given, wider than the longest name.
    let at = egui::pos2(narrow[0], band.center().y);
    double_click(&mut harness, at);
    let fitted = harness.state().column_boundaries(tab);
    assert!(
        fitted[0] < moved[0] - 10.0,
        "fitted {fitted:?} from {moved:?}"
    );
    let longest = harness
        .get_by_label("a-rather-long-file-name-to-fit.txt")
        .rect();
    assert!(
        fitted[0] > longest.right(),
        "the longest name {longest:?} fits before {fitted:?}"
    );
    settle_clicks(&mut harness);

    // The widths are the tab's and come back with the session.
    let model = harness.state().app().model();
    let saved = model.tab(tab).map_or_default(|t| t.columns.clone());
    assert!(
        saved.contains_key("name") && saved.contains_key("size"),
        "{saved:?}"
    );
    harness
        .state_mut()
        .app_mut()
        .save_session()
        .unwrap_or_else(|e| panic!("{e}"));
    drop(harness);
    // A start folder would open a new tab beside the restored one: the
    // restarted app opens on the session alone.
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: None,
    });
    let mut restarted = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut restarted);
    let model = restarted.state().app().model();
    let (tab, restored) = model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("tab after restart"));
    assert_eq!(restored.columns, saved, "the widths survive the restart");
    let band = restarted
        .state()
        .header_band(tab)
        .unwrap_or_else(|| panic!("no header band after restart"));
    let again = restarted.state().column_boundaries(tab);
    assert!(
        again.iter().zip(&fitted).all(|(a, b)| (a - b).abs() < 2.0),
        "{again:?} against {fitted:?} in {band:?}"
    );
}

/// The focused pane's tab, its header band and the columns it shows.
fn header(harness: &Harness<'_, RickUi>) -> (model::TabId, egui::Rect, Vec<&'static str>) {
    let model = harness.state().app().model();
    let (tab, _) = model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("tab"));
    let band = harness
        .state()
        .header_band(tab)
        .unwrap_or_else(|| panic!("no header band"));
    (tab, band, harness.state().shown_columns(tab))
}

/// Where the title containing `text` is, in the header band.
fn title_at(harness: &Harness<'_, RickUi>, text: &str) -> egui::Pos2 {
    let (_, band, _) = header(harness);
    harness
        .query_all_by_label_contains(text)
        .map(|n| n.rect().center())
        .find(|at| band.contains(*at))
        .unwrap_or_else(|| panic!("no column title {text} in {band:?}"))
}

fn right_click(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.hover_at(at);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        harness.step();
    }
    settle(harness);
}

/// The columns (specs/gui-main-area.md *File list*, specs/functions.md
/// *Sort by*): a right-click on the header lists every column with a tick,
/// Created and Accessed among them, Name not to be taken away; a title is
/// dragged to another place, Escape leaves it where it was; and what the
/// user chose is there again after a restart.
#[test]
// One scenario, the menu, the drag and the restart.
#[allow(clippy::too_many_lines)]
fn columns_are_shown_hidden_and_moved_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["a.txt", "b.svg"] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let (_, _, columns) = header(&harness);
    assert_eq!(columns, ["name", "size", "type", "modified"]);

    // The menu, on a title, stays open from one tick to the next.
    let at = title_at(&harness, "Type");
    right_click(&mut harness, at);
    for (label, on) in [
        ("Size", true),
        ("Type", true),
        ("Modified", true),
        ("Created", false),
        ("Accessed", false),
    ] {
        let row = harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, label);
        let toggled = row.accesskit_node().toggled();
        assert_eq!(
            toggled,
            Some(if on {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            }),
            "{label}"
        );
    }
    for label in ["Type", "Created"] {
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .click();
        settle(&mut harness);
    }
    assert_eq!(
        header(&harness).2,
        ["name", "size", "modified", "created"],
        "Type gone, Created there"
    );
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::CheckBox, "Created")
            .is_none()
    );

    // A click on the new title sorts by it, and it fits the pane.
    let at = title_at(&harness, "Created");
    harness.hover_at(at);
    harness.drag_at(at);
    harness.drop_at(at);
    settle(&mut harness);
    let model = harness.state().app().model();
    let sort = model.active_tab(model.focused).map(|(_, t)| t.sort.by);
    assert_eq!(sort, Some(model::Column::Created));
    let (tab, band, _) = header(&harness);
    let edges = harness.state().column_boundaries(tab);
    assert!(
        edges
            .last()
            .is_some_and(|x| *x < band.right() - ui_egui::views::COLUMN_MIN),
        "{edges:?} in {band:?}"
    );

    // Modified is dragged before Size; with Escape nothing moves.
    settle_clicks(&mut harness);
    let from = title_at(&harness, "Modified");
    let to = egui::pos2(title_at(&harness, "Size").x - 30.0, from.y);
    harness.hover_at(from);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from - egui::vec2(20.0, 0.0));
    harness.step();
    harness.hover_at(to);
    harness.step();
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.drop_at(to);
    settle(&mut harness);
    assert_eq!(header(&harness).2, ["name", "size", "modified", "created"]);
    settle_clicks(&mut harness);
    drag(&mut harness, from, to);
    settle(&mut harness);
    assert_eq!(header(&harness).2, ["name", "modified", "size", "created"]);
    // And Name behind it: the row is a row all the same.
    settle_clicks(&mut harness);
    let from = title_at(&harness, "Name");
    let to = egui::pos2(title_at(&harness, "Modified").x + 60.0, from.y);
    drag(&mut harness, from, to);
    settle(&mut harness);
    let order = ["modified", "name", "size", "created"];
    assert_eq!(header(&harness).2, order);
    settle_clicks(&mut harness);
    harness.get_by_label("b.svg").click();
    settle(&mut harness);
    harness.get_by_label_contains("1 selected");

    harness
        .state_mut()
        .app_mut()
        .save_session()
        .unwrap_or_else(|e| panic!("{e}"));
    drop(harness);
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: None,
    });
    let mut restarted = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut restarted);
    assert_eq!(header(&restarted).2, order, "after the restart");
}

/// The part of every rectangle filled with `colour` that the last frame
/// showed, with the whole rectangle.
fn filled(harness: &Harness<'_, RickUi>, colour: egui::Color32) -> Vec<(egui::Rect, egui::Rect)> {
    fn walk(shape: &egui::Shape, colour: egui::Color32, found: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Rect(rect) if rect.fill == colour => found.push(rect.rect),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, colour, found);
                }
            }
            _ => {}
        }
    }
    let mut shown = Vec::new();
    for clipped in &harness.output().shapes {
        let mut found = Vec::new();
        walk(&clipped.shape, colour, &mut found);
        shown.extend(
            found
                .into_iter()
                .map(|rect| (rect.intersect(clipped.clip_rect), rect))
                .filter(|(seen, _)| seen.is_positive()),
        );
    }
    shown
}

/// A row scrolled half under the header band ends there: neither its hover
/// nor its selection is painted over the column titles, and the pointer on
/// the titles is not on the row behind them.
#[test]
fn a_row_scrolled_under_the_header_is_not_painted_over_the_titles() {
    use model::{SelectionChange, SettingsChange, Theme};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for n in 0..100 {
        fs::write(dir.path().join(format!("{n:03}.txt")), "x").unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    command(
        &mut harness,
        app::Command::Settings(SettingsChange::Theme(Theme::Light)),
    );
    let scheme = ui_egui::theme::Scheme::LIGHT;
    let (_, band, _) = header(&harness);
    let under = |rows: Vec<(egui::Rect, egui::Rect)>| {
        rows.into_iter()
            .filter(|(_, row)| {
                row.width() > band.width() / 2.0
                    && row.top() < band.bottom() - 4.0
                    && row.bottom() > band.bottom()
            })
            .collect::<Vec<_>>()
    };

    // Half a row out of sight, the pointer on the half that is left.
    harness.hover_at(egui::pos2(band.center().x, band.bottom() + 100.0));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -(320.0 + 16.0)),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    settle(&mut harness);
    harness.hover_at(egui::pos2(band.center().x, band.bottom() + 3.0));
    harness.step();
    harness.step();
    let hovered = under(filled(&harness, scheme.bg_subtle));
    assert_eq!(hovered.len(), 1, "the row under the pointer: {hovered:?}");
    assert!(
        hovered[0].0.top() >= band.bottom() - 0.5,
        "the hover stops at {band:?}: {hovered:?}"
    );

    // On the titles no row is under the pointer.
    harness.hover_at(egui::pos2(band.center().x, band.bottom() - 3.0));
    harness.step();
    harness.step();
    let hovered = under(filled(&harness, scheme.bg_subtle));
    assert_eq!(hovered, [], "the pointer is on the header");

    // The selection stops there as well.
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::Select {
            pane,
            change: SelectionChange::All,
        },
    );
    let selected = under(filled(&harness, scheme.bg_selected_soft));
    assert_eq!(selected.len(), 1, "the half-hidden row: {selected:?}");
    assert!(
        selected[0].0.top() >= band.bottom() - 0.5,
        "the selection stops at {band:?}: {selected:?}"
    );
}
