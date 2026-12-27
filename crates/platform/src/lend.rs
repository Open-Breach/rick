//! The platform as the services an extension is lent: `ext`'s [`Host`] over
//! a [`Platform`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{ElevatedOutput, Host, TrashedItem};
use types::Error;

use crate::Platform;

/// `platform` as the services a registry lends its extensions
/// (`Registry::with_host`): the short list of specs/plugin-boundary.md §9
/// and nothing beyond it.
///
/// ```
/// use std::sync::Arc;
///
/// let registry = ext::Registry::with_host(platform::lend(Arc::new(platform::Native::new())));
/// assert!(registry.host().is_some());
/// ```
#[must_use]
pub fn lend(platform: Arc<dyn Platform>) -> Arc<dyn Host> {
    Arc::new(Lent(platform))
}

/// The platform behind the services.
struct Lent(Arc<dyn Platform>);

impl Host for Lent {
    fn config_dir(&self) -> Result<PathBuf, Error> {
        Ok(self.0.config_dir())
    }

    fn home_dir(&self) -> Result<PathBuf, Error> {
        Ok(self.0.home_dir())
    }

    fn volumes(&self) -> Result<Vec<ext::host::Volume>, Error> {
        let volumes = self.0.volumes()?;
        Ok(volumes
            .into_iter()
            .map(|volume| ext::host::Volume {
                app_image: volume.is_app_image(),
                mount_point: volume.mount_point,
                free: volume.free,
            })
            .collect())
    }

    fn trash(&self, path: &Path) -> Result<TrashedItem, Error> {
        self.0.trash(path)
    }

    fn list_trash(&self) -> Result<Vec<TrashedItem>, Error> {
        self.0.list()
    }

    fn restore_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        self.0.restore(item)
    }

    fn delete_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        self.0.remove(item)
    }

    fn empty_trash(&self) -> Result<(), Error> {
        self.0.empty()
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, Error> {
        self.0.get_secret(key)
    }

    fn store_secret(&self, key: &str, secret: &str) -> Result<(), Error> {
        self.0.store_secret(key, secret)
    }

    fn remove_secret(&self, key: &str) -> Result<(), Error> {
        self.0.remove_secret(key)
    }

    fn run_detached(&self, program: &Path, args: &[OsString], dir: &Path) -> Result<(), Error> {
        self.0.run_detached(program, args, dir)
    }

    fn run_elevated(&self, program: &Path, args: &[OsString]) -> Result<ElevatedOutput, Error> {
        self.0.run_elevated(program, args)
    }

    fn open_terminal(&self, dir: &Path, command: Option<&[String]>) -> Result<(), Error> {
        self.0.open_terminal(dir, command)
    }

    fn clipboard_text(&self) -> Result<Option<String>, Error> {
        self.0.text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clipboard as _, ConfigDir as _, Fake, Secrets as _};

    fn lent() -> (Arc<Fake>, Arc<dyn Host>) {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        (Arc::clone(&fake), lend(fake))
    }

    #[test]
    fn the_folders_the_secrets_and_the_clipboard_are_the_platforms() {
        let (fake, host) = lent();
        assert_eq!(host.config_dir().ok(), Some(fake.config_dir()));
        assert_eq!(host.home_dir().ok(), Some(fake.home_dir()));

        host.store_secret("s3/me/key", "hush")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            fake.get_secret("s3/me/key").ok().flatten().as_deref(),
            Some("hush")
        );
        assert_eq!(
            host.get_secret("s3/me/key").ok().flatten().as_deref(),
            Some("hush")
        );
        host.remove_secret("s3/me/key")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(host.get_secret("s3/me/key").ok().flatten(), None);

        fake.set_text("copied").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            host.clipboard_text().ok().flatten().as_deref(),
            Some("copied")
        );
    }

    #[test]
    fn a_trashed_item_is_listed_restored_and_deleted() {
        let (_fake, host) = lent();
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "a").unwrap_or_else(|e| panic!("{e}"));

        let item = host.trash(&file).unwrap_or_else(|e| panic!("{e}"));
        assert!(!file.exists());
        assert_eq!(host.list_trash().ok().as_deref(), Some(&[item.clone()][..]));
        host.restore_trashed(&item)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(file.exists());

        let item = host.trash(&file).unwrap_or_else(|e| panic!("{e}"));
        host.delete_trashed(&item).unwrap_or_else(|e| panic!("{e}"));
        assert!(!item.trashed.exists());
        host.trash(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        host.empty_trash().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(host.list_trash().ok().as_deref(), Some(&[][..]));
    }

    /// The volumes come with what the installer asks about them.
    #[test]
    fn a_volume_says_whether_an_appimage_mounted_it() {
        let (fake, host) = lent();
        fake.add_volume(crate::Volume {
            name: "Tool".to_owned(),
            mount_point: PathBuf::from("/tmp/.mount_ToolXyz"),
            kind: crate::VolumeKind::Fixed,
            fs_type: "fuse.Tool".to_owned(),
            device: None,
            total: None,
            free: Some(7),
            read_only: true,
            system: true,
        });
        let volumes = host.volumes().unwrap_or_else(|e| panic!("{e}"));
        let apps: Vec<_> = volumes.iter().filter(|v| v.app_image).collect();
        assert_eq!(apps.len(), 1, "{volumes:?}");
        assert_eq!(apps[0].mount_point, Path::new("/tmp/.mount_ToolXyz"));
        assert_eq!(apps[0].free, Some(7));
    }

    #[test]
    fn programs_and_the_terminal_start_through_the_platform() {
        let (fake, host) = lent();
        let command = ["ssh".to_owned(), "box".to_owned()];
        host.open_terminal(Path::new("/tmp"), Some(&command))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fake.terminals().len(), 1);
        let _ = host.run_elevated(Path::new("/usr/bin/true"), &["x".into()]);
        assert_eq!(fake.elevated().len(), 1);
        host.run_detached(Path::new("/opt/app"), &[], Path::new("/opt"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fake.ran().len(), 1);
    }
}
