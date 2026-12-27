//! The plugged-in drives nothing has mounted, and mounting one: udisks2
//! over the system bus. What udisks says of each file system decides
//! whether it is offered ([`offered`]); Rick guesses nothing from a device
//! name and never runs `mount` itself.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use types::{CancelToken, Error};
use zbus::DBusError as _;
use zbus::fdo::ManagedObjects;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use crate::traits::{UnmountedVolume, VolumeKind};

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";

/// How long udisks may take to say what is there.
const LIST: Duration = Duration::from_secs(5);
/// How long mounting may take: a check of a large file system, and the
/// system asking for the administrator's password.
const MOUNT: Duration = Duration::from_secs(120);

/// The properties of one interface of one object.
type Properties = HashMap<String, OwnedVariant>;

/// The interface `name` of an object, when it has it.
fn interface<'a>(objects: &'a ManagedObjects, path: &str, name: &str) -> Option<&'a Properties> {
    objects
        .iter()
        .find(|(own, _)| own.as_str() == path)?
        .1
        .iter()
        .find(|(own, _)| own.as_str() == name)
        .map(|(_, properties)| properties)
}

/// The property `name`; `None` when it is missing or of another type.
fn get<'a, T>(properties: &'a Properties, name: &str) -> Option<T>
where
    T: TryFrom<&'a Variant<'a>>,
{
    let value: &Variant<'_> = properties.get(name)?;
    T::try_from(value).ok()
}

/// A path as udisks gives it: bytes that end in a NUL.
fn path_of(value: &Variant<'_>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    let mut bytes = Vec::<u8>::try_from(value.try_clone().ok()?).ok()?;
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// Where a file system is mounted, by its `MountPoints`.
fn mount_points(filesystem: &Properties) -> Vec<PathBuf> {
    match filesystem.get("MountPoints").map(|value| &**value) {
        Some(Variant::Array(points)) => points.iter().filter_map(path_of).collect(),
        _ => Vec::new(),
    }
}

/// The file systems of `objects` that are offered to be mounted, each with
/// its object: those udisks can mount and nothing has, on a drive it calls
/// removable, which includes every one on USB. Not one it says to ignore
/// or calls the system's own; and since a swap area, a member of an array
/// and an encrypted container are no file systems to it, none of them.
/// An encrypted drive would have to be unlocked first, which is left to
/// the desktop's own tools.
fn offered(objects: &ManagedObjects) -> Vec<(OwnedObjectPath, UnmountedVolume)> {
    let mut found: Vec<_> = objects
        .keys()
        .filter_map(|path| {
            let filesystem = interface(objects, path.as_str(), FILESYSTEM)?;
            let block = interface(objects, path.as_str(), BLOCK)?;
            let text = |properties: &Properties, name: &str| {
                get::<&str>(properties, name).map_or_default(|text| text.trim().to_owned())
            };
            // What udisks does not say counts against the drive.
            if text(block, "IdUsage") != "filesystem"
                || get::<bool>(block, "HintIgnore") != Some(false)
                || get::<bool>(block, "HintSystem") != Some(false)
                || !mount_points(filesystem).is_empty()
            {
                return None;
            }
            let drive = match block.get("Drive").map(|value| &**value) {
                Some(Variant::ObjectPath(drive)) => interface(objects, drive.as_str(), DRIVE)?,
                _ => return None,
            };
            if get::<bool>(drive, "Removable") != Some(true) {
                return None;
            }
            let device = path_of(block.get("Device")?)?.to_str()?.to_owned();
            let model = format!("{} {}", text(drive, "Vendor"), text(drive, "Model"));
            let name = [text(block, "IdLabel"), model.trim().to_owned()]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_else(|| device.clone());
            Some((
                path.clone(),
                UnmountedVolume {
                    name,
                    kind: if get::<bool>(drive, "Optical") == Some(true) {
                        VolumeKind::Optical
                    } else {
                        VolumeKind::Removable
                    },
                    fs_type: text(block, "IdType"),
                    size: get::<u64>(block, "Size").filter(|size| *size > 0),
                    device,
                },
            ))
        })
        .collect();
    found.sort_by(|a, b| a.1.device.cmp(&b.1.device));
    found
}

/// The error of a call to udisks: what it said, without the bus's words
/// around it.
fn bus_error(error: zbus::Error) -> Error {
    match error {
        zbus::Error::MethodError(name, said, _) => match name.as_str() {
            "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed" => Error::Cancelled,
            _ => Error::Io(std::io::Error::other(
                said.unwrap_or_else(|| name.to_string()),
            )),
        },
        // The errors D-Bus itself defines.
        zbus::Error::FDO(error) => match *error {
            zbus::fdo::Error::ServiceUnknown(_) => Error::Unsupported(
                "udisks is not installed, and Rick mounts drives through nothing else \
                 (the package udisks2)",
            ),
            error => Error::Io(std::io::Error::other(
                error
                    .description()
                    .map_or_else(|| error.name().to_string(), str::to_owned),
            )),
        },
        error => Error::Io(std::io::Error::other(format!("the system bus: {error}"))),
    }
}

/// The system bus, or the one at `address`, and everything udisks knows.
async fn objects(address: Option<&str>) -> Result<(zbus::Connection, ManagedObjects), Error> {
    let connection = match address {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::system(),
    }
    .build()
    .await
    .map_err(bus_error)?;
    let objects = connection
        .call_method(Some(SERVICE), ROOT, Some(MANAGER), "GetManagedObjects", &())
        .await
        .map_err(bus_error)?
        .body()
        .deserialize()
        .map_err(bus_error)?;
    Ok((connection, objects))
}

/// Waits for `work` on this thread, which is none of the runtime's own,
/// until it is done, `cancel` is cancelled or `limit` is over.
fn wait<T>(
    work: impl Future<Output = Result<T, Error>>,
    cancel: &CancelToken,
    limit: Duration,
) -> Result<T, Error> {
    runtime::handle().block_on(async {
        tokio::select! {
            result = work => result,
            () = cancel.cancelled() => Err(Error::Cancelled),
            () = tokio::time::sleep(limit) => Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "udisks did not answer in time",
            ))),
        }
    })
}

/// The file systems that can be mounted, on the bus at `address`, the
/// system's for `None`.
pub(super) fn list(address: Option<&str>) -> Result<Vec<UnmountedVolume>, Error> {
    let listed = wait(objects(address), &CancelToken::new(), LIST);
    let (_, objects) = listed?;
    Ok(offered(&objects)
        .into_iter()
        .map(|(_, volume)| volume)
        .collect())
}

/// Mounts `device` where the desktop mounts what is plugged in, and says
/// where that is. Only a device that is offered at this moment
/// ([`offered`]), or one that something else mounted just now.
pub(super) fn mount(
    address: Option<&str>,
    device: &str,
    cancel: &CancelToken,
) -> Result<PathBuf, Error> {
    let work = async {
        let (connection, known) = objects(address).await?;
        let Some((path, _)) = offered(&known)
            .into_iter()
            .find(|(_, volume)| volume.device == device)
        else {
            // The desktop was faster.
            return mounted_at(&known, device).ok_or(Error::NotFound);
        };
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let answer = connection
            .call_method(Some(SERVICE), &path, Some(FILESYSTEM), "Mount", &(options,))
            .await;
        match answer {
            Ok(answer) => answer
                .body()
                .deserialize::<String>()
                .map(PathBuf::from)
                .map_err(bus_error),
            Err(zbus::Error::MethodError(name, ..))
                if name.as_str() == "org.freedesktop.UDisks2.Error.AlreadyMounted" =>
            {
                let (_, now) = objects(address).await?;
                mounted_at(&now, device).ok_or(Error::NotFound)
            }
            Err(error) => Err(bus_error(error)),
        }
    };
    wait(work, cancel, MOUNT)
}

/// Where a removable `device` is mounted, if it is.
fn mounted_at(objects: &ManagedObjects, device: &str) -> Option<PathBuf> {
    objects.keys().find_map(|path| {
        let block = interface(objects, path.as_str(), BLOCK)?;
        let own = path_of(block.get("Device")?)?;
        if own.as_os_str() != device || get::<bool>(block, "HintSystem") != Some(false) {
            return None;
        }
        mount_points(interface(objects, path.as_str(), FILESYSTEM)?)
            .into_iter()
            .next()
    })
}

#[cfg(test)]
// The interfaces of the stand-in for udisks take what the bus gives them
// and answer most properties the same for every device.
#[allow(
    clippy::unused_self,
    clippy::unnecessary_literal_bound,
    clippy::needless_pass_by_value
)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A block device as udisks serves it.
    #[derive(Clone)]
    struct Block {
        name: &'static str,
        label: &'static str,
        usage: &'static str,
        ignore: bool,
        system: bool,
        drive: &'static str,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Block")]
    impl Block {
        #[zbus(property)]
        fn device(&self) -> Vec<u8> {
            format!("/dev/{}\0", self.name).into_bytes()
        }
        #[zbus(property)]
        fn id_label(&self) -> &str {
            self.label
        }
        #[zbus(property)]
        fn id_usage(&self) -> &str {
            self.usage
        }
        #[zbus(property)]
        fn id_type(&self) -> &str {
            "vfat"
        }
        #[zbus(property)]
        fn size(&self) -> u64 {
            32_000_000_000
        }
        #[zbus(property)]
        fn hint_ignore(&self) -> bool {
            self.ignore
        }
        #[zbus(property)]
        fn hint_system(&self) -> bool {
            self.system
        }
        #[zbus(property)]
        fn drive(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(self.drive).unwrap_or_else(|e| panic!("{e}"))
        }
    }

    struct Drive {
        removable: bool,
        optical: bool,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
    impl Drive {
        #[zbus(property)]
        fn removable(&self) -> bool {
            self.removable
        }
        #[zbus(property)]
        fn optical(&self) -> bool {
            self.optical
        }
        #[zbus(property)]
        fn vendor(&self) -> &'static str {
            "Kingston"
        }
        #[zbus(property)]
        fn model(&self) -> &'static str {
            "DataTraveler"
        }
    }

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
    enum Refused {
        #[zbus(error)]
        ZBus(zbus::Error),
        NotAuthorizedDismissed(String),
        Failed(String),
    }

    struct Filesystem {
        name: &'static str,
        mounted: Arc<Mutex<Vec<&'static str>>>,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
    impl Filesystem {
        #[zbus(property)]
        fn mount_points(&self) -> Vec<Vec<u8>> {
            let mounted = self.mounted.lock().unwrap_or_else(|e| panic!("{e}"));
            mounted
                .iter()
                .filter(|name| **name == self.name)
                .map(|name| format!("/run/media/me/{name}\0").into_bytes())
                .collect()
        }

        fn mount(&self, options: HashMap<String, OwnedVariant>) -> Result<String, Refused> {
            assert!(options.is_empty());
            match self.name {
                "sdc1" => return Err(Refused::Failed("wrong fs type".into())),
                "sdd1" => return Err(Refused::NotAuthorizedDismissed("dismissed".into())),
                _ => {}
            }
            let mut mounted = self.mounted.lock().unwrap_or_else(|e| panic!("{e}"));
            mounted.push(self.name);
            Ok(format!("/run/media/me/{}", self.name))
        }
    }

    const USB: &str = "/org/freedesktop/UDisks2/drives/usb";
    const INTERNAL: &str = "/org/freedesktop/UDisks2/drives/internal";
    const DISC: &str = "/org/freedesktop/UDisks2/drives/disc";

    fn blocks() -> Vec<Block> {
        let plain = Block {
            name: "",
            label: "",
            usage: "filesystem",
            ignore: false,
            system: false,
            drive: USB,
        };
        let block = |name| Block {
            name,
            ..plain.clone()
        };
        vec![
            Block {
                label: "STICK",
                ..block("sdb1")
            },
            block("sdc1"),
            block("sdd1"),
            Block {
                label: "Film",
                drive: DISC,
                ..block("sr0")
            },
            // Everything below is never offered.
            Block {
                label: "Windows",
                system: true,
                drive: INTERNAL,
                ..block("nvme0n1p3")
            },
            Block {
                label: "Data",
                drive: INTERNAL,
                ..block("sda1")
            },
            Block {
                label: "HIDDEN",
                ignore: true,
                ..block("sdb2")
            },
            Block {
                label: "EFI",
                system: true,
                ..block("sdb3")
            },
            Block {
                usage: "other",
                ..block("sdb4")
            },
            Block {
                usage: "crypto",
                ..block("sdb5")
            },
            Block {
                usage: "raid",
                ..block("sdb6")
            },
            Block {
                label: "image",
                drive: "/",
                ..block("loop3")
            },
        ]
    }

    /// Serves the blocks on a private bus.
    async fn serve(address: &str) -> zbus::Connection {
        let connection = zbus::connection::Builder::address(address)
            .name(SERVICE)
            .serve_at(ROOT, zbus::fdo::ObjectManager)
            .build()
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let server = connection.object_server();
        for (path, removable, optical) in [
            (USB, true, false),
            (INTERNAL, false, false),
            (DISC, true, true),
        ] {
            let added = server.at(path, Drive { removable, optical }).await;
            assert!(added.unwrap_or_else(|e| panic!("{e}")).is_none());
        }
        let mounted = Arc::new(Mutex::new(Vec::new()));
        for block in blocks() {
            let path = format!("{ROOT}/block_devices/{}", block.name);
            let filesystem = Filesystem {
                name: block.name,
                mounted: Arc::clone(&mounted),
            };
            // Swap, a RAID member and an encrypted container are no file
            // system to udisks; one that claims to be is judged by its use.
            server
                .at(path.as_str(), filesystem)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            server
                .at(path.as_str(), block)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
        }
        connection
    }

    #[test]
    fn only_plugged_in_drives_are_offered_and_one_is_mounted() {
        let Some(bus) = crate::appearance::portal_tests::bus() else {
            return;
        };
        let address = bus.address.as_str();
        let service = runtime::block_on(serve(address));
        let devices = || -> Vec<(String, String)> {
            list(Some(address))
                .unwrap_or_else(|e| panic!("{e}"))
                .into_iter()
                .map(|volume| (volume.device, volume.name))
                .collect()
        };
        let model = "Kingston DataTraveler".to_owned();
        assert_eq!(
            devices(),
            [
                ("/dev/sdb1".to_owned(), "STICK".to_owned()),
                ("/dev/sdc1".to_owned(), model.clone()),
                ("/dev/sdd1".to_owned(), model),
                ("/dev/sr0".to_owned(), "Film".to_owned()),
            ]
        );
        let listed = list(Some(address)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(listed[0].kind, VolumeKind::Removable);
        assert_eq!(listed[0].fs_type, "vfat");
        assert_eq!(listed[0].size, Some(32_000_000_000));
        assert_eq!(listed[3].kind, VolumeKind::Optical);

        let token = CancelToken::new();
        let mount = |device: &str| mount(Some(address), device, &token);
        let stick = PathBuf::from("/run/media/me/sdb1");
        assert_eq!(mount("/dev/sdb1").ok(), Some(stick.clone()));
        assert!(devices().iter().all(|(device, _)| device != "/dev/sdb1"));
        // Mounted by now: the same place.
        assert_eq!(mount("/dev/sdb1").ok(), Some(stick));
        // What is not offered is not mounted, whoever asks.
        for device in [
            "/dev/nvme0n1p3",
            "/dev/sda1",
            "/dev/sdb2",
            "/dev/sdb5",
            "sdb1",
        ] {
            assert!(
                matches!(mount(device), Err(Error::NotFound)),
                "{device} was mounted"
            );
        }
        // What udisks says is what the user reads.
        assert_eq!(
            mount("/dev/sdc1").err().map(|e| e.to_string()).as_deref(),
            Some("I/O error: wrong fs type")
        );
        assert!(matches!(mount("/dev/sdd1"), Err(Error::Cancelled)));
        token.cancel();
        assert!(matches!(mount("/dev/sr0"), Err(Error::Cancelled)));
        drop(service);
    }

    #[test]
    fn a_system_without_udisks_says_so() {
        let Some(bus) = crate::appearance::portal_tests::bus() else {
            return;
        };
        let error = list(Some(&bus.address));
        assert!(
            matches!(&error, Err(Error::Unsupported(text)) if text.contains("udisks2")),
            "{error:?}"
        );
    }
}
