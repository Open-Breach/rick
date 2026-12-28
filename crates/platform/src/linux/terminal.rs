//! The user's terminal emulator: `$TERMINAL`, then the usual ones.

use std::path::Path;
use std::process::{Command, Stdio};

use types::Error;

use super::apps::on_path;

/// A known emulator: its program, the flag that sets the working
/// directory, and the flag that precedes a command to run.
struct Known {
    program: &'static str,
    cwd: &'static [&'static str],
    exec: &'static [&'static str],
}

/// The emulators tried in order when `$TERMINAL` is unset: the Debian
/// alternative first, then the desktop ones.
const KNOWN: &[Known] = &[
    Known {
        program: "x-terminal-emulator",
        cwd: &[],
        exec: &["-e"],
    },
    Known {
        program: "gnome-terminal",
        cwd: &["--working-directory"],
        exec: &["--"],
    },
    Known {
        program: "konsole",
        cwd: &["--workdir"],
        exec: &["-e"],
    },
    Known {
        program: "xfce4-terminal",
        cwd: &["--working-directory"],
        exec: &["-x"],
    },
    Known {
        program: "kitty",
        cwd: &["--directory"],
        exec: &[],
    },
    Known {
        program: "alacritty",
        cwd: &["--working-directory"],
        exec: &["-e"],
    },
    Known {
        program: "foot",
        cwd: &["--working-directory"],
        exec: &[],
    },
    Known {
        program: "wezterm",
        cwd: &["start", "--cwd"],
        exec: &[],
    },
    Known {
        program: "xterm",
        cwd: &[],
        exec: &["-e"],
    },
    Known {
        program: "mate-terminal",
        cwd: &["--working-directory"],
        exec: &["-x"],
    },
    Known {
        program: "terminator",
        cwd: &["--working-directory"],
        exec: &["-x"],
    },
];

/// What is known of the emulator `$TERMINAL` names, with or without
/// options of its own.
fn known(terminal: &str) -> Option<&'static Known> {
    let program = terminal.split_whitespace().next()?;
    let name = Path::new(program).file_name()?.to_str()?;
    KNOWN.iter().find(|k| k.program == name)
}

/// The words that open `terminal`, a program with or without options, in
/// `dir`, running `command` there when given.
fn words(terminal: &str, dir: &Path, command: Option<&[String]>) -> Vec<String> {
    let mut words: Vec<String> = terminal.split_whitespace().map(str::to_owned).collect();
    let alone = words.len() == 1;
    let known = known(terminal);
    // What the user wrote after the program stands before the command; the
    // folder is then the one the process is started in.
    if alone && let Some(known) = known.filter(|k| !k.cwd.is_empty()) {
        words.extend(known.cwd.iter().map(|s| (*s).to_owned()));
        words.push(dir.to_string_lossy().into_owned());
    }
    if let Some(command) = command.filter(|c| !c.is_empty()) {
        let exec = match known {
            Some(known) if known.program == "wezterm" => {
                if alone {
                    &["--"]
                } else {
                    &["-e"]
                }
            }
            Some(known) => known.exec,
            None => &["-e"],
        };
        words.extend(exec.iter().map(|s| (*s).to_owned()));
        words.extend(command.iter().cloned());
    }
    words
}

/// Opens a terminal in `dir`, running `command` there when given.
pub(crate) fn open(dir: &Path, command: Option<&[String]>) -> Result<(), Error> {
    let dir = std::path::absolute(dir).map_err(Error::from_io)?;
    let terminal = std::env::var("TERMINAL")
        .ok()
        .filter(|t| {
            t.split_whitespace()
                .next()
                .is_some_and(|program| on_path(program).is_some())
        })
        .or_else(|| {
            KNOWN
                .iter()
                .find(|k| on_path(k.program).is_some())
                .map(|k| k.program.to_owned())
        })
        .ok_or(Error::Unsupported(
            "no terminal emulator found; set $TERMINAL",
        ))?;
    let words = words(&terminal, &dir, command);
    let (program, args) = words
        .split_first()
        .ok_or(Error::Unsupported("no terminal emulator named"))?;
    Command::new(program)
        .args(args)
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(Error::from_io)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::words;

    /// `-e` of some emulators takes one word and refuses the rest, so each
    /// known one gets the flag that takes a whole command, also when
    /// `$TERMINAL` names it, with options or without.
    #[test]
    fn a_command_of_several_words_reaches_each_emulator_whole() {
        let command = ["sh", "-c", "a b"].map(str::to_owned);
        let line = |terminal| words(terminal, Path::new("/d"), Some(&command)).join("|");
        for (terminal, before) in [
            ("gnome-terminal", "gnome-terminal|--working-directory|/d|--"),
            ("gnome-terminal --maximize", "gnome-terminal|--maximize|--"),
            (
                "/usr/bin/xfce4-terminal",
                "/usr/bin/xfce4-terminal|--working-directory|/d|-x",
            ),
            ("terminator", "terminator|--working-directory|/d|-x"),
            ("mate-terminal", "mate-terminal|--working-directory|/d|-x"),
            ("foot", "foot|--working-directory|/d"),
            ("kitty -1", "kitty|-1"),
            ("wezterm", "wezterm|start|--cwd|/d|--"),
            ("wezterm start", "wezterm|start|-e"),
            ("xterm", "xterm|-e"),
            ("st -f mono", "st|-f|mono|-e"),
        ] {
            assert_eq!(line(terminal), format!("{before}|sh|-c|a b"));
        }
        assert_eq!(words("st", Path::new("/d"), None), ["st"]);
    }
}
