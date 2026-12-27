//! The little of Thrift's compact protocol that is read here: the header of
//! a page, and a look over the footer before the `parquet` crate gets it.
//!
//! The crate follows the schema by recursion as deep as the file says and
//! makes room for as many row groups as the file claims, so a small file
//! could end the whole program. [`check_footer`] refuses such a file.

use parquet::basic::Encoding;

use crate::error::DataError;

/// The deepest the columns of a table may nest.
const MAX_DEPTH: usize = 64;

/// The longest list: elements of the schema, row groups, columns of one,
/// notes of the writer.
const MAX_LIST: u64 = 200_000;

/// How long the paths to all columns are at most, together. Each has the
/// names of all groups it lies in, so a few long names make many long paths.
const MAX_PATHS: usize = 32 * 1024 * 1024;

/// How deep the values of the protocol may nest that are only passed over.
const MAX_SKIP: usize = 32;

/// The types of the protocol, as a field and as an element of a list.
const LIST: u8 = 9;
const SET: u8 = 10;
const MAP: u8 = 11;
const STRUCT: u8 = 12;

/// The bytes end within a value, or are none of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Broken {
    /// More bytes might help.
    Short,
    /// They would not.
    Wrong,
}

impl From<Broken> for DataError {
    fn from(_: Broken) -> Self {
        Self::Damaged(ext::t!("preview-data-reason-structure"))
    }
}

type Read<T> = Result<T, Broken>;

/// Reads values from the start of a slice.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Read<u8> {
        let byte = *self.bytes.get(self.at).ok_or(Broken::Short)?;
        self.at += 1;
        Ok(byte)
    }

    fn pass(&mut self, count: u64) -> Read<()> {
        let count = usize::try_from(count).map_err(|_| Broken::Wrong)?;
        let end = self.at.checked_add(count).ok_or(Broken::Wrong)?;
        if end > self.bytes.len() {
            return Err(Broken::Short);
        }
        self.at = end;
        Ok(())
    }

    fn varint(&mut self) -> Read<u64> {
        varint(self.bytes, &mut self.at)
    }

    fn int(&mut self) -> Read<i32> {
        let value = self.varint()?;
        let half = i64::try_from(value >> 1).unwrap_or(i64::MAX);
        let value = if value & 1 == 0 { half } else { -half - 1 };
        i32::try_from(value).map_err(|_| Broken::Wrong)
    }

    /// The type and the length of a list.
    fn list(&mut self) -> Read<(u8, u64)> {
        let head = self.byte()?;
        let count = match head >> 4 {
            15 => self.varint()?,
            count => u64::from(count),
        };
        Ok((head & 15, count))
    }

    /// Reads a struct: `field` gets the number and the type of each field
    /// and answers whether it read the value; what it did not is passed over.
    fn fields(
        &mut self,
        depth: usize,
        mut field: impl FnMut(&mut Self, i32, u8) -> Read<bool>,
    ) -> Read<()> {
        let mut id = 0i32;
        loop {
            let head = self.byte()?;
            if head == 0 {
                return Ok(());
            }
            id = match head >> 4 {
                0 => self.int()?,
                more => id.checked_add(i32::from(more)).ok_or(Broken::Wrong)?,
            };
            let kind = head & 15;
            if !field(self, id, kind)? {
                self.skip(kind, false, depth)?;
            }
        }
    }

    /// Passes over a value. A truth value lies in the type of its field, but
    /// takes a byte in a list.
    fn skip(&mut self, kind: u8, listed: bool, depth: usize) -> Read<()> {
        if depth == 0 {
            return Err(Broken::Wrong);
        }
        match kind {
            1 | 2 => self.pass(u64::from(listed)),
            3 => self.pass(1),
            4..=6 => self.varint().map(|_| ()),
            7 => self.pass(8),
            8 => {
                let length = self.varint()?;
                self.pass(length)
            }
            LIST | SET => {
                let (kind, count) = self.list()?;
                // Texts, lists and structs: the crate makes room for all of
                // them at once. For the smaller ones it is little.
                if kind >= 8 && count > MAX_LIST {
                    return Err(Broken::Wrong);
                }
                (0..count).try_for_each(|_| self.skip(kind, true, depth - 1))
            }
            MAP => {
                let count = self.varint()?;
                let kinds = if count == 0 { 0 } else { self.byte()? };
                (0..count).try_for_each(|_| {
                    self.skip(kinds >> 4, true, depth - 1)?;
                    self.skip(kinds & 15, true, depth - 1)
                })
            }
            STRUCT => self.fields(depth - 1, |_, _, _| Ok(false)),
            13 => self.pass(16),
            _ => Err(Broken::Wrong),
        }
    }
}

/// A number in groups of seven bits, from `at` on.
pub(crate) fn varint(bytes: &[u8], at: &mut usize) -> Read<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at).ok_or(Broken::Short)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(Broken::Wrong)
}

/// Looks over the footer of a Parquet file: whether it is whole, no deeper
/// and no longer than the crate can take. Says whether some columns are
/// encrypted.
pub(crate) fn check_footer(footer: &[u8]) -> Result<bool, DataError> {
    let mut reader = Reader {
        bytes: footer,
        at: 0,
    };
    let (mut long, mut deep, mut encrypted) = (false, false, false);
    let read = reader.fields(MAX_SKIP, |reader, id, kind| {
        encrypted |= id == 8 && kind == STRUCT;
        if kind != LIST {
            return Ok(false);
        }
        let start = reader.at;
        let (_, count) = reader.list()?;
        if count > MAX_LIST {
            long = true;
            return Err(Broken::Wrong);
        }
        if id != 2 {
            reader.at = start;
            return Ok(false);
        }
        // The schema: a tree in the order it is walked, with the number of
        // children on every node. `open` has what is still to come on each
        // level, and how long the path to it is.
        let mut open: Vec<(i32, usize)> = Vec::new();
        let mut paths = 0;
        for _ in 0..count {
            let (mut children, mut path) = (0, open.last().map_or(0, |(_, path)| *path));
            reader.fields(MAX_SKIP, |reader, id, kind| {
                match (id, kind) {
                    (5, 5) => children = reader.int()?,
                    (4, 8) => {
                        let start = reader.at;
                        reader.skip(kind, false, 1)?;
                        path += reader.at - start;
                    }
                    _ => return Ok(false),
                }
                Ok(true)
            })?;
            if children > 0 {
                open.push((children, path));
                if open.len() > MAX_DEPTH {
                    deep = true;
                    return Err(Broken::Wrong);
                }
            } else {
                paths += path;
                if paths > MAX_PATHS {
                    long = true;
                    return Err(Broken::Wrong);
                }
                while let Some((left, _)) = open.last_mut() {
                    *left -= 1;
                    if *left > 0 {
                        break;
                    }
                    open.pop();
                }
            }
        }
        Ok(true)
    });
    match read {
        Err(_) if long => Err(DataError::TooLarge("preview-data-reason-lists")),
        Err(_) if deep => Err(DataError::TooLarge("preview-data-reason-depth")),
        Err(broken) => Err(broken.into()),
        Ok(()) => Ok(encrypted),
    }
}

/// What a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    Dictionary,
    /// A page of version 1, with how its levels are encoded.
    Data {
        definition: Encoding,
        repetition: Encoding,
    },
    /// A page of version 2, with how many bytes its levels take and whether
    /// its values are compressed.
    DataV2 {
        nulls: u32,
        rows: u32,
        definition: u32,
        repetition: u32,
        compressed: bool,
    },
    /// An index, which has no values.
    Other,
}

/// The header of a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageHeader {
    pub(crate) kind: PageKind,
    /// How many bytes the page takes in the file, and unpacked.
    pub(crate) packed: usize,
    pub(crate) unpacked: usize,
    pub(crate) values: u32,
    pub(crate) encoding: Encoding,
    /// How many bytes the header itself takes.
    pub(crate) length: usize,
}

fn encoding(value: i32) -> Read<Encoding> {
    Encoding::VARIANTS
        .iter()
        .copied()
        .find(|encoding| *encoding as i32 == value)
        .ok_or(Broken::Wrong)
}

/// Reads the header of a page from the start of `bytes`.
pub(crate) fn page_header(bytes: &[u8]) -> Read<PageHeader> {
    let mut reader = Reader { bytes, at: 0 };
    let mut sizes = [None; 3];
    // The fields of the header of its kind: whole numbers, and one truth
    // value, which holds where it is not said.
    let mut numbers = [None; 8];
    let (mut inner, mut compressed) = (0, true);
    reader.fields(MAX_SKIP, |reader, id, kind| match (id, kind) {
        (1..=3, 5) => {
            sizes[usize::try_from(id - 1).unwrap_or_default()] = Some(reader.int()?);
            Ok(true)
        }
        (5 | 7 | 8, STRUCT) => {
            inner = id;
            reader.fields(MAX_SKIP, |reader, id, kind| match (id, kind) {
                (1..=6, 5) => {
                    numbers[usize::try_from(id).unwrap_or_default()] = Some(reader.int()?);
                    Ok(true)
                }
                (7, 1 | 2) => {
                    compressed = kind == 1;
                    Ok(true)
                }
                _ => Ok(false),
            })?;
            Ok(true)
        }
        _ => Ok(false),
    })?;
    let size = |index: usize| -> Read<usize> {
        usize::try_from(sizes[index].ok_or(Broken::Wrong)?).map_err(|_| Broken::Wrong)
    };
    let number = |id: usize| numbers[id].ok_or(Broken::Wrong);
    let count = |id: usize| u32::try_from(number(id)?).map_err(|_| Broken::Wrong);
    let (kind, values, coding) = match (sizes[0].ok_or(Broken::Wrong)?, inner) {
        (0, 5) => {
            let kind = PageKind::Data {
                definition: encoding(number(3)?)?,
                repetition: encoding(number(4)?)?,
            };
            (kind, count(1)?, encoding(number(2)?)?)
        }
        (2, 7) => (PageKind::Dictionary, count(1)?, encoding(number(2)?)?),
        (3, 8) => {
            let kind = PageKind::DataV2 {
                nulls: count(2)?,
                rows: count(3)?,
                definition: count(5)?,
                repetition: count(6)?,
                compressed,
            };
            (kind, count(1)?, encoding(number(4)?)?)
        }
        (0 | 2 | 3, _) => return Err(Broken::Wrong),
        _ => (PageKind::Other, 0, Encoding::PLAIN),
    };
    Ok(PageHeader {
        kind,
        packed: size(2)?,
        unpacked: size(1)?,
        values,
        encoding: coding,
        length: reader.at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A footer of nothing but a schema: `children` by element.
    fn schema(children: &[i32]) -> Vec<u8> {
        let mut footer = vec![0x29, 0xfc];
        let mut count = children.len();
        while count > 0x7f {
            footer.push(u8::try_from(count & 0x7f).unwrap_or_default() | 0x80);
            count >>= 7;
        }
        footer.push(u8::try_from(count).unwrap_or_default());
        for children in children {
            footer.extend([0x55, u8::try_from(children * 2).unwrap_or_default(), 0]);
        }
        footer.push(0);
        footer
    }

    #[test]
    fn a_schema_that_nests_without_end_is_refused() {
        assert!(matches!(check_footer(&schema(&[1; 60])), Ok(false)));
        assert!(matches!(
            check_footer(&schema(&vec![1; 100_000])),
            Err(DataError::TooLarge("preview-data-reason-depth"))
        ));
        // Wide is no trouble: a thousand groups of two, side by side.
        let mut wide = vec![60];
        (0..60).for_each(|_| wide.extend([2, 0, 0]));
        assert!(matches!(check_footer(&schema(&wide)), Ok(false)));
    }

    #[test]
    fn long_names_of_groups_with_many_columns_are_refused() {
        // A group with a name of 100,000 letters and 60 columns in it, and
        // as many such groups.
        let mut footer = vec![0x29, 0xfc, 0xcd, 0x1c];
        footer.extend([0x55, 120, 0]);
        for _ in 0..60 {
            footer.extend([0x48, 0xa0, 0x8d, 0x06]);
            footer.extend(vec![b'n'; 100_000]);
            footer.extend([0x15, 120, 0]);
            footer.extend([0; 60]);
        }
        footer.push(0);
        assert!(matches!(
            check_footer(&footer),
            Err(DataError::TooLarge("preview-data-reason-lists"))
        ));
    }

    #[test]
    fn a_list_that_claims_too_much_is_refused() {
        // Row groups: four billion of them, in a dozen bytes.
        let claims = [0x49, 0xfc, 0xff, 0xff, 0xff, 0xff, 0x0f, 0];
        assert!(matches!(
            check_footer(&claims),
            Err(DataError::TooLarge("preview-data-reason-lists"))
        ));
        assert!(matches!(
            check_footer(&claims[..4]),
            Err(DataError::Damaged(_))
        ));
    }

    #[test]
    fn a_page_header_is_read_and_its_end_known() {
        // DATA_PAGE, 24 unpacked, 20 packed, 3 values PLAIN, levels RLE.
        let bytes = [
            0x15, 0, 0x15, 48, 0x15, 40, 0x2c, 0x15, 6, 0x15, 0, 0x15, 6, 0x15, 6, 0, 0, 0xee,
        ];
        let header = page_header(&bytes);
        assert_eq!(
            header,
            Ok(PageHeader {
                kind: PageKind::Data {
                    definition: Encoding::RLE,
                    repetition: Encoding::RLE
                },
                packed: 20,
                unpacked: 24,
                values: 3,
                encoding: Encoding::PLAIN,
                length: 17,
            })
        );
        for end in 0..17 {
            assert_eq!(page_header(&bytes[..end]), Err(Broken::Short));
        }
        // A size below zero.
        assert_eq!(
            page_header(&[0x15, 0, 0x15, 1, 0x15, 40, 0]),
            Err(Broken::Wrong)
        );
    }
}
