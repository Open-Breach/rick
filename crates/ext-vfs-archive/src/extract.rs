//! Unpacking a whole archive to disk in one pass: what the Extract actions
//! of `ext-action-compress` run.
//!
//! Reading an archive entry by entry through the provider's `open_read`
//! scans a tar or a solid 7z block from its start for every entry; this
//! pass reads each format the way it is laid out, once, and asks the caller
//! before every entry where it goes ([`Target`]), so the caller decides
//! about existing names, reports progress and stops when cancelled.
//!
//! Nothing is written outside the target folder. Paths are normalised and
//! an entry whose path climbs out of the folder is refused. The links on
//! the way to an entry are followed as they are on disk
//! ([`resolve_below`]) before it is written: through one that stays in the
//! folder the entry lands where the link leads, and an entry behind one
//! that leaves it is left out and listed in the result ([`Skipped`]). The
//! link itself is kept, wherever it points. A link that was in the folder
//! before is the user's own and is followed, unless the archive has a link
//! of the same name or an extraction of this session made it. A hard link
//! is made only to an entry this extraction wrote.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use ext::platform::fs::{Below, RawKind, resolve_below};
use types::{EntryKind, Error};

use crate::format::{Codec, Format};
use crate::index::{Item, normalize};
use crate::{ext_error, io_error};

/// One entry about to be unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracting {
    /// The path inside the archive, normalised.
    pub path: Vec<u8>,
    /// File, folder or link.
    pub kind: EntryKind,
    /// The size in bytes, for a file whose format records it.
    pub size: Option<u64>,
    /// The modification time the archive records.
    pub modified: Option<SystemTime>,
    /// The Unix permission bits the archive records.
    pub mode: Option<u32>,
}

/// Where an entry goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Write it here, replacing whatever is there.
    Write(PathBuf),
    /// Leave it out.
    Skip,
}

/// Decides where an entry goes; an error stops the extraction.
pub type Decide<'a> = dyn FnMut(&Extracting) -> Result<Target, Error> + 'a;

/// An entry that was left out because of where it leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The path inside the archive, normalised.
    pub path: Vec<u8>,
    /// Why.
    pub why: Why,
}

/// Why an entry was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A link on the way to it leads out of the target folder.
    Outside,
    /// It is a hard link to something this extraction did not write.
    HardLink,
}

/// Unpacks the archive at `archive`, of `format`, into the folder `into`,
/// asking `decide` for every entry in the archive's own order, and answers
/// what it left out itself. The paths `decide` returns are below `into`.
///
/// # Errors
///
/// Whatever `decide` returns; `Unsupported` for an entry whose path climbs
/// out of its folder; the I/O or library error otherwise. Entries written
/// before an error stay.
pub fn extract(
    archive: &Path,
    format: Format,
    into: &Path,
    decide: &mut Decide<'_>,
) -> Result<Vec<Skipped>, Error> {
    let mut place = Place {
        into,
        decide,
        folders: HashMap::new(),
        skipped: Vec::new(),
    };
    match format {
        Format::Zip => extract_zip(archive, &mut place),
        Format::Tar(codec) => extract_tar(archive, codec, &mut place),
        Format::SevenZ => extract_7z(archive, &mut place),
        Format::Rar => extract_rar(archive, &mut place),
        Format::Image => {
            extract_by_item(&crate::image::index(archive)?, &mut place, |inner, sink| {
                crate::image::copy_out(archive, inner, sink)
            })
        }
        Format::Disk(image) => {
            let resolver = crate::library::Resolver::shared();
            extract_by_item(
                &crate::diskimage::index(&resolver, archive, image)?,
                &mut place,
                |inner, sink| crate::diskimage::copy_out(&resolver, archive, image, inner, sink),
            )
        }
        Format::Single(codec) => {
            let items = crate::single::index(archive, codec);
            extract_by_item(&items, &mut place, |inner, sink| {
                crate::single::copy_out(archive, codec, inner, sink)
            })
        }
    }?;
    Ok(place.skipped)
}

/// The links the extractions of this session made, by the identity of the
/// link and with its target: not the user's own, so no entry is written
/// through one that leaves the folder, also not from the next archive.
static MADE: Mutex<BTreeMap<u128, PathBuf>> = Mutex::new(BTreeMap::new());

/// The link at `at` as [`MADE`] keeps it.
fn link_at(at: &Path) -> io::Result<(u128, PathBuf)> {
    Ok((ext::platform::fs::stat(at)?.id, std::fs::read_link(at)?))
}

/// Notes that the link at `at`, if one is there, is an archive's.
fn note_link(at: &Path) {
    if let Ok((id, target)) = link_at(at) {
        // Plain data; a panic elsewhere leaves it usable.
        MADE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, target);
    }
}

/// Whether the link at `at` is the user's own.
fn is_users(at: &Path) -> bool {
    link_at(at).is_ok_and(|(id, target)| {
        MADE.lock().unwrap_or_else(PoisonError::into_inner).get(&id) != Some(&target)
    })
}

/// Where the entries of one extraction go.
struct Place<'a, 'd> {
    into: &'a Path,
    decide: &'a mut Decide<'d>,
    /// The folders looked at since the last link was made, as named below
    /// `into`, with where they really are.
    folders: HashMap<PathBuf, PathBuf>,
    skipped: Vec<Skipped>,
}

impl Place<'_, '_> {
    /// Asks where the entry goes and answers its place on disk, written
    /// without the links that lead there; `None` when it is left out.
    fn of(&mut self, extracting: &Extracting) -> Result<Option<PathBuf>, Error> {
        Ok(self.named(extracting)?.map(|(place, _)| place))
    }

    /// [`of`](Self::of) with the path below the target folder the entry was
    /// given.
    fn named(&mut self, extracting: &Extracting) -> Result<Option<(PathBuf, PathBuf)>, Error> {
        let path = checked(&extracting.path)?;
        let Some(place) = self.real(&path)? else {
            self.skip(extracting, Why::Outside);
            return Ok(None);
        };
        if matches!(extracting.kind, EntryKind::Symlink { .. }) {
            // The archive says itself that this is a link of its own, as
            // when it is extracted once more.
            note_link(&place);
            self.folders.clear();
        }
        let Target::Write(target) = (self.decide)(extracting)? else {
            return Ok(None);
        };
        let rel = target.strip_prefix(self.into).map_err(|_| leaves())?;
        let place = if rel == path {
            Some(place)
        } else {
            self.real(rel)?
        };
        if place.is_none() {
            self.skip(extracting, Why::Outside);
        }
        Ok(place.map(|place| (place, rel.to_path_buf())))
    }

    /// Where the path `rel` below the target folder is on disk, a link at
    /// its end not followed; `None` when a link on the way leads out.
    fn real(&mut self, rel: &Path) -> Result<Option<PathBuf>, Error> {
        let (Some(parent), Some(name)) = (rel.parent(), rel.file_name()) else {
            return Err(leaves());
        };
        if let Some(folder) = self.folders.get(parent) {
            return Ok(Some(folder.join(name)));
        }
        match resolve_below(self.into, parent, &mut is_users).map_err(Error::from_io)? {
            Below::Inside(folder) => {
                let place = folder.join(name);
                self.folders.insert(parent.to_path_buf(), folder);
                Ok(Some(place))
            }
            Below::Outside(link) => {
                tracing::warn!(entry = %rel.display(), link = %link.display(), "a link leads out");
                Ok(None)
            }
        }
    }

    /// Makes way for a file or a link at `place`: its folder is there, and
    /// what has its name is not.
    fn prepare(&mut self, place: &Path) -> Result<(), Error> {
        if let Some(parent) = place.parent() {
            std::fs::create_dir_all(parent).map_err(Error::from_io)?;
        }
        match std::fs::symlink_metadata(place) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(place).map_err(Error::from_io),
            Ok(meta) => self.remove(place, &meta),
            Err(_) => Ok(()),
        }
    }

    /// Removes a file, or a link and not what it leads to.
    fn remove(&mut self, place: &Path, meta: &Metadata) -> Result<(), Error> {
        self.folders.clear();
        match std::fs::remove_file(place) {
            // Windows removes a link to a folder as a folder.
            Err(_) if meta.is_symlink() && std::fs::remove_dir(place).is_ok() => Ok(()),
            result => result.map_err(Error::from_io),
        }
    }

    fn make_dir(&mut self, place: &Path) -> Result<(), Error> {
        if let Ok(meta) = std::fs::symlink_metadata(place)
            && !meta.is_dir()
        {
            self.remove(place, &meta)?;
        }
        std::fs::create_dir_all(place).map_err(Error::from_io)
    }

    fn write_from(
        &mut self,
        reader: &mut dyn Read,
        place: &Path,
        extracting: &Extracting,
    ) -> Result<(), Error> {
        self.prepare(place)?;
        let mut file = File::create_new(place).map_err(Error::from_io)?;
        io::copy(reader, &mut file).map_err(io_error)?;
        file.flush().map_err(io_error)?;
        drop(file);
        finish(place, extracting);
        Ok(())
    }

    /// Makes the symbolic link at `place` with `make`.
    fn link(
        &mut self,
        place: &Path,
        make: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), Error> {
        self.prepare(place)?;
        make(place).map_err(io_error)?;
        note_link(place);
        self.folders.clear();
        Ok(())
    }

    /// Gives the entry this extraction wrote at `source`, below the target
    /// folder, the second name `place`, or copies it where the file system
    /// has no hard links. `false` when it is not there any more, and the
    /// hard link is left out.
    fn hard_link(
        &mut self,
        source: &Path,
        place: &Path,
        extracting: &Extracting,
    ) -> Result<bool, Error> {
        // As it is now: a later entry may have replaced it, or a folder
        // above it.
        let found = self.real(source)?.and_then(|source| {
            let entry = ext::platform::fs::stat(&source).ok()?;
            Some((source, entry))
        });
        let Some((source, entry)) = found else {
            self.skip(extracting, Why::HardLink);
            return Ok(false);
        };
        if ext::platform::fs::stat(place).is_ok_and(|there| there.id == entry.id) {
            // It has both names already.
            return Ok(true);
        }
        match entry.kind {
            RawKind::File => {
                self.prepare(place)?;
                if let Err(error) = std::fs::hard_link(&source, place) {
                    tracing::debug!(%error, at = %place.display(), "copied, not linked");
                    ext::platform::fs::copy_file(&source, place, false, &mut |_, _| true)
                        .map_err(Error::from_io)?;
                }
            }
            // A second name of a link is the same link once more.
            RawKind::Symlink => {
                let target = std::fs::read_link(&source).map_err(Error::from_io)?;
                self.link(place, |at| ext::platform::fs::symlink(&target, at))?;
            }
            RawKind::Dir | RawKind::Other => {
                self.skip(extracting, Why::HardLink);
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn skip(&mut self, extracting: &Extracting, why: Why) {
        self.skipped.push(Skipped {
            path: extracting.path.clone(),
            why,
        });
    }
}

fn leaves() -> Error {
    Error::Unsupported("an entry's path leaves the folder it is extracted to")
}

/// The path of an entry below the target folder: nothing but plain names,
/// so no `..` and on Windows no drive.
fn checked(path: &[u8]) -> Result<PathBuf, Error> {
    let path = PathBuf::from(String::from_utf8_lossy(path).into_owned());
    // Windows drops the spaces at the end of a name.
    let climbs = |name: &str| name.trim_end_matches(' ') == "..";
    let plain = path.components().all(|component| {
        matches!(component, Component::Normal(name) if !name.to_str().is_some_and(climbs))
    });
    if plain && !path.as_os_str().is_empty() {
        Ok(path)
    } else {
        Err(leaves())
    }
}

/// Applies the recorded time and mode to a written entry.
fn finish(target: &Path, extracting: &Extracting) {
    if let Some(modified) = extracting.modified
        && let Ok(file) = File::options().write(true).open(target)
    {
        let _ = file.set_modified(modified);
    }
    if let Some(mode) = extracting.mode
        && extracting.kind == EntryKind::File
    {
        let _ = ext::platform::fs::set_unix_mode(target, mode);
    }
}

fn extract_zip(archive: &Path, place: &mut Place<'_, '_>) -> Result<(), Error> {
    let file = File::open(archive).map_err(Error::from_io)?;
    let mut zip = zip::ZipArchive::new(file).map_err(ext_error)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(ext_error)?;
        let path = normalize(entry.name_raw());
        if path.is_empty() {
            continue;
        }
        let kind = if entry.is_dir() {
            EntryKind::Dir
        } else if entry.is_symlink() {
            EntryKind::Symlink {
                target: types::VPath::new(),
                broken: false,
            }
        } else {
            EntryKind::File
        };
        let extracting = Extracting {
            path,
            size: (kind == EntryKind::File).then(|| entry.size()),
            modified: crate::zipfmt::time_of(entry.last_modified()),
            mode: entry.unix_mode(),
            kind: kind.clone(),
        };
        let Some(target) = place.of(&extracting)? else {
            continue;
        };
        match kind {
            EntryKind::Dir => place.make_dir(&target)?,
            EntryKind::Symlink { .. } => {
                let mut link = Vec::new();
                entry.read_to_end(&mut link).map_err(io_error)?;
                let link = PathBuf::from(String::from_utf8_lossy(&link).into_owned());
                place.link(&target, |at| ext::platform::fs::symlink(&link, at))?;
            }
            _ => place.write_from(&mut entry, &target, &extracting)?,
        }
    }
    Ok(())
}

fn extract_tar(
    archive: &Path,
    codec: Option<Codec>,
    place: &mut Place<'_, '_>,
) -> Result<(), Error> {
    let mut tar = tar::Archive::new(crate::tarfmt::stream(archive, codec)?);
    tar.set_preserve_mtime(true);
    tar.set_preserve_permissions(true);
    // The files and links written, by their path in the archive: what a hard
    // link may name.
    let mut written: HashMap<Vec<u8>, PathBuf> = HashMap::new();
    for entry in tar.entries().map_err(io_error)? {
        let mut entry = entry.map_err(io_error)?;
        let path = normalize(&entry.path_bytes());
        if path.is_empty() {
            continue;
        }
        let header = entry.header();
        let recorded = header.entry_type();
        let kind = if recorded.is_dir() {
            EntryKind::Dir
        } else if recorded.is_symlink() {
            EntryKind::Symlink {
                target: entry
                    .link_name_bytes()
                    .map_or_default(|b| types::VPath::from_bytes(b.into_owned())),
                broken: false,
            }
        } else if recorded.is_file() || recorded.is_hard_link() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let extracting = Extracting {
            path,
            size: recorded.is_file().then(|| entry.size()),
            modified: header.mtime().ok().and_then(crate::index::unix_time),
            mode: header.mode().ok(),
            kind: kind.clone(),
        };
        let source = if recorded.is_hard_link() {
            let source = entry
                .link_name_bytes()
                .and_then(|name| written.get(&normalize(&name)).cloned());
            if source.is_none() {
                place.skip(&extracting, Why::HardLink);
                continue;
            }
            source
        } else {
            None
        };
        let Some((target, rel)) = place.named(&extracting)? else {
            continue;
        };
        // The tar crate writes files and links with their recorded mode and
        // time.
        match kind {
            EntryKind::Dir => place.make_dir(&target)?,
            EntryKind::Other => {}
            EntryKind::Symlink { .. } => {
                place.link(&target, |at| entry.unpack(at).map(drop))?;
                written.insert(extracting.path, rel);
            }
            EntryKind::File => {
                if let Some(source) = source {
                    if !place.hard_link(&source, &target, &extracting)? {
                        continue;
                    }
                } else {
                    place.prepare(&target)?;
                    entry.unpack(&target).map_err(io_error)?;
                }
                written.insert(extracting.path, rel);
            }
        }
    }
    Ok(())
}

fn extract_7z(archive: &Path, place: &mut Place<'_, '_>) -> Result<(), Error> {
    let mut reader = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
        .map_err(ext_error)?;
    let mut failure: Option<Error> = None;
    reader
        .for_each_entries(|entry, data| {
            let path = normalize(entry.name().as_bytes());
            if path.is_empty() || entry.is_anti_item {
                return Ok(true);
            }
            let outcome = (|| -> Result<(), Error> {
                let kind = if entry.is_directory {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                };
                let extracting = Extracting {
                    path,
                    size: (!entry.is_directory).then_some(entry.size),
                    modified: entry
                        .has_last_modified_date
                        .then(|| SystemTime::from(entry.last_modified_date)),
                    mode: None,
                    kind: kind.clone(),
                };
                let Some(target) = place.of(&extracting)? else {
                    return Ok(());
                };
                if kind == EntryKind::Dir {
                    place.make_dir(&target)
                } else {
                    place.write_from(data, &target, &extracting)
                }
            })();
            match outcome {
                Ok(()) => Ok(true),
                Err(error) => {
                    failure = Some(error);
                    Ok(false)
                }
            }
        })
        .map_err(ext_error)?;
    failure.map_or(Ok(()), Err)
}

fn extract_rar(archive: &Path, place: &mut Place<'_, '_>) -> Result<(), Error> {
    let mut rar = unrar::Archive::new(archive)
        .open_for_processing()
        .map_err(ext_error)?;
    while let Some(before) = rar.read_header().map_err(ext_error)? {
        let header = before.entry();
        let path = normalize(header.filename.to_string_lossy().as_bytes());
        if path.is_empty() {
            rar = before.skip().map_err(ext_error)?;
            continue;
        }
        let is_dir = header.is_directory();
        let extracting = Extracting {
            path,
            kind: if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            size: (!is_dir).then_some(header.unpacked_size),
            modified: crate::rar::dos_time(header.file_time),
            mode: None,
        };
        let Some(target) = place.of(&extracting)? else {
            rar = before.skip().map_err(ext_error)?;
            continue;
        };
        if is_dir {
            place.make_dir(&target)?;
            rar = before.skip().map_err(ext_error)?;
        } else {
            place.prepare(&target)?;
            let (data, rest) = before.read().map_err(ext_error)?;
            let mut file = File::create_new(&target).map_err(Error::from_io)?;
            file.write_all(&data).map_err(io_error)?;
            drop(file);
            finish(&target, &extracting);
            rar = rest;
        }
    }
    Ok(())
}

/// Formats with random access and an index: each item is copied out on
/// its own.
fn extract_by_item(
    items: &[Item],
    place: &mut Place<'_, '_>,
    mut copy_out: impl FnMut(&[u8], &mut dyn Write) -> Result<(), Error>,
) -> Result<(), Error> {
    for item in items {
        let extracting = Extracting {
            path: item.path.clone(),
            kind: item.kind.clone(),
            size: item.size,
            modified: item.modified,
            mode: item.mode,
        };
        let Some(target) = place.of(&extracting)? else {
            continue;
        };
        if item.kind == EntryKind::Dir {
            place.make_dir(&target)?;
            continue;
        }
        place.prepare(&target)?;
        let mut file = File::create_new(&target).map_err(Error::from_io)?;
        copy_out(&item.path, &mut file)?;
        file.flush().map_err(io_error)?;
        drop(file);
        finish(&target, &extracting);
    }
    Ok(())
}
