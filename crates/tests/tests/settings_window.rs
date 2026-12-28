//! Acceptance (issue 60, settings window): the left column with the
//! category list, the View page's cards, a switch that changes a setting,
//! the search that narrows the rows and the categories, the Appearance
//! page's segmented controls, and the close button.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use model::Theme;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: &Path) -> Harness<'static, RickUi> {
    harness_with(start, vec![Arc::new(ext_preview_pdf::PdfPreview::new())])
}

fn harness_with(
    start: &Path,
    extensions: Vec<Arc<dyn ext::Extension>>,
) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions,
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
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

fn click_at(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        harness.step();
    }
    harness.step();
}

/// The settings window's search field: the text input right under the
/// *Settings* title, apart from the title row's search box and the
/// footer's filter field.
fn settings_search<'h>(harness: &'h Harness<'_, RickUi>) -> egui_kittest::Node<'h> {
    let title = harness.get_by_label("Settings").rect();
    harness
        .get_all_by_role(Role::TextInput)
        .find(|node| {
            let rect = node.rect();
            (rect.left() - title.left()).abs() < 40.0
                && rect.top() > title.bottom()
                && rect.top() < title.bottom() + 80.0
        })
        .unwrap_or_else(|| panic!("no search field under the Settings title"))
}

fn click_role(harness: &mut Harness<'_, RickUi>, role: Role, label: &str) {
    let at = harness.get_by_role_and_label(role, label).rect().center();
    click_at(harness, at);
}

/// The labels of the window's buttons, an open dropdown's options among
/// them.
fn buttons(harness: &Harness<'_, RickUi>) -> Vec<String> {
    harness
        .get_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// The width of a dropdown of the settings window whose options need no
/// more. What an option needs depends on the system's font, so a dropdown
/// may be wider on one machine and not on another.
const WIDTH: f32 = 250.0;

/// The `index`th dropdown of the open page: its rectangle and the option
/// it shows.
fn dropdown(harness: &Harness<'_, RickUi>, index: usize) -> (egui::Rect, String) {
    let node = harness
        .get_all_by_role(Role::ComboBox)
        .nth(index)
        .unwrap_or_else(|| panic!("no dropdown {index}"));
    (node.rect(), node.value().unwrap_or_default())
}

/// Opens the dropdown at `closed` and gives its options: the buttons that
/// were not there before.
fn open(harness: &mut Harness<'_, RickUi>, closed: egui::Rect) -> Vec<String> {
    let mut before = buttons(harness);
    click_at(harness, closed.center());
    harness.run_steps(4);
    buttons(harness)
        .into_iter()
        .filter(|label| {
            before
                .iter()
                .position(|other| other == label)
                .map(|at| before.swap_remove(at))
                .is_none()
        })
        .collect()
}

/// PR 378 (Serge's decision of 3 December): every option of every
/// dropdown of the settings window shows whole while the dropdown is
/// closed, at the size the window opens in. The dropdown is as wide as
/// its field and no wider; the field is what is as wide as its longest
/// option needs. Walked here: every page, the built-in ones and a
/// plugin's with a choice setting, and every dropdown on it, opened for
/// its options and closed on the one it had. The dropdowns of a page are
/// one width, the page's column: 250 px unless an option of the page
/// needs more in this machine's font, as the start-up dropdown's does on
/// the General page here, with a saved layout of a longer name.
#[test]
#[allow(clippy::too_many_lines)]
fn every_option_of_every_settings_dropdown_shows_whole_while_closed() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness_with(
        dir.path(),
        vec![
            Arc::new(ext_preview_pdf::PdfPreview::new()),
            Arc::new(ext_action_terminal::TerminalExtension::new()),
        ],
    );
    let layout = "Quarterly review, two panes with the console";
    harness
        .state_mut()
        .app_mut()
        .handle(app::Command::SaveLayout(layout.into()), &mut Vec::new());
    settle(&mut harness);
    harness.state_mut().open_settings();
    for _ in 0..3 {
        harness.step();
    }
    let mut walked = Vec::new();
    let mut whole = false;
    for page in [
        "General",
        "View",
        "Appearance",
        "Behaviour",
        "Integration",
        "Console",
    ] {
        if harness
            .query_by_role_and_label(Role::RadioButton, page)
            .is_none()
        {
            continue;
        }
        click_role(&mut harness, Role::RadioButton, page);
        let count = harness.query_all_by_role(Role::ComboBox).count();
        let mut right = None;
        let mut column = None;
        // Whether an option of the page needs the column as wide as it is.
        let mut needed = false;
        for index in 0..count {
            harness
                .get_all_by_role(Role::ComboBox)
                .nth(index)
                .unwrap_or_else(|| panic!("no dropdown {index} on {page}"))
                .scroll_to_me();
            harness.run_steps(4);
            let (closed, current) = dropdown(&harness, index);
            // The dropdowns of a page end at the same edge, the end of
            // their rows, however wide each one is.
            let edge = *right.get_or_insert(closed.right());
            assert!((closed.right() - edge).abs() < 0.5, "{page} {index}");

            let options = open(&mut harness, closed);

            assert!(
                options.contains(&current),
                "{page} {index}: {current:?} {options:?}"
            );
            let cut = |width: f32| {
                options.iter().find(|option| {
                    !ui_egui::widgets::dropdown_shows_whole(&harness.ctx, width, option, false)
                })
            };
            let width = closed.width();
            assert_eq!(cut(width), None, "{page}: cut in a dropdown {width} wide");
            // The dropdowns of a page are one width, the page's column:
            // the width every page shares, or wider.
            assert!(width > WIDTH - 0.5, "{page}: {closed:?}");
            let column = *column.get_or_insert(width);
            assert!((width - column).abs() < 0.5, "{page} {index}: {closed:?}");
            needed |= cut(width - 2.0).is_some();
            if options.iter().any(|o| o == "Continue where I left off") {
                whole = true;
                assert!(options.iter().any(|o| o == layout), "{options:?}");
                assert!(width > WIDTH + 1.0, "{closed:?}");
            }

            // Closed again on the option it had: nothing is changed, the
            // dropdown is as wide as before, and resting on it brings no
            // tooltip, which only a cut option has.
            let same = harness
                .get_all_by_role_and_label(Role::Button, &current)
                .last()
                .unwrap_or_else(|| panic!("the option {current}"))
                .rect()
                .center();
            click_at(&mut harness, same);
            harness.run_steps(4);
            let (again, shown) = dropdown(&harness, index);
            assert_eq!(shown, current, "{page} {index}");
            assert!((again.width() - closed.width()).abs() < 0.5);
            let texts = harness.query_all_by_label(&current).count();
            harness.event(egui::Event::PointerMoved(again.center()));
            harness.run_steps(12);
            assert_eq!(
                harness.query_all_by_label(&current).count(),
                texts,
                "{page}: a tooltip on {current:?}, so it is cut"
            );
            walked.push((page, closed.width()));
        }
        // The column is wider than the width every page shares only as
        // far as an option needs in the font of this machine: one of the
        // page's dropdowns, or of its segmented controls where it has one.
        let segmented = column_controls(&harness)
            .iter()
            .any(|(kind, _)| *kind == "segmented");
        assert!(
            column.is_none_or(|width| width < WIDTH + 0.5) || needed || segmented,
            "{page}: the column is {column:?} px and no option needs it"
        );
    }
    assert!(whole, "the start-up dropdown was not among them");
    assert!(
        walked.iter().any(|(page, _)| *page == "Console"),
        "a plugin's dropdown was not among them: {walked:?}"
    );
    assert!(walked.len() >= 8, "{walked:?}");
}

/// Where the open page of the settings stands: right of the column of
/// categories, from the *Settings* title down. The main window's own
/// fields are above it.
fn page_of(harness: &Harness<'_, RickUi>) -> egui::Rect {
    let title = harness.get_by_label("Settings").rect();
    egui::Rect::from_min_size(
        egui::pos2(title.left() + 200.0, title.top()),
        egui::vec2(660.0, 4000.0),
    )
}

/// The controls of the open page that fill its column, each with what it
/// is: the dropdowns, the text fields and the segmented controls, a
/// segmented control being the row of its options with the track's 2 px
/// around them.
fn column_controls(harness: &Harness<'_, RickUi>) -> Vec<(&'static str, egui::Rect)> {
    let page = page_of(harness);
    let on_page = |rect: &egui::Rect| page.contains(rect.center());
    let mut controls: Vec<(&'static str, egui::Rect)> = Vec::new();
    // A text field's node is the text in its frame, 10 px in from each
    // side of it.
    for (kind, role, frame) in [
        ("dropdown", Role::ComboBox, 0.0),
        ("field", Role::TextInput, 10.0),
    ] {
        controls.extend(
            harness
                .query_all_by_role(role)
                .map(|node| node.rect())
                .filter(on_page)
                .map(|rect| (kind, rect.expand2(egui::vec2(frame, 0.0)))),
        );
    }
    let mut segmented: Vec<egui::Rect> = Vec::new();
    for tile in harness
        .query_all_by_role(Role::RadioButton)
        .map(|node| node.rect())
        .filter(on_page)
        // The tiles of the Title bar colour card are radio buttons too,
        // 40 px swatches in a block of their own.
        .filter(|tile| tile.height() < 30.0)
    {
        match segmented
            .iter_mut()
            .find(|track| (track.center().y - tile.center().y).abs() < 1.0)
        {
            Some(track) => *track = track.union(tile),
            None => segmented.push(tile),
        }
    }
    controls.extend(
        segmented
            .into_iter()
            .map(|track| ("segmented", track.expand(2.0))),
    );
    controls
}

/// PR 378 (Serge's decision of 3 December, from a screenshot of the
/// General page), in the real window at its default size, on every page,
/// a plugin's included: (1) a row's description starts 4 px under its
/// title; (2) the title and the description, as one block, are centred
/// on the row's control, and a title alone is too; (3) the dropdowns, the
/// text fields and the segmented controls of a page have one left edge
/// and one width, 250 px unless an option needs more in this machine's
/// font.
#[test]
#[allow(clippy::too_many_lines)]
fn every_row_centres_its_text_on_its_control_and_a_pages_controls_are_one_column() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness_with(
        dir.path(),
        vec![
            Arc::new(ext_preview_pdf::PdfPreview::new()),
            Arc::new(ext_action_terminal::TerminalExtension::new()),
        ],
    );
    harness.state_mut().open_settings();
    for _ in 0..3 {
        harness.step();
    }
    let mut kinds = std::collections::BTreeSet::new();
    let (mut described, mut alone, mut walked) = (0, 0, 0);
    for page in [
        "General",
        "View",
        "Appearance",
        "Behaviour",
        "Integration",
        "PDF preview",
        "Console",
    ] {
        if harness
            .query_by_role_and_label(Role::RadioButton, page)
            .is_none()
        {
            continue;
        }
        click_role(&mut harness, Role::RadioButton, page);
        harness.run_steps(4);
        walked += 1;
        let on_page = page_of(&harness);

        // Rule 3: one left edge and one width.
        let controls = column_controls(&harness);
        for (kind, rect) in &controls {
            kinds.insert(*kind);
            // 250 px, or what an option of the page needs in the font of
            // this machine: one width for the page either way.
            let first = controls[0].1;
            assert!(rect.width() > WIDTH - 0.5, "{page}: a {kind} at {rect:?}");
            assert!(
                (rect.width() - first.width()).abs() < 0.5,
                "{page}: a {kind} {} px wide, the page's column {}",
                rect.width(),
                first.width()
            );
            assert!(
                (rect.left() - first.left()).abs() < 0.5,
                "{page}: a {kind} starts at {}, the page's column at {}",
                rect.left(),
                first.left()
            );
        }

        // Rules 1 and 2: the text of each row against its control, the
        // switches at the rows' ends included.
        let mut rows: Vec<egui::Rect> = controls.iter().map(|(_, rect)| *rect).collect();
        rows.extend(
            harness
                .query_all_by_role(Role::CheckBox)
                .map(|node| node.rect())
                .filter(|rect| on_page.contains(rect.center())),
        );
        // The rows' text starts 16 px inside the cards' 1 px border, and
        // the cards' left edge is the page title's. The main window behind the settings has
        // labels of its own.
        let heading = harness
            .query_all_by_role_and_label(Role::Label, page)
            .map(|node| node.rect())
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap_or_else(|| panic!("no title on the {page} page"));
        let labels: Vec<egui::Rect> = harness
            .query_all_by_role(Role::Label)
            .map(|node| node.rect())
            .filter(|rect| (rect.left() - heading.left() - 17.0).abs() < 0.5)
            .collect();
        for control in rows {
            let middle = control.center().y;
            // A row is 44 px at least and grows with its text, so the lines
            // this near are the row's own: up to four of a description.
            let mut text: Vec<egui::Rect> = labels
                .iter()
                .copied()
                .filter(|label| {
                    label.right() <= control.left() && (label.center().y - middle).abs() < 34.0
                })
                .collect();
            text.sort_by(|a, b| a.top().total_cmp(&b.top()));
            let (Some(title), Some(last)) = (text.first(), text.last()) else {
                panic!("{page}: no text beside the control at {control:?}");
            };
            let block = title.union(*last);
            assert!(
                (block.center().y - middle).abs() < 0.75,
                "{page}: the text {block:?} is not centred on its control {control:?}"
            );
            assert!((title.left() - last.left()).abs() < 0.5, "{page}: {text:?}");
            match text.len() {
                1 => alone += 1,
                2 => {
                    described += 1;
                    let gap = last.top() - title.bottom();
                    assert!(
                        (gap - 4.0).abs() < 0.5,
                        "{page}: {gap} px between a title and its description"
                    );
                }
                lines => panic!("{page}: {lines} lines of text in one row, {text:?}"),
            }
        }
    }
    assert!(walked >= 6, "{walked} pages");
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        ["dropdown", "field", "segmented"],
        "every kind of control that fills the column was among them"
    );
    assert!(
        described >= 8 && alone >= 8,
        "{described} described, {alone} alone"
    );
}

/// Issue 367: *Show system volumes* is gone from the View page. The Side
/// panel group ends with *Position*.
#[test]
fn the_view_page_has_no_show_system_volumes() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness(dir.path());
    harness.state_mut().open_settings();
    for _ in 0..3 {
        harness.step();
    }
    click_role(&mut harness, Role::RadioButton, "View");
    harness.get_by_role_and_label(Role::CheckBox, "Show side panel");
    harness.get_by_label("Position");
    assert!(harness.query_by_label("Show system volumes").is_none());
}

#[test]
fn the_window_has_the_columns_the_pages_the_search_and_a_working_switch() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness(dir.path());
    assert!(!harness.state().settings_open());
    harness.state_mut().open_settings();
    for _ in 0..3 {
        harness.step();
    }
    assert!(harness.state().settings_open());
    // The column: the title, the three categories, the plugins' header
    // and the PDF plugin's row; the General page is open first.
    harness.get_by_label("Settings");
    for page in ["General", "View", "Appearance"] {
        harness.get_by_role_and_label(Role::RadioButton, page);
    }
    harness.get_by_label("Plugins");
    harness.get_by_role_and_label(Role::RadioButton, "PDF preview");
    harness.get_by_label("Interface");
    harness.get_by_label("Session");

    // The View page: its groups, rows and controls.
    click_role(&mut harness, Role::RadioButton, "View");
    for group in ["Files", "Sorting", "Side panel"] {
        harness.get_by_label(group);
    }
    for row in [
        "Folders first",
        "Show hidden files",
        "Show system files",
        "Show file extensions",
        "Zebra stripes",
    ] {
        harness.get_by_role_and_label(Role::CheckBox, row);
    }
    harness.get_by_label("Folders always stay on top, whatever the sort order");
    harness.get_by_label("Sort by");
    for option in ["Ascending", "Descending", "Left", "Right"] {
        harness.get_by_role_and_label(Role::RadioButton, option);
    }
    harness.get_by_role_and_label(Role::CheckBox, "Show side panel");

    // A switch changes the setting it stands for.
    assert!(harness.state().app().model().settings.folders_first);
    click_role(&mut harness, Role::CheckBox, "Folders first");
    harness.step();
    assert!(
        !harness.state().app().model().settings.folders_first,
        "the switch turned Folders first off"
    );

    // The search narrows the rows and the categories to the matches.
    let search = settings_search(&harness);
    search.focus();
    search.type_text("zebra");
    harness.step();
    harness.step();
    harness.get_by_role_and_label(Role::CheckBox, "Zebra stripes");
    assert!(
        harness
            .query_by_role_and_label(Role::CheckBox, "Folders first")
            .is_none(),
        "rows that do not match are gone"
    );
    assert!(
        harness.query_by_label("Sorting").is_none(),
        "groups without a match are gone"
    );
    assert!(
        harness
            .query_by_role_and_label(Role::RadioButton, "General")
            .is_none(),
        "categories without a match are gone"
    );
    harness.get_by_role_and_label(Role::RadioButton, "View");
    for _ in 0..5 {
        harness.key_press(egui::Key::Backspace);
        harness.step();
    }
    harness.step();
    harness.get_by_role_and_label(Role::CheckBox, "Folders first");
    harness.get_by_role_and_label(Role::RadioButton, "General");

    // The Appearance page: Theme as a segmented control that changes it.
    click_role(&mut harness, Role::RadioButton, "Appearance");
    harness.get_by_label("Colours");
    for option in ["System", "Light", "Dark"] {
        harness.get_by_role_and_label(Role::RadioButton, option);
    }
    click_role(&mut harness, Role::RadioButton, "Dark");
    harness.step();
    assert_eq!(harness.state().app().model().settings.theme, Theme::Dark);

    // The plugin page renders the schema's rows; the close button closes.
    click_role(&mut harness, Role::RadioButton, "PDF preview");
    assert!(
        harness.get_all_by_label("PDF preview").count() >= 2,
        "the plugin's page is titled after it"
    );
    assert!(
        harness
            .get_all_by_role(Role::TextInput)
            .filter(|node| node.rect().left() > 400.0)
            .count()
            >= 1,
        "the plugin's Text setting is a field on its page"
    );
    click_role(&mut harness, Role::Button, "Close");
    harness.step();
    assert!(!harness.state().settings_open());
}

/// The description of a setting is wrapped over as many lines as it needs
/// and never cut, and its row grows with it
/// (specs/gui-dialogues.md *Settings window*).
#[test]
fn a_long_description_is_wrapped_and_its_row_grows() {
    fn walk(shape: &egui::Shape, found: &mut Vec<(egui::Rect, usize, bool, String)>) {
        match shape {
            egui::Shape::Text(text) => found.push((
                text.galley.rect.translate(text.pos.to_vec2()),
                text.galley.rows.len(),
                text.galley.elided,
                text.galley.text().to_owned(),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness(dir.path());
    harness.state_mut().open_settings();
    harness.run_steps(3);
    let mut wrapped = 0;
    for page in ["General", "View", "Appearance", "Behaviour"] {
        click_role(&mut harness, Role::RadioButton, page);
        harness.run_steps(3);
        let left = harness
            .query_all_by_role_and_label(Role::Label, page)
            .map(|node| node.rect())
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .map_or_else(|| panic!("no title on {page}"), |rect| rect.left() + 17.0);
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut found);
        }
        found.retain(|(rect, ..)| (rect.left() - left).abs() < 0.5);
        found.sort_by(|a, b| a.0.top().total_cmp(&b.0.top()));
        for (_, _, elided, text) in &found {
            assert!(!elided, "{page}: {text} is cut");
        }
        for pair in found.windows(2) {
            assert!(
                pair[0].0.bottom() <= pair[1].0.top() + 0.5,
                "{page}: {pair:?} overlap"
            );
        }
        wrapped += found.iter().filter(|(_, lines, ..)| *lines > 1).count();
    }
    assert!(wrapped > 0, "no description needed a second line");
}
