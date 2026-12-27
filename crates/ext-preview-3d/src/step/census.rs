//! What a STEP file says it holds, against which the picture is counted.
//!
//! The reader leaves out what it cannot do and goes on. So the faces of
//! every body are counted here from the file itself, per part, and what
//! the reader did not draw is missing.

use std::collections::{HashMap, HashSet};

use oxideav_step::StepFile;
use oxideav_step::schema::Entity;
use oxideav_step::units::{ContextUnits, context_units};
use oxideav_step::{Part, StepModel};

use super::StepError;
use super::colours::Colours;

/// The most faces, or outlines where a face has several, of all bodies
/// together. One that is named more than once counts every time: the reader
/// goes through it every time, and keeps a message when it cannot do it.
const MAX_FACES: usize = 1_000_000;

/// How deep shells may be nested in a body.
const MAX_NESTING: usize = 64;

/// The attributes that lead from a body down to its faces. Others lead to
/// geometry, or from a tessellated body to the exact one it stands for.
const DOWN: [&str; 8] = [
    "outer",
    "voids",
    "sbsm_boundary",
    "fbsm_faces",
    "cfs_faces",
    "closed_shell_element",
    "open_shell_element",
    "face_element",
];

/// The bodies of a file and the faces under them.
pub struct Census<'a> {
    step: &'a StepFile,
    colours: Colours,
    /// Every exact face that is not another one seen from its other side.
    faces: HashSet<u64>,
    /// The items of each representation.
    items: HashMap<u64, Vec<u64>>,
    /// The context of each item, which has its unit.
    contexts: HashMap<u64, u64>,
    /// The representations of each product definition.
    representations: HashMap<u64, Vec<u64>>,
    /// The product definition of each representation.
    definitions: HashMap<u64, u64>,
    /// Representations that belong together.
    links: HashMap<u64, Vec<u64>>,
    /// What tessellated bodies and faces stand for.
    linked: HashSet<u64>,
}

impl<'a> Census<'a> {
    /// Counts `step`.
    ///
    /// # Errors
    ///
    /// [`StepError::TooLarge`] when its bodies have more faces than the
    /// reader is given.
    pub fn of(step: &'a StepFile) -> Result<Self, StepError> {
        let mut census = Self {
            step,
            colours: Colours::of(step),
            faces: HashSet::new(),
            items: HashMap::new(),
            contexts: HashMap::new(),
            representations: HashMap::new(),
            definitions: HashMap::new(),
            links: HashMap::new(),
            linked: HashSet::new(),
        };
        for inst in step.instances.values() {
            census.add(Entity { inst });
        }
        let mut known = HashMap::new();
        let faces = census
            .items
            .values()
            .flatten()
            .map(|item| census.work(*item, 0, &mut known))
            .fold(0, usize::saturating_add);
        if faces > MAX_FACES {
            return Err(StepError::TooLarge);
        }
        Ok(census)
    }

    fn add(&mut self, entity: Entity<'_>) {
        let id = entity.inst.id;
        if entity.is_a("FACE") {
            if !entity.is_a("ORIENTED_FACE") {
                self.faces.insert(id);
            }
        } else if entity.is_a("REPRESENTATION") {
            let items = entity.list("items").unwrap_or_default();
            let items: Vec<u64> = items
                .iter()
                .filter_map(oxideav_ifc::Value::as_reference)
                .collect();
            if let Some(context) = entity.reference("context_of_items") {
                self.contexts
                    .extend(items.iter().map(|item| (*item, context)));
            }
            self.items.insert(id, items);
        } else if entity.is_a("SHAPE_DEFINITION_REPRESENTATION") {
            // A detail of a product, or its place, may have one as well.
            let definition = entity
                .reference("definition")
                .and_then(|shape| Entity::get(self.step, shape)?.reference("definition"))
                .and_then(|definition| Entity::get(self.step, definition))
                .filter(|definition| definition.is_a("PRODUCT_DEFINITION"))
                .map(|definition| definition.inst.id);
            if let (Some(definition), Some(representation)) =
                (definition, entity.reference("used_representation"))
            {
                self.representations
                    .entry(definition)
                    .or_default()
                    .push(representation);
                self.definitions.entry(representation).or_insert(definition);
            }
        } else if entity.is_a("REPRESENTATION_RELATIONSHIP")
            && !entity.is_a("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            && let (Some(a), Some(b)) = (entity.reference("rep_1"), entity.reference("rep_2"))
        {
            self.links.entry(a).or_default().push(b);
            self.links.entry(b).or_default().push(a);
        }
        self.linked.extend(link(entity));
    }

    /// What the reader goes through for `id`, in the terms of
    /// [`MAX_FACES`]. The answers are kept in `known`.
    fn work(&self, id: u64, depth: usize, known: &mut HashMap<u64, usize>) -> usize {
        if let Some(work) = known.get(&id) {
            return *work;
        }
        // A body that contains itself, or one no reader follows this far.
        known.insert(id, 0);
        let Some(entity) = Entity::get(self.step, id).filter(|_| depth < MAX_NESTING) else {
            return 0;
        };
        let work = if self.faces.contains(&id) {
            entity
                .list("bounds")
                .map_or(1, |bounds| bounds.len().max(1))
        } else {
            below(entity)
                .map(|id| self.work(id, depth + 1, known))
                .fold(0, usize::saturating_add)
        };
        known.insert(id, work);
        work
    }

    /// The colours of the file.
    pub fn colours(&self) -> &Colours {
        &self.colours
    }

    /// Whether `relation` places a part without a transformation, at the
    /// origin of the assembly.
    pub fn at_the_origin(&self, relation: u64) -> bool {
        Entity::get(self.step, relation).is_some_and(|relation| {
            relation.is_a("REPRESENTATION_RELATIONSHIP")
                && !relation.is_a("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
        })
    }

    /// The units of the body `item`.
    pub fn units(&self, item: u64) -> ContextUnits {
        self.contexts
            .get(&item)
            .map(|context| context_units(self.step, *context))
            .unwrap_or_default()
    }

    /// The faces under `item`, hidden ones included, up to `most`.
    fn under(&self, item: u64, most: usize) -> HashSet<u64> {
        let mut found = HashSet::new();
        let mut stack = vec![item];
        let mut visited = HashSet::from([item]);
        while let Some(id) = stack.pop() {
            if found.len() >= most {
                break;
            }
            if self.faces.contains(&id) {
                found.insert(id);
                continue;
            }
            let Some(entity) = Entity::get(self.step, id) else {
                continue;
            };
            stack.extend(below(entity).filter(|id| visited.insert(*id)));
        }
        found
    }

    /// The faces of `item` that are to be seen.
    pub fn faces_of(&self, item: u64) -> HashSet<u64> {
        let mut faces = self.under(item, usize::MAX);
        faces.retain(|face| !self.colours.styles.hidden.contains(face));
        faces
    }

    /// The representations that make up `part`, as the reader gathers them.
    fn representations_of(&self, part: &Part) -> HashSet<u64> {
        let of_definition = part
            .definition
            .and_then(|definition| self.representations.get(&definition));
        let mut stack: Vec<u64> = of_definition.cloned().unwrap_or_default();
        stack.extend(part.representation);
        let mut found: HashSet<u64> = stack.iter().copied().collect();
        while let Some(id) = stack.pop() {
            for next in self.links.get(&id).into_iter().flatten() {
                let foreign = part.definition.is_some()
                    && self
                        .definitions
                        .get(next)
                        .is_some_and(|definition| Some(*definition) != part.definition);
                if !foreign && found.insert(*next) {
                    stack.push(*next);
                }
            }
        }
        found
    }

    /// The faces of the bodies the reader gave up on: for each part, and
    /// those that belong to no part.
    pub fn lost(&self, model: &StepModel) -> (Vec<usize>, usize) {
        let drawn: HashSet<u64> = model
            .parts
            .iter()
            .flat_map(|part| &part.shapes)
            .flat_map(|shape| std::iter::once(shape.item).chain(shape.triangle_faces.clone()))
            .collect();
        let drawn = self.with_shells(drawn);
        let mut accounted: HashSet<u64> = HashSet::new();
        let lost = model
            .parts
            .iter()
            .map(|part| {
                let mut lost = 0;
                for representation in self.representations_of(part) {
                    for item in self.items.get(&representation).into_iter().flatten() {
                        if self.colours.styles.hidden.contains(item) {
                            continue;
                        }
                        accounted.extend(self.under(*item, usize::MAX));
                        if !drawn.contains(item) {
                            lost += self.lost_in(*item, &drawn);
                        }
                    }
                }
                lost
            })
            .collect();
        // Faces no part accounts for, unless the file hides what they are in.
        let hidden = self.reached(self.colours.styles.hidden.iter().copied());
        let loose = self
            .faces
            .iter()
            .filter(|face| {
                !accounted.contains(face) && !hidden.contains(face) && !self.linked.contains(face)
            })
            .count();
        (lost, loose)
    }

    /// `drawn` and the shells of the bodies in it.
    pub fn with_shells(&self, mut drawn: HashSet<u64>) -> HashSet<u64> {
        let shells: Vec<u64> = drawn
            .iter()
            .filter_map(|id| Entity::get(self.step, *id))
            .filter(|entity| !entity.is_a("FACE"))
            .flat_map(below)
            .collect();
        drawn.extend(shells);
        drawn
    }

    /// The faces of the body `item`, which is not drawn; one for a body
    /// whose faces the file does not name, and none for what is no body.
    fn lost_in(&self, item: u64, drawn: &HashSet<u64>) -> usize {
        let Some(entity) = Entity::get(self.step, item) else {
            return 0;
        };
        // A tessellated body stands for it, and is drawn or counted itself.
        if below(entity)
            .chain([item])
            .any(|id| self.linked.contains(&id))
        {
            return 0;
        }
        let faces = self.under(item, usize::MAX);
        if !faces.is_empty() {
            return faces
                .iter()
                .filter(|face| {
                    !self.colours.styles.hidden.contains(face) && !self.linked.contains(face)
                })
                .count();
        }
        if link(entity).any(|exact| drawn.contains(&exact)) {
            return 0;
        }
        let keyword = entity.inst.keyword.as_str();
        let body = entity.is_a("SOLID_MODEL")
            || keyword.ends_with("_SOLID")
            || matches!(keyword, "BOOLEAN_RESULT" | "TESSELLATED_SHELL")
            || entity.is_a("TESSELLATED_FACE")
            || entity.is_a("TESSELLATED_SURFACE_SET");
        if body {
            // Edges and vertices may be among the items of a tessellated one.
            let items = entity.list("items").unwrap_or_default().iter();
            items
                .filter_map(|item| Entity::get(self.step, item.as_reference()?))
                .filter(|item| item.is_a("TESSELLATED_FACE"))
                .count()
                .max(1)
        } else {
            0
        }
    }

    /// Everything the instances `roots` refer to, however far, and the
    /// representations that belong to one of them.
    fn reached(&self, roots: impl IntoIterator<Item = u64>) -> HashSet<u64> {
        let mut stack: Vec<u64> = roots.into_iter().collect();
        let mut found: HashSet<u64> = stack.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if self.faces.contains(&id) {
                continue;
            }
            let linked = self.links.get(&id).into_iter().flatten().copied();
            let next = self.step.references_of(id).into_iter().chain(linked);
            stack.extend(next.filter(|id| found.insert(*id)));
        }
        found
    }
}

/// The shells and faces `entity` names itself, as often as it names them.
pub fn below(entity: Entity<'_>) -> impl Iterator<Item = u64> {
    DOWN.into_iter().flat_map(move |name| {
        let many = entity.list(name).unwrap_or_default().iter();
        entity
            .reference(name)
            .into_iter()
            .chain(many.filter_map(oxideav_ifc::Value::as_reference))
    })
}

/// The exact body or face that a tessellated one stands for.
pub fn link(entity: Entity<'_>) -> impl Iterator<Item = u64> {
    ["geometric_link", "topological_link"]
        .into_iter()
        .filter_map(move |name| entity.reference(name))
}
