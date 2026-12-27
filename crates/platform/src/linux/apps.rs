//! The applications registered for a file type, from the freedesktop
//! databases: the MIME type from `globs2`, the defaults and associations
//! from `mimeapps.list`, the rest from `mimeinfo.cache`, each one a
//! desktop file whose `Exec` line launches it.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use types::Error;

use crate::traits::Application;

/// The data directories, in precedence order: `$XDG_DATA_HOME`, then
/// `$XDG_DATA_DIRS`.
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    if let Some(home) = home {
        dirs.push(home);
    }
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    dirs.extend(std::env::split_paths(&system));
    dirs
}

/// The configuration directories, in precedence order.
fn config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    if let Some(home) = home {
        dirs.push(home);
    }
    let system = std::env::var_os("XDG_CONFIG_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from("/etc/xdg"));
    dirs.extend(std::env::split_paths(&system));
    dirs
}

/// Where the freedesktop databases are read from: the configuration and
/// data directories in precedence order, and the desktops whose
/// `<desktop>-mimeapps.list` comes before the plain one.
#[derive(Debug, Clone)]
pub(crate) struct Dirs {
    config: Vec<PathBuf>,
    data: Vec<PathBuf>,
    desktops: Vec<String>,
}

impl Dirs {
    /// The directories this process's environment names.
    pub(crate) fn from_env() -> Self {
        Self {
            config: config_dirs(),
            data: data_dirs(),
            desktops: std::env::var("XDG_CURRENT_DESKTOP")
                .map_or_default(|d| d.split(':').map(str::to_lowercase).collect()),
        }
    }
}

/// Whether `name` matches the shell-style `pattern` (`*`, `?`, `[…]`),
/// ignoring case.
pub(crate) fn glob_matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', rest)) => (0..=n.len()).any(|i| go(rest, &n[i..])),
            Some(('?', rest)) => !n.is_empty() && go(rest, &n[1..]),
            Some(('[', rest)) => {
                let Some(close) = rest.iter().position(|c| *c == ']') else {
                    return !n.is_empty() && n[0] == '[' && go(rest, &n[1..]);
                };
                let (set, after) = (&rest[..close], &rest[close + 1..]);
                let Some((first, tail)) = n.split_first() else {
                    return false;
                };
                let (negate, set) = match set.split_first() {
                    Some(('!' | '^', s)) => (true, s),
                    _ => (false, set),
                };
                let mut found = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        if (set[i]..=set[i + 2]).contains(first) {
                            found = true;
                        }
                        i += 3;
                    } else {
                        if set[i] == *first {
                            found = true;
                        }
                        i += 1;
                    }
                }
                found != negate && go(after, tail)
            }
            Some((c, rest)) => !n.is_empty() && n[0] == *c && go(rest, &n[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    go(&p, &n)
}

/// The MIME type of a file name from the `globs2` databases: the heaviest
/// matching pattern wins, the longest on a tie.
pub(crate) fn mime_by_name(dirs: &Dirs, name: &str) -> Option<String> {
    let mut best: Option<(u32, usize, String)> = None;
    for dir in &dirs.data {
        let Ok(text) = std::fs::read_to_string(dir.join("mime/globs2")) else {
            continue;
        };
        for line in text.lines() {
            if line.starts_with('#') {
                continue;
            }
            let mut parts = line.split(':');
            let (Some(weight), Some(mime), Some(pattern)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(weight) = weight.parse::<u32>() else {
                continue;
            };
            if !glob_matches(pattern, name) {
                continue;
            }
            let better = best
                .as_ref()
                .is_none_or(|(w, len, _)| weight > *w || (weight == *w && pattern.len() > *len));
            if better {
                best = Some((weight, pattern.len(), mime.to_owned()));
            }
        }
    }
    best.map(|(_, _, mime)| mime)
}

/// How much of a file is read to tell its type from its content: the
/// 4 KiB that say whether it is text (SPEC.md *Executables and scripts*).
const HEAD_LEN: u64 = 4096;

/// One line of a `magic` section: `value` is looked for at the offsets
/// `start..start + range`, under `mask` when there is one, and a line
/// counts only if one of the lines indented under it does too.
struct MagicRule {
    indent: u32,
    start: usize,
    range: usize,
    value: Vec<u8>,
    mask: Option<Vec<u8>>,
}

impl MagicRule {
    fn matches(&self, head: &[u8]) -> bool {
        // An offset past what was read cannot match.
        let end = self.start.saturating_add(self.range).min(head.len());
        (self.start..end).any(|at| {
            let Some(found) = at
                .checked_add(self.value.len())
                .and_then(|end| head.get(at..end))
            else {
                return false;
            };
            match &self.mask {
                None => found == self.value,
                Some(mask) => found
                    .iter()
                    .zip(&self.value)
                    .zip(mask)
                    .all(|((f, v), m)| f & m == v & m),
            }
        })
    }
}

/// Whether one of `rules` at this level matches, with its children.
fn magic_level_matches(rules: &[MagicRule], depth: u32, head: &[u8]) -> bool {
    // The databases nest a handful of levels; a file that nests without
    // end is not followed.
    if depth > 32 {
        return false;
    }
    let mut i = 0;
    while i < rules.len() {
        let children = rules[i + 1..]
            .iter()
            .take_while(|rule| rule.indent > depth)
            .count();
        let end = i + 1 + children;
        if rules[i].matches(head)
            && (children == 0 || magic_level_matches(&rules[i + 1..end], depth + 1, head))
        {
            return true;
        }
        i = end;
    }
    false
}

/// The decimal number at the front of `bytes`, and what follows it.
fn magic_number(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    let number = std::str::from_utf8(&bytes[..digits]).ok()?.parse().ok()?;
    Some((number, &bytes[digits..]))
}

/// One rule line of a `magic` file, and what follows it:
/// `[indent]>start=<length><value>[&mask][~word][+range]\n`, the length two
/// bytes big-endian, the value and the mask that many bytes of anything.
fn magic_rule(line: &[u8]) -> Option<(MagicRule, &[u8])> {
    let (indent, rest) = match line.first()? {
        b'>' => (0, line),
        _ => magic_number(line)?,
    };
    let (start, rest) = magic_number(rest.strip_prefix(b">")?)?;
    let rest = rest.strip_prefix(b"=")?;
    let (length, rest) = rest.split_first_chunk::<2>()?;
    let length = usize::from(u16::from_be_bytes(*length));
    let (value, mut rest) = rest.split_at_checked(length)?;
    let mut value = value.to_vec();
    let mut mask = None;
    if let Some(after) = rest.strip_prefix(b"&") {
        let (bytes, after) = after.split_at_checked(length)?;
        mask = Some(bytes.to_vec());
        rest = after;
    }
    let mut word = 1;
    if let Some(after) = rest.strip_prefix(b"~") {
        (word, rest) = magic_number(after)?;
    }
    let mut range = 1;
    if let Some(after) = rest.strip_prefix(b"+") {
        (range, rest) = magic_number(after)?;
    }
    // A number of the host's byte order is written big-endian.
    if cfg!(target_endian = "little") && word > 1 {
        for bytes in std::iter::once(&mut value).chain(&mut mask) {
            bytes.chunks_exact_mut(word).for_each(<[u8]>::reverse);
        }
    }
    let rule = MagicRule {
        indent: u32::try_from(indent).ok()?,
        start,
        range,
        value,
        mask,
    };
    Some((rule, rest.strip_prefix(b"\n")?))
}

/// The heaviest type of one `magic` file whose rules match `head`, with
/// its weight: sections `[weight:type]`, each followed by its rule lines.
/// A file that does not read as one names nothing past where it stops.
fn magic_match(magic: &[u8], head: &[u8]) -> Option<(u32, String)> {
    let mut rest = magic.strip_prefix(b"MIME-Magic\0\n")?;
    let mut best: Option<(u32, String)> = None;
    while let Some(section) = rest.strip_prefix(b"[") {
        let close = section.iter().position(|b| *b == b']')?;
        let header = std::str::from_utf8(&section[..close]).ok()?;
        let (weight, mime) = header.split_once(':')?;
        let weight: u32 = weight.parse().ok()?;
        rest = section[close + 1..].strip_prefix(b"\n")?;
        let mut rules = Vec::new();
        while !rest.is_empty() && !rest.starts_with(b"[") {
            let Some((rule, after)) = magic_rule(rest) else {
                return best;
            };
            rules.push(rule);
            rest = after;
        }
        if best.as_ref().is_none_or(|(w, _)| weight > *w) && magic_level_matches(&rules, 0, head) {
            best = Some((weight, mime.to_owned()));
        }
    }
    best
}

/// The MIME type of a file's first bytes: what the heaviest matching rule
/// of the `magic` databases says, and where none matches plain text for
/// bytes without a NUL, as Rick tells a script from a binary.
fn mime_by_content(dirs: &Dirs, head: &[u8]) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for dir in &dirs.data {
        let Ok(magic) = std::fs::read(dir.join("mime/magic")) else {
            continue;
        };
        if let Some((weight, mime)) = magic_match(&magic, head)
            && best.as_ref().is_none_or(|(w, _)| weight > *w)
        {
            best = Some((weight, mime));
        }
    }
    best.map(|(_, mime)| mime)
        .or_else(|| (!head.contains(&0)).then(|| "text/plain".to_owned()))
}

/// The first bytes of a regular file; nothing of a pipe or a device,
/// which would not answer.
fn head_of(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(HEAD_LEN)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
}

/// The MIME type of an entry: a folder is `inode/directory`, a file is
/// what its name says, what its first bytes say where the name says
/// nothing (`AppRun`, a script without an extension), and
/// `application/octet-stream` when neither does.
pub(crate) fn mime_of(dirs: &Dirs, path: &Path) -> String {
    if path.is_dir() {
        return "inode/directory".to_owned();
    }
    path.file_name()
        .and_then(|n| mime_by_name(dirs, &n.to_string_lossy()))
        .or_else(|| mime_by_content(dirs, &head_of(path)?))
        .unwrap_or_else(|| "application/octet-stream".to_owned())
}

/// The desktop ids listed for `mime` under `section` of an INI-like file:
/// `mime=a.desktop;b.desktop;`.
pub(crate) fn ids_in(text: &str, section: &str, mime: &str) -> Vec<String> {
    let mut inside = false;
    let mut ids = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == format!("[{section}]");
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == mime {
            ids.extend(
                value
                    .split(';')
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    ids
}

/// The MIME types to look up for `mime`: itself, then the generic one of
/// its family where the databases usually register editors.
fn candidates(mime: &str) -> Vec<String> {
    let mut out = vec![mime.to_owned()];
    if mime.starts_with("text/") && mime != "text/plain" {
        out.push("text/plain".to_owned());
    }
    if mime != "application/octet-stream" && !mime.starts_with("inode/") {
        // `subclasses` makes most structured text a text/plain subclass.
        let text_like = [
            "xml",
            "json",
            "yaml",
            "toml",
            "javascript",
            "x-sh",
            "x-shellscript",
        ];
        if text_like.iter().any(|t| mime.ends_with(t)) && !out.contains(&"text/plain".to_owned()) {
            out.push("text/plain".to_owned());
        }
    }
    out
}

/// One desktop file, as far as launching it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesktopEntry {
    pub name: String,
    pub exec: String,
    pub terminal: bool,
    pub hidden: bool,
}

/// Reads the `[Desktop Entry]` group of a desktop file.
pub(crate) fn parse_desktop(text: &str) -> Option<DesktopEntry> {
    let mut inside = false;
    let mut name = None;
    let mut exec = None;
    let mut terminal = false;
    let mut hidden = false;
    let mut try_exec: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Name" => name = Some(value.trim().to_owned()),
            "Exec" => exec = Some(value.trim().to_owned()),
            "TryExec" => try_exec = Some(value.trim().to_owned()),
            "Terminal" => terminal = value.trim() == "true",
            "NoDisplay" | "Hidden" if value.trim() == "true" => hidden = true,
            _ => {}
        }
    }
    if let Some(program) = try_exec
        && !program.is_empty()
        && on_path(&program).is_none()
        && !Path::new(&program).is_absolute()
    {
        hidden = true;
    }
    Some(DesktopEntry {
        name: name?,
        exec: exec?,
        terminal,
        hidden,
    })
}

/// Where the desktop file `id` is, if anywhere: `applications/<id>` in a
/// data directory, with a `-` standing for a subdirectory as well.
fn find_desktop(dirs: &Dirs, id: &str) -> Option<PathBuf> {
    for dir in &dirs.data {
        let apps = dir.join("applications");
        let direct = apps.join(id);
        if direct.is_file() {
            return Some(direct);
        }
        let nested = apps.join(id.replace('-', "/"));
        if nested.is_file() {
            return Some(nested);
        }
    }
    None
}

/// The first directory of `PATH` holding an executable `program`.
pub(crate) fn on_path(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// The applications for `path`, the default first.
pub(crate) fn applications(path: &Path) -> Result<Vec<Application>, Error> {
    std::fs::symlink_metadata(path).map_err(Error::from_io)?;
    let dirs = Dirs::from_env();
    let mime = mime_of(&dirs, path);
    let mut out = registered(&dirs, &candidates(&mime));
    if out.is_empty() && on_path("xdg-open").is_some() {
        out.push(Application {
            name: "System default".to_owned(),
            id: "xdg-open".to_owned(),
        });
    }
    Ok(out)
}

/// The application *Open in editor* starts for `path` where the user
/// named no editor (SPEC.md *Open in editor*): the default application
/// for the file's own MIME type, then for its parent types, and only
/// where nothing is registered for any of them the first application
/// registered for plain text.
pub(crate) fn editor_for(dirs: &Dirs, path: &Path) -> Option<Application> {
    let mime = mime_of(dirs, path);
    registered(dirs, &candidates(&mime))
        .into_iter()
        .next()
        .or_else(|| {
            registered(dirs, &["text/plain".to_owned()])
                .into_iter()
                .next()
        })
}

/// The applications registered for `mimes`, the default first: the
/// defaults of `mimeapps.list`, then the added associations, then
/// everything the MIME cache lists, less what the user removed.
fn registered(dirs: &Dirs, mimes: &[String]) -> Vec<Application> {
    let mut ordered: Vec<String> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let push = |id: String, ordered: &mut Vec<String>| {
        if !ordered.contains(&id) {
            ordered.push(id);
        }
    };
    // mimeapps.list: the user's, then the system's; defaults first.
    let mut lists: Vec<PathBuf> = Vec::new();
    for dir in &dirs.config {
        for desktop in &dirs.desktops {
            lists.push(dir.join(format!("{desktop}-mimeapps.list")));
        }
        lists.push(dir.join("mimeapps.list"));
    }
    for dir in &dirs.data {
        for desktop in &dirs.desktops {
            lists.push(dir.join(format!("applications/{desktop}-mimeapps.list")));
        }
        lists.push(dir.join("applications/mimeapps.list"));
    }
    let texts: Vec<String> = lists
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    for mime in mimes {
        for text in &texts {
            for id in ids_in(text, "Default Applications", mime) {
                push(id, &mut ordered);
            }
        }
    }
    for mime in mimes {
        for text in &texts {
            for id in ids_in(text, "Added Associations", mime) {
                push(id, &mut ordered);
            }
            removed.extend(ids_in(text, "Removed Associations", mime));
        }
    }
    // mimeinfo.cache: everything registered for the type.
    for dir in &dirs.data {
        let Ok(text) = std::fs::read_to_string(dir.join("applications/mimeinfo.cache")) else {
            continue;
        };
        for mime in mimes {
            for id in ids_in(&text, "MIME Cache", mime) {
                push(id, &mut ordered);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    for id in ordered {
        if removed.contains(&id) {
            continue;
        }
        let Some(file) = find_desktop(dirs, &id) else {
            continue;
        };
        if seen.contains(&file) {
            continue;
        }
        let Some(entry) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| parse_desktop(&text))
        else {
            continue;
        };
        if entry.hidden {
            continue;
        }
        seen.insert(file.clone());
        out.push(Application {
            name: entry.name,
            id: file.to_string_lossy().into_owned(),
        });
    }
    out
}

/// Splits a desktop `Exec` line into its words: quoted with `"`, with the
/// backslash escapes the specification names.
pub(crate) fn split_exec(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    words
}

/// The command line of a desktop `Exec` for `path`: the field codes
/// replaced (`%f`, `%F`, `%u`, `%U` by the path or its URI), the others
/// dropped, the path appended when the line names no file.
pub(crate) fn command_for(exec: &str, path: &Path) -> Vec<OsString> {
    let uri = crate::paths::file_uri(path);
    let mut out: Vec<OsString> = Vec::new();
    let mut placed = false;
    for word in split_exec(exec) {
        match word.as_str() {
            "%f" | "%F" => {
                out.push(path.as_os_str().to_owned());
                placed = true;
            }
            "%u" | "%U" => {
                out.push(OsString::from(&uri));
                placed = true;
            }
            "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            other => {
                let mut text = other.replace("%%", "\u{0}");
                for code in ["%f", "%F", "%u", "%U"] {
                    if text.contains(code) {
                        text = text.replace(code, &path.to_string_lossy());
                        placed = true;
                    }
                }
                for code in ["%i", "%c", "%k", "%d", "%D", "%n", "%N", "%v", "%m"] {
                    text = text.replace(code, "");
                }
                out.push(OsString::from(text.replace('\u{0}', "%")));
            }
        }
    }
    if !placed {
        out.push(path.as_os_str().to_owned());
    }
    out
}

/// Starts `app` on `path`: a desktop file's `Exec` line, or an executable
/// with the path as its argument.
pub(crate) fn open_with(path: &Path, app: &Application) -> Result<(), Error> {
    let path = std::path::absolute(path).map_err(Error::from_io)?;
    let command: Vec<OsString> = if app.id.ends_with(".desktop") {
        let text = std::fs::read_to_string(&app.id).map_err(Error::from_io)?;
        let entry = parse_desktop(&text).ok_or(Error::Unsupported(
            "the desktop file has no name or Exec line",
        ))?;
        let mut command = command_for(&entry.exec, &path);
        if entry.terminal {
            // A terminal application runs in the user's terminal.
            let args: Vec<String> = command
                .iter()
                .map(|w| w.to_string_lossy().into_owned())
                .collect();
            return super::terminal::open(path.parent().unwrap_or(&path), Some(&args));
        }
        if command.is_empty() {
            return Err(Error::Unsupported("the Exec line is empty"));
        }
        std::mem::take(&mut command)
    } else {
        let mut words: Vec<OsString> = split_exec(&app.id)
            .into_iter()
            .map(OsString::from)
            .collect();
        if words.is_empty() {
            return Err(Error::Unsupported("no application named"));
        }
        words.push(path.as_os_str().to_owned());
        words
    };
    let (program, args) = command
        .split_first()
        .ok_or(Error::Unsupported("no application named"))?;
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(Error::from_io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_like_the_shell() {
        assert!(glob_matches("*.txt", "notes.TXT"));
        assert!(glob_matches("*.tar.gz", "a.tar.gz"));
        assert!(!glob_matches("*.txt", "notes.txt.bak"));
        assert!(glob_matches("Makefile", "makefile"));
        assert!(glob_matches("*.[ch]", "x.c"));
        assert!(glob_matches("*.[ch]", "x.h"));
        assert!(!glob_matches("*.[ch]", "x.o"));
        assert!(glob_matches("*.p[a-c]", "x.pb"));
        assert!(glob_matches("[!a]*", "b"));
        assert!(glob_matches("?.txt", "a.txt"));
        assert!(!glob_matches("?.txt", "ab.txt"));
    }

    #[test]
    fn desktop_files_parse_and_exec_lines_split() {
        let entry = parse_desktop(
            "[Desktop Entry]\nName=Editor\nExec=edit --new-window %F\nTerminal=false\n\
             [Desktop Action new]\nName=New\nExec=edit %u\n",
        )
        .unwrap_or_else(|| panic!("parsed"));
        assert_eq!(entry.name, "Editor");
        assert_eq!(entry.exec, "edit --new-window %F");
        assert!(!entry.hidden);
        let hidden = parse_desktop("[Desktop Entry]\nName=X\nExec=x\nNoDisplay=true\n")
            .unwrap_or_else(|| panic!("parsed"));
        assert!(hidden.hidden);
        assert!(parse_desktop("[Desktop Entry]\nName=X\n").is_none());

        assert_eq!(
            split_exec(r#"edit "a b" c\ d %%"#),
            vec!["edit", "a b", "c\\", "d", "%%"]
        );
        let command = command_for("edit --new-window %F", Path::new("/tmp/x y.txt"));
        assert_eq!(
            command,
            vec![
                OsString::from("edit"),
                OsString::from("--new-window"),
                OsString::from("/tmp/x y.txt")
            ]
        );
        let command = command_for("view %i %c", Path::new("/tmp/x.png"));
        assert_eq!(
            command,
            vec![OsString::from("view"), OsString::from("/tmp/x.png")]
        );
        let command = command_for("browse %u", Path::new("/tmp/x.html"));
        assert_eq!(
            command,
            vec![
                OsString::from("browse"),
                OsString::from("file:///tmp/x.html")
            ]
        );
    }

    #[test]
    fn mime_types_come_from_the_databases_when_present() {
        let dirs = Dirs::from_env();
        let mime = mime_of(&dirs, Path::new("/"));
        assert_eq!(mime, "inode/directory");
        if Path::new("/usr/share/mime/globs2").is_file() {
            assert_eq!(
                mime_by_name(&dirs, "notes.txt").as_deref(),
                Some("text/plain")
            );
        }
        if Path::new("/usr/share/mime/magic").is_file() {
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let script = dir.path().join("AppRun");
            std::fs::write(&script, "#!/bin/sh\necho hi\n").unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(mime_of(&dirs, &script), "application/x-shellscript");
        }
    }

    /// A machine of the test's own: a data directory with the MIME
    /// databases and two applications, a notepad and a word processor
    /// that both take plain text, the word processor listed first, and a
    /// configuration directory with the `mimeapps.list` given.
    fn machine(root: &Path, mimeapps: &str) -> Dirs {
        let write = |path: &str, bytes: &[u8]| {
            let path = root.join(path);
            let parent = path.parent().unwrap_or_else(|| panic!("a parent"));
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(path, bytes).unwrap_or_else(|e| panic!("{e}"));
        };
        write(
            "data/mime/globs2",
            b"50:application/x-shellscript:*.sh\n50:text/plain:*.txt\n50:image/png:*.png\n",
        );
        // As `update-mime-database` writes it: a shebang is a shell
        // script, the interpreter anywhere in the 15 bytes after it.
        write(
            "data/mime/magic",
            b"MIME-Magic\0\n[50:application/x-shellscript]\n\
              >2=\x00\x09/bin/bash+15\n>2=\x00\x07/bin/sh+15\n\
              >2=\x00\x0d/bin/env bash+15\n\
              [50:image/png]\n>0=\x00\x04\x89PNG\n\
              [40:application/x-nested]\n>0=\x00\x01N\n1>4=\x00\x02ok\n",
        );
        for (id, name) in [("notepad", "Notepad"), ("writer", "Writer")] {
            write(
                &format!("data/applications/{id}.desktop"),
                format!("[Desktop Entry]\nName={name}\nExec={id} %F\n").as_bytes(),
            );
        }
        write(
            "data/applications/mimeinfo.cache",
            b"[MIME Cache]\ntext/plain=writer.desktop;notepad.desktop;\n",
        );
        write("config/mimeapps.list", mimeapps.as_bytes());
        Dirs {
            config: vec![root.join("config")],
            data: vec![root.join("data")],
            desktops: Vec::new(),
        }
    }

    /// The name of the application *Open in editor* starts for a file of
    /// this name and content.
    fn editor_of(dirs: &Dirs, dir: &Path, name: &str, content: &[u8]) -> Option<String> {
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap_or_else(|e| panic!("{e}"));
        editor_for(dirs, &path).map(|app| app.name)
    }

    /// Issue 382: with no editor named, a shell script opens in the
    /// default application of its own type, not in whatever is first for
    /// plain text.
    #[test]
    fn the_editor_is_the_default_application_of_the_files_own_type() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        // A default for shell scripts, none for plain text.
        let dirs = machine(
            root.path(),
            "[Default Applications]\napplication/x-shellscript=notepad.desktop\n",
        );
        let files = root.path();
        assert_eq!(
            editor_of(&dirs, files, "test.sh", b"#!/bin/sh\necho hi\n").as_deref(),
            Some("Notepad"),
            "the default of application/x-shellscript"
        );
        // The same script without an extension, as an AppImage's AppRun:
        // its first bytes name the type.
        assert_eq!(
            editor_of(&dirs, files, "AppRun", b"#!/usr/bin/env bash\necho hi\n").as_deref(),
            Some("Notepad"),
            "the type read from the content"
        );
        // Plain text has no default: the first application registered.
        assert_eq!(
            editor_of(&dirs, files, "notes.txt", b"notes").as_deref(),
            Some("Writer")
        );
        // Nothing is registered for the type or a parent of it: the
        // application for plain text.
        assert_eq!(
            editor_of(&dirs, files, "picture.png", b"\x89PNG\r\n").as_deref(),
            Some("Writer")
        );
        assert_eq!(
            editor_of(&dirs, files, "blob", b"\0\x01\x02").as_deref(),
            Some("Writer")
        );
    }

    /// A type without a default of its own takes the default of its
    /// parent type before anything the MIME cache lists.
    #[test]
    fn the_editor_of_a_type_without_a_default_is_its_parents_default() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let dirs = machine(
            root.path(),
            "[Default Applications]\ntext/plain=notepad.desktop\n",
        );
        assert_eq!(
            editor_of(&dirs, root.path(), "test.sh", b"#!/bin/sh\n").as_deref(),
            Some("Notepad")
        );
        // No application at all: nothing to start.
        let empty = Dirs {
            config: Vec::new(),
            data: Vec::new(),
            desktops: Vec::new(),
        };
        assert_eq!(
            editor_of(&empty, root.path(), "test.sh", b"#!/bin/sh\n"),
            None
        );
    }

    #[test]
    fn the_content_names_the_type_where_the_name_does_not() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let dirs = machine(root.path(), "");
        let type_of = |name: &str, content: &[u8]| {
            let path = root.path().join(name);
            std::fs::write(&path, content).unwrap_or_else(|e| panic!("{e}"));
            mime_of(&dirs, &path)
        };
        assert_eq!(type_of("run", b"#!/bin/sh\n"), "application/x-shellscript");
        assert_eq!(
            type_of("env", b"#!/usr/bin/env bash\n"),
            "application/x-shellscript"
        );
        // The name comes first: a `.txt` is text whatever it holds.
        assert_eq!(type_of("script.txt", b"#!/bin/sh\n"), "text/plain");
        // A line counts only with one of the lines indented under it.
        assert_eq!(type_of("nested", b"N...ok"), "application/x-nested");
        assert_eq!(type_of("flat", b"N...no"), "text/plain");
        // No rule matches: text without a NUL byte, a binary with one.
        assert_eq!(type_of("README-like", b"read me"), "text/plain");
        assert_eq!(type_of("empty", b""), "text/plain");
        assert_eq!(type_of("blob", b"\x7f\0\0"), "application/octet-stream");
        // A database cut short names what it read up to there.
        assert_eq!(
            magic_match(
                b"MIME-Magic\0\n[50:a/b]\n>0=\x00\x01a\n[60:c/d]\n>0=\x00",
                b"a"
            ),
            Some((50, "a/b".to_owned()))
        );
        assert_eq!(magic_match(b"not a magic file", b"a"), None);
        // A mask: the bits it clears are not compared.
        assert_eq!(
            magic_match(b"MIME-Magic\0\n[50:a/b]\n>0=\x00\x01A&\xdf\n", b"a"),
            Some((50, "a/b".to_owned()))
        );
    }
}
