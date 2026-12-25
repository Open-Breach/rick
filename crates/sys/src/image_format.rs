//! The disk-image formats, by file name.

/// A disk-image format, by the file's extension: what the *Mount* action
/// asks `platform::Mount::mountable` about and what the archive provider browses
/// (SPEC.md "Disk images").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// An ISO 9660 or UDF disc image, `.iso`.
    Iso,
    /// A raw image of a disk or a partition, `.img`, `.ima`, `.raw`.
    Img,
    /// An Apple disk image, `.dmg`.
    Dmg,
    /// A Virtual PC or `Hyper-V` disk, `.vhd`.
    Vhd,
    /// A `Hyper-V` disk, `.vhdx`.
    Vhdx,
    /// A `VMware` disk, `.vmdk`.
    Vmdk,
    /// A `VirtualBox` disk, `.vdi`.
    Vdi,
    /// A QEMU copy-on-write disk, `.qcow2` or `.qcow`.
    Qcow2,
}

impl ImageFormat {
    /// Every format, in the order of the spec's Disk images table.
    pub const ALL: [Self; 8] = [
        Self::Iso,
        Self::Img,
        Self::Dmg,
        Self::Vhd,
        Self::Vhdx,
        Self::Vmdk,
        Self::Vdi,
        Self::Qcow2,
    ];

    /// The format a file name's extension names, if any; case does not
    /// matter.
    #[must_use]
    pub fn for_name(name: &str) -> Option<Self> {
        let (stem, ext) = name.rsplit_once('.')?;
        if stem.is_empty() {
            return None;
        }
        Some(match ext.to_ascii_lowercase().as_str() {
            "iso" => Self::Iso,
            "img" | "ima" | "raw" => Self::Img,
            "dmg" => Self::Dmg,
            "vhd" => Self::Vhd,
            "vhdx" => Self::Vhdx,
            "vmdk" => Self::Vmdk,
            "vdi" => Self::Vdi,
            "qcow2" | "qcow" => Self::Qcow2,
            _ => return None,
        })
    }

    /// The format's name for messages: `ISO`, `raw image`, `DMG`, …
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Iso => "ISO",
            Self::Img => "raw image",
            Self::Dmg => "DMG",
            Self::Vhd => "VHD",
            Self::Vhdx => "VHDX",
            Self::Vmdk => "VMDK",
            Self::Vdi => "VDI",
            Self::Qcow2 => "QCOW2",
        }
    }
}
