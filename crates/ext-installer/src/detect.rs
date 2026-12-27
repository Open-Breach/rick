//! Detection: the archive's index and the heads of its candidate files,
//! read together in one streaming pass, answer the spec's five questions
//! (source or prebuilt, main executable, GUI or CLI, icon, name and
//! version) and fill the install form with defaults. Headers and text
//! only; nothing from the archive runs.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use types::{CancelToken, Error};

use crate::appimage;
use crate::archive::{self, Format, Index, Item, OnProgress};
use crate::desktop::{self, DesktopEntry};
use crate::elf::{self, Elf};
use crate::record::Kind;

/// How much of an ELF candidate is read for its dynamic section.
const ELF_HEAD: u64 = 1 << 20;
/// How much of a text or icon file is read.
const TEXT_MAX: u64 = 1 << 20;
/// An icon file up to this size is kept whole, for the dialogue's header.
const ICON_MAX: u64 = 256 << 10;
/// What the scan keeps of an icon file: the raster's size and, for a
/// small file, its bytes.
pub(crate) type IconHead = (Option<(u32, u32)>, Option<Arc<Vec<u8>>>);

/// Top-level files that mean a source tree.
const SOURCE_MARKERS: [&str; 11] = [
    "configure",
    "configure.ac",
    "autogen.sh",
    "Makefile",
    "CMakeLists.txt",
    "Cargo.toml",
    "meson.build",
    "setup.py",
    "pyproject.toml",
    "build.gradle",
    "go.mod",
];

/// Libraries a GUI program links against; a `DT_NEEDED` entry starting
/// with one of these means GUI.
const GUI_LIBRARIES: [&str; 13] = [
    "libX11",
    "libxcb",
    "libwayland-client",
    "libgtk",
    "libgdk",
    "libQt",
    "libSDL",
    "libGL.",
    "libGLX",
    "libEGL",
    "libglfw",
    "libgio",
    "libatk",
];

/// A top-level script an archive asks the user to run; never run by Rick.
const INSTALL_SCRIPTS: [&str; 6] = [
    "install.sh",
    "install",
    "INSTALL.sh",
    "setup.sh",
    "postinst",
    "uninstall.sh",
];

/// The categories the form offers.
pub const CATEGORIES: [&str; 11] = [
    "Utility",
    "Development",
    "Network",
    "Office",
    "Graphics",
    "AudioVideo",
    "Game",
    "Education",
    "Science",
    "Settings",
    "System",
];

/// An executable found in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Its path relative to the version folder.
    pub rel: String,
    /// What its header says.
    pub elf: Elf,
}

impl Candidate {
    /// The file name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or(&self.rel)
    }

    /// Whether it sits at the top level or in `bin/`.
    #[must_use]
    pub fn is_prominent(&self) -> bool {
        !self.rel.contains('/')
            || self
                .rel
                .strip_prefix("bin/")
                .is_some_and(|r| !r.contains('/'))
    }
}

/// An icon file found in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconFile {
    /// Its path relative to the version folder.
    pub rel: String,
    /// `svg` or `png`.
    pub ext: String,
    /// The raster's width and height from its header, if read.
    pub size: Option<(u32, u32)>,
    /// Its file size.
    pub bytes: u64,
    /// The file's bytes when it is small enough to show in the dialogue's
    /// header (see `ICON_MAX`).
    pub data: Option<Arc<Vec<u8>>>,
}

impl IconFile {
    /// The file name without its extension.
    #[must_use]
    pub fn stem(&self) -> &str {
        let name = self.rel.rsplit('/').next().unwrap_or(&self.rel);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    }

    /// The hicolor size folder the icon goes to: `scalable` for SVG, the
    /// raster's own size (`512x512`) otherwise; `48x48` when the header
    /// could not be read.
    #[must_use]
    pub fn size_dir(&self) -> String {
        if self.ext == "svg" {
            return "scalable".to_owned();
        }
        match self.size {
            Some((w, h)) => format!("{w}x{h}"),
            None => "48x48".to_owned(),
        }
    }
}

/// A `.desktop` file shipped in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippedDesktop {
    /// Its path relative to the version folder.
    pub rel: String,
    /// The parsed entry.
    pub entry: DesktopEntry,
}

/// What detection found, the defaults of the install form.
#[derive(Debug, Clone)]
pub struct Detected {
    /// The archive.
    pub archive: PathBuf,
    /// Its format.
    pub format: Format,
    /// Its index.
    pub index: Arc<Index>,
    /// The archive is a source tree: refused.
    pub source: bool,
    /// The executables, in archive order.
    pub candidates: Vec<Candidate>,
    /// The index into `candidates` detection prefers, `None` when several
    /// remain and the user picks.
    pub main: Option<usize>,
    /// GUI or CLI.
    pub kind: Kind,
    /// Why that kind, for the summary.
    pub kind_reason: &'static str,
    /// The vendor's desktop entry, if shipped.
    pub desktop: Option<ShippedDesktop>,
    /// Every PNG and SVG in the archive, best first.
    pub icons: Vec<IconFile>,
    /// Whether the best icon earns preselection: it is the one the
    /// vendor's desktop entry names, it is named like the app, or it sits
    /// in an icon folder. A stray PNG (a screenshot in `docs/`) is listed
    /// but not preselected.
    pub icon_trusted: bool,
    /// The display name.
    pub name: String,
    /// The version, possibly empty.
    pub version: String,
    /// The archive file name with the version masked.
    pub source_pattern: String,
    /// The commands under `bin/`: ELF programs and shebang scripts, by
    /// relative path.
    pub bins: Vec<String>,
    /// A top-level install script, which is never run.
    pub install_script: Option<String>,
    /// The main executable's machine when it is not this machine's.
    pub arch_mismatch: Option<u16>,
    /// Entries the archive-safety rules will leave out: hostile paths.
    pub hostile: Vec<String>,
    /// An AppImage whose runtime needs FUSE 2 to run
    /// ([`appimage::needs_fuse2`]); `false` for an archive.
    pub needs_fuse2: bool,
}

impl Detected {
    /// The preferred main executable's relative path, if one is preferred.
    #[must_use]
    pub fn main_rel(&self) -> Option<&str> {
        self.main.map(|i| self.candidates[i].rel.as_str())
    }

    /// The archive's file name.
    #[must_use]
    pub fn archive_name(&self) -> String {
        self.archive
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned())
    }

    /// The app id detection proposes.
    #[must_use]
    pub fn app_id(&self) -> String {
        slug(&self.name)
    }

    /// The `StartupWMClass` the vendor's entry carries.
    #[must_use]
    pub fn wm_class(&self) -> Option<String> {
        self.desktop
            .as_ref()
            .and_then(|d| d.entry.get("StartupWMClass"))
            .map(str::to_owned)
    }
}

/// What the pass over the archive read of its files, by the entries' full
/// paths (the top-level folder is only known once the pass is over).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Heads {
    /// The executables, with what their headers say.
    pub(crate) elves: HashMap<String, Elf>,
    /// The desktop entries' text.
    pub(crate) desktops: HashMap<String, String>,
    /// The PNG and SVG files, with the raster's size when read and the
    /// bytes of a file small enough to show in the dialogue.
    pub(crate) icons: HashMap<String, IconHead>,
    /// The shebang scripts, in archive order.
    pub(crate) shebangs: Vec<String>,
}

impl Heads {
    /// Reads what matters of one file entry: a desktop entry's text, a PNG
    /// header, an ELF header with its dynamic section, or a shebang.
    pub(crate) fn probe(&mut self, item: &Item, reader: &mut dyn Read) -> Result<(), Error> {
        let name = item.name();
        if name.to_ascii_lowercase().ends_with(".desktop") {
            let mut text = Vec::new();
            reader
                .take(TEXT_MAX)
                .read_to_end(&mut text)
                .map_err(crate::error::io_read)?;
            self.desktops.insert(
                item.path.clone(),
                String::from_utf8_lossy(&text).into_owned(),
            );
            return Ok(());
        }
        if is_icon_name(name).is_some() {
            // The whole file when it is small, for the dialogue's header;
            // the header's 24 bytes otherwise, for the raster's size.
            let mut bytes = Vec::new();
            reader
                .take(ICON_MAX)
                .read_to_end(&mut bytes)
                .map_err(crate::error::io_read)?;
            let size = png_size(&bytes[..bytes.len().min(24)]);
            let data = (item.size <= ICON_MAX).then(|| Arc::new(bytes));
            self.icons.insert(item.path.clone(), (size, data));
            return Ok(());
        }
        if is_library_name(name) || item.size < 2 {
            return Ok(());
        }
        let mut head = [0u8; 4];
        let got = read_up_to(reader, &mut head)?;
        if got == 4 && elf::is_elf(&head) && item.size >= 52 {
            let mut bytes = head.to_vec();
            reader
                .take(ELF_HEAD - 4)
                .read_to_end(&mut bytes)
                .map_err(crate::error::io_read)?;
            if let Some(elf) = elf::read_bytes(&bytes)
                && elf.is_executable()
            {
                self.elves.insert(item.path.clone(), elf);
            }
        } else if got >= 2 && &head[..2] == b"#!" {
            self.shebangs.push(item.path.clone());
        }
        Ok(())
    }
}

fn is_icon_name(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?;
    if ext.eq_ignore_ascii_case("svg") {
        Some("svg")
    } else if ext.eq_ignore_ascii_case("png") {
        Some("png")
    } else {
        None
    }
}

fn is_library_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("so"))
        || name.contains(".so.")
}

/// The width and height of a PNG from its header.
#[must_use]
pub fn png_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() < 24 || !head.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return None;
    }
    if &head[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let h = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    Some((w, h))
}

/// The name rule of the spec's detection rules 2 and 4: `stem` names the
/// app when it is a word of one of `names` (`rider` in `JetBrains Rider`)
/// or a suffix of one of their app ids (`rider` in `jetbrains-rider`),
/// compared as slugs, so case and separators do not matter. A candidate's
/// name is tried whole and without its extension.
#[must_use]
pub fn name_matches(stem: &str, names: &[&str]) -> bool {
    let stems = [
        slug(stem),
        stem.rsplit_once('.')
            .map_or_else(String::new, |(s, _)| slug(s)),
    ];
    stems.iter().filter(|s| !s.is_empty()).any(|stem| {
        names.iter().any(|name| {
            let id = slug(name);
            id == *stem
                || id.ends_with(&format!("-{stem}"))
                || name
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|word| !word.is_empty() && slug(word) == *stem)
        })
    })
}

/// Why an icon ranks where it does.
struct IconSignals {
    /// The vendor's desktop entry names it.
    named_in_desktop: bool,
    /// Its stem names the app ([`name_matches`]).
    named_like_app: bool,
    /// It sits under `icons/`, `resources/` or `share/`.
    under_icon_dir: bool,
}

impl IconSignals {
    fn of(icon: &IconFile, icon_hint: Option<&str>, names: &[&str]) -> Self {
        Self {
            named_in_desktop: icon_hint.is_some_and(|h| icon.stem().eq_ignore_ascii_case(h)),
            named_like_app: name_matches(icon.stem(), names),
            under_icon_dir: icon.rel.starts_with("icons/")
                || icon.rel.starts_with("resources/")
                || icon.rel.starts_with("share/")
                || icon.rel.contains("/icons/"),
        }
    }

    /// Whether the icon earns preselection.
    fn trusted(&self) -> bool {
        self.named_in_desktop || self.named_like_app || self.under_icon_dir
    }
}

/// Reads the archive once: its index and the heads of the files that
/// matter, with `cancel` checked between entries and `progress` told the
/// bytes of the file read so far.
pub(crate) fn read_archive(
    path: &Path,
    format: Format,
    cancel: &CancelToken,
    progress: &mut OnProgress<'_>,
) -> Result<(Index, Heads), Error> {
    let mut heads = Heads::default();
    let index = archive::scan(path, format, cancel, progress, &mut |item, reader| {
        heads.probe(item, reader)
    })?;
    Ok((index, heads))
}

fn read_up_to(reader: &mut dyn Read, buf: &mut [u8]) -> Result<usize, Error> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(crate::error::io_read(e)),
        }
    }
    Ok(filled)
}

/// Detects what the archive at `path` is and proposes the form's defaults,
/// reading the whole archive without a cancel or progress; the actions use
/// [`detect_with`] from a job.
///
/// # Errors
///
/// The errors of reading the archive.
pub fn detect(path: &Path) -> Result<Detected, Error> {
    detect_with(path, &CancelToken::new(), &mut |_| {})
}

/// Detects what the archive at `path` is and proposes the form's defaults.
/// The archive is read in one streaming pass: `cancel` is checked between
/// entries and `progress` is told the bytes of the file read so far. An
/// AppImage never goes through this: it is told first, by its name or its
/// header, and [`appimage::detect`] reads it.
///
/// # Errors
///
/// `Error::Cancelled` when `cancel` fires; the errors of reading the
/// archive.
#[allow(clippy::too_many_lines)]
pub fn detect_with(
    path: &Path,
    cancel: &CancelToken,
    progress: &mut OnProgress<'_>,
) -> Result<Detected, Error> {
    let listed_as = path
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    if appimage::is_appimage(path, &listed_as) {
        let detected = appimage::detect(path)?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        progress(detected.index.total_size);
        return Ok(detected);
    }
    let format = Format::detect(path)?;
    let (index, heads) = read_archive(path, format, cancel, progress)?;
    let index = Arc::new(index);

    let hostile: Vec<String> = index
        .items
        .iter()
        .filter(|i| i.hostile)
        .map(|i| i.path.clone())
        .collect();

    let mut candidates: Vec<Candidate> = index
        .items
        .iter()
        .filter_map(|i| {
            let rel = index.relative(&i.path)?;
            heads.elves.get(&i.path).map(|elf| Candidate {
                rel: rel.to_owned(),
                elf: elf.clone(),
            })
        })
        .collect();
    candidates.sort_by(|a, b| a.rel.cmp(&b.rel));

    let top_files: Vec<&str> = index
        .items
        .iter()
        .filter_map(|i| index.relative(&i.path))
        .filter(|rel| !rel.contains('/'))
        .collect();
    let source = candidates.is_empty()
        && top_files
            .iter()
            .any(|f| SOURCE_MARKERS.contains(f) || *f == "src");

    let desktop = {
        // The shallowest desktop entry, by its path inside the version
        // folder; a hostile or top-level-folder entry has none.
        let mut paths: Vec<(&str, &String)> = heads
            .desktops
            .iter()
            .filter_map(|(path, text)| index.relative(path).map(|rel| (rel, text)))
            .collect();
        paths.sort_by_key(|(rel, _)| (rel.matches('/').count(), (*rel).to_owned()));
        paths.first().map(|(rel, text)| ShippedDesktop {
            rel: (*rel).to_owned(),
            entry: DesktopEntry::parse(text),
        })
    };

    let archive_name = path
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let stem = archive_stem(&archive_name);
    let (file_version, pattern) = split_version(&stem).map_or_else(
        || (None, archive_name.clone()),
        |(version, range)| {
            let mut pattern = stem.clone();
            pattern.replace_range(range, "*");
            (Some(version), pattern + &archive_name[stem.len()..])
        },
    );
    let folder_version = index
        .top_level
        .as_deref()
        .and_then(|top| split_version(top).map(|(v, _)| v));
    let version = file_version.or(folder_version).unwrap_or_default();

    let base_name = index
        .top_level
        .as_deref()
        .map(base_name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| base_name(&stem));
    let name = desktop
        .as_ref()
        .and_then(|d| d.entry.get("Name"))
        .map(str::to_owned)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| base_name.clone());

    // The main executable: the desktop file's Exec; then the one prominent
    // binary (top level or `bin/`) named like the app, a top-level one
    // first when several are; then the one matching binary anywhere; then
    // the single prominent one or the single candidate. A helper never
    // wins by alphabetical order: anything else is the user's pick.
    let names = [name.as_str(), base_name.as_str()];
    let exec_program = desktop
        .as_ref()
        .and_then(|d| d.entry.get("Exec"))
        .and_then(desktop::exec_program);
    let only = |indexes: &[usize]| match indexes {
        [one] => Some(*one),
        _ => None,
    };
    let main = exec_program
        .as_deref()
        .and_then(|program| {
            candidates
                .iter()
                .position(|c| c.name() == program || c.rel == program)
        })
        .or_else(|| {
            let matching: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| c.is_prominent() && name_matches(c.name(), &names))
                .map(|(i, _)| i)
                .collect();
            let top: Vec<usize> = matching
                .iter()
                .copied()
                .filter(|i| !candidates[*i].rel.contains('/'))
                .collect();
            only(&matching).or_else(|| only(&top))
        })
        .or_else(|| {
            let matching: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| name_matches(c.name(), &names))
                .map(|(i, _)| i)
                .collect();
            only(&matching)
        })
        .or_else(|| {
            let prominent: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| c.is_prominent())
                .map(|(i, _)| i)
                .collect();
            only(&prominent).or_else(|| (candidates.len() == 1).then_some(0))
        });

    let mut icons: Vec<IconFile> = index
        .items
        .iter()
        .filter_map(|i| {
            let rel = index.relative(&i.path)?;
            let ext = is_icon_name(i.name())?;
            let (size, data) = heads.icons.get(&i.path).cloned().unwrap_or_default();
            Some(IconFile {
                rel: rel.to_owned(),
                ext: ext.to_owned(),
                size,
                bytes: i.size,
                data,
            })
        })
        .collect();
    let icon_hint = desktop
        .as_ref()
        .and_then(|d| d.entry.get("Icon"))
        .map(|i| i.rsplit('/').next().unwrap_or(i).to_owned())
        .map(|i| i.rsplit_once('.').map_or(i.clone(), |(s, _)| s.to_owned()));
    // Every PNG and SVG stays a choice; the ranking decides which one is
    // preselected, and only a trusted best one is.
    icons.sort_by_key(|icon| {
        let signals = IconSignals::of(icon, icon_hint.as_deref(), &names);
        let area = icon.size.map_or(0, |(w, h)| u64::from(w) * u64::from(h));
        (
            std::cmp::Reverse(u8::from(signals.named_in_desktop)),
            std::cmp::Reverse(u8::from(signals.named_like_app)),
            std::cmp::Reverse(u8::from(signals.under_icon_dir)),
            std::cmp::Reverse(u8::from(icon.ext == "svg")),
            std::cmp::Reverse(area),
            std::cmp::Reverse(icon.bytes),
        )
    });
    let icon_trusted = icons
        .first()
        .is_some_and(|icon| IconSignals::of(icon, icon_hint.as_deref(), &names).trusted());

    let mut bins: Vec<String> = candidates
        .iter()
        .filter(|c| c.rel.strip_prefix("bin/").is_some_and(|r| !r.contains('/')))
        .map(|c| c.rel.clone())
        .chain(
            heads
                .shebangs
                .iter()
                .filter_map(|path| index.relative(path))
                .filter(|rel| rel.starts_with("bin/"))
                .map(str::to_owned),
        )
        .collect();
    bins.sort();
    bins.dedup();

    let (kind, kind_reason) = if desktop.is_some() {
        (Kind::Gui, "the archive ships a desktop entry")
    } else if icon_trusted {
        (Kind::Gui, "the archive ships an icon")
    } else if main.is_some_and(|i| {
        candidates[i]
            .elf
            .needed
            .iter()
            .any(|lib| GUI_LIBRARIES.iter().any(|g| lib.starts_with(g)))
    }) {
        (Kind::Gui, "the main executable links against a GUI toolkit")
    } else if bins.len() >= 2 {
        (Kind::Cli, "a bin folder with several commands and no icons")
    } else {
        (Kind::Cli, "no desktop entry, icon or GUI toolkit")
    };

    let install_script = top_files
        .iter()
        .find(|f| INSTALL_SCRIPTS.contains(f))
        .map(|f| (*f).to_owned());

    let arch_mismatch = main.and_then(|i| {
        let found = candidates[i].elf.machine;
        elf::current_machine()
            .filter(|running| *running != found)
            .map(|_| found)
    });

    Ok(Detected {
        archive: path.to_path_buf(),
        format,
        index,
        source,
        candidates,
        main,
        kind,
        kind_reason,
        desktop,
        icons,
        icon_trusted,
        name,
        version,
        source_pattern: pattern,
        bins,
        install_script,
        arch_mismatch,
        hostile,
        needs_fuse2: false,
    })
}

/// The archive's file name without its archive extension.
#[must_use]
pub fn archive_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for ext in [
        ".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tgz", ".txz", ".tbz2", ".tbz", ".tzst",
        ".tar", ".zip",
    ] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    name.to_owned()
}

/// The version digits in a name, conservatively: the last run of
/// `digits(.digits)+`, optionally led by `v`, bounded by separators or the
/// name's ends; the range covers the `v` too, so a pattern masks it.
#[must_use]
pub fn split_version(name: &str) -> Option<(String, std::ops::Range<usize>)> {
    let bytes = name.as_bytes();
    let mut best: Option<(String, std::ops::Range<usize>)> = None;
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i;
        let mut dots = 0;
        while end < bytes.len() {
            if bytes[end].is_ascii_digit() {
                end += 1;
            } else if bytes[end] == b'.' && end + 1 < bytes.len() && bytes[end + 1].is_ascii_digit()
            {
                dots += 1;
                end += 1;
            } else {
                break;
            }
        }
        let bounded_after = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        let mut range_start = start;
        let led_by_v = start > 0
            && matches!(bytes[start - 1], b'v' | b'V')
            && (start == 1 || !bytes[start - 2].is_ascii_alphanumeric());
        if led_by_v {
            range_start -= 1;
        }
        let bounded_before = range_start == 0 || !bytes[range_start - 1].is_ascii_alphanumeric();
        if dots >= 1 && bounded_after && bounded_before {
            best = Some((name[start..end].to_owned(), range_start..end));
        }
        i = end.max(start + 1);
    }
    best
}

/// The app's name as a folder or file name gives it: without its version
/// ([`strip_version`]) and without platform and architecture tokens
/// ([`strip_platform`]): `Postman-linux-x64-11.3.0` → `Postman`,
/// `gossip-0.1.0-linux-arm64` → `gossip`.
#[must_use]
pub fn base_name(name: &str) -> String {
    strip_platform(&strip_version(name))
}

/// Operating systems, architectures and the other parts of a target
/// triple that name a build, never an app. Compared without case, as
/// whole words between `-`, `_` or spaces; `x86_64` and `x86-64` are the
/// two words `x86` and `64`.
const PLATFORM_WORDS: [&str; 24] = [
    "linux",
    "linux64",
    "gnulinux",
    "arm64",
    "aarch64",
    "x64",
    "amd64",
    "x86",
    "i386",
    "i686",
    "armv7",
    "armv7l",
    "armhf",
    "armel",
    "riscv64",
    "ppc64le",
    "s390x",
    "loong64",
    "unknown",
    "gnu",
    "musl",
    "gnueabihf",
    "musleabihf",
    "static",
];

/// Words of [`PLATFORM_WORDS`] that are also ordinary words: removed only
/// in a run with a word that names a system or a machine, so
/// `tool-aarch64-unknown-linux-gnu` loses all four but `unknown-horizons`
/// keeps its name.
const WEAK_PLATFORM_WORDS: [&str; 6] = [
    "unknown",
    "gnu",
    "musl",
    "gnueabihf",
    "musleabihf",
    "static",
];

/// A name without its platform and architecture tokens and the separators
/// before them: `Postman-linux-x64` → `Postman`,
/// `tool-aarch64-unknown-linux-gnu` → `tool`. A token goes only as a whole
/// word, and a name that is nothing but tokens is kept as it is.
#[must_use]
pub fn strip_platform(name: &str) -> String {
    // The words with the separator before each.
    let mut words: Vec<(&str, &str)> = Vec::new();
    let mut start = 0;
    let mut sep_start = 0;
    for (i, c) in name.char_indices() {
        if matches!(c, '-' | '_' | ' ') {
            if start < i {
                words.push((&name[sep_start..start], &name[start..i]));
                sep_start = i;
            }
            start = i + c.len_utf8();
        }
    }
    if start < name.len() {
        words.push((&name[sep_start..start], &name[start..]));
    }
    let lower: Vec<String> = words.iter().map(|(_, w)| w.to_ascii_lowercase()).collect();
    let mut platform: Vec<bool> = lower
        .iter()
        .map(|w| PLATFORM_WORDS.contains(&w.as_str()))
        .collect();
    // `x86_64`: the 64 after x86 belongs to it.
    for i in 1..lower.len() {
        if lower[i] == "64" && lower[i - 1] == "x86" {
            platform[i] = true;
        }
    }
    // A run of weak words alone is part of the name.
    let mut i = 0;
    while i < words.len() {
        if !platform[i] {
            i += 1;
            continue;
        }
        let end = (i..words.len())
            .find(|&j| !platform[j])
            .unwrap_or(words.len());
        if lower[i..end]
            .iter()
            .all(|w| WEAK_PLATFORM_WORDS.contains(&w.as_str()))
        {
            platform[i..end].fill(false);
        }
        i = end;
    }
    if platform.iter().all(|p| *p) {
        return name.to_owned();
    }
    let mut out = String::new();
    for ((sep, word), drop) in words.iter().zip(&platform) {
        if *drop {
            continue;
        }
        if !out.is_empty() {
            out.push_str(sep);
        }
        out.push_str(word);
    }
    out
}

/// A name without its version digits and the separators around them:
/// `DataGrip-2026.3.0.1` → `DataGrip`. Platform tokens are left to
/// [`strip_platform`]; [`base_name`] takes both.
#[must_use]
pub fn strip_version(name: &str) -> String {
    let mut out = match split_version(name) {
        Some((_, range)) => {
            let mut s = name.to_owned();
            s.replace_range(range, "-");
            s
        }
        None => name.to_owned(),
    };
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches(['-', '_', '.', ' ']).to_owned()
}

/// The app id of a display name: lowercase, hyphenated, `[a-z0-9-]`.
#[must_use]
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Whether `id` is a valid app id: `[a-z0-9][a-z0-9-]*`.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Whether `version` can name a folder: not empty, no separators, not
/// `current` or a staging name.
#[must_use]
pub fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version != "current"
        && !version.starts_with('.')
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '~'))
}

/// Compares two versions component by component: numeric components by
/// value, others as text, a shorter version lower than its extension.
#[must_use]
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| -> Vec<String> {
        v.split(['.', '-', '_', '+', '~'])
            .filter(|p| !p.is_empty())
            .map(|p| p.trim_start_matches(['v', 'V']).to_owned())
            .collect()
    };
    let (pa, pb) = (parts(a), parts(b));
    for (x, y) in pa.iter().zip(pb.iter()) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    pa.len().cmp(&pb.len())
}
