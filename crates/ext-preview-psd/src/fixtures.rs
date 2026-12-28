//! Small Photoshop files written part by part, for the tests of this crate
//! and of the workspace.

/// The number of the colour mode RGB.
pub const RGB: u16 = 3;

/// A Photoshop file to be written.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    /// Written as a PSB.
    pub large: bool,
    /// Width and height in pixels.
    pub size: (u32, u32),
    /// The number of the colour mode.
    pub mode: u16,
    /// The bits of a channel.
    pub bits: u16,
    /// The colour table of an indexed picture.
    pub table: Vec<u8>,
    /// The image resources: number and data.
    pub resources: Vec<(u16, Vec<u8>)>,
    /// The layers from the lowest: name, and the number of its section block
    /// (1 a group, 3 the end of one, 0 a layer).
    pub layers: Vec<(String, u32)>,
    /// The merged picture is transparent: the count of the layers is written
    /// below zero, or for 16 and 32 bits the block `Mt16` or `Mt32`.
    pub transparent: bool,
    /// The samples of each channel as they are stored.
    pub channels: Vec<Vec<u8>>,
    /// Every row is packed.
    pub packed: bool,
}

impl Sample {
    /// A flat picture of these channels.
    #[must_use]
    pub fn new(mode: u16, bits: u16, size: (u32, u32), channels: Vec<Vec<u8>>) -> Self {
        Self {
            size,
            mode,
            bits,
            channels,
            ..Self::default()
        }
    }

    /// Says whether the file has a real merged picture, as Photoshop does.
    #[must_use]
    pub fn merged(mut self, merged: bool) -> Self {
        let mut data = vec![0, 0, 0, 1, u8::from(merged)];
        for name in ["Adobe Photoshop", "Adobe Photoshop 2025"] {
            data.extend(utf16(name));
        }
        data.extend([0, 0, 0, 1]);
        self.resources.push((1057, data));
        self
    }

    /// Adds a thumbnail.
    #[must_use]
    pub fn thumbnail(mut self, jpeg: &[u8]) -> Self {
        let mut data = vec![0, 0, 0, 1];
        data.extend([0; 24]);
        data.extend(jpeg);
        self.resources.push((1036, data));
        self
    }

    /// Adds layers with these names, the lowest first.
    #[must_use]
    pub fn layers(mut self, names: &[&str]) -> Self {
        let names = names.iter().map(|name| ((*name).to_owned(), 0));
        self.layers.extend(names);
        self
    }

    /// The file.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = b"8BPS\0".to_vec();
        out.push(if self.large { 2 } else { 1 });
        out.extend([0; 6]);
        out.extend(short(self.channels.len()));
        out.extend(self.size.1.to_be_bytes());
        out.extend(self.size.0.to_be_bytes());
        out.extend(self.bits.to_be_bytes());
        out.extend(self.mode.to_be_bytes());
        out.extend(length(self.table.len(), false));
        out.extend(&self.table);

        let mut resources = Vec::new();
        for (number, data) in &self.resources {
            resources.extend(b"8BIM");
            resources.extend(number.to_be_bytes());
            resources.extend([0, 0]);
            resources.extend(length(data.len(), false));
            resources.extend(data);
            resources.resize(resources.len().next_multiple_of(2), 0);
        }
        out.extend(length(resources.len(), false));
        out.extend(resources);

        let layers = self.layer_section();
        out.extend(length(layers.len(), self.large));
        out.extend(layers);
        out.extend(self.picture());
        out
    }

    fn layer_section(&self) -> Vec<u8> {
        if self.layers.is_empty() && !self.transparent {
            return Vec::new();
        }
        let deep = self.bits > 8;
        let mut info = Vec::new();
        let count = i16::try_from(self.layers.len()).unwrap_or(i16::MAX);
        let below = self.transparent && !deep;
        info.extend(if below { -count } else { count }.to_be_bytes());
        for (name, kind) in &self.layers {
            info.extend(self.record(name, *kind));
        }
        info.resize(info.len().next_multiple_of(4), 0);
        let mut section = Vec::new();
        if deep {
            // The layers have a block of their own after an empty list and
            // an empty mask.
            section.extend(length(0, self.large));
            section.extend([0; 4]);
            let (transparent, layers) = if self.bits == 16 {
                (b"Mt16", b"Lr16")
            } else {
                (b"Mt32", b"Lr32")
            };
            if self.transparent {
                section.extend(b"8BIM");
                section.extend(transparent);
                section.extend(length(0, self.large));
            }
            section.extend(b"8BIM");
            section.extend(layers);
            section.extend(length(info.len(), self.large));
            section.extend(info);
        } else {
            section.extend(length(info.len(), self.large));
            section.extend(info);
            section.extend([0; 4]);
        }
        section
    }

    /// A layer without pixels: its name in question marks and, in a block,
    /// as it is.
    fn record(&self, name: &str, kind: u32) -> Vec<u8> {
        let mut extra = vec![0; 8];
        let short_name: Vec<u8> = name
            .chars()
            .take(255)
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .collect();
        extra.push(u8::try_from(short_name.len()).unwrap_or(255));
        extra.extend(short_name);
        extra.resize(extra.len().next_multiple_of(4), 0);
        let mut block = |key: &[u8; 4], data: Vec<u8>| {
            extra.extend(b"8BIM");
            extra.extend(key);
            extra.extend(length(data.len(), false));
            extra.extend(data);
        };
        block(b"luni", utf16(name));
        block(b"lsct", kind.to_be_bytes().to_vec());

        let mut record = vec![0; 16];
        record.extend(short(1));
        record.extend([0; 2]);
        record.extend(length(2, self.large));
        record.extend(b"8BIMnorm\xff\0\0\0");
        record.extend(length(extra.len(), false));
        record.extend(extra);
        record
    }

    fn picture(&self) -> Vec<u8> {
        let mut out = vec![0, u8::from(self.packed)];
        if !self.packed {
            out.extend(self.channels.concat());
            return out;
        }
        let row = (self.size.0 as usize * usize::from(self.bits)).div_ceil(8);
        let rows: Vec<Vec<u8>> = self
            .channels
            .iter()
            .flat_map(|channel| channel.chunks(row).map(pack))
            .collect();
        for row in &rows {
            let len = length(row.len(), false);
            out.extend(if self.large { &len[..] } else { &len[2..] });
        }
        out.extend(rows.concat());
        out
    }
}

/// Packs a row, runs of three and more equal bytes as such.
fn pack(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut plain: Vec<u8> = Vec::new();
    let flush = |plain: &mut Vec<u8>, out: &mut Vec<u8>| {
        for part in plain.chunks(128) {
            out.push(u8::try_from(part.len() - 1).unwrap_or(127));
            out.extend(part);
        }
        plain.clear();
    };
    for run in row.chunk_by(|a, b| a == b).flat_map(|run| run.chunks(128)) {
        if run.len() < 3 {
            plain.extend(run);
            continue;
        }
        flush(&mut plain, &mut out);
        out.push(u8::try_from(257 - run.len()).unwrap_or(128));
        out.push(run[0]);
    }
    flush(&mut plain, &mut out);
    out
}

/// A text with its length, both in units of 16 bits.
fn utf16(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = length(units.len(), false);
    out.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
    out
}

fn short(value: usize) -> [u8; 2] {
    u16::try_from(value).unwrap_or(u16::MAX).to_be_bytes()
}

fn length(value: usize, long: bool) -> Vec<u8> {
    let bytes = (value as u64).to_be_bytes();
    bytes[if long { 0 } else { 4 }..].to_vec()
}
