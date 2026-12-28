//! The colours of a STEP file, those of single placements included.
//!
//! A program may colour one placement of a part in two ways. The reader
//! knows `context_dependent_over_riding_styled_item`. What `OpenCASCADE`
//! writes, and with it `FreeCAD` and `KiCad`, it takes for a colour of the
//! part itself: a style of the shared body that holds only in a context,
//! `presentation_style_by_context`, which leads to the placement.

use std::collections::{HashMap, HashSet};

use oxideav_step::schema::Entity;
use oxideav_step::style::{Styles, predefined_colour};
use oxideav_step::{Rgba, StepFile};

/// What a style is made of on the way to the colour of a surface. The
/// styles of curves and points lead elsewhere.
const SURFACE: [&str; 6] = [
    "PRESENTATION_STYLE_ASSIGNMENT",
    "SURFACE_STYLE_USAGE",
    "SURFACE_SIDE_STYLE",
    "SURFACE_STYLE_FILL_AREA",
    "FILL_AREA_STYLE",
    "FILL_AREA_STYLE_COLOUR",
];

/// The colours of a file by the body, shell, face or mapped item.
#[derive(Debug)]
pub struct Colours {
    /// Those that hold everywhere, and what is hidden.
    pub styles: Styles,
    /// By placement, an assembly usage or the relation that places it: the
    /// items with a colour of their own there.
    pub placed: HashMap<u64, Vec<(u64, Rgba)>>,
    /// The items in `placed`, for which the reader's own answer is wrong.
    pub corrected: HashSet<u64>,
}

impl Colours {
    /// The colours in `step`.
    pub fn of(step: &StepFile) -> Self {
        let mut styles = Styles::collect(step);
        let mut placements = None;
        let mut placed: HashMap<u64, Vec<(u64, Rgba)>> = HashMap::new();
        let mut corrected = HashSet::new();
        for (item, style, context) in in_context(step) {
            let placements = placements.get_or_insert_with(|| placements_of(step));
            let placement = placements.get(&context).copied().or_else(|| {
                let context = Entity::get(step, context)?;
                let itself =
                    context.is_a("REPRESENTATION_RELATIONSHIP") || context.is_a("MAPPED_ITEM");
                itself.then_some(context.inst.id)
            });
            if let (Some(placement), Some(colour)) = (placement, surface_colour(step, style)) {
                placed.entry(placement).or_default().push((item, colour));
                corrected.insert(item);
            }
        }
        if !corrected.is_empty() {
            let everywhere = everywhere(step, &corrected);
            styles.colour_of.retain(|item, _| !corrected.contains(item));
            styles.colour_of.extend(everywhere);
        }
        Self {
            styles,
            placed,
            corrected,
        }
    }
}

/// The items styled item by item, those for one placement that the reader
/// knows aside.
fn styled(step: &StepFile) -> impl Iterator<Item = (Entity<'_>, u64)> {
    step.instances
        .values()
        .map(|inst| Entity { inst })
        .filter(|entity| {
            entity.is_a("STYLED_ITEM") && !entity.is_a("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")
        })
        .filter_map(|entity| Some((entity, entity.reference("item")?)))
}

/// The styles of a styled item.
fn styles_of<'a>(step: &'a StepFile, entity: Entity<'a>) -> impl Iterator<Item = Entity<'a>> {
    let styles = entity.list("styles").unwrap_or_default().iter();
    styles
        .filter_map(oxideav_ifc::Value::as_reference)
        .filter_map(|style| Entity::get(step, style))
}

/// The item, the style and the context of every style that has one.
fn in_context(step: &StepFile) -> Vec<(u64, u64, u64)> {
    styled(step)
        .flat_map(|(entity, item)| {
            styles_of(step, entity).filter_map(move |style| {
                let context = style
                    .is_a("PRESENTATION_STYLE_BY_CONTEXT")
                    .then(|| style.reference("style_context"))??;
                Some((item, style.inst.id, context))
            })
        })
        .collect()
}

/// The assembly usage that each representation of one stands for.
fn placements_of(step: &StepFile) -> HashMap<u64, u64> {
    step.instances
        .values()
        .map(|inst| Entity { inst })
        .filter(|entity| entity.is_a("SHAPE_DEFINITION_REPRESENTATION"))
        .filter_map(|entity| {
            let shape = Entity::get(step, entity.reference("definition")?)?;
            let usage = Entity::get(step, shape.reference("definition")?)?;
            usage
                .is_a("PRODUCT_DEFINITION_USAGE")
                .then_some((entity.reference("used_representation")?, usage.inst.id))
        })
        .collect()
}

/// The colours `items` have wherever they are, an overriding one first.
fn everywhere(step: &StepFile, items: &HashSet<u64>) -> HashMap<u64, Rgba> {
    let mut found: HashMap<u64, (bool, Rgba)> = HashMap::new();
    for (entity, item) in styled(step).filter(|(_, item)| items.contains(item)) {
        let colour = styles_of(step, entity)
            .filter(|style| !style.is_a("PRESENTATION_STYLE_BY_CONTEXT"))
            .find_map(|style| surface_colour(step, style.inst.id));
        let Some(colour) = colour else {
            continue;
        };
        let over = entity.is_a("OVER_RIDING_STYLED_ITEM");
        if over || !found.contains_key(&item) {
            found.insert(item, (over, colour));
        }
    }
    found
        .into_iter()
        .map(|(item, (_, colour))| (item, colour))
        .collect()
}

/// The colour that `style` gives a surface.
fn surface_colour(step: &StepFile, style: u64) -> Option<Rgba> {
    let mut stack = vec![style];
    let mut seen = HashSet::from([style]);
    while let Some(id) = stack.pop() {
        let Some(entity) = Entity::get(step, id) else {
            continue;
        };
        if entity.is_a("COLOUR_RGB") {
            let part = |name| entity.number(name);
            // A colour needs no more than single precision.
            #[allow(clippy::cast_possible_truncation)]
            let [r, g, b] = [part("red")?, part("green")?, part("blue")?].map(|v| v as f32);
            return Some([r, g, b, 1.0]);
        }
        if entity.is_a("PRE_DEFINED_COLOUR") {
            let [r, g, b] = predefined_colour(entity.string("name")?)?;
            return Some([r, g, b, 1.0]);
        }
        let next = if entity.is_a("SURFACE_STYLE_RENDERING") {
            entity.reference("surface_colour").into_iter().collect()
        } else if SURFACE.iter().any(|kind| entity.is_a(kind)) {
            step.references_of(id)
        } else {
            Vec::new()
        };
        // Of several styles the first one named holds.
        stack.extend(next.into_iter().rev().filter(|id| seen.insert(*id)));
    }
    None
}
