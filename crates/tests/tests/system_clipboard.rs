//! Issue 338: text Rick puts on the system clipboard can be pasted by
//! another client of the same session after the call returned, under X11
//! and under Wayland, with no clipboard manager running. And text another
//! client copied is read by Rick. The same for files (issue 354), with
//! the clipboard emptied after a cut only while it is still Rick's.
//!
//! Each case runs in a process of its own, because the clipboard Rick
//! keeps is made once per process and picks its route from the
//! environment then: the X11 case without `WAYLAND_DISPLAY`, the Wayland
//! case with it (a compositor with the data-control protocol, sway
//! headless in tier 2). A case runs where its display, and its command
//! line client (`xclip`, `wl-paste`/`wl-copy`), are there; elsewhere it
//! skips with a note, unless `RICK_REQUIRE_SYSTEM_CLIPBOARD` is set, as
//! tier 2 sets it.

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use platform::{Clipboard as _, ClipboardEntry, ClipboardFiles, Native};

/// Names the case the second process runs.
const MARK: &str = "RICK_TEST_SYSTEM_CLIPBOARD";
/// Turns a skip into a failure.
const REQUIRE: &str = "RICK_REQUIRE_SYSTEM_CLIPBOARD";

/// Whether `program` can be started.
fn has(program: &str) -> bool {
    Command::new(program)
        .arg("-h")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Skips the case, or fails it where tier 2 asks for it.
fn skip(why: &str) {
    assert!(std::env::var_os(REQUIRE).is_none(), "{why}");
    eprintln!("system_clipboard: skipped, {why}");
}

/// In the run of the whole binary: starts it again for the case `name`
/// with `wayland` deciding whether `WAYLAND_DISPLAY` stays, passes a
/// failure on and says `false`. In that second process: `true`.
fn in_own_process(name: &str, wayland: bool) -> bool {
    if std::env::var(MARK).is_ok_and(|case| case == name) {
        return true;
    }
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    let mut command = Command::new(&exe);
    command
        .args([name, "--exact", "--nocapture"])
        .env(MARK, name);
    if !wayland {
        command.env_remove("WAYLAND_DISPLAY");
    }
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{name} in a process of its own ({}):\n{stdout}\n{stderr}",
        output.status
    );
    false
}

/// What `program args` writes, given at most five seconds.
fn output_of(program: &str, args: &[&str]) -> String {
    let output = Command::new("timeout")
        .arg("5")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Has the client `write` put `contents` on the clipboard.
fn offer(write: &mut Command, contents: &[u8]) {
    let mut child = write
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("{e}"));
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write as _;
        stdin.write_all(contents).unwrap_or_else(|e| panic!("{e}"));
    }
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(300));
}

/// Rick sets the text, the call returns, a moment passes, and another
/// client reads it; then another client copies, and Rick reads that.
fn round_trip(read: &[&str], write: &mut Command, route: &str) {
    let rick = Native::new();
    let text = format!("Rick's text over {route}, process {}", std::process::id());
    rick.set_text(&text)
        .unwrap_or_else(|e| panic!("set_text over {route}: {e}"));
    // A dropped owner would have given its selection up by now.
    std::thread::sleep(Duration::from_millis(300));
    let (program, args) = read.split_first().unwrap_or_else(|| panic!("a reader"));
    assert_eq!(
        output_of(program, args),
        text,
        "{program} reads what Rick copied over {route}"
    );
    // And the way back, for the paths that read text (the hash dialogue's
    // Verify field, a form field that takes the clipboard's value).
    let theirs = format!("their text over {route}");
    offer(write, theirs.as_bytes());
    assert_eq!(
        rick.text()
            .unwrap_or_else(|e| panic!("text over {route}: {e}")),
        Some(theirs),
        "Rick reads what another client copied over {route}"
    );
}

/// `count` files, cut in Rick.
fn cut(count: usize) -> ClipboardFiles {
    let paths: Vec<PathBuf> = (0..count)
        .map(|n| PathBuf::from(format!("/tmp/a folder/file {n}.txt")))
        .collect();
    ClipboardFiles {
        cut: true,
        entries: paths
            .iter()
            .map(|path| ClipboardEntry {
                provider: "local".to_owned(),
                path: platform::paths::from_path(path),
            })
            .collect(),
        text: format!("{count} paths"),
        paths,
    }
}

/// Files another client copies are read by Rick, and Rick's by another
/// client, a list that is handed over in many pieces included; both take
/// the media type as their last argument.
fn files_round_trip(read: &[&str], write: &[&str], route: &str) {
    let rick = Native::new();
    let theirs = |kind: &str, contents: &str| {
        let mut client = Command::new(write[0]);
        offer(client.args(&write[1..]).arg(kind), contents.as_bytes());
        assert!(rick.holds_files(), "{kind} over {route}");
        let files = rick.files().unwrap_or_else(|e| panic!("{route}: {e}"));
        files.map(|files| (files.cut, files.paths))
    };
    assert_eq!(
        theirs("text/uri-list", "file:///a%20b\r\nfile:///c\r\n"),
        Some((false, vec!["/a b".into(), "/c".into()]))
    );
    assert_eq!(
        theirs("x-special/gnome-copied-files", "cut\nfile:///a%20b"),
        Some((true, vec!["/a b".into()]))
    );

    for count in [2, 30_000] {
        let files = cut(count);
        rick.set_files(&files)
            .unwrap_or_else(|e| panic!("set_files over {route}: {e}"));
        let ours = |kind: &str| {
            let mut args = read[1..].to_vec();
            args.push(kind);
            output_of(read[0], &args)
        };
        let list = ours("text/uri-list");
        assert_eq!(list.lines().count(), count, "{route}");
        assert!(list.starts_with("file:///tmp/a%20folder/file%200.txt\r\n"));
        assert!(ours("x-special/gnome-copied-files").starts_with("cut\nfile:///tmp/a%20"));
        assert_eq!(ours("text/plain"), files.text);
        let back = rick.files().ok().flatten().unwrap_or_default();
        assert!(back.cut && back.entries == files.entries, "{count} back");
    }

    // Something else is copied: not Rick's to clear.
    rick.set_text("a text").unwrap_or_else(|e| panic!("{e}"));
    // What the clipboard holds is asked in the background.
    let deadline = Instant::now() + Duration::from_secs(5);
    while rick.holds_files() {
        assert!(Instant::now() < deadline, "a text is no files");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(rick.files().ok(), Some(None));
    rick.clear_files().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rick.text().ok().flatten().as_deref(), Some("a text"));
    // Rick's own.
    rick.set_files(&cut(1)).unwrap_or_else(|e| panic!("{e}"));
    rick.clear_files().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rick.files().ok(), Some(None));
    assert_eq!(rick.text().ok().flatten(), None);
}

#[test]
fn text_round_trips_with_another_client_over_x11() {
    const NAME: &str = "system_clipboard::text_round_trips_with_another_client_over_x11";
    if std::env::var_os("DISPLAY").is_none() {
        return skip("no X display");
    }
    if !has("xclip") {
        return skip("no xclip");
    }
    if !in_own_process(NAME, false) {
        return;
    }
    round_trip(
        &["xclip", "-o", "-selection", "clipboard"],
        Command::new("xclip").args(["-i", "-selection", "clipboard", "-loops", "1"]),
        "X11",
    );
    files_round_trip(
        &["xclip", "-o", "-selection", "clipboard", "-t"],
        &["xclip", "-i", "-selection", "clipboard", "-t"],
        "X11",
    );
}

#[test]
fn text_round_trips_with_another_client_over_wayland() {
    const NAME: &str = "system_clipboard::text_round_trips_with_another_client_over_wayland";
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return skip("no Wayland display");
    }
    if !has("wl-paste") || !has("wl-copy") {
        return skip("no wl-clipboard");
    }
    if !in_own_process(NAME, true) {
        return;
    }
    round_trip(
        &["wl-paste", "-n"],
        Command::new("wl-copy").arg("-o"),
        "Wayland",
    );
    files_round_trip(&["wl-paste", "-n", "-t"], &["wl-copy", "-t"], "Wayland");
}
