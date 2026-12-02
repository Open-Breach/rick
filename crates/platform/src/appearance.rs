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
/// its light or dark: on Linux the portal's `accent-color`, or GNOME's
/// `accent-color` where there is no portal; on macOS and Windows the
/// accent the system settings hold, read when Rick starts.
pub fn watch_accent(changed: AccentChanged) {
    #[cfg(target_os = "linux")]
    linux::watch(None, &linux::ACCENT, changed);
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
    fn watch_gnome<T>(setting: &Setting<T>, changed: &Changed<T>) {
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

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
            if namespace == "org.freedesktop.appearance" && key == "color-scheme" {
                Ok(OwnedValue::from(self.scheme))
            } else if let (true, Some(accent)) = (
                namespace == "org.freedesktop.appearance" && key == "accent-color",
                self.accent,
            ) {
                OwnedValue::try_from(Value::from(accent))
                    .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
            } else {
                Err(zbus::fdo::Error::Failed("no such setting".to_owned()))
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
