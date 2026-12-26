//! STEP files for the tests: boxes and cylinders in any unit, coloured,
//! alone or placed in an assembly.

use std::fmt::Write as _;

/// The unit a file is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    /// Millimetres.
    Millimetre,
    /// Metres.
    Metre,
    /// Inches, as a multiple of the millimetre.
    Inch,
}

/// A part of the file: what a placement refers to.
#[derive(Debug, Clone, Copy)]
pub struct Part {
    definition: u64,
    representation: u64,
    origin: u64,
}

/// A body and its faces, for the colours.
#[derive(Debug, Clone)]
pub struct Body {
    /// The solid.
    pub solid: u64,
    /// Its faces.
    pub faces: Vec<u64>,
}

/// An exchange file being written.
#[derive(Debug)]
pub struct File {
    data: String,
    next: u64,
    context: u64,
    product_context: u64,
    definition_context: u64,
    /// The styles, for the representation that lists them.
    styled: Vec<u64>,
}

impl File {
    /// An empty file whose lengths are in `unit`.
    #[must_use]
    pub fn new(unit: Length) -> Self {
        let mut file = Self {
            data: String::new(),
            next: 1,
            context: 0,
            product_context: 0,
            definition_context: 0,
            styled: Vec::new(),
        };
        let application = file.add("APPLICATION_CONTEXT('mechanical design')");
        file.product_context =
            file.add(&format!("PRODUCT_CONTEXT('',#{application},'mechanical')"));
        file.definition_context = file.add(&format!(
            "PRODUCT_DEFINITION_CONTEXT('part definition',#{application},'design')"
        ));
        let metre = "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.))";
        let milli = "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))";
        let length = match unit {
            Length::Metre => file.add(metre),
            Length::Millimetre => file.add(milli),
            Length::Inch => {
                let milli = file.add(milli);
                let factor = file.add(&format!(
                    "LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#{milli})"
                ));
                let powers = file.add("DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.)");
                file.add(&format!(
                    "(CONVERSION_BASED_UNIT('INCH',#{factor}) LENGTH_UNIT() NAMED_UNIT(#{powers}))"
                ))
            }
        };
        let angle = file.add("(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))");
        let solid = file.add("(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())");
        file.context = file.add(&format!(
            "(GEOMETRIC_REPRESENTATION_CONTEXT(3) \
             GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle},#{solid})) \
             REPRESENTATION_CONTEXT('','3D'))"
        ));
        file
    }

    /// Adds an instance and gives its id.
    pub fn add(&mut self, instance: &str) -> u64 {
        let id = self.next;
        self.next += 1;
        // Writing into a String cannot fail.
        let _ = writeln!(self.data, "#{id}={instance};");
        id
    }

    fn point(&mut self, [x, y, z]: [f64; 3]) -> u64 {
        self.add(&format!("CARTESIAN_POINT('',({x:?},{y:?},{z:?}))"))
    }

    /// A vertex at a point.
    pub fn vertex(&mut self, at: [f64; 3]) -> u64 {
        let point = self.point(at);
        self.add(&format!("VERTEX_POINT('',#{point})"))
    }

    /// A placement at `origin` looking along `axis`, with `x` to the side.
    pub fn placement(&mut self, origin: [f64; 3], axis: [f64; 3], x: [f64; 3]) -> u64 {
        let origin = self.point(origin);
        let [axis, x] =
            [axis, x].map(|[a, b, c]| self.add(&format!("DIRECTION('',({a:?},{b:?},{c:?}))")));
        self.add(&format!("AXIS2_PLACEMENT_3D('',#{origin},#{axis},#{x})"))
    }

    fn line(&mut self, vertices: [u64; 2], from: [f64; 3], to: [f64; 3]) -> u64 {
        let point = self.point(from);
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let direction = self.add(&format!("DIRECTION('',({:?},{:?},{:?}))", d[0], d[1], d[2]));
        let vector = self.add(&format!("VECTOR('',#{direction},1.)"));
        let line = self.add(&format!("LINE('',#{point},#{vector})"));
        self.add(&format!(
            "EDGE_CURVE('',#{},#{},#{line},.T.)",
            vertices[0], vertices[1]
        ))
    }

    /// A circle around `axis` from the direction `x` on, as a closed edge.
    pub fn circle(&mut self, centre: [f64; 3], axis: [f64; 3], x: [f64; 3], radius: f64) -> u64 {
        let start = [0, 1, 2].map(|i| centre[i] + radius * x[i]);
        let vertex = self.vertex(start);
        let at = self.placement(centre, axis, x);
        let circle = self.add(&format!("CIRCLE('',#{at},{radius:?})"));
        self.add(&format!("EDGE_CURVE('',#{vertex},#{vertex},#{circle},.T.)"))
    }

    /// An outline of edges, each with its sense.
    pub fn outline(&mut self, edges: &[(u64, bool)]) -> u64 {
        let edges = edges
            .iter()
            .map(|(edge, forward)| {
                let sense = if *forward { ".T." } else { ".F." };
                self.add(&format!("ORIENTED_EDGE('',*,*,#{edge},{sense})"))
            })
            .collect::<Vec<_>>();
        let edges = references(&edges);
        self.add(&format!("EDGE_LOOP('',({edges}))"))
    }

    /// A face on `surface` inside its outlines.
    pub fn face_in(&mut self, surface: u64, outlines: &[u64]) -> u64 {
        let bounds = outlines
            .iter()
            .map(|outline| self.add(&format!("FACE_BOUND('',#{outline},.T.)")))
            .collect::<Vec<_>>();
        let bounds = references(&bounds);
        self.add(&format!("ADVANCED_FACE('',({bounds}),#{surface},.T.)"))
    }

    fn face(&mut self, surface: u64, edges: &[(u64, bool)]) -> u64 {
        let outline = self.outline(edges);
        self.face_in(surface, &[outline])
    }

    /// The body inside `faces`.
    pub fn solid(&mut self, faces: Vec<u64>) -> Body {
        let shell = self.add(&format!("CLOSED_SHELL('',({}))", references(&faces)));
        Body {
            solid: self.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})")),
            faces,
        }
    }

    /// A box from the origin to `size`, its faces bottom, top, front,
    /// right, back and left.
    pub fn cuboid(&mut self, size: [f64; 3]) -> Body {
        let [x, y, z] = size;
        let corners = [
            [0.0, 0.0, 0.0],
            [x, 0.0, 0.0],
            [x, y, 0.0],
            [0.0, y, 0.0],
            [0.0, 0.0, z],
            [x, 0.0, z],
            [x, y, z],
            [0.0, y, z],
        ];
        let vertices = corners.map(|corner| self.vertex(corner));
        let mut edge =
            |a: usize, b: usize| self.line([vertices[a], vertices[b]], corners[a], corners[b]);
        let low = [edge(0, 1), edge(1, 2), edge(2, 3), edge(3, 0)];
        let high = [edge(4, 5), edge(5, 6), edge(6, 7), edge(7, 4)];
        let up = [edge(0, 4), edge(1, 5), edge(2, 6), edge(3, 7)];
        let wall = |a: usize| {
            let b = (a + 1) % 4;
            vec![
                (low[a], true),
                (up[b], true),
                (high[a], false),
                (up[a], false),
            ]
        };
        let along_x = [1.0, 0.0, 0.0];
        let along_z = [0.0, 0.0, 1.0];
        let planes = [
            (corners[0], [0.0, 0.0, -1.0], along_x),
            (corners[4], along_z, along_x),
            (corners[0], [0.0, -1.0, 0.0], along_x),
            (corners[1], along_x, along_z),
            (corners[2], [0.0, 1.0, 0.0], along_x),
            (corners[0], [-1.0, 0.0, 0.0], along_z),
        ];
        let loops = [
            low.iter().rev().map(|edge| (*edge, false)).collect(),
            high.iter().map(|edge| (*edge, true)).collect(),
            wall(0),
            wall(1),
            wall(2),
            wall(3),
        ];
        let faces = planes
            .into_iter()
            .zip(loops)
            .map(|((origin, axis, x), edges)| {
                let plane = self.placement(origin, axis, x);
                let plane = self.add(&format!("PLANE('',#{plane})"));
                self.face(plane, &edges)
            })
            .collect();
        self.solid(faces)
    }

    /// A cylinder on the origin, its faces side, bottom and top.
    pub fn cylinder(&mut self, radius: f64, height: f64) -> Body {
        let (low, high) = ([radius, 0.0, 0.0], [radius, 0.0, height]);
        let v = [self.vertex(low), self.vertex(high)];
        let along_x = [1.0, 0.0, 0.0];
        let along_z = [0.0, 0.0, 1.0];
        let seam = self.line(v, low, high);
        let ends = [0.0, height].map(|z| self.placement([0.0, 0.0, z], along_z, along_x));
        let mut circle = |at: usize| {
            let circle = self.add(&format!("CIRCLE('',#{},{radius:?})", ends[at]));
            self.add(&format!("EDGE_CURVE('',#{0},#{0},#{circle},.T.)", v[at]))
        };
        let (bottom, top) = (circle(0), circle(1));
        let round = self.add(&format!("CYLINDRICAL_SURFACE('',#{},{radius:?})", ends[0]));
        let down = self.placement([0.0; 3], [0.0, 0.0, -1.0], along_x);
        let lower = self.add(&format!("PLANE('',#{down})"));
        let upper = self.add(&format!("PLANE('',#{})", ends[1]));
        let faces = vec![
            self.face(
                round,
                &[(bottom, true), (seam, true), (top, false), (seam, false)],
            ),
            self.face(lower, &[(bottom, false)]),
            self.face(upper, &[(top, true)]),
        ];
        self.solid(faces)
    }

    /// Makes `bodies` a part called `name`; none make it an assembly.
    pub fn part(&mut self, name: &str, bodies: &[&Body]) -> Part {
        let items: Vec<u64> = bodies.iter().map(|body| body.solid).collect();
        self.part_of(name, &items)
    }

    /// Makes `items`, bodies of any kind, a part called `name`.
    pub fn part_of(&mut self, name: &str, bodies: &[u64]) -> Part {
        let product = self.add(&format!(
            "PRODUCT('{name}','{name}','',(#{}))",
            self.product_context
        ));
        let formation = self.add(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let definition = self.add(&format!(
            "PRODUCT_DEFINITION('design','',#{formation},#{})",
            self.definition_context
        ));
        let shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
        let origin = self.placement([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let mut items = vec![origin];
        items.extend(bodies);
        let kind = if bodies.is_empty() {
            "SHAPE_REPRESENTATION"
        } else {
            "ADVANCED_BREP_SHAPE_REPRESENTATION"
        };
        let representation = self.add(&format!(
            "{kind}('{name}',({}),#{})",
            references(&items),
            self.context
        ));
        self.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
        ));
        Part {
            definition,
            representation,
            origin,
        }
    }

    /// Places `child` in `parent` at `at` and gives the id of the placement.
    pub fn place(&mut self, parent: Part, child: Part, at: [f64; 3]) -> u64 {
        let there = self.placement(at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let usage = self.add(&format!(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{},#{},$)",
            parent.definition, child.definition
        ));
        let shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{usage})"));
        let transform = self.add(&format!(
            "ITEM_DEFINED_TRANSFORMATION('','',#{},#{there})",
            child.origin
        ));
        let relation = self.add(&format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{},#{}) \
             REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{transform}) \
             SHAPE_REPRESENTATION_RELATIONSHIP())",
            child.representation, parent.representation
        ));
        self.add(&format!(
            "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#{shape})"
        ));
        relation
    }

    /// The representation map of `item`, to be placed with
    /// [`File::mapped`].
    pub fn map(&mut self, item: u64) -> u64 {
        let origin = self.placement([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let context = self.context;
        let representation = self.add(&format!(
            "SHAPE_REPRESENTATION('',(#{origin},#{item}),#{context})"
        ));
        self.add(&format!("REPRESENTATION_MAP(#{origin},#{representation})"))
    }

    /// A copy of what is in `map`, at `at`.
    pub fn mapped(&mut self, map: u64, at: [f64; 3]) -> u64 {
        let there = self.placement(at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        self.add(&format!("MAPPED_ITEM('',#{map},#{there})"))
    }

    /// Colours a body or a face, and gives the id of the styled item.
    pub fn colour(&mut self, item: u64, colour: [f64; 3]) -> u64 {
        let style = self.style(colour);
        let styled = self.add(&format!("STYLED_ITEM('',(#{style}),#{item})"));
        self.styled.push(styled);
        styled
    }

    /// Colours a body or a face in one placement alone.
    pub fn colour_at(&mut self, placement: u64, item: u64, colour: [f64; 3]) {
        let style = self.style([0.5; 3]);
        let shared = self.add(&format!("STYLED_ITEM('',(#{style}),#{item})"));
        let style = self.style(colour);
        let styled = self.add(&format!(
            "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#{style}),#{item},#{shared},(#{placement}))"
        ));
        self.styled.push(styled);
    }

    fn style(&mut self, [r, g, b]: [f64; 3]) -> u64 {
        let colour = self.add(&format!("COLOUR_RGB('',{r:?},{g:?},{b:?})"));
        let fill = self.add(&format!("FILL_AREA_STYLE_COLOUR('',#{colour})"));
        let fill = self.add(&format!("FILL_AREA_STYLE('',(#{fill}))"));
        let fill = self.add(&format!("SURFACE_STYLE_FILL_AREA(#{fill})"));
        let side = self.add(&format!("SURFACE_SIDE_STYLE('',(#{fill}))"));
        let usage = self.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
        self.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{usage}))"))
    }

    /// The bytes of the file.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        if !self.styled.is_empty() {
            let items = references(&self.styled);
            let context = self.context;
            self.add(&format!(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({items}),#{context})"
            ));
        }
        format!(
            "ISO-10303-21;\nHEADER;\n\
             FILE_DESCRIPTION(('Rick test file'),'2;1');\n\
             FILE_NAME('test.stp','2026-01-01T00:00:00',('A. Author'),(''),\
             'Translator 1','Drawing Program 2','');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\n\
             ENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n",
            self.data
        )
        .into_bytes()
    }
}

/// `#1,#2,#3`.
fn references(ids: &[u64]) -> String {
    ids.iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// A box of `size` in `unit`, a part of its own.
#[must_use]
pub fn cuboid(size: [f64; 3], unit: Length) -> Vec<u8> {
    let mut file = File::new(unit);
    let body = file.cuboid(size);
    file.part("box", &[&body]);
    file.finish()
}

/// A plate of 100 × 60 × 5 mm with four pins of 5 mm radius and 20 mm
/// height standing on it.
#[must_use]
pub fn assembly() -> Vec<u8> {
    let mut file = File::new(Length::Millimetre);
    let plate = file.cuboid([100.0, 60.0, 5.0]);
    let pin = file.cylinder(5.0, 20.0);
    file.colour(pin.solid, [1.0, 0.0, 0.0]);
    let plate = file.part("plate", &[&plate]);
    let pin = file.part("pin", &[&pin]);
    let whole = file.part("assembly", &[]);
    file.place(whole, plate, [0.0; 3]);
    for (x, y) in [(10.0, 10.0), (90.0, 10.0), (90.0, 50.0), (10.0, 50.0)] {
        file.place(whole, pin, [x, y, 5.0]);
    }
    file.finish()
}
