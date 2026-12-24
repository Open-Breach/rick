//! Acceptance of a pane with little room (specs/gui-main-area.md *File
//! list*, *Footer*): the names stay readable while the default columns
//! give way one after the other, a width the user set stays, and in the
//! footer the filter field shrinks before the counts and the selection.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Key, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

const HEIGHT: f32 = 600.0;

fn window(start: &Path) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, HEIGHT))
        .with_pixels_per_point(1.0)
        .with_step_dt(0.05)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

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

fn files() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["budget.txt", "report.txt"] {
        fs::write(dir.path().join(name), "x").unwrap_or_else(|e| panic!("{e}"));
    }
    dir
}

fn tab_id(harness: &Harness<'_, RickUi>) -> model::TabId {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("no tab"))
        .0
}

/// The list's header band.
fn band(harness: &Harness<'_, RickUi>) -> Rect {
    harness
        .state()
        .header_band(tab_id(harness))
        .unwrap_or_else(|| panic!("no header band"))
}

/// Makes the window as wide as gives the pane `width`.
fn pane_width(harness: &mut Harness<'_, RickUi>, width: f32) {
    // The window beside the pane: the side panel and the frame.
    let window = harness.ctx.content_rect().width();
    let beside = window - band(harness).width();
    harness.set_size(egui::vec2(width + beside, HEIGHT));
    settle(harness);
    let now = band(harness).width();
    assert!((now - width).abs() < 1.0, "the pane is {now} wide");
}

/// The titles in the header, in the order of their columns, each with
/// where it is.
fn titles(harness: &Harness<'_, RickUi>) -> Vec<&'static str> {
    let band = band(harness);
    let mut found: Vec<(f32, &'static str)> = ["Name", "Size", "Type", "Modified"]
        .into_iter()
        .filter_map(|title| {
            harness
                .query_all_by_label_contains(title)
                .map(|n| n.rect())
                .find(|r| band.contains(r.center()))
                .map(|r| (r.left(), title))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, title)| title).collect()
}

/// How wide the Name column is: to the first boundary, or the whole list.
fn name_width(harness: &Harness<'_, RickUi>) -> f32 {
    let band = band(harness);
    harness
        .state()
        .column_boundaries(tab_id(harness))
        .first()
        .map_or(band.width(), |x| x - band.left())
}

fn event(harness: &mut Harness<'_, RickUi>, event: egui::Event) {
    harness.event(event);
    harness.step();
}

fn drag(harness: &mut Harness<'_, RickUi>, from: Pos2, to: Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    event(harness, egui::Event::PointerMoved(from));
    event(harness, button(from, true));
    for i in 1..=10u8 {
        let at = from + (to - from) * (f32::from(i) / 10.0);
        event(harness, egui::Event::PointerMoved(at));
    }
    event(harness, button(to, false));
    settle(harness);
}

/// As the pane narrows Type goes first, then Modified, then Size, and the
/// names keep about 160 px throughout; as it widens they come back.
#[test]
fn the_default_columns_give_way_to_the_names_and_come_back() {
    let dir = files();
    let mut harness = window(dir.path());
    let steps: [(f32, &[&str]); 7] = [
        (700.0, &["Name", "Size", "Type", "Modified"]),
        (430.0, &["Name", "Size", "Modified"]),
        (330.0, &["Name", "Size"]),
        (220.0, &["Name"]),
        (330.0, &["Name", "Size"]),
        (430.0, &["Name", "Size", "Modified"]),
        (700.0, &["Name", "Size", "Type", "Modified"]),
    ];
    for (width, expected) in steps {
        pane_width(&mut harness, width);
        assert_eq!(titles(&harness), expected, "in {width}");
        let name = name_width(&harness);
        assert!(name >= 158.0, "Name is {name} wide in {width}");
        harness.get_by_label("budget.txt");
    }
}

/// A width the user set is kept, and its column stays while the others
/// give way.
#[test]
fn a_column_the_user_sized_stays_as_it_is() {
    let dir = files();
    let mut harness = window(dir.path());
    pane_width(&mut harness, 700.0);
    let before = name_width(&harness);
    // Name to 100, narrower than it would get by itself.
    let from = egui::pos2(band(&harness).left() + before, band(&harness).center().y);
    drag(&mut harness, from, from - egui::vec2(before - 100.0, 0.0));
    let set = name_width(&harness);
    assert!((set - 100.0).abs() < 4.0, "Name is {set} wide");
    pane_width(&mut harness, 260.0);
    let kept = name_width(&harness);
    assert!((kept - set).abs() < 1.0, "{kept} against {set}");
    let shown = titles(&harness);
    assert!(
        shown.starts_with(&["Name", "Size"]),
        "the sized columns stay: {shown:?}"
    );
    assert!(!shown.contains(&"Modified"), "{shown:?}");
    pane_width(&mut harness, 700.0);
    assert_eq!(titles(&harness), ["Name", "Size", "Type", "Modified"]);
    let again = name_width(&harness);
    assert!((again - set).abs() < 1.0, "{again} against {set}");
}

/// Dragging a boundary never pushes the last column out of the list, from
/// where nothing could bring it back.
#[test]
fn a_dragged_boundary_leaves_room_for_the_last_column() {
    let dir = files();
    let mut harness = window(dir.path());
    pane_width(&mut harness, 700.0);
    let x = band(&harness).left() + name_width(&harness);
    let from = egui::pos2(x, band(&harness).center().y);
    drag(&mut harness, from, from + egui::vec2(600.0, 0.0));
    assert_eq!(titles(&harness), ["Name", "Size", "Type", "Modified"]);
    let last = harness
        .state()
        .column_boundaries(tab_id(&harness))
        .last()
        .copied()
        .unwrap_or_default();
    let left = band(&harness).right() - last;
    assert!(
        left >= ui_egui::views::COLUMN_MIN,
        "Modified has {left} left"
    );
}

/// Where a labelled thing of the footer is, when all of it is in view.
fn in_footer(harness: &Harness<'_, RickUi>, label: &str) -> Option<Rect> {
    let row = harness.state().footer_row(tab_id(harness))?;
    harness
        .query_all_by_label(label)
        .map(|n| n.rect())
        .find(|r| row.contains(r.center()) && r.right() <= row.right() && r.width() > 1.0)
}

/// The filter field gives its room to the counts and the selection pill:
/// it narrows, and in the end it is its icon, which opens it.
#[test]
fn the_filter_field_shrinks_before_the_selection_and_the_counts() {
    let dir = files();
    let mut harness = window(dir.path());
    harness.key_press(Key::ArrowDown);
    settle(&mut harness);
    let mut widths = Vec::new();
    for width in [700.0, 430.0, 330.0, 260.0] {
        pane_width(&mut harness, width);
        let pill = in_footer(&harness, "1 selected \u{b7} 1 B")
            .unwrap_or_else(|| panic!("no pill in {width}"));
        in_footer(&harness, "2 files").unwrap_or_else(|| panic!("no count in {width}"));
        let field = harness
            .state()
            .filter_rect(tab_id(&harness))
            .unwrap_or_else(|| panic!("no filter in {width}"));
        assert!(
            field.left() >= pill.right(),
            "{field:?} covers {pill:?} in {width}"
        );
        assert!(field.right() <= band(&harness).right());
        widths.push(field.width());
    }
    assert!((widths[0] - 200.0).abs() < 0.5, "{widths:?}");
    assert!(widths[1] < 200.0 && widths[1] > 60.0, "{widths:?}");
    assert!(widths[2] < 40.0, "an icon: {widths:?}");
    // The icon opens the field, and typing filters.
    let icon = harness
        .state()
        .filter_rect(tab_id(&harness))
        .unwrap_or_else(|| panic!("no filter"));
    for pressed in [true, false] {
        event(&mut harness, egui::Event::PointerMoved(icon.center()));
        event(
            &mut harness,
            egui::Event::PointerButton {
                pos: icon.center(),
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        );
    }
    harness.step();
    let open = harness
        .state()
        .filter_rect(tab_id(&harness))
        .unwrap_or_else(|| panic!("no filter"));
    assert!(open.width() > 90.0, "{open:?}");
    event(&mut harness, egui::Event::Text("rep".to_owned()));
    settle(&mut harness);
    let model = harness.state().app().model();
    assert_eq!(
        model
            .active_tab(model.focused)
            .map(|(_, tab)| tab.filter.clone())
            .as_deref(),
        Some("rep")
    );
}
