use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ext::{
    ChangeStream, EntryStream, LinkKind, ListOptions, ReadHandle, RemoveMode, WriteHandle,
    WriteOptions,
};
use tokio::io::AsyncReadExt as _;
use types::{Attrs, EntryId, ProviderId};

use super::*;
use fixtures::{LARGE, MIDDLE, Tiff, Value, boxed, jpeg, photo, sensor_data};

/// Puts the plugin's own texts in, as loading it does.
fn texts() {
    Registry::new()
        .load(&RawPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
}

fn entry(name: &str, size: Option<u64>) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind: EntryKind::File,
        size,
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

/// A file on another machine, and how much of it was sent. It has no path
/// here, so every read goes through the provider.
struct Remote {
    file: Vec<u8>,
    /// The name the provider gives the file.
    name: &'static str,
    seek: bool,
    /// Whether the provider knows the size of the file.
    sized: bool,
    sent: Arc<AtomicU64>,
}

fn remote(file: Vec<u8>, seek: bool) -> (Arc<dyn Provider>, Arc<AtomicU64>) {
    let sent = Arc::new(AtomicU64::new(0));
    let remote = Remote {
        file,
        name: "x",
        seek,
        sized: true,
        sent: Arc::clone(&sent),
    };
    (Arc::new(remote), sent)
}

/// Counts what is read.
struct Counted(std::io::Cursor<Vec<u8>>, Arc<AtomicU64>);

impl tokio::io::AsyncRead for Counted {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let done = std::pin::Pin::new(&mut self.0).poll_read(cx, buf);
        let read = buf.filled().len() - before;
        self.1.fetch_add(read as u64, Ordering::Relaxed);
        done
    }
}

const NOT_HERE: Error = Error::Unsupported("not in this test");

#[async_trait]
impl Provider for Remote {
    fn id(&self) -> ProviderId {
        ProviderId("t")
    }
    fn capabilities(&self, _loc: &Location) -> Capabilities {
        if self.seek {
            Capabilities::REMOTE | Capabilities::SEEK
        } else {
            Capabilities::REMOTE
        }
    }
    fn list(&self, _loc: &Location, _opts: ListOptions, _cancel: CancelToken) -> EntryStream {
        unimplemented!()
    }
    async fn stat(&self, _loc: &Location) -> Result<Entry, Error> {
        Ok(entry(
            self.name,
            self.sized.then_some(self.file.len() as u64),
        ))
    }
    async fn open_read(&self, _loc: &Location) -> Result<ReadHandle, Error> {
        let file = std::io::Cursor::new(self.file.clone());
        Ok(Box::new(Counted(file, Arc::clone(&self.sent))))
    }
    async fn open_read_at(&self, loc: &Location, offset: u64) -> Result<ReadHandle, Error> {
        if self.seek {
            let mut file = std::io::Cursor::new(self.file.clone());
            file.set_position(offset);
            return Ok(Box::new(Counted(file, Arc::clone(&self.sent))));
        }
        let mut reader = self.open_read(loc).await?;
        let skipped = (&mut reader)
            .take(offset)
            .read_to_end(&mut Vec::new())
            .await;
        skipped.map_err(Error::from_io)?;
        Ok(reader)
    }
    async fn open_write(&self, _: &Location, _: WriteOptions) -> Result<WriteHandle, Error> {
        Err(NOT_HERE)
    }
    async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
        Err(NOT_HERE)
    }
    async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
        Err(NOT_HERE)
    }
    async fn remove(&self, _: &Location, _: RemoveMode) -> Result<(), Error> {
        Err(NOT_HERE)
    }
    async fn link(&self, _: &Location, _: &Location, _: LinkKind) -> Result<Entry, Error> {
        Err(NOT_HERE)
    }
    async fn copy(
        &self,
        _: &Location,
        _: &Location,
        _: ext::CopyOptions,
        _: ext::ProgressSink,
        _: CancelToken,
    ) -> Result<(), Error> {
        Err(NOT_HERE)
    }
    fn watch(&self, _: &Location) -> Result<ChangeStream, Error> {
        Err(NOT_HERE)
    }
}

/// Opens a file that a provider has under this name.
fn open_from(
    provider: Arc<dyn Provider>,
    name: &str,
    cancel: &CancelToken,
) -> Result<Box<dyn PreviewDoc>, Error> {
    let loc = Location::new(ProviderId("t"), format!("/{name}").as_str());
    runtime::block_on(RawPreviewer.open(&loc, provider, cancel.clone()))
}

fn try_open(name: &str, file: Vec<u8>) -> Result<Box<dyn PreviewDoc>, Error> {
    texts();
    open_from(remote(file, true).0, name, &CancelToken::new())
}

fn open(name: &str, file: Vec<u8>) -> Box<dyn PreviewDoc> {
    try_open(name, file).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// What the pane says of a file that does not open.
fn refused(name: &str, file: Vec<u8>) -> String {
    match try_open(name, file) {
        Err(Error::Extension { source, .. }) => source.to_string(),
        Err(other) => panic!("{name}: {other}"),
        Ok(doc) => panic!("{name} opened: {:?}", doc.status()),
    }
}

fn req(width: u32, height: u32) -> RenderRequest {
    RenderRequest {
        width,
        height,
        scale: 1.0,
        dark: false,
    }
}

/// The size of a frame, and the colours in the middle of its quarters, row
/// by row.
fn seen(frame: Result<Frame, Error>) -> ((u32, u32), String) {
    let (width, height, data) = match frame {
        Ok(Frame::Rgba {
            width,
            height,
            data,
        }) => (width, height, data),
        Ok(_) => panic!("no pixels"),
        Err(e) => panic!("{e}"),
    };
    let at = |x: u32, y: u32| {
        let at = (y * width + x) as usize * 4;
        match data[at..at + 3] {
            [r, g, b] => match (r > 128, g > 128, b > 128) {
                (true, false, false) => 'r',
                (false, true, false) => 'g',
                (false, false, true) => 'b',
                (true, true, true) => 'w',
                _ => '?',
            },
            _ => '?',
        }
    };
    let (w, h) = (width / 4, height / 4);
    let places = [(w, h), (3 * w, h), (w, 3 * h), (3 * w, 3 * h)];
    let colours = places.iter().map(|(x, y)| at(*x, *y)).collect();
    ((width, height), colours)
}

fn row(rows: &[(String, String)], label: &str) -> Option<String> {
    let row = rows.iter().find(|(known, _)| known == label)?;
    Some(row.1.clone())
}

const NAMES: [&str; 5] = ["a.cr2", "a.CR3", "a.nef", "a.arw", "a.Dng"];

fn format(name: &str) -> String {
    name[2..].to_ascii_lowercase()
}

/// A TIFF that is no RAW photo, as the image crate writes it.
fn plain_tiff() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 8)
        .write_to(&mut bytes, image::ImageFormat::Tiff)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

#[test]
fn a_raw_file_is_known_by_its_name_and_its_header_together() {
    let score = |name: &str, bytes: &[u8]| RawPreviewer.score(&entry(name, None), bytes);
    for name in NAMES {
        let file = photo(&format(name), 1);
        assert_eq!(score(name, &file[..64]), SCORE, "{name}");
        // By its name alone, without the content.
        assert_eq!(score(name, b""), SCORE, "{name}");
        assert_eq!(score(name, b"no photo at all"), 0, "{name}");
        for other in ["a.tif", "a.tiff", "a.mp4", "nef", "a.nef.txt"] {
            assert_eq!(score(other, &file[..64]), 0, "{name} as {other}");
        }
        let mut folder = entry(name, None);
        folder.kind = EntryKind::Dir;
        assert_eq!(RawPreviewer.score(&folder, &file[..64]), 0);
    }
    // A CR2 has a mark of its own, and an MP4 is no CR3.
    assert_eq!(score("a.cr2", &plain_tiff()), 0);
    assert_eq!(score("a.cr3", b"\0\0\0\x18ftypisom\0\0\0\x01isomcrx "), 0);
}

/// Acceptance: every format shows its largest embedded JPEG upright, though
/// the JPEG says itself, too, how it is turned.
#[test]
fn every_format_shows_its_largest_picture_upright() {
    for name in NAMES {
        let mut doc = open(name, photo(&format(name), 1));
        assert_eq!(seen(doc.render(0, req(1000, 1000))), (LARGE, "rgbw".into()));
        // Fitted, and never larger than it is.
        let (size, colours) = seen(doc.render(0, req(60, 500)));
        assert_eq!((size, colours.as_str()), ((60, 40), "rgbw"), "{name}");
        assert!(matches!(doc.render(1, req(60, 60)), Err(Error::NotFound)));

        // A quarter to the right, where the left side comes up.
        let mut doc = open(name, photo(&format(name), 6));
        let (size, colours) = seen(doc.render(0, req(1000, 1000)));
        assert_eq!((size, colours.as_str()), ((160, 240), "brwg"), "{name}");
        let (size, colours) = seen(doc.thumbnail(req(48, 48)));
        assert_eq!((size, colours.as_str()), ((32, 48), "brwg"), "{name}");
        assert!(doc.pages().is_none() && doc.controls().is_empty());
    }
    // Every other turn, by where the quarters come to lie.
    for (turn, expected) in [
        (0, "rgbw"),
        (2, "grwb"),
        (3, "wbgr"),
        (4, "bwrg"),
        (5, "rbgw"),
        (7, "wgbr"),
        (8, "gwrb"),
        (9, "rgbw"),
    ] {
        let mut doc = open("a.nef", photo("nef", turn));
        let (size, colours) = seen(doc.render(0, req(1000, 1000)));
        let upright = !(5..=8).contains(&turn);
        assert_eq!(size == LARGE, upright, "{turn}: {size:?}");
        assert_eq!(colours, expected, "{turn}");
    }
}

#[test]
fn the_footer_names_both_sizes() {
    for (name, size, turned) in [
        ("a.cr2", "6000 × 4000", "4000 × 6000"),
        ("a.CR3", "6000 × 4000", "4000 × 6000"),
        ("a.nef", "6064 × 4040", "4040 × 6064"),
        ("a.arw", "6000 × 4000", "4000 × 6000"),
        ("a.Dng", "6000 × 4000", "4000 × 6000"),
    ] {
        let format = format(name).to_uppercase();
        let doc = open(name, photo(&format.to_lowercase(), 1));
        assert_eq!(doc.status(), [&format, size, "preview 240 × 160"]);
        let doc = open(name, photo(&format.to_lowercase(), 8));
        assert_eq!(doc.status(), [&format, turned, "preview 160 × 240"]);
    }
}

/// The trash keeps a second file of the same name under another one, and
/// says what it was called.
#[test]
fn a_file_is_known_by_its_name_though_its_path_has_another() {
    texts();
    for name in NAMES {
        for path in [format!("{name}.1"), format!("{name} (2)")] {
            let provider = Arc::new(Remote {
                file: photo(&format(name), 1),
                name,
                seek: true,
                sized: true,
                sent: Arc::default(),
            });
            let mut doc =
                open_from(provider, &path, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(doc.status()[0], format(name).to_uppercase(), "{path}");
            assert_eq!(seen(doc.render(0, req(500, 500))), (LARGE, "rgbw".into()));
        }
    }
}

/// A NEF names only the size of the raw picture, some pixels more than the
/// photo has; its JPEG of full size has the photo's.
#[test]
fn a_nef_has_the_size_of_its_full_picture() {
    let mut found = Found {
        raw: Some((6064, 4040)),
        ..Found::default()
    };
    let picture = |size| found::Picture {
        at: 0,
        len: 1,
        size,
    };
    assert_eq!(found.size(), Some((6064, 4040)));
    found.pictures = vec![picture((1620, 1080))];
    assert_eq!(found.size(), Some((6064, 4040)));
    found.pictures = vec![picture((6048, 4024))];
    assert_eq!(found.size(), Some((6048, 4024)));
    found.crop = Some((6000, 4000));
    assert_eq!(found.size(), Some((6000, 4000)));
}

#[test]
fn the_file_info_has_the_camera_the_lens_the_exposure_and_the_date() {
    for name in NAMES {
        let file = photo(&format(name), 6);
        let size = format_size(file.len() as u64);
        let sections = open(name, file).sections();
        let [info, exif] = &sections[..] else {
            panic!("{sections:?}")
        };
        assert_eq!(
            (info.id, info.title.key()),
            ("file", "preview-raw-file-info")
        );
        assert_eq!((exif.id, exif.title.key()), ("exif", "preview-raw-exif"));
        for (label, value) in [
            ("Format", format(name).to_uppercase()),
            ("Embedded picture", "160 × 240".into()),
            ("Size", size),
            ("Lens", "Rick 24-70mm F2.8".into()),
            ("Taken", "2026-11-06 12:34".into()),
            ("Exposure", "1/250 s".into()),
            ("Aperture", "f/2.8".into()),
            ("ISO", "400".into()),
            ("Focal length", "35 mm".into()),
        ] {
            assert_eq!(row(&info.rows, label), Some(value), "{name}: {label}");
        }
        assert!(row(&info.rows, "Camera").is_some() && row(&info.rows, "Model").is_some());
        let turn = row(&exif.rows, "Orientation");
        assert_eq!(
            turn.as_deref(),
            Some("row 0 at right and column 0 at top"),
            "{name}"
        );
        assert_eq!(row(&exif.rows, "FNumber").as_deref(), Some("f/2.8"));
        assert!(!exif.rows.iter().any(|(label, _)| label.starts_with("Tag(")));
    }
}

/// The tags as cameras really write them: texts filled up with zeros, a
/// lens without a name, times that are no simple fraction, a position that
/// is none, and in a DNG of a phone the date in the first directory.
#[test]
fn odd_tags_read_well() {
    let rows = |first: &[(u16, Value)], settings: &[(u16, Value)], position: &[(u16, Value)]| {
        let mut file = Tiff::new(true, false);
        let mut entries = first.to_vec();
        for (tag, dir) in [(0x8769, settings), (0x8825, position)] {
            if !dir.is_empty() {
                entries.push((tag, Value::Long(vec![file.dir(dir, 0)])));
            }
        }
        let picture = jpeg((16, 16), 0);
        let len = u32::try_from(picture.len()).unwrap_or(0);
        entries.push((0x0201, Value::Long(vec![file.add(&picture)])));
        entries.push((0x0202, Value::Long(vec![len])));
        let first = file.dir(&entries, 0);
        open("a.dng", file.finish(first)).sections()
    };
    let value = |sections: &[InfoSection], label: &str| {
        let row = row(&sections[0].rows, label);
        row.unwrap_or_else(|| panic!("no {label}: {sections:?}"))
    };
    for (time, expected) in [
        ((1, 250), "1/250 s"),
        ((10, 2500), "1/250 s"),
        ((470_196, 1_000_000_000), "1/2127 s"),
        ((1, 4), "1/4 s"),
        ((1, 3), "1/3 s"),
        ((3, 10), "0.3 s"),
        ((4, 10), "0.4 s"),
        ((13, 10), "1.3 s"),
        ((1, 1), "1 s"),
        ((30, 1), "30 s"),
        ((0, 1), "0 s"),
    ] {
        let sections = rows(&[], &[(0x829a, Value::Ratio(vec![time]))], &[]);
        assert_eq!(value(&sections, "Exposure"), expected, "{time:?}");
    }
    for (lens, expected) in [
        ([(24, 1), (70, 1), (28, 10), (28, 10)], "24-70 mm f/2.8"),
        (
            [(880, 100), (7330, 100), (28, 10), (45, 10)],
            "8.8-73.3 mm f/2.8-4.5",
        ),
        ([(50, 1), (50, 1), (0, 1), (0, 1)], "50 mm"),
        ([(50, 1), (50, 1), (0, 0), (0, 0)], "50 mm"),
    ] {
        let lens = [
            (0xa432, Value::Ratio(lens.to_vec())),
            (0xa434, Value::Text("\0\0\0\0\0")),
        ];
        assert_eq!(value(&rows(&[], &lens, &[]), "Lens"), expected);
    }
    let sections = rows(
        &[
            (0x010f, Value::Text("DJI\0\0\0\0\0")),
            (0x9003, Value::Text("2018:01:09 08:06:29")),
            (0x0100, Value::Long(vec![160])),
        ],
        &[(0x829d, Value::Ratio(vec![(1, 0)]))],
        &[(0x0002, Value::Ratio(vec![(0, 0), (0, 0), (0, 0)]))],
    );
    assert_eq!(value(&sections, "Camera"), "DJI");
    assert_eq!(value(&sections, "Taken"), "2018-01-09 08:06");
    let labels: Vec<&str> = sections[1].rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(labels, ["Make", "DateTimeOriginal"]);
}

/// The thumbnail comes from the smallest picture that fills its square; the
/// one with the black bars is of another shape and never taken.
#[test]
fn a_thumbnail_takes_the_smallest_picture_that_is_large_enough() {
    let picture = |size| found::Picture {
        at: 0,
        len: 1,
        size,
    };
    let found = Found {
        pictures: vec![
            picture((6000, 4000)),
            picture((1616, 1080)),
            picture((570, 375)),
            picture((160, 120)),
        ],
        ..Found::default()
    };
    for (side, expected) in [
        (96, 2),
        (256, 2),
        (570, 2),
        (571, 1),
        (1616, 1),
        (2000, 0),
        (9000, 0),
    ] {
        assert_eq!(found.thumbnail(side), expected, "{side}");
    }
    for name in ["a.arw", "a.nef", "a.dng", "a.cr3"] {
        let mut doc = open(name, photo(&format(name), 1));
        let (size, colours) = seen(doc.thumbnail(req(120, 120)));
        assert_eq!((size, colours.as_str()), (MIDDLE, "rgbw"), "{name}");
    }
}

/// Only the headers and the one picture are read, of a file of many
/// megabytes; without ranged reads, the file up to that picture and no part
/// of it twice.
#[test]
fn only_the_parts_needed_are_read() {
    const RAW: usize = 40 * 1024 * 1024;
    texts();
    // The raw data lies between the headers and the middle picture.
    let mut file = Tiff::new(false, false);
    let middle = jpeg(MIDDLE, 0);
    let large = jpeg(LARGE, 0);
    let place = |at: u32, jpeg: &[u8]| {
        let len = u32::try_from(jpeg.len()).unwrap_or(0);
        [
            (0x0201, Value::Long(vec![at])),
            (0x0202, Value::Long(vec![len])),
        ]
    };
    let at = file.add(&large);
    let sub = file.dir(&place(at, &large), 0);
    let end = u32::try_from(RAW).unwrap_or(0);
    let mut entries = place(end, &middle).to_vec();
    entries.push((0x014a, Value::Long(vec![sub])));
    let first = file.dir(&entries, 0);
    let mut file = file.finish(first);
    file.resize(RAW, 0);
    file.extend(&middle);
    file.resize(2 * RAW, 0);

    let chunk = 32 * 1024;
    let (provider, sent) = remote(file.clone(), true);
    let mut doc =
        open_from(provider, "a.nef", &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert!(sent.load(Ordering::Relaxed) <= 4 * chunk, "{sent:?}");
    assert_eq!(seen(doc.thumbnail(req(100, 100))).1, "rgbw");
    assert!(sent.load(Ordering::Relaxed) <= 5 * chunk, "{sent:?}");

    let (provider, sent) = remote(file, false);
    let mut doc =
        open_from(provider, "a.nef", &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(seen(doc.thumbnail(req(100, 100))).1, "rgbw");
    assert_eq!(seen(doc.render(0, req(500, 500))).0, LARGE);
    let sent = sent.load(Ordering::Relaxed);
    assert!(sent <= RAW as u64 + 4 * chunk, "{sent}");
}

/// A file on this machine is read where it lies, and one whose provider
/// does not know the size reads as well.
#[test]
fn files_read_from_a_disk_and_without_a_size() {
    texts();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    for name in NAMES {
        let path = dir.path().join(name);
        std::fs::write(&path, photo(&format(name), 1)).unwrap_or_else(|e| panic!("{e}"));
        let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&path));
        let doc = RawPreviewer.open(&loc, Arc::clone(&provider), CancelToken::new());
        let mut doc = runtime::block_on(doc).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(seen(doc.render(0, req(500, 500))), (LARGE, "rgbw".into()));

        for seek in [true, false] {
            let provider = Arc::new(Remote {
                file: photo(&format(name), 1),
                name,
                seek,
                sized: false,
                sent: Arc::default(),
            });
            let mut doc =
                open_from(provider, name, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(seen(doc.render(0, req(500, 500))), (LARGE, "rgbw".into()));
            assert_eq!(row(&doc.sections()[0].rows, "Size"), None);
        }
    }
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap_or_else(|e| panic!("{e}"))
        .collect();
    assert_eq!(
        left.len(),
        NAMES.len(),
        "nothing is written beside the file"
    );
}

/// Acceptance: a file without an embedded picture says so. What the sensor
/// saw is none, though it is packed as a JPEG.
#[test]
fn a_file_without_a_picture_says_so() {
    let mut file = Tiff::new(false, false);
    let raw = file.add(&sensor_data());
    let strip = |kind: u16| {
        vec![
            (0x0103, Value::Short(vec![7])),
            (0x0106, Value::Short(vec![kind])),
            (0x0111, Value::Long(vec![raw])),
            (0x0117, Value::Long(vec![4096])),
        ]
    };
    let sub = file.dir(&strip(6), 0);
    let mut entries = strip(32803);
    entries.push((0x014a, Value::Long(vec![sub])));
    let first = file.dir(&entries, 0);
    let file = file.finish(first);
    let none = "file has no embedded picture that could be shown";
    assert_eq!(refused("a.dng", file.clone()), format!("this DNG {none}"));
    assert_eq!(refused("a.arw", plain_tiff()), format!("this ARW {none}"));
    let head = boxed(*b"ftyp", &[b"crx ", &[0; 4]]);
    let cr3 = [
        head,
        boxed(*b"moov", &[]),
        boxed(*b"mdat", &[&sensor_data()]),
    ];
    assert_eq!(refused("a.cr3", cr3.concat()), format!("this CR3 {none}"));

    // A mask or a depth map of a DNG is a JPEG, and not the photo.
    let mut file = Tiff::new(false, false);
    let mask = jpeg(LARGE, 0);
    let at = file.add(&mask);
    let mut entries = strip(52527);
    entries[2].1 = Value::Long(vec![at]);
    entries[3].1 = Value::Long(vec![u32::try_from(mask.len()).unwrap_or(0)]);
    let first = file.dir(&entries, 0);
    assert_eq!(
        refused("a.dng", file.finish(first)),
        format!("this DNG {none}")
    );
}

/// Some cameras and phones store one small picture without compression and
/// no JPEG. It shows, turned as well, and never before a JPEG.
#[test]
fn a_picture_without_compression_shows_where_there_is_no_jpeg() {
    let pixels: Vec<u8> = (0..64 * 48)
        .flat_map(|at| match (at % 64 < 32, at / 64 < 24) {
            (true, true) => [255, 0, 0],
            (false, true) => [0, 255, 0],
            (true, false) => [0, 0, 255],
            (false, false) => [255; 3],
        })
        .collect();
    // With the bits of its colours, its place, and further entries.
    let file = |bits: [u16; 3], at: Option<u32>, small: Option<Vec<u8>>| {
        let mut file = Tiff::new(true, false);
        let place = file.add(&pixels);
        let mut entries = vec![
            (0x00fe, Value::Long(vec![1])),
            (0x0100, Value::Long(vec![64])),
            (0x0101, Value::Long(vec![48])),
            (0x0102, Value::Short(bits.to_vec())),
            (0x0103, Value::Short(vec![1])),
            (0x0106, Value::Short(vec![2])),
            (0x0111, Value::Long(vec![at.unwrap_or(place)])),
            (0x0112, Value::Short(vec![6])),
            (0x0117, Value::Long(vec![64 * 48 * 3])),
        ];
        if let Some(jpeg) = small {
            let len = u32::try_from(jpeg.len()).unwrap_or(0);
            entries.push((0x0201, Value::Long(vec![file.add(&jpeg)])));
            entries.push((0x0202, Value::Long(vec![len])));
        }
        let first = file.dir(&entries, 0);
        file.finish(first)
    };
    let mut doc = open("a.dng", file([8; 3], None, None));
    assert_eq!(doc.status(), ["DNG", "preview 48 × 64"]);
    let whole = seen(doc.render(0, req(500, 500)));
    assert_eq!(whole, ((48, 64), "brwg".into()));
    let small = seen(doc.thumbnail(req(32, 32)));
    assert_eq!(small, ((24, 32), "brwg".into()));

    let doc = open("a.dng", file([8; 3], None, Some(jpeg((32, 24), 0))));
    assert_eq!(doc.status(), ["DNG", "preview 24 × 32"]);
    let message = refused("a.dng", file([16; 3], None, None));
    assert!(message.contains("no embedded picture"), "{message}");
    let message = refused("a.dng", file([8; 3], Some(5000), None));
    assert!(message.contains("damaged or incomplete"), "{message}");
}

/// Acceptance: a file cut short says that it is damaged, or shows a
/// smaller picture that is still whole.
#[test]
fn a_file_cut_short_says_so_or_shows_what_is_left() {
    for name in NAMES {
        let file = photo(&format(name), 1);
        let mut messages = 0;
        for len in (12..file.len()).step_by(97) {
            match try_open(name, file[..len].to_vec()) {
                Ok(mut doc) => {
                    let (_, colours) = seen(doc.render(0, req(300, 300)));
                    assert!(colours == "rgbw", "{name} at {len}: {colours}");
                }
                Err(e) => {
                    messages += 1;
                    let text = e.to_string();
                    assert!(
                        text.contains("damaged or incomplete"),
                        "{name} at {len}: {text}"
                    );
                }
            }
        }
        assert!(messages > 0, "{name}");
    }
    // The headers are whole and the picture is not.
    let file = photo("arw", 1);
    let at = file.windows(2).rposition(|pair| pair == [0xff, 0xda]);
    let mut broken = file.clone();
    let from = file
        .windows(2)
        .position(|pair| pair == [0xff, 0xda])
        .unwrap_or(0);
    assert!(from > 0 && at > Some(from));
    broken[from + 2..from + 400].fill(0xff);
    let mut doc = open("a.arw", broken);
    let Err(error) = doc.render(0, req(300, 300)) else {
        panic!("decoded");
    };
    assert!(
        error
            .to_string()
            .contains("the picture in this ARW file is damaged")
    );
}

/// Directories that name each other, or a hundred thousand of them, end.
#[test]
fn directories_in_a_circle_end() {
    let mut file = Tiff::new(false, false);
    // Where the only directory will lie, and it names itself all over.
    let to = 8 + 4 * 600;
    let first = file.dir(
        &[
            (0x014a, Value::Long(vec![to; 600])),
            (0x8769, Value::Long(vec![to])),
        ],
        to,
    );
    assert_eq!(first, to);
    let message = refused("a.nef", file.finish(first));
    assert!(message.contains("no embedded picture"), "{message}");

    // Every four bytes lead to a further directory of the longest kind.
    let mut file = Tiff::new(false, false);
    let mut next = 0;
    for _ in 0..200 {
        let subs = vec![next; 500];
        let entries: Vec<_> = (0..500)
            .map(|_| (0x014a, Value::Long(subs[..2].to_vec())))
            .collect();
        next = file.dir(&entries, next);
    }
    let started = Instant::now();
    refused("a.nef", file.finish(next));
    assert!(started.elapsed() < Duration::from_secs(20));

    // A box in a box, and boxes without a size.
    let head = boxed(*b"ftyp", &[b"crx ", &[0; 4]]);
    let mut nested = Vec::new();
    for _ in 0..500 {
        nested = boxed(*b"moov", &[&nested]);
    }
    refused("a.cr3", [head.clone(), nested].concat());
    refused("a.cr3", [head.clone(), vec![0; 100_000]].concat());
    refused("a.cr3", [head, [0, 0, 0, 1].repeat(10_000)].concat());
}

/// A header can claim any size; nothing of it is taken into memory.
#[test]
fn a_huge_picture_is_refused() {
    for (width, height, message) in [
        (
            0xffff_u16,
            0xffff_u16,
            "is too large to show (65535 × 65535 pixels)",
        ),
        (0, 100, "no embedded picture"),
    ] {
        let mut picture = jpeg((16, 16), 0);
        let frame = picture.windows(2).position(|pair| pair == [0xff, 0xc0]);
        let at = frame.unwrap_or_else(|| panic!("no frame")) + 5;
        picture[at..at + 2].copy_from_slice(&height.to_be_bytes());
        picture[at + 2..at + 4].copy_from_slice(&width.to_be_bytes());
        let mut file = Tiff::new(false, false);
        let len = u32::try_from(picture.len()).unwrap_or(0);
        let entries = [
            (0x0201, Value::Long(vec![file.add(&picture)])),
            (0x0202, Value::Long(vec![len])),
        ];
        let first = file.dir(&entries, 0);
        let refused = refused("a.nef", file.finish(first));
        assert!(refused.contains(message), "{refused}");
    }
    // A progressive one takes far more memory, whatever its size on screen.
    let wide = |progressive| nef_of(&empty_scans((8000, 5000), progressive, 1));
    let message = "is too large to show (8000 × 5000 pixels)";
    assert!(refused("a.nef", wide(true)).contains(message));
    assert_eq!(
        open("a.nef", wide(false)).status()[1],
        "preview 8000 × 5000"
    );
    let mut small = open("a.nef", nef_of(&empty_scans((800, 500), true, 1)));
    assert!(small.thumbnail(req(80, 80)).is_ok());

    // Passes over the picture cost time without costing bytes.
    let decode = |bytes: &[u8]| jpeg::decode(bytes, (16, 16), &CancelToken::new());
    let one = jpeg((16, 16), 0);
    let scan = one.windows(2).position(|pair| pair == [0xff, 0xda]);
    let many = [&one[..], &one[scan.unwrap_or(0)..].repeat(100)].concat();
    assert!(decode(&one).is_some());
    assert!(decode(&many).is_none());
    // The larger the picture, the fewer of them.
    assert!(decode(&empty_scans((4000, 4000), false, 3)).is_some());
    assert!(decode(&empty_scans((11_000, 11_000), false, 9)).is_none());
    assert!(decode(&empty_scans((8000, 5000), true, 1)).is_none());
}

/// A JPEG of one colour that says it has this size, and whose scans have no
/// data: the decoder goes over the whole picture for each of them.
fn empty_scans((width, height): (u16, u16), progressive: bool, scans: usize) -> Vec<u8> {
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
    jpeg.extend([1; 64]);
    // One code each, for a block without a value.
    for table in [0x00, 0x10] {
        jpeg.extend([0xff, 0xc4, 0, 20, table, 1]);
        jpeg.extend([0; 16]);
    }
    jpeg.extend([0xff, 0xc0 + 2 * u8::from(progressive), 0, 11, 8]);
    jpeg.extend(height.to_be_bytes());
    jpeg.extend(width.to_be_bytes());
    jpeg.extend([1, 1, 0x11, 0]);
    let last = if progressive { 0 } else { 63 };
    for _ in 0..scans {
        jpeg.extend([0xff, 0xda, 0, 8, 1, 1, 0, 0, last, 0, 0, 0, 0, 0]);
    }
    jpeg.extend([0xff, 0xd9]);
    jpeg
}

/// A NEF of a directory with this JPEG and nothing else.
fn nef_of(jpeg: &[u8]) -> Vec<u8> {
    let mut file = Tiff::new(false, false);
    let len = u32::try_from(jpeg.len()).unwrap_or(0);
    let entries = [
        (0x0201, Value::Long(vec![file.add(jpeg)])),
        (0x0202, Value::Long(vec![len])),
    ];
    let first = file.dir(&entries, 0);
    file.finish(first)
}

#[test]
fn a_cancelled_preview_stops() {
    texts();
    let cancel = CancelToken::new();
    let (provider, sent) = remote(photo("nef", 1), true);
    let mut doc =
        open_from(Arc::clone(&provider), "a.nef", &cancel).unwrap_or_else(|e| panic!("{e}"));
    cancel.cancel();
    assert!(matches!(doc.thumbnail(req(90, 90)), Err(Error::Cancelled)));
    let before = sent.load(Ordering::Relaxed);
    assert!(matches!(
        open_from(provider, "a.nef", &cancel),
        Err(Error::Cancelled)
    ));
    assert_eq!(sent.load(Ordering::Relaxed), before);
}

/// A few bytes can keep the decoder busy for long, and it stops between
/// them.
#[test]
fn a_cancel_stops_the_decoding() {
    texts();
    let cancel = CancelToken::new();
    let picture = empty_scans((4000, 4000), false, 60);
    let file = nef_of(&picture);
    let mut doc =
        open_from(remote(file, true).0, "a.nef", &cancel).unwrap_or_else(|e| panic!("{e}"));
    let token = cancel.clone();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        token.cancel();
    });
    let result = doc.thumbnail(req(96, 96));
    stop.join().unwrap_or_else(|_| panic!("no cancel"));
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(jpeg::decode(&picture, (96, 96), &cancel).is_none());
}

/// Several hundred damaged copies of every format, each a picture or a
/// message, quickly and without a panic, which [`guarded`] would hide: the
/// hook counts them, but for those of the other tests.
#[test]
fn damaged_files_do_not_panic() {
    static PANICS: AtomicU64 = AtomicU64::new(0);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let here = info.location().is_some_and(|at| at.file() == file!());
        PANICS.fetch_add(u64::from(!here), Ordering::Relaxed);
        before(info);
    }));
    // xorshift, so that a failure can be repeated.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).unwrap_or(0)
    };
    let started = Instant::now();
    for name in NAMES {
        let file = photo(&format(name), 6);
        // Where the headers lie, not the pixels: near the names of tags.
        for round in 0..400 {
            let mut bytes = file.clone();
            for _ in 0..=random(6) {
                let at = random(bytes.len());
                match random(4) {
                    0 => bytes[at] = 0xff,
                    1 => bytes[at] = 0,
                    2 => bytes[at] ^= 1 << random(8),
                    _ => {
                        let end = (at + 1 + random(8)).min(bytes.len());
                        let from = random(bytes.len() - 8);
                        bytes.copy_within(from..from + end - at, at);
                    }
                }
            }
            if round % 5 == 0 {
                bytes.truncate(random(bytes.len()));
            }
            if let Ok(mut doc) = try_open(name, bytes) {
                let _ = doc.render(0, req(100, 100));
                let _ = doc.thumbnail(req(30, 30));
                let _ = (doc.sections(), doc.status());
            }
        }
    }
    assert_eq!(PANICS.load(Ordering::Relaxed), 0);
    assert!(started.elapsed() < Duration::from_secs(120));
}

/// Both languages have the same messages, and the plugin's own name and
/// description are the manifest's.
#[test]
fn the_texts_are_there_in_both_languages() {
    let keys = |source: &str| -> Vec<String> {
        source
            .lines()
            .filter(|line| !line.starts_with(['#', ' ']))
            .filter_map(|line| Some(line.split_once(" =")?.0.to_owned()))
            .collect()
    };
    let english = include_str!("../locales/en.ftl");
    assert_eq!(keys(english), keys(include_str!("../locales/de.ftl")));
    let plugin = RawPreview::new();
    let manifest = plugin.manifest();
    for (key, text) in [
        ("name", manifest.name),
        ("description", manifest.description),
    ] {
        let line = format!("plugin-preview-raw-{key} = {text}");
        assert!(english.lines().any(|known| known == line), "{line}");
    }
}
