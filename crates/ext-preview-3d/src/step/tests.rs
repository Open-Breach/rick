//! The STEP reader: sizes in every unit, assemblies, colours, what is
//! missing, and files that are damaged, deep or endless.

// Whole millimetres in single precision, compared as they are.
#![allow(clippy::float_cmp)]

use ext::{ControlValue, Frame, PreviewControl, PreviewDoc, RenderRequest};

use super::turn::Turns;
use super::*;
use crate::Doc3d;
use crate::fixtures::step::{File, Length, assembly, cuboid};
use crate::mesh::pack;

mod colours;
mod missing;
mod nesting;

/// The English messages, for the tests that read a text.
fn english() {
    ext::i18n::add_bundled("en", include_str!("../../locales/en.ftl"));
}

fn read_all(bytes: &[u8]) -> Result<Step, StepError> {
    english();
    parse(bytes.to_vec(), &CancelToken::new())
}

fn step(bytes: &[u8]) -> Step {
    read_all(bytes).unwrap_or_else(|e| panic!("{e}"))
}

/// The triangles of each colour.
fn colours(mesh: &Mesh) -> HashMap<u32, usize> {
    let mut out = HashMap::new();
    for triangle in mesh.vertices.chunks(3) {
        *out.entry(triangle[0].color).or_default() += 1;
    }
    out
}

fn row<'a>(step: &'a Step, key: &str) -> Option<&'a str> {
    step.metadata
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
}

#[test]
fn a_box_has_its_size_in_every_unit() {
    let size = [180.0, 150.0, 90.0];
    for (unit, millimetres) in [
        (Length::Millimetre, 1.0),
        (Length::Inch, 25.4),
        (Length::Metre, 1000.0),
    ] {
        let step = step(&cuboid(size, unit));
        let expected = [180.0, 150.0, 90.0].map(|v: f32| v * millimetres);
        assert!(
            close(step.mesh.bounds.size(), expected),
            "{unit:?}: {:?}",
            step.mesh.bounds.size()
        );
        assert_eq!(step.mesh.triangles(), 12);
        assert_eq!(
            step.faces,
            Faces {
                total: 6,
                missing: 0
            }
        );
    }
}

#[test]
fn the_parts_of_an_assembly_stand_in_their_places() {
    let step = step(&assembly());
    // The pins stand on the plate, and the outer ones do not reach over it.
    assert!(close(step.mesh.bounds.min, [0.0, 0.0, 0.0]));
    assert!(
        close(step.mesh.bounds.max, [100.0, 60.0, 25.0]),
        "{:?}",
        step.mesh.bounds
    );
    // Every pin counts: 6 faces of the plate and 4 × 3.
    assert_eq!(
        step.faces,
        Faces {
            total: 18,
            missing: 0
        }
    );
    assert_eq!(row(&step, "Parts"), Some("5, 2 different"));
    assert_eq!(row(&step, "Schema"), Some("AP214"));
    assert_eq!(row(&step, "Author"), Some("A. Author"));
    assert_eq!(row(&step, "Program"), Some("Drawing Program 2"));
    let red = pack([0xFF, 0, 0, 0xFF]);
    for corner in [[10.0, 10.0], [90.0, 10.0], [90.0, 50.0], [10.0, 50.0]] {
        assert!(
            step.mesh
                .vertices
                .iter()
                .any(|v| v.color == red && close(v.position, [corner[0] + 5.0, corner[1], 25.0])),
            "a pin at {corner:?}"
        );
    }
}

#[test]
fn faces_and_bodies_keep_their_colours() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    file.colour(body.solid, [0.0, 0.0, 1.0]);
    file.colour(body.faces[1], [1.0, 0.0, 0.0]);
    file.part("box", &[&body]);
    let step = step(&file.finish());
    assert_eq!(
        colours(&step.mesh),
        HashMap::from([
            (pack([0, 0, 0xFF, 0xFF]), 10),
            (pack([0xFF, 0, 0, 0xFF]), 2)
        ])
    );
    let plain = read_all(&cuboid([10.0; 3], Length::Millimetre)).map(|s| colours(&s.mesh));
    assert_eq!(plain, Ok(HashMap::from([(pack(mesh::NEUTRAL), 12)])));
}

#[test]
fn a_part_may_have_a_colour_of_its_own_in_one_place() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let part = file.part("box", &[&body]);
    let whole = file.part("assembly", &[]);
    file.place(whole, part, [0.0; 3]);
    let second = file.place(whole, part, [20.0, 0.0, 0.0]);
    file.colour_at(second, body.solid, [0.0, 1.0, 0.0]);
    let step = step(&file.finish());
    let green = pack([0, 0xFF, 0, 0xFF]);
    let grey = pack([0x80, 0x80, 0x80, 0xFF]);
    assert_eq!(
        colours(&step.mesh),
        HashMap::from([(grey, 12), (green, 12)])
    );
    for vertex in &step.mesh.vertices {
        assert_eq!(vertex.color == green, vertex.position[0] >= 20.0);
    }
}

/// A box whose first `broken` faces lie on a surface that is not there.
fn with_broken_faces(broken: usize) -> Vec<u8> {
    let text =
        String::from_utf8(cuboid([10.0; 3], Length::Millimetre)).unwrap_or_else(|e| panic!("{e}"));
    let mut left = broken;
    text.lines()
        .map(|line| {
            if left > 0
                && let Some((face, _)) = line.split_once("),#")
                && line.contains("=ADVANCED_FACE")
            {
                left -= 1;
                format!("{face}),#999999,.T.);\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect::<String>()
        .into_bytes()
}

#[test]
fn faces_that_cannot_be_read_are_counted() {
    let step = step(&with_broken_faces(2));
    assert_eq!(
        step.faces,
        Faces {
            total: 6,
            missing: 2
        }
    );
    let doc = Doc3d::new(step.into(), 1_000_000, Some(10));
    assert_eq!(
        doc.status(),
        [
            "STEP",
            "6 faces",
            "8 triangles",
            "10 × 10 × 10 mm",
            "2 faces not shown"
        ]
    );
    let rows = &doc.sections()[0].rows;
    for expected in [("Faces", "6"), ("Faces not shown", "2")] {
        assert!(
            rows.contains(&(expected.0.to_owned(), expected.1.to_owned())),
            "{rows:?}"
        );
    }
}

#[test]
fn a_model_that_lost_half_of_its_faces_is_refused() {
    assert_eq!(
        read_all(&with_broken_faces(3)),
        Err(StepError::Broken {
            missing: 3,
            total: 6
        })
    );
    assert!(read_all(&with_broken_faces(6)).is_err());
}

#[test]
fn a_cut_or_damaged_file_says_so() {
    let whole = assembly();
    for cut in [0, 13, 200, whole.len() / 2, whole.len() * 9 / 10] {
        let error = read_all(&whole[..cut]).err();
        assert!(
            matches!(error, Some(StepError::Damaged | StepError::Empty)),
            "cut at {cut}: {error:?}"
        );
    }
    assert_eq!(read_all(b"hello"), Err(StepError::Damaged));
}

#[test]
fn damage_anywhere_never_panics() {
    let whole = assembly();
    // A small generator, the same on every run.
    let mut state = 0x9E37_79B9_u32;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        usize::try_from(state).unwrap_or_default() % below
    };
    for _ in 0..150 {
        let mut bytes = whole.clone();
        for _ in 0..=next(6) {
            let at = next(bytes.len());
            let with = b"0123456789#,()'.$*-E;"[next(21)];
            bytes[at] = with;
        }
        assert_ne!(read_all(&bytes), Err(StepError::Failed));
    }
}

#[test]
fn a_wireframe_has_nothing_to_draw() {
    let mut file = File::new(Length::Millimetre);
    file.part("nothing", &[]);
    assert_eq!(read_all(&file.finish()), Err(StepError::Empty));
}

/// Assemblies one in the other, `levels` deep, each holding the next
/// `copies` times, with a box at the end.
fn nested(levels: usize, copies: usize) -> Vec<u8> {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([1.0; 3]);
    let mut inner = file.part("box", &[&body]);
    for _ in 0..levels {
        let outer = file.part("assembly", &[]);
        for _ in 0..copies {
            file.place(outer, inner, [1.0, 0.0, 0.0]);
        }
        inner = outer;
    }
    file.finish()
}

#[test]
fn a_deep_assembly_is_read_to_the_end() {
    let step = step(&nested(100, 1));
    assert_eq!(step.mesh.bounds.max, [101.0, 1.0, 1.0]);
    // Far deeper than any real one: whatever comes of it, no overflow.
    let _ = read_all(&nested(3000, 1));
}

/// The reader stops at 256 levels, but goes on from what it has read: a box
/// at every 200th level gives it a chain without end.
#[test]
fn a_chain_of_assemblies_ends_where_the_reader_would() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([1.0; 3]);
    let mut inner = file.part("box", &[&body]);
    for level in 0..1000 {
        let outer = file.part("assembly", &[]);
        file.place(outer, inner, [1.0, 0.0, 0.0]);
        inner = outer;
        if level % 200 == 199 {
            let root = file.part("root", &[]);
            file.place(root, inner, [0.0; 3]);
        }
    }
    assert_eq!(read_all(&file.finish()), Err(StepError::TooLarge));
}

/// Failed faces come to no triangles, but to a message each time.
#[test]
fn a_shell_named_a_thousand_times_is_too_large() {
    let mut file = File::new(Length::Millimetre);
    let face = file.add("ADVANCED_FACE('',(),$,.T.)");
    let faces = vec![format!("#{face}"); 1100].join(",");
    let shell = file.add(&format!("OPEN_SHELL('',({faces}))"));
    let shells = vec![format!("#{shell}"); 1000].join(",");
    let model = file.add(&format!("SHELL_BASED_SURFACE_MODEL('',({shells}))"));
    file.part_of("shells", &[model]);
    assert_eq!(read_all(&file.finish()), Err(StepError::TooLarge));
}

#[test]
fn what_follows_the_end_of_the_file_does_not_matter() {
    let whole = cuboid([10.0; 3], Length::Millimetre);
    let expected = step(&whole);
    let signature = b"SIGNATURE;\nMIIB\nENDSEC;\n".as_slice();
    for tail in [[0; 512].as_slice(), b"\x1a", signature] {
        assert_eq!(step(&[&whole, tail].concat()), expected);
    }
}

#[test]
fn a_header_against_its_rules_is_named() {
    let text = String::from_utf8(cuboid([10.0; 3], Length::Millimetre));
    let text = text.unwrap_or_else(|e| panic!("{e}"));
    let bytes = text.replace("('A. Author')", "($)").into_bytes();
    assert_eq!(read_all(&bytes), Err(StepError::Header));
}

#[test]
fn an_endless_assembly_is_too_large() {
    assert_eq!(read_all(&nested(30, 2)), Err(StepError::TooLarge));
}

#[test]
fn an_assembly_in_itself_ends() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([1.0; 3]);
    let part = file.part("box", &[&body]);
    let outer = file.part("outer", &[]);
    let inner = file.part("inner", &[]);
    file.place(outer, part, [0.0; 3]);
    file.place(outer, inner, [0.0; 3]);
    file.place(inner, outer, [5.0, 0.0, 0.0]);
    let _ = read_all(&file.finish());
}

#[test]
fn brackets_without_end_do_not_overflow() {
    let deep = format!(
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A({}",
        "(".repeat(1_000_000)
    );
    assert!(read_all(deep.as_bytes()).is_err());
}

/// Waits until `count` files stand in line.
fn until_waiting(turns: &Turns, count: usize) {
    while turns.waiting() < count {
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn files_take_turns_in_the_order_they_came() {
    static TURNS: Turns = Turns::new();
    let cancel = CancelToken::new();
    let first = TURNS.wait(&cancel, LIMIT).unwrap_or_else(|e| panic!("{e}"));
    let order = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for id in 0..4 {
            let (order, cancel) = (&order, &cancel);
            scope.spawn(move || {
                let _turn = TURNS.wait(cancel, LIMIT).unwrap_or_else(|e| panic!("{e}"));
                order.lock().unwrap_or_else(|e| panic!("{e}")).push(id);
            });
            until_waiting(&TURNS, id + 1);
        }
        assert!(order.lock().unwrap_or_else(|e| panic!("{e}")).is_empty());
        drop(first);
    });
    let order = order.into_inner().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(order, [0, 1, 2, 3]);
}

#[test]
fn a_file_that_waits_leaves_the_line_when_cancelled() {
    static TURNS: Turns = Turns::new();
    let reading = TURNS.wait(&CancelToken::new(), LIMIT);
    let cancel = CancelToken::new();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| TURNS.wait(&cancel, LIMIT).err());
        until_waiting(&TURNS, 1);
        cancel.cancel();
        let result = waiting.join().unwrap_or_else(|_| panic!("it panicked"));
        assert_eq!(result, Some(StepError::Cancelled));
    });
    assert_eq!(TURNS.waiting(), 0);
    drop(reading);
    assert!(TURNS.wait(&CancelToken::new(), LIMIT).is_ok());
}

#[test]
fn a_reader_that_never_ends_holds_nobody_up_and_two_are_enough() {
    static TURNS: Turns = Turns::new();
    let turn = || TURNS.wait(&CancelToken::new(), Duration::ZERO);
    let first = turn().unwrap_or_else(|e| panic!("{e}"));
    TURNS.give_up(first.id(), Duration::ZERO);
    let second = turn().unwrap_or_else(|e| panic!("{e}"));
    TURNS.give_up(second.id(), Duration::ZERO);
    assert_eq!(turn().err(), Some(StepError::Busy));
    // One with patience gets its turn once a reader has ended.
    std::thread::scope(|scope| {
        let patient = scope.spawn(|| TURNS.wait(&CancelToken::new(), LIMIT).is_ok());
        until_waiting(&TURNS, 1);
        drop(first);
        assert!(patient.join().unwrap_or_else(|_| panic!("it panicked")));
    });
    drop(second);
    assert!(turn().is_ok());
}

#[test]
fn a_file_that_takes_too_long_is_given_up() {
    // Sixty thousand boxes take longer than no time at all.
    let slow = nested(15, 2);
    assert_eq!(
        parse_within(slow, &CancelToken::new(), Duration::ZERO),
        Err(StepError::TooSlow)
    );
    assert!(read_all(&cuboid([1.0; 3], Length::Millimetre)).is_ok());
}

#[test]
fn a_file_over_the_limit_is_not_read() {
    let mut bytes = cuboid([1.0; 3], Length::Millimetre);
    bytes.resize(MAX_BYTES + 1, b' ');
    assert_eq!(read_all(&bytes), Err(StepError::TooLarge));
}

const REQUEST: RenderRequest = RenderRequest {
    width: 64,
    height: 64,
    scale: 1.0,
    dark: false,
};

fn toggle_and_pointers(doc: &StepDoc) -> (Option<bool>, usize) {
    let controls = doc.controls();
    let on = controls.iter().find_map(|control| match control {
        PreviewControl::Toggle { id, on, .. } if *id == RENDERED => Some(*on),
        _ => None,
    });
    let pointers = controls
        .iter()
        .filter(|control| matches!(control, PreviewControl::Pointer { .. }))
        .count();
    (on, pointers)
}

#[test]
fn the_source_is_one_toggle_away() {
    let bytes = cuboid([10.0, 20.0, 30.0], Length::Millimetre);
    let model = Doc3d::new(step(&bytes).into(), 1_000_000, Some(10));
    let mut doc = StepDoc::new(Ok(model), Source::of(&bytes), Some(10));
    assert_eq!(toggle_and_pointers(&doc), (Some(true), 3));
    assert_eq!(
        doc.status(),
        ["STEP", "6 faces", "12 triangles", "10 × 20 × 30 mm"]
    );
    doc.set_control(RENDERED, ControlValue::Bool(false))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(toggle_and_pointers(&doc), (Some(false), 0));
    let Ok(Frame::Text(block)) = doc.render(0, REQUEST) else {
        panic!("the source is text");
    };
    assert_eq!(block.text.as_bytes(), bytes);
    let layer = doc.text_layer().map(|layer| layer.pages.concat());
    assert_eq!(layer.as_deref().map(str::as_bytes), Some(&bytes[..]));
}

#[test]
fn a_file_that_is_not_drawn_shows_its_source_and_why() {
    english();
    let bytes = with_broken_faces(4);
    let model = read_all(&bytes).map(|step| Doc3d::new(step.into(), 10, None));
    let mut doc = StepDoc::new(model, Source::of(&bytes), None);
    assert_eq!(
        doc.status(),
        ["STEP", "not rendered: 4 of 6 faces could not be read"]
    );
    assert_eq!(toggle_and_pointers(&doc), (Some(true), 0));
    assert!(doc.model().is_none());
    assert!(matches!(doc.render(0, REQUEST), Ok(Frame::Text(_))));
    assert!(doc.render(1, REQUEST).is_err());
}

#[test]
fn the_source_is_decoded_like_any_text() {
    for (bytes, expected) in [
        (b"M\xFCller \x80".as_slice(), "M\u{FC}ller \u{20AC}"),
        ("Müller".as_bytes(), "Müller"),
        (b"\xEF\xBB\xBFISO".as_slice(), "ISO"),
    ] {
        let doc = StepDoc::new(Err(StepError::Damaged), Source::of(bytes), None);
        let layer = doc.text_layer().map(|layer| layer.pages.concat());
        assert_eq!(layer.as_deref(), Some(expected));
    }
}

#[test]
fn a_source_cut_within_a_character_is_still_utf_8() {
    let mut text = "ü".to_owned() + &"x".repeat(WINDOW - 3);
    text.push('é');
    text.push('x');
    let doc = StepDoc::new(Err(StepError::Damaged), Source::of(text.as_bytes()), None);
    let shown = doc.text_layer().map(|layer| layer.pages.concat());
    let shown = shown.unwrap_or_default();
    assert!(shown.starts_with("üx") && shown.ends_with('x'));
}

#[test]
fn a_long_source_is_cut_at_a_line() {
    english();
    let line = "#1=CARTESIAN_POINT('',(0.,0.,0.));\n";
    let long = line.repeat(WINDOW / line.len() + 100);
    let doc = StepDoc::new(Err(StepError::Damaged), Source::of(long.as_bytes()), None);
    assert_eq!(
        doc.status(),
        [
            "STEP",
            "not rendered: the file is damaged or cut short",
            "first 1.0 MiB shown"
        ]
    );
    let shown = doc.text_layer().map(|layer| layer.pages.concat());
    let shown = shown.unwrap_or_default();
    assert!(shown.len() <= WINDOW && shown.ends_with(");\n"));
}
