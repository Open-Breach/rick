//! What is not in the picture is counted, and what is right is not.

use super::*;

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const X: [f64; 3] = [1.0, 0.0, 0.0];

/// The file with the line of the instance `id` changed.
fn change(bytes: &[u8], id: u64, with: impl Fn(&str) -> String) -> Vec<u8> {
    let start = format!("#{id}=");
    let text = std::str::from_utf8(bytes).unwrap_or_else(|e| panic!("{e}"));
    let mut found = false;
    let out: String = text
        .lines()
        .map(|line| {
            if line.starts_with(&start) {
                found = true;
                with(line) + "\n"
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    assert!(found, "no instance {id}");
    out.into_bytes()
}

/// The file with `faces` on surfaces that are not there.
fn spoil(mut bytes: Vec<u8>, faces: &[u64]) -> Vec<u8> {
    for face in faces {
        bytes = change(&bytes, *face, |line| {
            let (head, _) = line
                .split_once("),#")
                .unwrap_or_else(|| panic!("no face: {line}"));
            format!("{head}),#999999,.T.);")
        });
    }
    bytes
}

fn faces(total: usize, missing: usize) -> Faces {
    Faces { total, missing }
}

#[test]
fn a_body_without_a_face_left_counts_wherever_it_is_placed() {
    let file = |pins: u32| {
        let mut file = File::new(Length::Millimetre);
        let plate = file.cuboid([100.0, 60.0, 5.0]);
        let pin = file.cylinder(5.0, 20.0);
        let plate = file.part("plate", &[&plate]);
        let spoilt = pin.faces.clone();
        let pin = file.part("pin", &[&pin]);
        let whole = file.part("assembly", &[]);
        file.place(whole, plate, [0.0; 3]);
        for i in 0..pins {
            file.place(whole, pin, [f64::from(i) * 10.0, 0.0, 5.0]);
        }
        spoil(file.finish(), &spoilt)
    };
    let one = step(&file(1));
    assert_eq!(one.faces, faces(9, 3));
    assert_eq!(row(&one, "Parts"), Some("2"));
    assert_eq!(
        read_all(&file(4)),
        Err(StepError::Broken {
            missing: 12,
            total: 18
        })
    );
}

#[test]
fn a_face_that_lost_an_outline_is_not_drawn_without_it() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let hole = file.add("EDGE_LOOP('',(#999999))");
    let hole = file.add(&format!("FACE_BOUND('',#{hole},.T.)"));
    file.part("box", &[&body]);
    let bytes = change(&file.finish(), body.faces[1], |line| {
        line.replacen("),#", &format!(",#{hole}),#"), 1)
    });
    let step = step(&bytes);
    assert_eq!(step.faces, faces(6, 1));
    assert_eq!(step.mesh.triangles(), 10);
}

#[test]
fn a_part_without_a_place_is_missing_not_at_the_origin() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let part = file.part("box", &[&body]);
    let inner = file.part("inner", &[]);
    file.place(inner, part, [0.0; 3]);
    let whole = file.part("assembly", &[]);
    file.place(whole, part, [20.0, 0.0, 0.0]);
    file.place(whole, part, [40.0, 0.0, 0.0]);
    let lost = file.place(whole, inner, [60.0, 0.0, 0.0]);
    // The transformation comes right before the relation that uses it.
    let bytes = change(&file.finish(), lost - 1, |line| {
        let (head, _) = line.split_once('(').unwrap_or_else(|| panic!("{line}"));
        format!("{head}('','',#999998,#999999);")
    });
    let step = step(&bytes);
    assert_eq!(step.faces, faces(18, 6));
    assert_eq!(step.mesh.bounds.min, [20.0, 0.0, 0.0]);
    assert_eq!(row(&step, "Parts"), Some("3, 1 different"));
}

/// A part modelled where it belongs needs no transformation.
#[test]
fn a_part_placed_without_a_transformation_stands_at_the_origin() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let part = file.part("box", &[&body]);
    let whole = file.part("assembly", &[]);
    let plain = file.place(whole, part, [0.0; 3]);
    file.place(whole, part, [20.0, 0.0, 0.0]);
    let bytes = change(&file.finish(), plain, |line| {
        let ids: Vec<&str> = line.split('#').collect();
        let id = |at: usize| ids[at].trim_end_matches([',', ')', ' ', '(']);
        let child = id(2);
        let parent = ids[3].split(')').next().unwrap_or_default();
        format!("#{plain}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{child},#{parent});")
    });
    let step = step(&bytes);
    assert_eq!(step.faces, faces(12, 0));
    assert_eq!(step.mesh.bounds.min, [0.0; 3]);
}

#[test]
fn a_product_of_its_own_without_a_readable_face_is_missing() {
    let mut file = File::new(Length::Millimetre);
    let bodies = [10.0, 20.0, 30.0].map(|size| file.cuboid([size; 3]));
    for body in &bodies {
        file.part("box", &[body]);
    }
    let step = step(&spoil(file.finish(), &bodies[1].faces));
    assert_eq!(step.faces, faces(18, 6));
}

#[test]
fn a_body_of_a_kind_the_reader_does_not_know_is_missing() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let at = file.placement([0.0; 3], UP, X);
    let block = file.add(&format!("BLOCK('',#{at},1.,2.,3.)"));
    let solid = file.add(&format!("CSG_SOLID('',#{block})"));
    // A point beside the bodies is no body.
    let point = file.add("CARTESIAN_POINT('',(0.,0.,0.))");
    file.part_of("two", &[body.solid, solid, point]);
    assert_eq!(step(&file.finish()).faces, faces(7, 1));
}

#[test]
fn a_hidden_copy_does_not_hide_what_the_others_lack() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let map = file.map(body.solid);
    let copies = [0.0, 20.0, 40.0].map(|x| file.mapped(map, [x, 0.0, 0.0]));
    let styled = file.colour(copies[2], [1.0, 0.0, 0.0]);
    file.add(&format!("INVISIBILITY((#{styled}))"));
    file.part_of("copies", &copies);
    let bytes = spoil(file.finish(), &body.faces[..2]);
    let step = step(&bytes);
    assert_eq!(step.faces, faces(12, 4));
    assert_eq!(step.mesh.bounds.max[0], 30.0, "the third is hidden");
}

#[test]
fn a_part_out_of_all_measure_is_missing() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let part = file.part("box", &[&body]);
    let whole = file.part("assembly", &[]);
    file.place(whole, part, [0.0; 3]);
    file.place(whole, part, [20.0, 0.0, 0.0]);
    file.place(whole, part, [1e39, 0.0, 0.0]);
    let step = step(&file.finish());
    assert_eq!(step.faces, faces(18, 6));
    assert_eq!(step.mesh.bounds.max, [30.0, 10.0, 10.0]);
}

/// The representation of a hidden component may be tied to its bodies by a
/// relation alone, and a detail of the part may own that representation.
#[test]
fn bodies_in_a_representation_of_their_own_are_counted_once() {
    for hidden in [false, true] {
        let mut file = File::new(Length::Millimetre);
        let boxes = [10.0, 5.0].map(|size| file.cuboid([size; 3]).solid);
        let map = file.map(boxes[1]);
        let part = file.part_of("box", &[boxes[0]]);
        let copy = file.mapped(map, [20.0, 0.0, 0.0]);
        let holder = file.part_of("holder", &[copy]);
        file.place(holder, part, [0.0; 3]);
        // The map comes right after its representation: the body moves to one
        // beside it.
        let representation = map - 1;
        let beside = file.add("PLACEHOLDER()");
        file.add(&format!(
            "SHAPE_REPRESENTATION_RELATIONSHIP('','',#{representation},#{beside})"
        ));
        let aspect = file.add("SHAPE_ASPECT('','',$,.T.)");
        let property = file.add(&format!("PROPERTY_DEFINITION('','',#{aspect})"));
        file.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{property},#{beside})"
        ));
        if hidden {
            let styled = file.colour(copy, [1.0, 0.0, 0.0]);
            file.add(&format!("INVISIBILITY((#{styled}))"));
        }
        let bytes = file.finish();
        let text = String::from_utf8(bytes.clone()).unwrap_or_else(|e| panic!("{e}"));
        let old = text
            .lines()
            .find_map(|line| line.strip_prefix(&format!("#{representation}=")))
            .unwrap_or_else(|| panic!("no representation"))
            .to_owned();
        let solid = format!(",#{})", boxes[1]);
        let bytes = change(&bytes, representation, |line| line.replace(&solid, ")"));
        let bytes = change(&bytes, beside, |_| {
            let old = old.replace("SHAPE_REP", "ADVANCED_BREP_SHAPE_REP");
            format!("#{beside}={old}")
        });
        let step = step(&bytes);
        let total = if hidden { 6 } else { 12 };
        assert_eq!(step.faces, faces(total, 0), "hidden: {hidden}");
        assert_eq!(step.mesh.triangles(), total * 2, "hidden: {hidden}");
    }
}

/// The triangles of a box from the origin to `size`, for the points in the
/// order of [`File::cuboid`], one face of it per link.
fn tessellated(file: &mut File, size: f64, links: &[Option<u64>; 6], last: u32) -> Vec<u64> {
    let s = size;
    let points = file.add(&format!(
        "COORDINATES_LIST('',8,((0.,0.,0.),({s:?},0.,0.),({s:?},{s:?},0.),(0.,{s:?},0.),\
         (0.,0.,{s:?}),({s:?},0.,{s:?}),({s:?},{s:?},{s:?}),(0.,{s:?},{s:?})))"
    ));
    let triangles = [
        "(1,4,3),(1,3,2)".to_owned(),
        "(5,6,7),(5,7,8)".to_owned(),
        "(1,2,6),(1,6,5)".to_owned(),
        "(2,3,7),(2,7,6)".to_owned(),
        "(3,4,8),(3,8,7)".to_owned(),
        format!("(4,1,5),(4,5,{last})"),
    ];
    triangles
        .iter()
        .zip(links)
        .map(|(triangles, link)| {
            let link = link.map_or_else(|| "$".to_owned(), |link| format!("#{link}"));
            file.add(&format!(
                "TRIANGULATED_FACE('',#{points},8,((0.,0.,1.)),{link},(),({triangles}))"
            ))
        })
        .collect()
}

fn tessellated_solid(file: &mut File, faces: &[u64], link: Option<u64>) -> u64 {
    let faces: Vec<String> = faces.iter().map(|face| format!("#{face}")).collect();
    let link = link.map_or_else(|| "$".to_owned(), |link| format!("#{link}"));
    file.add(&format!(
        "TESSELLATED_SOLID('',({}),{link})",
        faces.join(",")
    ))
}

#[test]
fn a_body_in_both_forms_is_drawn_and_counted_once() {
    for exact_too in [true, false] {
        let mut file = File::new(Length::Millimetre);
        let body = file.cuboid([10.0; 3]);
        let mut links = [None; 6];
        for (link, face) in links.iter_mut().zip(&body.faces) {
            *link = Some(*face);
        }
        let triangles = tessellated(&mut file, 10.0, &links, 8);
        let solid = tessellated_solid(&mut file, &triangles, Some(body.solid));
        let both = [body.solid, solid];
        file.part_of("box", if exact_too { &both } else { &both[1..] });
        let step = step(&file.finish());
        assert_eq!(step.faces, faces(6, 0), "exact too: {exact_too}");
        assert_eq!(step.mesh.triangles(), 12, "exact too: {exact_too}");
    }
}

/// The links of the faces are optional, and a tessellated shell names the
/// shell.
#[test]
fn a_body_linked_as_a_whole_is_counted_once() {
    for (shell, spoilt) in [(false, true), (true, true), (true, false)] {
        let mut file = File::new(Length::Millimetre);
        let body = file.cuboid([10.0; 3]);
        let triangles = tessellated(&mut file, 10.0, &[None; 6], 8);
        let tessellated = if shell {
            let faces: Vec<String> = triangles.iter().map(|face| format!("#{face}")).collect();
            // The shell comes right before its solid.
            let link = body.solid - 1;
            file.add(&format!(
                "TESSELLATED_SHELL('',({}),#{link})",
                faces.join(",")
            ))
        } else {
            tessellated_solid(&mut file, &triangles, Some(body.solid))
        };
        file.part_of("box", &[body.solid, tessellated]);
        let lost: &[u64] = if spoilt { &body.faces } else { &[] };
        let step = step(&spoil(file.finish(), lost));
        assert_eq!(step.faces, faces(6, 0), "shell: {shell}, spoilt: {spoilt}");
        assert_eq!(
            step.mesh.triangles(),
            12,
            "shell: {shell}, spoilt: {spoilt}"
        );
    }
}

/// An edge among its items makes the reader give up, and is no face.
#[test]
fn only_the_faces_of_a_tessellated_body_are_missing() {
    let mut file = File::new(Length::Millimetre);
    let bodies = [10.0, 20.0].map(|size| file.cuboid([size; 3]).solid);
    let mut items = tessellated(&mut file, 50.0, &[None; 6], 8);
    for _ in 0..12 {
        items.push(file.add("TESSELLATED_CONNECTING_EDGE('',$,$,$,$,$,$,$)"));
    }
    let solid = tessellated_solid(&mut file, &items, None);
    file.part_of("three", &[bodies[0], bodies[1], solid]);
    assert_eq!(step(&file.finish()).faces, faces(18, 6));
}

#[test]
fn a_tessellated_body_the_reader_gives_up_on_is_missing() {
    let mut file = File::new(Length::Millimetre);
    let bodies = [10.0, 20.0].map(|size| file.cuboid([size; 3]).solid);
    // The last triangle names a ninth point of eight.
    let triangles = tessellated(&mut file, 50.0, &[None; 6], 9);
    let solid = tessellated_solid(&mut file, &triangles, None);
    file.part_of("three", &[bodies[0], bodies[1], solid]);
    let step = step(&file.finish());
    assert_eq!(step.faces, faces(18, 6));
    assert_eq!(step.mesh.bounds.max, [20.0; 3]);
}

/// Twenty plates in one set of triangles have far more area than one face
/// could, and are what the file says.
#[test]
fn a_body_that_is_one_set_of_triangles_is_not_a_folded_face() {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for plate in 0..20 {
        for (y, z) in [(0, 0), (20, 0), (20, 20), (0, 20)] {
            points.push(format!("({plate}.,{y}.,{z}.)"));
        }
        let at = plate * 4;
        triangles.push(format!("({},{},{})", at + 1, at + 2, at + 3));
        triangles.push(format!("({},{},{})", at + 1, at + 3, at + 4));
    }
    let mut file = File::new(Length::Millimetre);
    let list = file.add(&format!("COORDINATES_LIST('',80,({}))", points.join(",")));
    let set = file.add(&format!(
        "TRIANGULATED_SURFACE_SET('',#{list},80,((1.,0.,0.)),(),({}))",
        triangles.join(",")
    ));
    file.part_of("fins", &[set]);
    let step = step(&file.finish());
    assert_eq!(step.faces, faces(1, 0));
    assert_eq!(step.mesh.triangles(), 40);
}

/// A cone whose only edge is the circle at its foot, with or without its
/// tip as an outline of its own.
#[test]
fn a_cone_reaches_beyond_the_circle_it_stands_on() {
    for tip in [true, false] {
        let mut file = File::new(Length::Millimetre);
        let foot = file.circle([0.0; 3], UP, X, 2.0);
        let down = file.placement([0.0; 3], [0.0, 0.0, -1.0], X);
        let half_angle = 2.0_f64.atan2(20.0);
        let cone = file.add(&format!("CONICAL_SURFACE('',#{down},2.,{half_angle:?})"));
        let mut outlines = vec![file.outline(&[(foot, true)])];
        if tip {
            let tip = file.vertex([0.0, 0.0, 20.0]);
            outlines.push(file.add(&format!("VERTEX_LOOP('',#{tip})")));
        }
        let side = file.face_in(cone, &outlines);
        let plane = file.add(&format!("PLANE('',#{down})"));
        let outline = file.outline(&[(foot, false)]);
        let base = file.face_in(plane, &[outline]);
        let body = file.solid(vec![side, base]);
        file.part("cone", &[&body]);
        let step = step(&file.finish());
        assert_eq!(step.faces, faces(2, 0), "tip: {tip}");
        let top = step.mesh.bounds.max[2];
        assert!((top - 20.0).abs() < 0.1, "tip: {tip}, up to {top}");
        let across = step.mesh.bounds.size();
        assert!((across[0] - 4.0).abs() < 0.1, "tip: {tip}, {across:?}");
    }
}

/// A ring of round wire with a gap, its side bounded by its two ends or by
/// one outline along a seam. Gives the side as well.
fn ring(seam: bool) -> (Vec<u8>, u64) {
    let mut file = File::new(Length::Millimetre);
    let at = file.placement([0.0; 3], UP, X);
    let torus = file.add(&format!("TOROIDAL_SURFACE('',#{at},10.,1.)"));
    let last = 340.0_f64.to_radians();
    let ends = [0.0, last].map(|angle: f64| {
        let (sin, cos) = angle.sin_cos();
        let circle = file.circle(
            [10.0 * cos, 10.0 * sin, 0.0],
            [sin, -cos, 0.0],
            [cos, sin, 0.0],
            1.0,
        );
        (circle, [cos, sin, 0.0])
    });
    let outlines = if seam {
        // The vertex, the placement and the circle come before the edge.
        let start = ends.map(|(circle, _)| circle - 6);
        let big = file.add(&format!("CIRCLE('',#{at},11.)"));
        let along = file.add(&format!(
            "EDGE_CURVE('',#{},#{},#{big},.T.)",
            start[0], start[1]
        ));
        vec![file.outline(&[
            (along, true),
            (ends[1].0, true),
            (along, false),
            (ends[0].0, false),
        ])]
    } else {
        vec![
            file.outline(&[(ends[0].0, false)]),
            file.outline(&[(ends[1].0, true)]),
        ]
    };
    let side = file.face_in(torus, &outlines);
    let body = file.solid(vec![side]);
    file.part("ring", &[&body]);
    (file.finish(), side)
}

#[test]
fn a_ring_reaches_beyond_the_circles_at_its_ends() {
    for seam in [false, true] {
        let (bytes, _) = ring(seam);
        let step = step(&bytes);
        assert_eq!(step.faces, faces(1, 0), "seam: {seam}");
        assert!(step.mesh.bounds.min[0] < -10.9, "seam: {seam}");
    }
}

/// The model of `bytes` as the reader gives it, to be spoiled.
fn model_of(bytes: &[u8]) -> (StepFile, StepModel) {
    let file = oxideav_ifc::parse_step(bytes).unwrap_or_else(|e| panic!("{e}"));
    let model = oxideav_step::model_from_file(&file, &ReadOptions::default())
        .unwrap_or_else(|e| panic!("{e}"));
    (file, model)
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
fn a_slice_of_a_ring_far_beyond_its_outline_is_nonsense() {
    let (bytes, side) = ring(true);
    let (file, mut model) = model_of(&bytes);
    let shape = first_shape(&mut model);
    let units = oxideav_step::units::ContextUnits::default();
    // Only a ring that crosses itself is asked, as that of a screw thread.
    let crossed = String::from_utf8(bytes).unwrap_or_else(|e| panic!("{e}"));
    let crossed = crossed.replace(",10.,1.)", ",1.,10.)");
    let crossed = oxideav_ifc::parse_step(crossed.as_bytes()).unwrap_or_else(|e| panic!("{e}"));

    let far = u32::try_from(shape.mesh.positions.len()).unwrap_or_default();
    shape.mesh.positions.push([0.0, 0.0, 60.0]);
    shape.mesh.triangles[0][0] = far;
    assert_eq!(check::refused(&file, shape, &units, 0.001), HashSet::new());
    assert_eq!(
        check::refused(&crossed, shape, &units, 0.001),
        HashSet::from([side])
    );
}

#[test]
fn a_free_form_face_folded_over_itself_is_nonsense() {
    let mut file = File::new(Length::Millimetre);
    let body = file.cuboid([10.0; 3]);
    let points = [[0.0, 0.0], [0.0, 10.0], [10.0, 0.0], [10.0, 10.0]]
        .map(|[x, y]| file.add(&format!("CARTESIAN_POINT('',({x:?},{y:?},10.))")));
    let surface = file.add(&format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,\
         (2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
        points[0], points[1], points[2], points[3]
    ));
    file.part("box", &[&body]);
    let top = body.faces[1];
    let bytes = change(&file.finish(), top, |line| {
        let (head, _) = line
            .split_once("),#")
            .unwrap_or_else(|| panic!("no face: {line}"));
        format!("{head}),#{surface},.T.);")
    });
    let (file, mut model) = model_of(&bytes);
    let shape = first_shape(&mut model);
    let units = oxideav_step::units::ContextUnits::default();
    assert!(check::refused(&file, shape, &units, 0.001).is_empty());

    let again: Vec<_> = shape
        .mesh
        .triangles
        .iter()
        .zip(&shape.triangle_faces)
        .filter(|(_, f)| **f == top)
        .map(|(triangle, _)| *triangle)
        .collect();
    assert_ne!(again.len(), 0);
    // Half as large as the square of the diagonal, seven times over.
    for _ in 0..6 {
        shape.mesh.triangles.extend(&again);
        shape.triangle_faces.extend(again.iter().map(|_| top));
    }
    assert_eq!(
        check::refused(&file, shape, &units, 0.001),
        HashSet::from([top])
    );
}

/// A strip in pleats: far more area than room, and as much as the net of
/// its control points.
#[test]
fn a_pleated_face_is_not_a_folded_one() {
    let mut file = File::new(Length::Millimetre);
    let rows: Vec<[f64; 2]> = (0..61_u32)
        .map(|i| [f64::from(i) * 0.1, if i % 2 == 0 { 0.0 } else { 20.0 }])
        .collect();
    let net: Vec<String> = rows
        .iter()
        .map(|[x, z]| {
            let ends =
                [0.0, 20.0].map(|y| file.add(&format!("CARTESIAN_POINT('',({x:?},{y:?},{z:?}))")));
            format!("(#{},#{})", ends[0], ends[1])
        })
        .collect();
    let knots: Vec<String> = (0..61).map(|i| format!("{i}.")).collect();
    let mut times = vec!["1"; 61];
    times[0] = "2";
    times[60] = "2";
    let surface = file.add(&format!(
        "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,({}),.UNSPECIFIED.,.F.,.F.,.F.,\
         ({}),(2,2),({}),(0.,1.),.UNSPECIFIED.)",
        net.join(","),
        times.join(","),
        knots.join(",")
    ));
    let edge = |file: &mut File, points: &[[f64; 3]]| {
        let ends = [points[0], points[points.len() - 1]].map(|end| file.vertex(end));
        let line: Vec<String> = points
            .iter()
            .map(|[x, y, z]| {
                let point = file.add(&format!("CARTESIAN_POINT('',({x:?},{y:?},{z:?}))"));
                format!("#{point}")
            })
            .collect();
        let line = file.add(&format!("POLYLINE('',({}))", line.join(",")));
        file.add(&format!(
            "EDGE_CURVE('',#{},#{},#{line},.T.)",
            ends[0], ends[1]
        ))
    };
    let side = |y: f64| rows.iter().map(|[x, z]| [*x, y, *z]).collect::<Vec<_>>();
    let edges = [
        (edge(&mut file, &side(0.0)), true),
        (edge(&mut file, &[[6.0, 0.0, 0.0], [6.0, 20.0, 0.0]]), true),
        (edge(&mut file, &side(20.0)), false),
        (edge(&mut file, &[[0.0; 3], [0.0, 20.0, 0.0]]), false),
    ];
    let outline = file.outline(&edges);
    let face = file.face_in(surface, &[outline]);
    let shell = file.add(&format!("OPEN_SHELL('',(#{face}))"));
    let model = file.add(&format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"));
    file.part_of("pleats", &[model]);
    let step = step(&file.finish());
    assert_eq!(step.faces, faces(1, 0));
    assert!(step.mesh.triangles() >= 120);
}
