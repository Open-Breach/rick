//! The desktop's light-or-dark answer on Linux (issue 336), where winit
//! asks the desktop nothing: its `Window::theme` is `None` on X11 and only
//! the app's own choice on Wayland, and no `ThemeChanged` ever comes, so
//! egui's *System* followed nothing on any Linux desktop.
//!
//! The answer comes from the settings portal, `org.freedesktop.appearance`
//! `color-scheme` (`1` dark, `2` light, `0` no preference), and its
//! `SettingChanged` signal for the live switch. Where there is no portal
//! on the session bus, GNOME's own `org.gnome.desktop.interface
//! color-scheme` (`prefer-dark`, `prefer-light`, `default`) through
//! `gsettings`, and `gsettings monitor` for the switch. No preference,
//! and no answer at all, read as `None`: Rick then behaves as before. On
//! macOS and Windows the window system carries the answer and nothing is
//! read here.

use crate::traits::{AccentChanged, ColorScheme, SchemeChanged};

/// The scheme the portal's `color-scheme` value names.
#[must_use]
pub fn of_portal(value: u32) -> Option<ColorScheme> {
    match value {
        1 => Some(ColorScheme::Dark),
        2 => Some(ColorScheme::Light),
        _ => None,
    }
}

/// The scheme GNOME's `color-scheme` setting names, as `gsettings` prints
/// it (`'prefer-dark'`) or as its monitor does (`color-scheme:
/// 'prefer-dark'`).
#[must_use]
pub fn of_gnome(text: &str) -> Option<ColorScheme> {
    let value = text.rsplit(':').next().unwrap_or(text);
    match value.trim().trim_matches(['\'', '"']) {
        "prefer-dark" => Some(ColorScheme::Dark),
        "prefer-light" => Some(ColorScheme::Light),
        _ => None,
    }
}

/// The accent colour the portal's `accent-color` value names: three
/// numbers from 0 to 1 for red, green and blue; one out of that range
/// means no accent.
#[must_use]
pub fn accent_of_portal(red: f64, green: f64, blue: f64) -> Option<[u8; 3]> {
    let channel = |v: f64| {
        (0.0..=1.0)
            .contains(&v)
            // In range, so the product is 0 to 255 and the cast exact.
            .then(|| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let byte = (v * 255.0).round() as u8;
                byte
            })
    };
    Some([channel(red)?, channel(green)?, channel(blue)?])
}

/// The accent colour GNOME's `accent-color` setting names (GNOME 47 and
/// later), as `gsettings` prints it or as its monitor does: one of nine
/// names, with the colour GNOME gives each.
#[must_use]
pub fn accent_of_gnome(text: &str) -> Option<[u8; 3]> {
    let value = text.rsplit(':').next().unwrap_or(text);
    Some(match value.trim().trim_matches(['\'', '"']) {
        "blue" => [0x35, 0x84, 0xe4],
        "teal" => [0x21, 0x90, 0xa4],
        "green" => [0x3a, 0x94, 0x4a],
        "yellow" => [0xc8, 0x88, 0x00],
        "orange" => [0xed, 0x5b, 0x00],
        "red" => [0xe6, 0x2d, 0x42],
        "pink" => [0xd5, 0x61, 0x99],
        "purple" => [0x91, 0x41, 0xac],
        "slate" => [0x6f, 0x83, 0x96],
        _ => return None,
    })
}

/// Follows the desktop's light-or-dark answer, calling `changed` with it
/// now and with each change, on the process-wide runtime.
pub fn watch(changed: SchemeChanged) {
    #[cfg(target_os = "linux")]
    linux::watch(None, &linux::SCHEME, changed);
    #[cfg(not(target_os = "linux"))]
    let _ = changed;
}

/// Follows the desktop's accent colour (issue 339), as [`watch`] follows
/// its light or dark. On Linux, in this order ([`Fallback`]): the
/// portal's `accent-color` where it reports one; the `accent` of
/// Omarchy's current theme where an Omarchy theme folder exists
/// ([`omarchy`]); GNOME's `accent-color`, read only on a GNOME desktop
/// ([`is_gnome`]); else none, Rick's blue. On macOS and Windows the
/// accent the system settings hold, read when Rick starts.
pub fn watch_accent(changed: AccentChanged) {
    #[cfg(target_os = "linux")]
    {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let gnome: Option<GnomeAccent> = is_gnome(desktop.as_deref())
            .then(|| Box::new(|changed| linux::watch_gnome(&linux::ACCENT, &changed)) as _);
        follow_accent(None, omarchy::current_dir(), gnome, changed);
    }
    #[cfg(target_os = "macos")]
    {
        runtime::handle().spawn_blocking(move || changed(other::macos_accent()));
    }
    #[cfg(windows)]
    {
        runtime::handle().spawn_blocking(move || changed(other::windows_accent()));
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = changed;
}

#[cfg(target_os = "linux")]
pub use linux::{ACCENT, SCHEME, Setting, watch_portal_at};

#[cfg(target_os = "linux")]
use std::sync::Arc;

/// Whether `XDG_CURRENT_DESKTOP` (a colon-separated list, `ubuntu:GNOME`)
/// names GNOME: only there is GNOME's own accent setting read, so that its
/// default, `blue`, left behind on another desktop says nothing.
#[must_use]
pub fn is_gnome(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|desktops| {
        desktops
            .split(':')
            .any(|desktop| desktop.trim().eq_ignore_ascii_case("GNOME"))
    })
}

/// What follows GNOME's accent setting, calling its argument with each
/// answer: `gsettings` in Rick, a stand-in in a test.
#[cfg(target_os = "linux")]
pub type GnomeAccent = Box<dyn FnOnce(AccentChanged) + Send>;

/// The three Linux sources wired into one [`Fallback`]: the portal of the
/// bus at `address` (the session bus for `None`), Omarchy's `current`
/// folder where there is one, and `gnome` where it is given.
#[cfg(target_os = "linux")]
pub fn follow_accent(
    address: Option<String>,
    omarchy: Option<std::path::PathBuf>,
    gnome: Option<GnomeAccent>,
    changed: AccentChanged,
) {
    let all = Arc::new(Fallback::new(changed));
    let portal = Arc::clone(&all);
    runtime::handle().spawn(async move {
        let heard: AccentChanged = Arc::new(move |accent| portal.portal(accent));
        if let Err(error) = watch_portal_at(address.as_deref(), &ACCENT, &heard).await {
            tracing::debug!(%error, "no settings portal for the accent");
        }
    });
    if let Some(current) = omarchy {
        let heard = Arc::clone(&all);
        omarchy::watch(current, Arc::new(move |accent| heard.omarchy(accent)));
    }
    if let Some(gnome) = gnome {
        let heard = Arc::clone(&all);
        runtime::handle()
            .spawn_blocking(move || gnome(Arc::new(move |accent| heard.gnome(accent))));
    }
}

/// The three sources of the accent on Linux, in order: the settings
/// portal, Omarchy's theme file, GNOME's setting. Each keeps its latest
/// answer; `changed` hears the first that has an accent, or none, and
/// only when that differs from what it heard last.
pub struct Fallback {
    changed: AccentChanged,
    state: std::sync::Mutex<FallbackState>,
}

#[derive(Default)]
struct FallbackState {
    portal: Option<[u8; 3]>,
    omarchy: Option<[u8; 3]>,
    gnome: Option<[u8; 3]>,
    /// Whether `changed` was called yet, and with what.
    told: bool,
    last: Option<[u8; 3]>,
}

impl Fallback {
    /// Sends the combined answer to `changed`.
    #[must_use]
    pub fn new(changed: AccentChanged) -> Self {
        Self {
            changed,
            state: std::sync::Mutex::new(FallbackState::default()),
        }
    }

    /// The settings portal answered.
    pub fn portal(&self, accent: Option<[u8; 3]>) {
        self.update(|state| state.portal = accent);
    }

    /// Omarchy's theme file answered.
    pub fn omarchy(&self, accent: Option<[u8; 3]>) {
        self.update(|state| state.omarchy = accent);
    }

    /// GNOME's setting answered.
    pub fn gnome(&self, accent: Option<[u8; 3]>) {
        self.update(|state| state.gnome = accent);
    }

    fn update(&self, set: impl FnOnce(&mut FallbackState)) {
        let now = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            set(&mut state);
            let now = state.portal.or(state.omarchy).or(state.gnome);
            if state.told && state.last == now {
                return;
            }
            state.told = true;
            state.last = now;
            now
        };
        (self.changed)(now);
    }
}

/// The accent of an Omarchy theme's `colors.toml`: its `accent` key, a
/// `#rrggbb` colour (the `#` optional). `None` for a file that is not
/// TOML, has no such key, or holds anything else in it.
#[must_use]
pub fn accent_of_omarchy(text: &str) -> Option<[u8; 3]> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let hex = table.get("accent")?.as_str()?.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Omarchy (issue 339, decided by Serge on 2026-12-02): its theme switch
/// announces no accent through a standard channel, but every theme's
/// colours are in `omarchy/current/theme/colors.toml` under the XDG state
/// folder (`~/.local/state` by default; under `~/.config` in older
/// versions), which the theme switch replaces as a whole folder. Rick only reads that
/// file, never writes it, and follows a switch with inotify on the
/// `current` folder and on the theme folder inside it. A missing file or
/// key, or one that does not read, is no accent: Rick's own blue.
#[cfg(target_os = "linux")]
pub mod omarchy {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use rustix::fs::inotify;

    use crate::traits::AccentChanged;

    /// The theme folder inside `current`, and the file in it.
    const THEME: &str = "theme";
    const COLORS: &str = "colors.toml";
    /// How long a switch is given to settle: the theme switch removes the
    /// folder and moves the next one into its place.
    const SETTLE: Duration = Duration::from_millis(150);

    /// Omarchy's `current` folder, where Omarchy is installed; `None`
    /// elsewhere, where nothing is read or watched. See [`find_current`].
    #[must_use]
    pub fn current_dir() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        find_current(home.as_deref(), state.as_deref())
    }

    /// The first of these that is a folder: `omarchy/current` in the state
    /// folder (`state_home` where it is absolute, else `~/.local/state`),
    /// where Omarchy keeps it now; then `~/.config/omarchy/current`, where
    /// older versions kept it.
    #[must_use]
    pub fn find_current(home: Option<&Path>, state_home: Option<&Path>) -> Option<PathBuf> {
        let state = state_home
            .filter(|dir| dir.is_absolute())
            .map(Path::to_path_buf)
            .or_else(|| home.map(|home| home.join(".local/state")));
        [
            state.map(|state| state.join("omarchy/current")),
            home.map(|home| home.join(".config/omarchy/current")),
        ]
        .into_iter()
        .flatten()
        .find(|dir| dir.is_dir())
    }

    /// The accent in `current/theme/colors.toml` now.
    #[must_use]
    pub fn read(current: &Path) -> Option<[u8; 3]> {
        let text = std::fs::read_to_string(current.join(THEME).join(COLORS)).ok()?;
        super::accent_of_omarchy(&text)
    }

    /// Calls `changed` with the accent of `current` now, then after every
    /// change to the theme folder or its `colors.toml`, on a thread of its
    /// own for as long as Rick runs. Where inotify cannot be set up, the
    /// accent is read once.
    pub fn watch(current: PathBuf, changed: AccentChanged) {
        let spawned = std::thread::Builder::new()
            .name("omarchy-accent".to_owned())
            .spawn(move || follow(&current, &changed));
        if let Err(error) = spawned {
            tracing::debug!(%error, "Omarchy's accent is not followed");
        }
    }

    fn follow(current: &Path, changed: &AccentChanged) {
        changed(read(current));
        let Ok(fd) = inotify::init(inotify::CreateFlags::CLOEXEC) else {
            return;
        };
        let folder = inotify::WatchFlags::CREATE
            | inotify::WatchFlags::DELETE
            | inotify::WatchFlags::MOVED_TO
            | inotify::WatchFlags::MOVED_FROM;
        let file = inotify::WatchFlags::CLOSE_WRITE
            | inotify::WatchFlags::CREATE
            | inotify::WatchFlags::DELETE
            | inotify::WatchFlags::MOVED_TO;
        if inotify::add_watch(&fd, current, folder).is_err() {
            return;
        }
        // The theme folder is replaced on a switch: watched again each time.
        let _ = inotify::add_watch(&fd, current.join(THEME), file);
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        loop {
            let mut events = inotify::Reader::new(&fd, &mut buf);
            if events.next().is_err() {
                return;
            }
            // Let the switch finish, then take what queued meanwhile.
            std::thread::sleep(SETTLE);
            drain(&fd);
            let _ = inotify::add_watch(&fd, current.join(THEME), file);
            changed(read(current));
        }
    }

    /// Reads every event already queued, without waiting for more.
    fn drain(fd: &rustix::fd::OwnedFd) {
        let mut poll = [rustix::event::PollFd::new(fd, rustix::event::PollFlags::IN)];
        let none = rustix::event::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        while rustix::event::poll(&mut poll, Some(&none)).is_ok_and(|ready| ready > 0) {
            let mut events = inotify::Reader::new(fd, &mut buf);
            if events.next().is_err() {
                return;
            }
            while !events.is_buffer_empty() {
                if events.next().is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::Arc;

    use futures::StreamExt as _;
    use zbus::zvariant::{OwnedValue, Value};

    use super::{accent_of_gnome, accent_of_portal, of_gnome, of_portal};
    use crate::traits::ColorScheme;

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const NAMESPACE: &str = "org.freedesktop.appearance";
    const GNOME_SCHEMA: &str = "org.gnome.desktop.interface";

    /// One setting of `org.freedesktop.appearance`, which GNOME's
    /// `org.gnome.desktop.interface` holds under the same key: how each
    /// reads.
    pub struct Setting<T> {
        /// The key in both.
        pub key: &'static str,
        /// The answer a portal value gives.
        pub portal: fn(&Value<'_>) -> Option<T>,
        /// The answer a line of `gsettings` gives.
        pub gnome: fn(&str) -> Option<T>,
    }

    /// Light or dark.
    pub static SCHEME: Setting<ColorScheme> = Setting {
        key: "color-scheme",
        portal: scheme_of,
        gnome: of_gnome,
    };

    /// The accent colour.
    pub static ACCENT: Setting<[u8; 3]> = Setting {
        key: "accent-color",
        portal: accent_of,
        gnome: accent_of_gnome,
    };

    type Changed<T> = Arc<dyn Fn(Option<T>) + Send + Sync>;

    /// The portal first; GNOME's setting where there is no portal.
    pub(super) fn watch<T: Send + 'static>(
        address: Option<String>,
        setting: &'static Setting<T>,
        changed: Changed<T>,
    ) {
        runtime::handle().spawn(async move {
            if let Err(error) = watch_portal(address.as_deref(), setting, &changed).await {
                tracing::debug!(%error, key = setting.key, "no settings portal; GNOME's setting instead");
                let _ = runtime::handle()
                    .spawn_blocking(move || watch_gnome(setting, &changed))
                    .await;
            }
        });
    }

    /// The portal of the bus at `address` (the session bus for `None`):
    /// what a test runs against a portal of its own. Answers through
    /// `changed` as [`super::watch`] does; `Err` when there is no portal
    /// to read, before `changed` was called.
    ///
    /// # Errors
    ///
    /// The bus's error when it cannot be reached or has no portal.
    pub async fn watch_portal_at<T>(
        address: Option<&str>,
        setting: &Setting<T>,
        changed: &Changed<T>,
    ) -> Result<(), zbus::Error> {
        watch_portal(address, setting, changed).await
    }

    async fn watch_portal<T>(
        address: Option<&str>,
        setting: &Setting<T>,
        changed: &Changed<T>,
    ) -> zbus::Result<()> {
        let connection = match address {
            Some(address) => zbus::connection::Builder::address(address)?.build().await?,
            None => zbus::Connection::session().await?,
        };
        // Subscribed before the read, so a change between the two is not
        // lost.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(SETTINGS)?
            .member("SettingChanged")?
            .build();
        let mut signals = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
        changed(read(&connection, setting).await?);
        while let Some(message) = signals.next().await {
            let Ok(message) = message else { continue };
            let Ok((namespace, key, value)) =
                message.body().deserialize::<(String, String, OwnedValue)>()
            else {
                continue;
            };
            if namespace == NAMESPACE && key == setting.key {
                changed((setting.portal)(&value));
            }
        }
        Ok(())
    }

    /// The portal's answer now: `ReadOne` (version 2 of the interface),
    /// else `Read`, whose answer is wrapped once more. A portal that does
    /// not know the key (an older one, for the accent) answers `None`.
    async fn read<T>(
        connection: &zbus::Connection,
        setting: &Setting<T>,
    ) -> zbus::Result<Option<T>> {
        let args = (NAMESPACE, setting.key);
        let call = |method: &'static str| {
            connection.call_method(Some(PORTAL), PORTAL_PATH, Some(SETTINGS), method, &args)
        };
        let reply = match call("ReadOne").await {
            Ok(reply) => reply,
            Err(zbus::Error::MethodError(name, ..))
                if name.as_str() == "org.freedesktop.portal.Error.NotFound" =>
            {
                return Ok(None);
            }
            Err(_) => match call("Read").await {
                Ok(reply) => reply,
                Err(zbus::Error::MethodError(name, ..))
                    if name.as_str() == "org.freedesktop.portal.Error.NotFound" =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            },
        };
        let value: OwnedValue = reply.body().deserialize()?;
        Ok((setting.portal)(&value))
    }

    /// The scheme a portal value names, unwrapping the variants around it.
    fn scheme_of(value: &Value<'_>) -> Option<ColorScheme> {
        match value {
            Value::Value(inner) => scheme_of(inner),
            Value::U32(n) => of_portal(*n),
            _ => None,
        }
    }

    /// The accent a portal value names, `(ddd)`, unwrapping the variants
    /// around it.
    fn accent_of(value: &Value<'_>) -> Option<[u8; 3]> {
        match value {
            Value::Value(inner) => accent_of(inner),
            Value::Structure(fields) => match fields.fields() {
                [Value::F64(r), Value::F64(g), Value::F64(b)] => accent_of_portal(*r, *g, *b),
                _ => None,
            },
            _ => None,
        }
    }

    /// GNOME's setting through `gsettings`: read now, then followed with
    /// `gsettings monitor` until it ends. Without `gsettings` or the key
    /// (an older GNOME, for the accent), nothing is called.
    pub(super) fn watch_gnome<T>(setting: &Setting<T>, changed: &Changed<T>) {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};

        let Ok(now) = Command::new("gsettings")
            .args(["get", GNOME_SCHEMA, setting.key])
            .stderr(Stdio::null())
            .output()
        else {
            return;
        };
        if !now.status.success() {
            return;
        }
        changed((setting.gnome)(&String::from_utf8_lossy(&now.stdout)));
        let Ok(mut monitor) = Command::new("gsettings")
            .args(["monitor", GNOME_SCHEMA, setting.key])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        if let Some(out) = monitor.stdout.take() {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                changed((setting.gnome)(&line));
            }
        }
        let _ = monitor.wait();
    }
}

/// macOS and Windows: the accent the system settings hold, read once with
/// the system's own command line tool, as `motion` reads its setting.
#[cfg(any(target_os = "macos", windows))]
mod other {
    /// `AppleAccentColor`: absent for the default (multicolour, blue),
    /// `-1` graphite, `0` red to `6` pink; the default reads as none, so
    /// Rick keeps its own blue.
    #[cfg(target_os = "macos")]
    pub(super) fn macos_accent() -> Option<[u8; 3]> {
        let out = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleAccentColor"])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        super::accent_of_macos(String::from_utf8_lossy(&out.stdout).trim())
    }

    /// `HKCU\Software\Microsoft\Windows\DWM` `AccentColor`, a DWORD
    /// `0xAABBGGRR`.
    #[cfg(windows)]
    pub(super) fn windows_accent() -> Option<[u8; 3]> {
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\DWM",
                "/v",
                "AccentColor",
            ])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        super::accent_of_windows(&String::from_utf8_lossy(&out.stdout))
    }
}

/// The accent macOS's `AppleAccentColor` number names, with the colour the
/// system draws it in; `None` for anything else.
#[must_use]
pub fn accent_of_macos(number: &str) -> Option<[u8; 3]> {
    Some(match number.parse::<i32>().ok()? {
        -1 => [0x98, 0x98, 0x98],
        0 => [0xe0, 0x38, 0x3e],
        1 => [0xf7, 0x82, 0x1b],
        2 => [0xff, 0xc6, 0x00],
        3 => [0x62, 0xba, 0x46],
        4 => [0x00, 0x7a, 0xff],
        5 => [0x95, 0x3d, 0x96],
        6 => [0xf7, 0x4f, 0x9e],
        _ => return None,
    })
}

/// The accent in the output of `reg query … /v AccentColor`: the DWORD
/// `0xAABBGGRR` at the end of its line.
#[must_use]
pub fn accent_of_windows(output: &str) -> Option<[u8; 3]> {
    let line = output.lines().find(|l| l.contains("AccentColor"))?;
    let word = line.split_whitespace().last()?;
    let value = u32::from_str_radix(word.trim_start_matches("0x"), 16).ok()?;
    let [r, g, b, _] = value.to_le_bytes();
    Some([r, g, b])
}

/// The reader against a settings portal of the test's own, on a session
/// bus of the test's own (`dbus-daemon` on a socket in a temporary
/// folder). Where `dbus-daemon` is not installed the tests say so and
/// pass.
#[cfg(all(test, target_os = "linux"))]
mod portal_tests {
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedValue, Value};

    use super::watch_portal_at;
    use crate::traits::{ColorScheme, SchemeChanged};

    const PATH: &str = "/org/freedesktop/portal/desktop";

    struct Portal {
        scheme: u32,
        accent: Option<(f64, f64, f64)>,
    }

    /// The portal's own errors, as a real one names them.
    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.portal.Error")]
    enum PortalError {
        #[zbus(error)]
        ZBus(zbus::Error),
        NotFound(String),
    }

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, namespace: &str, key: &str) -> Result<OwnedValue, PortalError> {
            if namespace == "org.freedesktop.appearance" && key == "color-scheme" {
                Ok(OwnedValue::from(self.scheme))
            } else if let (true, Some(accent)) = (
                namespace == "org.freedesktop.appearance" && key == "accent-color",
                self.accent,
            ) {
                OwnedValue::try_from(Value::from(accent))
                    .map_err(|e| PortalError::ZBus(zbus::Error::Variant(e)))
            } else {
                // What a portal without the setting answers.
                Err(PortalError::NotFound(
                    "Requested setting not found".to_owned(),
                ))
            }
        }

        #[zbus(signal)]
        async fn setting_changed(
            emitter: &SignalEmitter<'_>,
            namespace: &str,
            key: &str,
            value: Value<'_>,
        ) -> zbus::Result<()>;
    }

    /// A bus daemon of the test's own, killed at the end.
    struct Bus {
        daemon: Child,
        address: String,
        _dir: tempfile::TempDir,
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    fn bus() -> Option<Bus> {
        let dir = tempfile::tempdir().ok()?;
        let socket = dir.path().join("bus");
        let config = dir.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                socket.display()
            ),
        )
        .ok()?;
        let Ok(daemon) = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .arg("--nofork")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            eprintln!("dbus-daemon not installed; skipping");
            return None;
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(Bus {
            daemon,
            address: format!("unix:path={}", socket.display()),
            _dir: dir,
        })
    }

    /// The next answer, waited for at most five seconds.
    async fn next(answers: &Receiver<Option<ColorScheme>>) -> Option<Option<ColorScheme>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(answer) = answers.try_recv() {
                return Some(answer);
            }
            if Instant::now() > deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn the_portal_is_read_at_start_and_followed_while_rick_runs() {
        let Some(bus) = bus() else { return };
        runtime::block_on(async {
            let portal = zbus::connection::Builder::address(bus.address.as_str())
                .and_then(|b| b.name("org.freedesktop.portal.Desktop"))
                .and_then(|b| {
                    b.serve_at(
                        PATH,
                        Portal {
                            scheme: 2,
                            accent: None,
                        },
                    )
                })
                .unwrap_or_else(|e| panic!("{e}"))
                .build()
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let (tx, answers) = channel();
            let changed: SchemeChanged = Arc::new(move |scheme| {
                let _ = tx.send(scheme);
            });
            let address = bus.address.clone();
            let watching = runtime::handle().spawn(async move {
                watch_portal_at(Some(&address), &super::SCHEME, &changed).await
            });
            assert_eq!(
                next(&answers).await,
                Some(Some(ColorScheme::Light)),
                "at start"
            );

            let emitter = SignalEmitter::new(&portal, PATH).unwrap_or_else(|e| panic!("{e}"));
            let emit = |namespace: &'static str, key: &'static str, value: u32| {
                let emitter = emitter.clone();
                async move {
                    Portal::setting_changed(&emitter, namespace, key, Value::from(value))
                        .await
                        .unwrap_or_else(|e| panic!("{e}"));
                }
            };
            emit("org.freedesktop.appearance", "color-scheme", 1).await;
            assert_eq!(
                next(&answers).await,
                Some(Some(ColorScheme::Dark)),
                "switched"
            );
            // Another setting changes: no answer.
            emit("org.freedesktop.appearance", "accent-color", 1).await;
            emit("org.freedesktop.appearance", "color-scheme", 0).await;
            assert_eq!(next(&answers).await, Some(None), "no preference");
            watching.abort();
        });
    }

    #[test]
    fn the_accent_is_read_at_start_and_followed_while_rick_runs() {
        let Some(bus) = bus() else { return };
        runtime::block_on(async {
            let portal = zbus::connection::Builder::address(bus.address.as_str())
                .and_then(|b| b.name("org.freedesktop.portal.Desktop"))
                .and_then(|b| {
                    b.serve_at(
                        PATH,
                        Portal {
                            scheme: 1,
                            accent: Some((1.0, 0.5, 0.0)),
                        },
                    )
                })
                .unwrap_or_else(|e| panic!("{e}"))
                .build()
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let (tx, answers) = channel();
            let changed: crate::traits::AccentChanged = Arc::new(move |accent| {
                let _ = tx.send(accent);
            });
            let address = bus.address.clone();
            let watching = runtime::handle().spawn(async move {
                watch_portal_at(Some(&address), &super::ACCENT, &changed).await
            });
            let next = || {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    if let Ok(answer) = answers.try_recv() {
                        return Some(answer);
                    }
                    if Instant::now() > deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            assert_eq!(next(), Some(Some([255, 128, 0])), "at start");
            let emitter = SignalEmitter::new(&portal, PATH).unwrap_or_else(|e| panic!("{e}"));
            Portal::setting_changed(
                &emitter,
                "org.freedesktop.appearance",
                "accent-color",
                Value::from((0.0, 0.0, 1.0)),
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(next(), Some(Some([0, 0, 255])), "changed");
            // Out of range: no accent.
            Portal::setting_changed(
                &emitter,
                "org.freedesktop.appearance",
                "accent-color",
                Value::from((-1.0, -1.0, -1.0)),
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(next(), Some(None), "unset");
            watching.abort();
        });
    }

    /// The A16 running Omarchy (issue 339): the portal has no accent
    /// (`NotFound`), GNOME's setting holds its default `blue`, and
    /// Omarchy's theme has an accent. Omarchy's wins, on a GNOME desktop
    /// too.
    #[test]
    fn with_no_portal_accent_omarchy_wins_over_gnome_blue() {
        let Some(bus) = bus() else { return };
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let current = home.path().join(".local/state/omarchy/current");
        std::fs::create_dir_all(current.join("theme")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            current.join("theme/colors.toml"),
            "accent = \"#7AA2F7\"\nbackground = \"#1A1B26\"\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let _portal = runtime::block_on(async {
            zbus::connection::Builder::address(bus.address.as_str())
                .and_then(|b| b.name("org.freedesktop.portal.Desktop"))
                .and_then(|b| {
                    b.serve_at(
                        PATH,
                        Portal {
                            scheme: 1,
                            accent: None,
                        },
                    )
                })
                .unwrap_or_else(|e| panic!("{e}"))
                .build()
                .await
                .unwrap_or_else(|e| panic!("{e}"))
        });
        let (tx, answers) = channel();
        let gnome: super::GnomeAccent = Box::new(|changed| {
            changed(super::accent_of_gnome("'blue'"));
        });
        super::follow_accent(
            Some(bus.address.clone()),
            super::omarchy::find_current(Some(home.path()), None),
            Some(gnome),
            Arc::new(move |accent| {
                let _ = tx.send(accent);
            }),
        );
        // The last answer once all three have spoken.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            match answers.recv_timeout(Duration::from_millis(500)) {
                Ok(answer) => last = Some(answer),
                Err(_) if last.is_some() => break,
                Err(_) => {}
            }
        }
        assert_eq!(last, Some(Some([0x7a, 0xa2, 0xf7])), "Omarchy's colour");
    }

    #[test]
    fn without_a_portal_the_reader_says_so_before_answering() {
        let Some(bus) = bus() else { return };
        runtime::block_on(async {
            let (tx, answers) = channel();
            let changed: SchemeChanged = Arc::new(move |scheme| {
                let _ = tx.send(scheme);
            });
            let result = watch_portal_at(Some(&bus.address), &super::SCHEME, &changed).await;
            assert!(result.is_err(), "no portal on this bus");
            assert!(answers.try_recv().is_err(), "and no answer");
        });
    }
}

/// Omarchy's theme file: read, followed through a theme switch and an
/// edit, never written, and blue where it says nothing usable.
#[cfg(all(test, target_os = "linux"))]
mod omarchy_tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    use super::{Fallback, accent_of_omarchy, omarchy};
    use crate::traits::AccentChanged;
    use omarchy::find_current;

    fn colors(accent: &str) -> String {
        format!(
            "accent = \"{accent}\"\nbackground = \"#FFFCF0\"\nforeground = \"#100F0F\"\ncolor0 = \"#100F0F\"\n"
        )
    }

    /// The answer that settles after a change: the last one heard once
    /// the watcher has been quiet for half a second; a failure when none
    /// comes within five seconds.
    fn settled(answers: &Receiver<Option<[u8; 3]>>) -> Option<[u8; 3]> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            match answers.recv_timeout(Duration::from_millis(500)) {
                Ok(answer) => last = Some(answer),
                Err(_) if last.is_some() => break,
                Err(_) => {}
            }
        }
        last.unwrap_or_else(|| panic!("the watcher said nothing"))
    }

    /// What Omarchy's theme switch does: the next theme built beside the
    /// current one, the current one removed, the next one moved into its
    /// place.
    fn switch_theme(current: &Path, accent: &str) {
        let next = current.join("next-theme");
        fs::create_dir_all(&next).unwrap_or_else(|e| panic!("{e}"));
        fs::write(next.join("colors.toml"), colors(accent)).unwrap_or_else(|e| panic!("{e}"));
        fs::remove_dir_all(current.join("theme")).unwrap_or_else(|e| panic!("{e}"));
        fs::rename(&next, current.join("theme")).unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn the_accent_key_of_colors_toml_is_read_and_anything_else_is_blue() {
        assert_eq!(
            accent_of_omarchy(&colors("#205EA6")),
            Some([0x20, 0x5e, 0xa6])
        );
        assert_eq!(
            accent_of_omarchy(&colors("#7aa2f7")),
            Some([0x7a, 0xa2, 0xf7])
        );
        assert_eq!(
            accent_of_omarchy("accent = \"205EA6\""),
            Some([0x20, 0x5e, 0xa6])
        );
        for text in [
            "",
            "background = \"#FFFCF0\"",
            "accent = \"#205EA\"",
            "accent = \"#205EA6FF\"",
            "accent = \"#GG5EA6\"",
            "accent = \"blue\"",
            "accent = 3",
            "accent = [1, 2, 3]",
            "this is = = not toml",
            "accent = \"#205EA6",
        ] {
            assert_eq!(accent_of_omarchy(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_state_folder_comes_first_then_the_config_folder() {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let home = home.path();
        let mkdir = |dir: &Path| {
            fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{e}"));
            dir.to_path_buf()
        };
        assert_eq!(find_current(Some(home), None), None, "no Omarchy");
        assert_eq!(find_current(None, None), None, "no home");
        let config = mkdir(&home.join(".config/omarchy/current"));
        assert_eq!(
            find_current(Some(home), None).as_ref(),
            Some(&config),
            "an older Omarchy"
        );
        let state = mkdir(&home.join(".local/state/omarchy/current"));
        assert_eq!(find_current(Some(home), None).as_ref(), Some(&state));
        // XDG_STATE_HOME names the state folder; a relative one is ignored.
        let elsewhere = home.join("state");
        assert_eq!(
            find_current(Some(home), Some(&elsewhere)).as_ref(),
            Some(&config),
            "not there yet: the config folder"
        );
        let moved = mkdir(&elsewhere.join("omarchy/current"));
        assert_eq!(
            find_current(Some(home), Some(&elsewhere)).as_ref(),
            Some(&moved)
        );
        assert_eq!(
            find_current(Some(home), Some(Path::new("state"))).as_ref(),
            Some(&state)
        );
    }

    #[test]
    fn the_portal_comes_first_then_omarchy_then_gnome_then_blue() {
        let (tx, heard) = channel();
        let changed: AccentChanged = Arc::new(move |accent| {
            let _ = tx.send(accent);
        });
        let all = Fallback::new(changed);
        let gnome_blue = Some([0x35, 0x84, 0xe4]);
        let omarchy = Some([0x20, 0x5e, 0xa6]);
        let portal = Some([0xed, 0x5b, 0x00]);
        all.gnome(gnome_blue);
        assert_eq!(heard.try_recv().ok(), Some(gnome_blue), "GNOME alone");
        all.omarchy(omarchy);
        assert_eq!(heard.try_recv().ok(), Some(omarchy), "Omarchy before GNOME");
        all.portal(None);
        assert!(heard.try_recv().is_err(), "the portal has none: no change");
        all.portal(portal);
        assert_eq!(heard.try_recv().ok(), Some(portal), "the portal first");
        all.omarchy(Some([1, 2, 3]));
        assert!(heard.try_recv().is_err(), "while the portal has an accent");
        all.portal(None);
        assert_eq!(
            heard.try_recv().ok(),
            Some(Some([1, 2, 3])),
            "back to Omarchy's"
        );
        all.omarchy(None);
        assert_eq!(heard.try_recv().ok(), Some(gnome_blue), "then GNOME's");
        all.gnome(None);
        assert_eq!(heard.try_recv().ok(), Some(None), "none at all: blue");
    }

    #[test]
    fn gnome_is_asked_only_on_a_gnome_desktop() {
        for desktop in ["GNOME", "ubuntu:GNOME", "GNOME-Classic:GNOME", "gnome"] {
            assert!(super::is_gnome(Some(desktop)), "{desktop}");
        }
        for desktop in ["Hyprland", "KDE", "GNOME-Flashback", "", "sway:wlroots"] {
            assert!(!super::is_gnome(Some(desktop)), "{desktop}");
        }
        assert!(!super::is_gnome(None));
    }

    #[test]
    fn a_theme_switch_and_an_edit_are_followed_and_the_file_is_never_written() {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir_all(home.path().join(".local/state/omarchy/current/theme"))
            .unwrap_or_else(|e| panic!("{e}"));
        let current = find_current(Some(home.path()), None)
            .unwrap_or_else(|| panic!("the state folder is found"));
        let file = current.join("theme/colors.toml");
        fs::write(&file, colors("#205EA6")).unwrap_or_else(|e| panic!("{e}"));
        let (tx, answers) = channel();
        omarchy::watch(
            current.clone(),
            Arc::new(move |accent| {
                let _ = tx.send(accent);
            }),
        );
        assert_eq!(settled(&answers), Some([0x20, 0x5e, 0xa6]), "at start");

        switch_theme(&current, "#7AA2F7");
        assert_eq!(
            settled(&answers),
            Some([0x7a, 0xa2, 0xf7]),
            "after a switch"
        );
        switch_theme(&current, "#F38BA8");
        assert_eq!(settled(&answers), Some([0xf3, 0x8b, 0xa8]), "and another");

        fs::write(&file, colors("#A6E3A1")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            settled(&answers),
            Some([0xa6, 0xe3, 0xa1]),
            "edited in place"
        );

        fs::write(&file, "accent = \"not a colour\"\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(settled(&answers), None, "malformed: blue");
        fs::write(&file, "background = \"#FFFCF0\"\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(settled(&answers), None, "no key: blue");
        fs::remove_dir_all(current.join("theme")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(settled(&answers), None, "no theme: blue");

        // Only read: what is there is what the test last wrote.
        fs::create_dir_all(current.join("theme")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(&file, colors("#205EA6")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(settled(&answers), Some([0x20, 0x5e, 0xa6]), "back again");
        let before = fs::metadata(&file).and_then(|m| m.modified()).ok();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(fs::read_to_string(&file).ok(), Some(colors("#205EA6")));
        assert_eq!(fs::metadata(&file).and_then(|m| m.modified()).ok(), before);
        let names: Vec<String> = fs::read_dir(&current)
            .unwrap_or_else(|e| panic!("{e}"))
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["theme".to_owned()], "nothing added beside it");
    }

    #[test]
    fn a_missing_file_reads_as_no_accent() {
        let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(omarchy::read(home.path()), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_of_the_portal_and_of_gnome_read_as_schemes() {
        assert_eq!(of_portal(1), Some(ColorScheme::Dark));
        assert_eq!(of_portal(2), Some(ColorScheme::Light));
        assert_eq!(of_portal(0), None);
        assert_eq!(of_portal(7), None);
        assert_eq!(of_gnome("'prefer-dark'\n"), Some(ColorScheme::Dark));
        assert_eq!(of_gnome("'prefer-light'"), Some(ColorScheme::Light));
        assert_eq!(of_gnome("'default'"), None);
        assert_eq!(
            of_gnome("color-scheme: 'prefer-light'"),
            Some(ColorScheme::Light)
        );
        assert_eq!(of_gnome(""), None);
        assert_eq!(accent_of_portal(1.0, 0.0, 0.5), Some([255, 0, 128]));
        assert_eq!(accent_of_portal(-1.0, 0.0, 0.0), None);
        assert_eq!(accent_of_gnome("'teal'"), Some([0x21, 0x90, 0xa4]));
        assert_eq!(
            accent_of_gnome("accent-color: 'blue'"),
            Some([0x35, 0x84, 0xe4])
        );
        assert_eq!(accent_of_gnome("'chartreuse'"), None);
        assert_eq!(accent_of_macos("4"), Some([0x00, 0x7a, 0xff]));
        assert_eq!(accent_of_macos("9"), None);
        assert_eq!(
            accent_of_windows(
                "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\DWM\r\n    AccentColor    REG_DWORD    0xff9d5a00\r\n"
            ),
            Some([0x00, 0x5a, 0x9d])
        );
    }
}
