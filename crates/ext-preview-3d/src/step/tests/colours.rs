//! Which of several colours a face gets.

use super::*;

const RED: [u8; 4] = [0xFF, 0, 0, 0xFF];
const GREEN: [u8; 4] = [0, 0xFF, 0, 0xFF];
const BLUE: [u8; 4] = [0, 0, 0xFF, 0xFF];

/// The triangles of each colour, `(colour, triangles)`, as a map.
fn expected(all: &[([u8; 4], usize)]) -> HashMap<u32, usize> {
    all.iter().map(|(c, n)| (pack(*c), *n)).collect()
}

#[test]
fn a_colour_given_inside_an_assembly_holds_wherever_that_is_placed() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    file.colour(body.solid, [1.0, 0.0, 0.0]);
    let part = file.part("box", &[&body]);
    let inner = file.part("inner", &[]);
    file.place(inner, part, [0.0; 3]);
    let second = file.place(inner, part, [20.0, 0.0, 0.0]);
    let outer = file.part("outer", &[]);
    file.place(outer, inner, [0.0; 3]);
    file.place(outer, inner, [0.0, 20.0, 0.0]);
    file.colour_at(second, body.solid, [0.0, 1.0, 0.0]);
    let step = step(&file.finish());
    let green = step.mesh.vertices.iter().filter(|v| v.color == pack(GREEN));
    assert_eq!(green.count(), 2 * 36, "the second box, twice");
    for vertex in &step.mesh.vertices {
        assert_eq!(vertex.color == pack(GREEN), vertex.position[0] >= 20.0);
    }
}

#[test]
fn a_face_keeps_its_colour_where_the_body_has_another() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    file.colour(body.faces[0], [0.0, 0.0, 1.0]);
    let part = file.part("box", &[&body]);
    let whole = file.part("assembly", &[]);
    let only = file.place(whole, part, [0.0; 3]);
    file.colour_at(only, body.solid, [0.0, 1.0, 0.0]);
    let step = step(&file.finish());
    assert_eq!(colours(&step.mesh), expected(&[(BLUE, 2), (GREEN, 10)]));
}

#[test]
fn a_mapped_copy_may_have_a_colour_of_its_own() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    file.colour(body.solid, [1.0, 0.0, 0.0]);
    let map = file.map(body.solid);
    let copies = [0.0, 20.0, 40.0].map(|x| file.mapped(map, [x, 0.0, 0.0]));
    file.colour(copies[1], [0.0, 1.0, 0.0]);
    file.part_of("copies", &copies);
    let step = step(&file.finish());
    assert_eq!(step.faces.total, 18);
    assert_eq!(colours(&step.mesh), expected(&[(RED, 24), (GREEN, 12)]));
    for vertex in &step.mesh.vertices {
        let second = (20.0..=30.0).contains(&vertex.position[0]);
        assert_eq!(vertex.color == pack(GREEN), second);
    }
}

#[test]
fn every_shell_of_a_surface_model_has_its_colour() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let shells = [&body.faces[..2], &body.faces[2..5], &body.faces[5..]].map(|faces| {
        let faces: Vec<String> = faces.iter().map(|face| format!("#{face}")).collect();
        file.add(&format!("OPEN_SHELL('',({}))", faces.join(",")))
    });
    let model = file.add(&format!(
        "SHELL_BASED_SURFACE_MODEL('',(#{},#{},#{}))",
        shells[0], shells[1], shells[2]
    ));
    file.colour(shells[0], [1.0, 0.0, 0.0]);
    file.colour(shells[1], [0.0, 1.0, 0.0]);
    file.colour(shells[2], [0.0, 0.0, 1.0]);
    file.part_of("shells", &[model]);
    let step = step(&file.finish());
    assert_eq!(
        colours(&step.mesh),
        expected(&[(RED, 4), (GREEN, 6), (BLUE, 2)])
    );
}

/// A colour of the body `item` in the place `at` alone, as `OpenCASCADE`
/// writes it: by a representation that stands for the usage.
fn colour_in_context(step: &mut File, item: u64, at: u64, colour: [f64; 3]) {
    // The usage and its shape come before the transformation and the
    // relation `at`.
    let shape = at - 2;
    let context = step.add("SHAPE_REPRESENTATION('',(),$)");
    step.add(&format!(
        "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{context})"
    ));
    let [r, g, b] = colour;
    let colour = step.add(&format!("COLOUR_RGB('',{r:?},{g:?},{b:?})"));
    let fill = step.add(&format!("FILL_AREA_STYLE_COLOUR('',#{colour})"));
    let fill = step.add(&format!("FILL_AREA_STYLE('',(#{fill}))"));
    let fill = step.add(&format!("SURFACE_STYLE_FILL_AREA(#{fill})"));
    let side = step.add(&format!("SURFACE_SIDE_STYLE('',(#{fill}))"));
    let usage = step.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
    let style = step.add(&format!(
        "PRESENTATION_STYLE_BY_CONTEXT((#{usage}),#{context})"
    ));
    step.add(&format!(
        "OVER_RIDING_STYLED_ITEM('overriding color',(#{style}),#{item},$)"
    ));
}

#[test]
fn a_colour_in_the_context_of_one_place_stays_there() {
    for base in [Some(RED), None] {
        let mut file = File::new(Length::Millimetre);
        let body = file.cuboid([10.0; 3]);
        if base.is_some() {
            file.colour(body.solid, [1.0, 0.0, 0.0]);
        }
        let part = file.part("box", &[&body]);
        let whole = file.part("assembly", &[]);
        let places = [0.0, 20.0, 40.0].map(|x| file.place(whole, part, [x, 0.0, 0.0]));
        colour_in_context(&mut file, body.solid, places[1], [0.0, 1.0, 0.0]);
        colour_in_context(&mut file, body.solid, places[2], [0.0, 0.0, 1.0]);
        let step = step(&file.finish());
        let base = pack(base.unwrap_or(mesh::NEUTRAL));
        for vertex in &step.mesh.vertices {
            let expected = match vertex.position[0] {
                x if x < 15.0 => base,
                x if x < 35.0 => pack(GREEN),
                _ => pack(BLUE),
            };
            assert_eq!(vertex.color, expected, "{:?}", vertex.position);
        }
    }
}

/// What is said of an assembly holds for the bodies without a colour.
#[test]
fn a_body_keeps_its_colour_in_an_assembly_with_another() {
    for (own, expected) in [(true, RED), (false, BLUE)] {
        let mut file = File::new(Length::Millimetre);
        let body = file.cuboid([10.0; 3]);
        if own {
            file.colour(body.solid, [1.0, 0.0, 0.0]);
        }
        let part = file.part("box", &[&body]);
        let inner = file.part("inner", &[]);
        file.place(inner, part, [0.0; 3]);
        let outer = file.part("outer", &[]);
        let only = file.place(outer, inner, [0.0; 3]);
        colour_in_context(&mut file, body.solid, only, [0.0, 0.0, 1.0]);
        let step = step(&file.finish());
        assert_eq!(colours(&step.mesh), self::expected(&[(expected, 12)]));
    }
}

#[test]
fn a_mapped_group_keeps_the_colours_of_its_bodies() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    file.colour(body.solid, [1.0, 0.0, 0.0]);
    let map = file.map(body.solid);
    let inner = file.mapped(map, [0.0; 3]);
    let group = file.map(inner);
    let outer = file.mapped(group, [20.0, 0.0, 0.0]);
    file.colour(outer, [0.0, 0.0, 1.0]);
    file.part_of("group", &[outer]);
    let step = step(&file.finish());
    assert_eq!(colours(&step.mesh), expected(&[(RED, 12)]));
}
