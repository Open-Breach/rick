//! What the system connects to when Rick asks it: a plugged-in drive that
//! is not mounted, and a network share by its address (SPEC.md *Network
//! file systems*). Both are jobs around the blocking calls of
//! [`platform::Volumes`]; when one is through, the pane it was asked for
//! in goes to the folder, unless the user has moved it on since.

use std::path::PathBuf;
use std::sync::Arc;

use ext::{Level, Prompts, t};
use model::{PaneId, TabId, UnmountedVolume, Volume, VolumeKind};
use platform::{Platform, ShareAddress, ShareAnswer, ShareQuestion};
use runtime::JobCtx;
use tracing::debug;
use types::{CancelToken, Error, Location, Progress, ProviderId};

use super::{App, Command, Event, Msg};

/// The plugged-in drives that are not mounted; none where the system
/// cannot say, which is no error to show: nobody asked for them.
pub(super) fn unmounted(platform: &dyn Platform) -> Vec<UnmountedVolume> {
    platform.unmounted_volumes().unwrap_or_else(|error| {
        debug!(%error, "unmounted drives not enumerated");
        Vec::new()
    })
}

impl App {
    /// Mounts the drive `device`, one of the model's unmounted ones, and
    /// opens it in the pane.
    pub(super) fn mount_volume(&mut self, pane: PaneId, device: &str, events: &mut Vec<Event>) {
        let Some(volume) = self
            .model
            .unmounted
            .iter()
            .find(|volume| volume.device == device)
        else {
            events.push(Event::Notify {
                level: Level::Warning,
                text: t!("notice-drive-gone", device = device.to_owned()),
            });
            return;
        };
        let (name, device) = (volume.name.clone(), volume.device.clone());
        self.reach_folder(
            pane,
            t!("job-mount-drive", name = name.clone()),
            t!("job-mounting-drive", name = name),
            move |platform, cancel| platform.mount_volume(&device, cancel),
        );
    }

    /// Hands the address of a share to the system and opens the folder it
    /// is at in the pane.
    pub(super) fn connect_share(&mut self, pane: PaneId, address: ShareAddress) {
        let name = address_name(&address);
        let prompts = Arc::clone(&self.prompts);
        self.reach_folder(
            pane,
            t!("job-connect-share", name = name.clone()),
            t!("job-connecting-share", name = name),
            move |platform, cancel| {
                let ask = |question| answer(&prompts, &address, question, cancel);
                platform.connect_share(&address, &ask, cancel)
            },
        );
    }

    /// Runs `reach`, which blocks until the system has the folder it
    /// returns, as a job; then lists the volumes again and sends the pane
    /// to the folder.
    fn reach_folder(
        &mut self,
        pane: PaneId,
        name: String,
        doing: String,
        reach: impl FnOnce(&dyn Platform, &CancelToken) -> Result<PathBuf, Error> + Send + 'static,
    ) {
        let from = self
            .model
            .active_tab(pane)
            .map(|(id, tab)| (id, tab.location.clone()));
        let platform = Arc::clone(&self.platform);
        let tx = self.mailbox.clone();
        let handle = self.jobs.spawn_named(name, move |job: JobCtx| async move {
            job.progress.report(Progress::Message(doing));
            let cancel = job.cancel.clone();
            runtime::handle()
                .spawn_blocking(move || {
                    let folder = reach(&*platform, &cancel)?;
                    tx.send(Msg::Volumes(platform.volumes()));
                    tx.send(Msg::Unmounted(unmounted(&*platform)));
                    if let Some((tab, from)) = from {
                        tx.send(Msg::FolderReached {
                            pane,
                            tab,
                            from,
                            folder,
                        });
                    }
                    Ok(())
                })
                .await
                .unwrap_or_else(|join| Err(Error::Io(std::io::Error::other(join))))
        });
        self.pane_jobs.insert(handle.id, pane);
    }

    /// The folder a job of [`reach_folder`](Self::reach_folder) was for is
    /// there: the pane goes to it, unless it has moved on meanwhile.
    pub(super) fn folder_reached(
        &mut self,
        pane: PaneId,
        tab: TabId,
        from: &Location,
        folder: &std::path::Path,
        events: &mut Vec<Event>,
    ) {
        let stayed = self
            .model
            .active_tab(pane)
            .is_some_and(|(id, shown)| id == tab && shown.location == *from);
        if stayed {
            let to = Location::new(ProviderId::LOCAL, platform::paths::from_path(folder));
            // The address may name a folder of the share that is not there:
            // the pane then shows the deepest one that is, and says so.
            self.dispatch(Command::GoTo { pane, to }, events);
        }
    }

    /// Takes over the drives that are not mounted, without those the list
    /// of volumes has by now: the two are read one after the other.
    pub(super) fn set_unmounted(&mut self, mut unmounted: Vec<UnmountedVolume>) {
        unmounted.retain(|drive| !is_mounted(drive, &self.model.volumes));
        self.model.unmounted = unmounted;
    }
}

/// What a row of `volume` says for `name`, the volume's own name or that
/// with its mount point after it ([`Volume::names_among`]): *projects on
/// nas* in the language in use. The platform names a connected share so,
/// in English; every other volume has a name somebody gave it, which
/// stands as it is.
#[must_use]
pub fn volume_name(volume: &Volume, name: &str) -> String {
    let own = volume.mount_point.file_name();
    if volume.kind != VolumeKind::Network || own.is_some_and(|own| *own == *volume.name) {
        return name.to_owned();
    }
    match (
        share_name(&volume.name),
        name.strip_prefix(volume.name.as_str()),
    ) {
        (Some(share), Some(after)) => format!("{share}{after}"),
        _ => name.to_owned(),
    }
}

/// What `address` is called for the user, as [`volume_name`] says a share
/// that is connected.
fn address_name(address: &ShareAddress) -> String {
    let label = address.label();
    share_name(&label).unwrap_or(label)
}

/// The platform's `projects on nas` in the language in use; `None` for any
/// other name. A host's name has no space in it.
fn share_name(label: &str) -> Option<String> {
    let (share, host) = label.rsplit_once(" on ")?;
    (!share.is_empty() && !host.contains(char::is_whitespace))
        .then(|| t!("volume-share-on", share = share, host = host))
}

/// Whether `drive` is one of `volumes`.
fn is_mounted(drive: &UnmountedVolume, volumes: &[Volume]) -> bool {
    volumes
        .iter()
        .any(|volume| volume.device.as_deref() == Some(&drive.device))
}

/// Puts what the system asks while it connects to `address` to the user,
/// from the job's blocking thread; `None` when the dialogue was dismissed
/// or the job cancelled. The password goes to the system and nowhere else.
fn answer(
    prompts: &Prompts,
    address: &ShareAddress,
    question: ShareQuestion,
    cancel: &CancelToken,
) -> Option<ShareAnswer> {
    let name = address_name(address);
    let asked = async {
        match question {
            ShareQuestion::Password { user, guest, again } => {
                let mut text = String::new();
                if again {
                    text.push_str(&t!("share-password-refused"));
                    text.push(' ');
                }
                // The address knows its user; the system names its own
                // choice where the address does not.
                text.push_str(&match address.user.clone().or(user) {
                    Some(user) => t!("share-password-of", name = name.clone(), user = user),
                    None => t!("share-password-text", name = name.clone()),
                });
                if guest {
                    text.push(' ');
                    text.push_str(&t!("share-password-guest"));
                }
                text.push(' ');
                text.push_str(&t!("share-password-kept-nowhere"));
                prompts
                    .secret(t!("share-password-title", name = name), text, None)
                    .await
                    .map(|(password, _)| ShareAnswer::Password(password))
            }
            ShareQuestion::Choice { text, options } => {
                // The last answer is the careful one: *No*, *Cancel*.
                let last = options.len().checked_sub(1)?;
                prompts
                    .choose(
                        t!("job-connect-share", name = name),
                        text,
                        options,
                        last,
                        true,
                    )
                    .await
                    .map(ShareAnswer::Choice)
            }
        }
    };
    runtime::handle().block_on(async {
        tokio::select! {
            answer = asked => answer,
            () = cancel.cancelled() => None,
        }
    })
}
