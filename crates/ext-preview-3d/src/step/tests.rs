//! The STEP reader: sizes in every unit, assemblies, colours, what is
//! missing, and files that are damaged, deep or endless.

// Whole millimetres in single precision, compared as they are.
#![allow(clippy::float_cmp)]

use ext::{ControlValue, Frame, PreviewControl, PreviewDoc, RenderRequest};

use super::*;
use crate::Doc3d;
use crate::fixtures::step::{File, Length, assembly, cuboid};
use crate::mesh::pack;

fn read_all(bytes: &[u8]) -> Result<Step, StepError> {
    parse(bytes, &CancelToken::new())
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

/// The model of a cylinder as the reader gives it, to be spoiled.
fn cylinder() -> (StepFile, StepModel) {
    let mut file = File::new(Length::Millimetre);
    let body = file.cylinder(5.0, 20.0);
    file.part("pin", &[&body]);
    let file = oxideav_ifc::parse_step(&file.finish()).unwrap_or_else(|e| panic!("{e}"));
    let model = oxideav_step::model_from_file(&file, &ReadOptions::default())
        .unwrap_or_else(|e| panic!("{e}"));
    (file, model)
}

/// The face on a cylinder, and the first triangle of it.
fn round_face(file: &StepFile, shape: &Shape) -> (u64, usize) {
    shape
        .triangle_faces
        .iter()
        .enumerate()
        .find(|(_, face)| {
            Entity::get(file, **face)
                .and_then(|face| Entity::get(file, face.reference("face_geometry")?))
                .is_some_and(|surface| surface.is_a("CYLINDRICAL_SURFACE"))
        })
        .map_or_else(|| panic!("a face on a cylinder"), |(at, face)| (*face, at))
}

fn first_shape(model: &mut StepModel) -> &mut Shape {
    model
        .parts
        .iter_mut()
        .flat_map(|part| &mut part.shapes)
        .next()
        .unwrap_or_else(|| panic!("a shape"))
}

#[test]
fn a_face_far_beyond_its_outline_is_nonsense() {
    let (file, mut model) = cylinder();
    let shape = first_shape(&mut model);
    let units = oxideav_step::units::ContextUnits::default();
    assert!(check::refused(&file, shape, &units, 0.001).is_empty());

    let (face, at) = round_face(&file, shape);
    let far = u32::try_from(shape.mesh.positions.len()).unwrap_or_default();
    shape.mesh.positions.push([0.0, 0.0, 60.0]);
    shape.mesh.triangles[at][0] = far;
    assert_eq!(
        check::refused(&file, shape, &units, 0.001),
        HashSet::from([face])
    );
}

#[test]
fn a_face_folded_over_itself_is_nonsense() {
    let (file, mut model) = cylinder();
    let shape = first_shape(&mut model);
    let units = oxideav_step::units::ContextUnits::default();
    let (face, _) = round_face(&file, shape);
    let again: Vec<_> = shape
        .mesh
        .triangles
        .iter()
        .zip(&shape.triangle_faces)
        .filter(|(_, f)| **f == face)
        .map(|(triangle, _)| *triangle)
        .collect();
    for _ in 0..5 {
        shape.mesh.triangles.extend(&again);
        shape.triangle_faces.extend(again.iter().map(|_| face));
    }
    assert_eq!(
        check::refused(&file, shape, &units, 0.001),
        HashSet::from([face])
    );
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

#[test]
fn a_file_waits_for_the_reader_and_gives_up_when_cancelled() {
    let cancel = CancelToken::new();
    let reading = READER.lock().unwrap_or_else(PoisonError::into_inner);
    let bytes = cuboid([1.0; 3], Length::Millimetre);
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| parse(&bytes, &cancel));
        std::thread::sleep(WAIT * 5);
        assert!(!waiting.is_finished(), "one file at a time");
        cancel.cancel();
        let result = waiting
            .join()
            .unwrap_or_else(|_| panic!("the reader panicked"));
        assert_eq!(result, Err(StepError::Cancelled));
    });
    drop(reading);
    assert!(read_all(&bytes).is_ok(), "the next file is read");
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
fn a_long_source_is_cut_at_a_line() {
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
