//! Curves and surfaces made of others, some of them without end: the
//! faces on those are missing, and the rest is drawn.

use super::*;

const WHOLE: Faces = Faces {
    total: 6,
    missing: 0,
};
/// Two faces share an edge.
const WITHOUT_AN_EDGE: Faces = Faces {
    total: 6,
    missing: 2,
};

/// A box with the line of one edge changed to `curve`, and with the
/// instances `more`. In both `EDGE` stands for the changed one, and `#1000`
/// is the line it was.
fn with_edge(curve: &str, more: &str) -> Step {
    let bytes = cuboid([10.0; 3], Length::Millimetre);
    let text = String::from_utf8(bytes).unwrap_or_else(|e| panic!("{e}"));
    let (edge, line) = text
        .lines()
        .find_map(|line| line.split_once("=LINE("))
        .unwrap_or_else(|| panic!("no line in the box"));
    let instances = format!("{edge}={curve};\n#1000=LINE({line}\n{more}");
    let text = text.replace(
        &format!("{edge}=LINE({line}\n"),
        &instances.replace("EDGE", edge),
    );
    step(text.as_bytes())
}

#[test]
fn a_curve_in_itself_costs_the_faces_on_it() {
    let step = with_edge("SURFACE_CURVE('',EDGE,(),.CURVE_3D.)", "");
    assert_eq!(step.faces, WITHOUT_AN_EDGE);
    assert!(step.mesh.triangles() > 0);
}

#[test]
fn a_curve_on_a_surface_swept_from_it_costs_the_faces_on_it() {
    for swept in [
        "SURFACE_OF_LINEAR_EXTRUSION('',EDGE,#1004)",
        "SURFACE_OF_REVOLUTION('',EDGE,#1005)",
    ] {
        let more = format!(
            "#1001={swept};\n\
             #1002=DEFINITIONAL_REPRESENTATION('',(#1000),$);\n\
             #1003=DIRECTION('',(0.,0.,1.));\n\
             #1004=VECTOR('',#1003,1.);\n\
             #1005=AXIS1_PLACEMENT('',#1006,#1003);\n\
             #1006=CARTESIAN_POINT('',(0.,0.,0.));\n"
        );
        let step = with_edge("PCURVE('',#1001,#1002)", &more);
        assert_eq!(step.faces, WITHOUT_AN_EDGE, "{swept}");
    }
}

/// The surface an edge lies on may be swept from that very edge.
#[test]
fn a_curve_in_space_does_not_need_the_one_on_its_surface() {
    let step = with_edge(
        "SURFACE_CURVE('',#1000,(#1001),.CURVE_3D.)",
        "#1001=PCURVE('',#1002,#1003);\n\
         #1002=SURFACE_OF_LINEAR_EXTRUSION('',EDGE,#1004);\n\
         #1003=DEFINITIONAL_REPRESENTATION('',(#1000),$);\n\
         #1004=VECTOR('',#1005,1.);\n\
         #1005=DIRECTION('',(0.,0.,1.));\n",
    );
    assert_eq!(step.faces, WHOLE);
}

/// A chain is not without end, but one this long overflows a stack too.
#[test]
fn a_chain_of_curves_is_followed_as_far_as_a_real_one_goes() {
    let chain = |levels: u32| {
        let links: Vec<String> = (1001..1001 + levels)
            .map(|id| format!("#{id}=SURFACE_CURVE('',#{},(),.CURVE_3D.);\n", id - 1))
            .collect();
        let last = 1000 + levels;
        with_edge(
            &format!("SURFACE_CURVE('',#{last},(),.CURVE_3D.)"),
            &links.concat(),
        )
    };
    assert_eq!(chain(20).faces, WHOLE);
    assert_eq!(chain(200_000).faces, WITHOUT_AN_EDGE);
}
