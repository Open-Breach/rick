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

use crate::traits::{ColorScheme, SchemeChanged};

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

/// Follows the desktop's answer, calling `changed` with it now and with
/// each change, on the process-wide runtime.
pub fn watch(changed: SchemeChanged) {
    #[cfg(target_os = "linux")]
    linux::watch(None, changed);
    #[cfg(not(target_os = "linux"))]
    let _ = changed;
}

#[cfg(target_os = "linux")]
pub use linux::watch_portal_at;

#[cfg(target_os = "linux")]
mod linux {
    use futures::StreamExt as _;
    use zbus::zvariant::{OwnedValue, Value};

    use super::{of_gnome, of_portal};
    use crate::traits::{ColorScheme, SchemeChanged};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const NAMESPACE: &str = "org.freedesktop.appearance";
    const KEY: &str = "color-scheme";
    const GNOME_SCHEMA: &str = "org.gnome.desktop.interface";

    /// The portal first; GNOME's setting where there is no portal.
    pub(super) fn watch(address: Option<String>, changed: SchemeChanged) {
        runtime::handle().spawn(async move {
            match watch_portal(address.as_deref(), &changed).await {
                Ok(()) => {}
                Err(error) => {
                    tracing::debug!(%error, "no settings portal; GNOME's color-scheme instead");
                    let _ = runtime::handle()
                        .spawn_blocking(move || watch_gnome(&changed))
                        .await;
                }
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
    pub async fn watch_portal_at(
        address: Option<&str>,
        changed: &SchemeChanged,
    ) -> Result<(), zbus::Error> {
        watch_portal(address, changed).await
    }

    async fn watch_portal(address: Option<&str>, changed: &SchemeChanged) -> zbus::Result<()> {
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
        changed(read(&connection).await?);
        while let Some(message) = signals.next().await {
            let Ok(message) = message else { continue };
            let Ok((namespace, key, value)) =
                message.body().deserialize::<(String, String, OwnedValue)>()
            else {
                continue;
            };
            if namespace == NAMESPACE && key == KEY {
                changed(scheme_of(&value));
            }
        }
        Ok(())
    }

    /// The portal's answer now: `ReadOne` (version 2 of the interface),
    /// else `Read`, whose answer is wrapped once more.
    async fn read(connection: &zbus::Connection) -> zbus::Result<Option<ColorScheme>> {
        let call = |method: &'static str| {
            connection.call_method(
                Some(PORTAL),
                PORTAL_PATH,
                Some(SETTINGS),
                method,
                &(NAMESPACE, KEY),
            )
        };
        let reply = match call("ReadOne").await {
            Ok(reply) => reply,
            Err(_) => call("Read").await?,
        };
        let value: OwnedValue = reply.body().deserialize()?;
        Ok(scheme_of(&value))
    }

    /// The scheme a portal value names, unwrapping the variants around it.
    fn scheme_of(value: &Value<'_>) -> Option<ColorScheme> {
        match value {
            Value::Value(inner) => scheme_of(inner),
            Value::U32(n) => of_portal(*n),
            _ => None,
        }
    }

    /// GNOME's setting through `gsettings`: read now, then followed with
    /// `gsettings monitor` until it ends. Without `gsettings` or the
    /// schema, nothing is called.
    fn watch_gnome(changed: &SchemeChanged) {
        use std::io::BufRead as _;
        use std::process::{Command, Stdio};

        let Ok(now) = Command::new("gsettings")
            .args(["get", GNOME_SCHEMA, KEY])
            .stderr(Stdio::null())
            .output()
        else {
            return;
        };
        if !now.status.success() {
            return;
        }
        changed(of_gnome(&String::from_utf8_lossy(&now.stdout)));
        let Ok(mut monitor) = Command::new("gsettings")
            .args(["monitor", GNOME_SCHEMA, KEY])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        if let Some(out) = monitor.stdout.take() {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                changed(of_gnome(&line));
            }
        }
        let _ = monitor.wait();
    }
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
    }

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
            if namespace == "org.freedesktop.appearance" && key == "color-scheme" {
                Ok(OwnedValue::from(self.scheme))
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
                .and_then(|b| b.serve_at(PATH, Portal { scheme: 2 }))
                .unwrap_or_else(|e| panic!("{e}"))
                .build()
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let (tx, answers) = channel();
            let changed: SchemeChanged = Arc::new(move |scheme| {
                let _ = tx.send(scheme);
            });
            let address = bus.address.clone();
            let watching = runtime::handle()
                .spawn(async move { watch_portal_at(Some(&address), &changed).await });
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
    fn without_a_portal_the_reader_says_so_before_answering() {
        let Some(bus) = bus() else { return };
        runtime::block_on(async {
            let (tx, answers) = channel();
            let changed: SchemeChanged = Arc::new(move |scheme| {
                let _ = tx.send(scheme);
            });
            let result = watch_portal_at(Some(&bus.address), &changed).await;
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
    }
}
