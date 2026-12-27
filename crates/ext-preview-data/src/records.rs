//! One column of a Parquet file, row by row, as text.
//!
//! A column can be a tree: groups, lists and maps in each other, of which
//! only the leaves are stored, each value with two levels. They say how much
//! of the way down to it is there, and which list goes on with it (see
//! <https://parquet.apache.org/docs/file-format/nestedencoding/>). Such a
//! column is written much like JSON.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use parquet::basic::{ConvertedType, LogicalType, Repetition};
use parquet::column::reader::{ColumnReader, ColumnReaderImpl, get_column_reader};
use parquet::data_type::DataType;
use parquet::file::metadata::RowGroupMetaData;
use parquet::schema::types::Type;

use crate::error::DataError;
use crate::pages::{MAX_VALUES, Pages, Shared};
use crate::thrift::Broken;
use crate::values::{Meaning, Value, write_quoted};

/// The longest text of a list, a map or a group, in bytes. It ends in "…"
/// where there is more.
pub(crate) const MAX_NESTED: usize = 4096;

/// What a column is made of, with the levels of its values: `definition` is
/// the level from which on the part is there.
#[derive(Debug)]
pub(crate) enum Node {
    Leaf {
        leaf: usize,
        meaning: Meaning,
    },
    Optional {
        definition: i16,
        leaves: Range<usize>,
        inner: Box<Node>,
    },
    List {
        definition: i16,
        repetition: i16,
        leaves: Range<usize>,
        item: Box<Node>,
    },
    Map {
        definition: i16,
        repetition: i16,
        leaves: Range<usize>,
        key: Box<Node>,
        value: Option<Box<Node>>,
    },
    Group(Vec<(String, Node)>),
}

/// Whether `field` is a list or a map by its annotation.
fn annotated(field: &Type, logical: &LogicalType, converted: &[ConvertedType]) -> bool {
    let info = field.get_basic_info();
    info.logical_type_ref() == Some(logical) || converted.contains(&info.converted_type())
}

/// What the items of the list `field` are, and whether they are the repeated
/// part itself, as old writers have it. None where it is no list.
fn item(field: &Type) -> Option<(&Type, bool)> {
    let [repeated] = field.get_fields() else {
        return None;
    };
    if !annotated(field, &LogicalType::List, &[ConvertedType::LIST])
        || repeated.get_basic_info().repetition() != Repetition::REPEATED
    {
        return None;
    }
    if repeated.is_primitive() {
        return Some((repeated, true));
    }
    Some(match repeated.get_fields() {
        [only]
            if repeated.name() != "array"
                && repeated.name() != format!("{}_tuple", field.name()) =>
        {
            (only, false)
        }
        _ => (repeated, true),
    })
}

/// The key and the value of the map `field`. None where it is no map.
fn pair(field: &Type) -> Option<(&Type, Option<&Type>)> {
    let [repeated] = field.get_fields() else {
        return None;
    };
    let kinds = [ConvertedType::MAP, ConvertedType::MAP_KEY_VALUE];
    if !annotated(field, &LogicalType::Map, &kinds)
        || repeated.is_primitive()
        || repeated.get_basic_info().repetition() != Repetition::REPEATED
    {
        return None;
    }
    match repeated.get_fields() {
        [key] => Some((key, None)),
        [key, value] => Some((key, Some(value))),
        _ => None,
    }
}

impl Node {
    /// The tree of `field`, whose leaves are counted on from `leaf`.
    pub(crate) fn new(field: &Type, leaf: &mut usize) -> Self {
        Self::field(field, 0, 0, leaf)
    }

    fn field(field: &Type, definition: i16, repetition: i16, leaf: &mut usize) -> Self {
        let first = *leaf;
        match field.get_basic_info().repetition() {
            Repetition::REQUIRED => Self::inner(field, definition, repetition, leaf),
            Repetition::OPTIONAL => {
                let definition = definition + 1;
                let inner = Box::new(Self::inner(field, definition, repetition, leaf));
                Self::Optional {
                    definition,
                    leaves: first..*leaf,
                    inner,
                }
            }
            Repetition::REPEATED => {
                let (definition, repetition) = (definition + 1, repetition + 1);
                let item = Box::new(Self::inner(field, definition, repetition, leaf));
                Self::List {
                    definition,
                    repetition,
                    leaves: first..*leaf,
                    item,
                }
            }
        }
    }

    fn inner(field: &Type, definition: i16, repetition: i16, leaf: &mut usize) -> Self {
        let first = *leaf;
        if field.is_primitive() {
            *leaf += 1;
            return Self::Leaf {
                leaf: first,
                meaning: Meaning::of(field),
            };
        }
        let (inside, again) = (definition + 1, repetition + 1);
        if let Some((item, itself)) = item(field) {
            let item = Box::new(if itself {
                Self::inner(item, inside, again, leaf)
            } else {
                Self::field(item, inside, again, leaf)
            });
            return Self::List {
                definition: inside,
                repetition: again,
                leaves: first..*leaf,
                item,
            };
        }
        if let Some((key, value)) = pair(field) {
            let key = Box::new(Self::field(key, inside, again, leaf));
            let value = value.map(|value| Box::new(Self::field(value, inside, again, leaf)));
            return Self::Map {
                definition: inside,
                repetition: again,
                leaves: first..*leaf,
                key,
                value,
            };
        }
        Self::Group(
            field
                .get_fields()
                .iter()
                .map(|field| {
                    let node = Self::field(field, definition, repetition, leaf);
                    (field.name().to_owned(), node)
                })
                .collect(),
        )
    }
}

/// The type of `field` in words, no longer than `most` letters or so.
pub(crate) fn type_name(field: &Type, most: usize) -> String {
    let mut name = String::new();
    write_field(field, most, &mut name);
    if name.chars().count() > most {
        name = name.chars().take(most).chain(['…']).collect();
    }
    name
}

/// The type of `field`, which may be a list only by being repeated.
fn write_field(field: &Type, most: usize, out: &mut String) {
    let repeated = field.get_basic_info().repetition() == Repetition::REPEATED;
    if repeated {
        out.push_str("list<");
    }
    write_type(field, most, out);
    if repeated {
        out.push('>');
    }
}

fn write_type(field: &Type, most: usize, out: &mut String) {
    // Enough is written.
    if out.len() > most * 4 {
        return;
    }
    if field.is_primitive() {
        out.push_str(&Meaning::of(field).name(field.get_physical_type()));
    } else if let Some((item, itself)) = item(field) {
        out.push_str("list<");
        if itself {
            write_type(item, most, out);
        } else {
            write_field(item, most, out);
        }
        out.push('>');
    } else if let Some((key, value)) = pair(field) {
        out.push_str("map<");
        write_field(key, most, out);
        if let Some(value) = value {
            out.push_str(", ");
            write_field(value, most, out);
        }
        out.push('>');
    } else {
        write_group(field, most, out);
    }
}

fn write_group(field: &Type, most: usize, out: &mut String) {
    out.push_str("struct<");
    for (index, field) in field.get_fields().iter().enumerate() {
        if out.len() > most * 4 {
            break;
        }
        if index > 0 {
            out.push_str(", ");
        }
        out.extend(field.name().chars().take(most));
        out.push_str(": ");
        write_field(field, most, out);
    }
    out.push('>');
}

/// The stored values of one leaf, a row at a time.
struct Leaf {
    reader: ColumnReader,
    /// The deepest level of definition: from there on a value is there.
    whole: i16,
    definitions: Vec<i16>,
    repetitions: Vec<i16>,
    values: Vec<Value>,
    /// How many places of the row there are, how many of them were written,
    /// and how many values.
    places: usize,
    place: usize,
    value: usize,
}

fn read<T: DataType>(
    reader: &mut ColumnReaderImpl<T>,
    leaf: (&mut Vec<i16>, &mut Vec<i16>, &mut Vec<Value>),
    value: impl Fn(T::T) -> Value,
) -> Result<(usize, usize), DataError> {
    let (definitions, repetitions, values) = leaf;
    let mut read = Vec::new();
    let (rows, _, places) =
        reader.read_records(1, Some(definitions), Some(repetitions), &mut read)?;
    values.extend(read.into_iter().map(value));
    Ok((rows, places))
}

impl Leaf {
    /// Reads the values of the next row.
    fn advance(&mut self) -> Result<(), DataError> {
        self.definitions.clear();
        self.repetitions.clear();
        self.values.clear();
        self.place = 0;
        self.value = 0;
        let leaf = (
            &mut self.definitions,
            &mut self.repetitions,
            &mut self.values,
        );
        let (rows, places) = match &mut self.reader {
            ColumnReader::BoolColumnReader(reader) => read(reader, leaf, Value::Bool),
            ColumnReader::Int32ColumnReader(reader) => read(reader, leaf, Value::Int),
            ColumnReader::Int64ColumnReader(reader) => read(reader, leaf, Value::Long),
            ColumnReader::Int96ColumnReader(reader) => read(reader, leaf, Value::Int96),
            ColumnReader::FloatColumnReader(reader) => read(reader, leaf, Value::Float),
            ColumnReader::DoubleColumnReader(reader) => read(reader, leaf, Value::Double),
            ColumnReader::ByteArrayColumnReader(reader) => read(reader, leaf, Value::Bytes),
            ColumnReader::FixedLenByteArrayColumnReader(reader) => {
                read(reader, leaf, |value| Value::Bytes(value.into()))
            }
        }?;
        if rows != 1 {
            return Err(Broken::Short.into());
        }
        self.places = places;
        Ok(())
    }

    /// The level of definition of the place that comes next.
    fn definition(&self) -> Result<i16, Stop> {
        if self.place >= self.places {
            Err(Stop::Broken)
        } else if self.whole == 0 {
            Ok(0)
        } else {
            self.definitions
                .get(self.place)
                .copied()
                .ok_or(Stop::Broken)
        }
    }
}

/// Why the writing of a cell ended early.
enum Stop {
    /// It is long enough.
    Full,
    /// The levels of its leaves contradict each other.
    Broken,
}

/// A column within a row group.
pub(crate) struct Records<'a> {
    node: &'a Node,
    leaves: Vec<Leaf>,
    /// The number of the first leaf in the file.
    first: usize,
    shared: Shared,
}

impl<'a> Records<'a> {
    pub(crate) fn new(
        node: &'a Node,
        leaves: Range<usize>,
        group: &RowGroupMetaData,
        shared: &Shared,
    ) -> Result<Self, DataError> {
        let shared = Shared {
            row: Arc::default(),
            ..shared.clone()
        };
        let first = leaves.start;
        let chunks = group.columns().get(leaves).ok_or(Broken::Wrong)?;
        let leaves = chunks
            .iter()
            .map(|chunk| {
                let pages = Pages::new(shared.clone(), chunk)?;
                let column = chunk.column_descr_ptr();
                Ok(Leaf {
                    whole: column.max_def_level(),
                    reader: get_column_reader(column, Box::new(pages)),
                    definitions: Vec::new(),
                    repetitions: Vec::new(),
                    values: Vec::new(),
                    places: 0,
                    place: 0,
                    value: 0,
                })
            })
            .collect::<Result<_, DataError>>()?;
        Ok(Self {
            node,
            leaves,
            first,
            shared,
        })
    }

    /// Writes the cell of the next row into `out`, which is empty.
    pub(crate) fn next(&mut self, out: &mut String) -> Result<(), DataError> {
        self.shared.row.store(0, Ordering::Relaxed);
        let mut places = 0;
        for leaf in &mut self.leaves {
            leaf.advance()?;
            places += leaf.places;
            self.shared.charge_values(leaf.places)?;
            if places > MAX_VALUES as usize {
                return Err(DataError::TooLarge("preview-data-reason-values"));
            }
        }
        let node = self.node;
        match self.write(node, false, out) {
            Ok(()) => Ok(()),
            Err(Stop::Full) => {
                out.truncate(out.floor_char_boundary(MAX_NESTED));
                out.push('…');
                Ok(())
            }
            Err(Stop::Broken) => Err(Broken::Wrong.into()),
        }
    }

    /// The first of `leaves`; none in a group without any, which is allowed.
    fn leaf(&mut self, leaves: &Range<usize>) -> Option<&mut Leaf> {
        if leaves.is_empty() {
            None
        } else {
            self.leaves.get_mut(leaves.start - self.first)
        }
    }

    /// Whether something is there from level `definition` on. Where not,
    /// each of the leaves has one place that says so, which is passed.
    fn there(&mut self, definition: i16, leaves: &Range<usize>) -> Result<bool, Stop> {
        let Some(leaf) = self.leaf(leaves) else {
            return Ok(false);
        };
        let there = leaf.definition()? >= definition;
        if !there {
            let first = self.first;
            for leaf in leaves.clone() {
                self.leaves.get_mut(leaf - first).ok_or(Stop::Broken)?.place += 1;
            }
        }
        Ok(there)
    }

    /// Whether the next place goes on with the list at level `repetition`.
    fn goes_on(&mut self, repetition: i16, leaves: &Range<usize>) -> bool {
        self.leaf(leaves).is_some_and(|leaf| {
            leaf.place < leaf.places && leaf.repetitions.get(leaf.place) == Some(&repetition)
        })
    }

    fn write(&mut self, node: &Node, nested: bool, out: &mut String) -> Result<(), Stop> {
        match node {
            Node::Leaf { leaf, meaning } => {
                let leaf = self.leaves.get_mut(leaf - self.first).ok_or(Stop::Broken)?;
                let value = leaf.values.get(leaf.value).ok_or(Stop::Broken)?;
                meaning.write(value, nested, out);
                leaf.value += 1;
                leaf.place += 1;
            }
            Node::Optional {
                definition,
                leaves,
                inner,
            } => {
                if self.there(*definition, leaves)? {
                    self.write(inner, nested, out)?;
                } else {
                    out.push_str(if nested { "null" } else { "NULL" });
                }
            }
            Node::List {
                definition,
                repetition,
                leaves,
                item,
            } => {
                out.push('[');
                let mut more = self.there(*definition, leaves)?;
                while more {
                    self.write(item, true, out)?;
                    more = self.goes_on(*repetition, leaves);
                    if more {
                        out.push_str(", ");
                    }
                }
                out.push(']');
            }
            Node::Map {
                definition,
                repetition,
                leaves,
                key,
                value,
            } => {
                out.push('{');
                let mut more = self.there(*definition, leaves)?;
                while more {
                    self.write(key, true, out)?;
                    if let Some(value) = value {
                        out.push_str(": ");
                        self.write(value, true, out)?;
                    }
                    more = self.goes_on(*repetition, leaves);
                    if more {
                        out.push_str(", ");
                    }
                }
                out.push('}');
            }
            Node::Group(fields) => {
                out.push('{');
                for (index, (name, node)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    write_quoted(name, out);
                    out.push_str(": ");
                    self.write(node, true, out)?;
                }
                out.push('}');
            }
        }
        if (nested || !matches!(node, Node::Leaf { .. } | Node::Optional { .. }))
            && out.len() > MAX_NESTED
        {
            return Err(Stop::Full);
        }
        Ok(())
    }
}
