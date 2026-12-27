//! What the operating system knows about a process Rick started: whether
//! the shell in a console has handed its terminal to a job
//! (specs/system-integration.md §4), so the application types `cd` into
//! the console only at the prompt.
//!
//! Linux reads `/proc/<pid>/stat`: the shell's process group against the
//! terminal's foreground process group. macOS asks `proc_pidinfo` for the
//! same two numbers. Windows has no foreground process group on a pseudo
//! console, so it cannot tell.
//!
//! And what Windows has consoles for: `rick.exe` is a program with a
//! window and none of its own, so it takes the console it was started
//! from for as long as it prints ([`attach_console`], [`leave_console`]),
//! and starts its helpers without one showing ([`no_window`]).
//!
//! ```
//! let mut git = std::process::Command::new("git");
//! sys::process::no_window(&mut git).arg("--version");
//! ```

use std::process::Command;

/// Starts `command` without a console window of its own: for a helper
/// whose output Rick reads, such as `git`. Windows opens one for every
/// console program a program without a console starts; elsewhere there is
/// nothing to do. Not for a program the user is to see, such as a
/// terminal or an editor.
pub fn no_window(command: &mut Command) -> &mut Command {
    imp::no_window(command);
    command
}

/// The command that runs `script` in a terminal's window so that its output
/// can be read. Terminal.app and `cmd /k` stay open by themselves; an
/// emulator on Linux closes its window with the command, so there the
/// user's shell follows the script, also after Ctrl+C ended it.
#[must_use]
pub fn in_terminal(script: &str) -> Vec<String> {
    if cfg!(target_os = "linux") {
        let then_shell = "trap : INT; \"$0\"; exec \"${SHELL:-sh}\"";
        ["sh", "-c", then_shell, script].map(str::to_owned).to_vec()
    } else {
        vec![script.to_owned()]
    }
}

/// Gives a process that was started from a terminal, and has no standard
/// output or error, that terminal's console to print to. Output that is
/// redirected stays where it goes. Windows only, where a program with a
/// window starts without a console; elsewhere a process has its terminal.
pub fn attach_console() {
    imp::attach_console();
}

/// Lets go of the console [`attach_console`] took, before a window is
/// opened: Ctrl+C in that terminal, or closing it, would otherwise end
/// the process. Output that is redirected still arrives.
pub fn leave_console() {
    imp::leave_console();
}

/// Whether a program other than the shell with process id `shell` has the
/// terminal (`Some(true)`), the shell itself is in the foreground
/// (`Some(false)`), or the system cannot say (`None`: no such process, no
/// controlling terminal, Windows).
#[must_use]
pub fn foreground_job(shell: u32) -> Option<bool> {
    imp::foreground_job(shell)
}

#[cfg(target_os = "linux")]
mod imp {
    /// The process group and the terminal's foreground process group of a
    /// process, from `/proc/<pid>/stat`: the fields after the command
    /// name, which is in parentheses and may hold anything, so the split
    /// is at the last closing one.
    pub(super) fn foreground_job(shell: u32) -> Option<bool> {
        let stat = std::fs::read_to_string(format!("/proc/{shell}/stat")).ok()?;
        let rest = &stat[stat.rfind(')')? + 1..];
        let mut fields = rest.split_whitespace();
        // state, ppid, pgrp, session, tty_nr, tpgid
        let _state = fields.next()?;
        let _ppid = fields.next()?;
        let pgrp: i64 = fields.next()?.parse().ok()?;
        let _session = fields.next()?;
        let _tty = fields.next()?;
        let tpgid: i64 = fields.next()?.parse().ok()?;
        if tpgid <= 0 {
            // No controlling terminal.
            return None;
        }
        Some(tpgid != pgrp)
    }

    pub(super) fn no_window(_command: &mut std::process::Command) {}

    pub(super) fn attach_console() {}

    pub(super) fn leave_console() {}
}

#[cfg(target_os = "macos")]
mod imp {
    /// `proc_pidinfo` with `PROC_PIDTBSDINFO`: the process group and the
    /// terminal's foreground process group, and the terminal's device,
    /// which is `NODEV` without a controlling terminal.
    pub(super) fn foreground_job(shell: u32) -> Option<bool> {
        let pid = i32::try_from(shell).ok()?;
        // SAFETY: `proc_bsdinfo` is plain data the call fills in full or
        // not at all; the buffer size is the struct's own, and a short
        // answer is refused below.
        let info = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
            let got = libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                std::ptr::from_mut(&mut info).cast::<std::ffi::c_void>(),
                size,
            );
            if got != size {
                return None;
            }
            info
        };
        if info.e_tdev == u32::MAX {
            // No controlling terminal.
            return None;
        }
        Some(info.e_tpgid != info.pbi_pgid)
    }

    pub(super) fn no_window(_command: &mut std::process::Command) {}

    pub(super) fn attach_console() {}

    pub(super) fn leave_console() {}
}

#[cfg(windows)]
mod imp {
    use std::os::windows::io::IntoRawHandle as _;
    use std::os::windows::process::CommandExt as _;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, CONSOLE_MODE, FreeConsole, GetConsoleMode,
        GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    pub(super) fn no_window(command: &mut std::process::Command) {
        command.creation_flags(CREATE_NO_WINDOW.0);
    }

    /// The standard handle `which` when it leads somewhere: a process
    /// without a console has none, or a number that is no handle.
    fn standard(which: STD_HANDLE) -> Option<HANDLE> {
        // SAFETY: neither call takes a pointer, and `GetFileType` answers
        // "unknown" for a value that is no handle.
        unsafe {
            GetStdHandle(which)
                .ok()
                .filter(|handle| !handle.is_invalid() && GetFileType(*handle) != FILE_TYPE_UNKNOWN)
        }
    }

    pub(super) fn attach_console() {
        let outputs = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
        if outputs.iter().all(|which| standard(*which).is_some()) {
            return;
        }
        // What is redirected stays so, whatever attaching does with it.
        let redirected =
            [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|w| (w, standard(w)));
        // SAFETY: the call takes no pointer; it fails where the parent has
        // no console, as Explorer, or this process has one.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
            return;
        }
        for (which, handle) in redirected {
            if let Some(handle) = handle {
                // SAFETY: a handle this process had as its standard one and
                // nobody closed.
                let _ = unsafe { SetStdHandle(which, handle) };
            }
        }
        for which in outputs {
            if standard(which).is_some() {
                continue;
            }
            let console = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("CONOUT$");
            if let Ok(console) = console {
                // SAFETY: the handle was just opened, and it is given away:
                // it stays open for as long as it is the standard one.
                let _ = unsafe { SetStdHandle(which, HANDLE(console.into_raw_handle())) };
            }
        }
    }

    pub(super) fn leave_console() {
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let Some(handle) = standard(which) else {
                continue;
            };
            let mut mode = CONSOLE_MODE::default();
            // SAFETY: `handle` is open and `mode` outlives the call, which
            // succeeds for a console only. The standard handle of a console
            // this process leaves is none; the write to none is dropped.
            unsafe {
                if GetConsoleMode(handle, &raw mut mode).is_ok() {
                    let _ = SetStdHandle(which, HANDLE::default());
                }
            }
        }
        // SAFETY: the call takes nothing; without a console it fails, and
        // there is nothing to leave.
        let _ = unsafe { FreeConsole() };
    }

    /// A pseudo console has no foreground process group to ask about.
    pub(super) fn foreground_job(_shell: u32) -> Option<bool> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that is not there has no answer; this one, when it has
    /// a terminal, is either at the prompt or not, never a panic.
    #[test]
    fn a_missing_process_has_no_answer_and_this_one_does_not_panic() {
        assert_eq!(foreground_job(u32::MAX - 1), None);
        let _ = foreground_job(std::process::id());
    }

    /// A helper started without a window of its own is read as any other.
    #[test]
    fn a_helper_without_a_window_still_answers() {
        let output = no_window(Command::new(env!("CARGO")).arg("--version"))
            .output()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("cargo "));
    }

    /// The script runs in the terminal, whatever its name holds, and the
    /// user's shell comes after it, also when Ctrl+C, which reaches both,
    /// ended it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_script_in_a_terminal_is_followed_by_the_users_shell() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .unwrap_or_else(|e| panic!("{e}"));
            path.to_string_lossy().into_owned()
        };
        let shell = write("shell", "#!/bin/sh\necho shell\n");
        let script = write(
            "it's $HOME \"x\".sh",
            "#!/bin/sh\necho script\nkill -INT $PPID\nkill -INT $$\necho not reached\n",
        );
        let words = in_terminal(&script);
        let output = Command::new(&words[0])
            .args(&words[1..])
            .env("SHELL", shell)
            .output()
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "script\nshell\n");
    }
}
