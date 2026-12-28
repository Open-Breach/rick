//! Where a path below a folder leads: for writing what a stranger's archive
//! holds without leaving the folder it is unpacked to.

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

/// The most links one path may lead through, as on Linux.
const MAX_LINKS: usize = 40;

/// What [`resolve_below`] finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Below {
    /// The place, written without the links that lead to it. It need not
    /// exist.
    Inside(PathBuf),
    /// This link leads out of the folder, or in a circle.
    Outside(PathBuf),
}

/// One step of a way still to go.
enum Step {
    Into(OsString),
    /// `..` in the target of this link.
    Up(PathBuf),
}

/// Follows `path` below the folder `root` the way the system would, link by
/// link, and says where it ends. What does not exist is taken as a folder
/// yet to be made. A link with an absolute target, or one that climbs above
/// `root` at any point, leads outside; `root` itself may be reached through
/// links, which are not looked at.
///
/// A link that `trusted` answers for, asked with the link's own path, is
/// followed wherever it leads, and what comes after it must stay in the
/// folder it leads to.
///
/// The answer holds until something on the way is replaced: it guards
/// against what an archive holds, not against another program that changes
/// the folder meanwhile.
///
/// # Errors
///
/// `InvalidInput` when `path` is not made of plain names alone; otherwise
/// the I/O error from looking at an entry on the way.
pub fn resolve_below(
    root: &Path,
    path: &Path,
    trusted: &mut dyn FnMut(&Path) -> bool,
) -> io::Result<Below> {
    let mut steps = Vec::new();
    for component in path.components().rev() {
        let Component::Normal(name) = component else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        steps.push(Step::Into(name.to_owned()));
    }
    let mut here = root.to_path_buf();
    // How far `here` is below the folder that may not be left.
    let mut depth = 0usize;
    let mut links = 0usize;
    while let Some(step) = steps.pop() {
        let name = match step {
            Step::Into(name) => name,
            Step::Up(link) => {
                if depth == 0 {
                    return Ok(Below::Outside(link));
                }
                depth -= 1;
                here.pop();
                continue;
            }
        };
        here.push(name);
        depth += 1;
        match std::fs::symlink_metadata(&here) {
            Ok(meta) if meta.is_symlink() => {}
            Ok(_) => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
        links += 1;
        if links > MAX_LINKS {
            return Ok(Below::Outside(here));
        }
        if trusted(&here) {
            let Ok(real) = std::fs::canonicalize(&here) else {
                return Ok(Below::Outside(here));
            };
            here = real;
            depth = 0;
            continue;
        }
        let target = std::fs::read_link(&here)?;
        let mut way = Vec::new();
        for component in target.components() {
            match component {
                Component::Normal(name) => way.push(Step::Into(name.to_owned())),
                Component::ParentDir => way.push(Step::Up(here.clone())),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => return Ok(Below::Outside(here)),
            }
        }
        steps.extend(way.into_iter().rev());
        here.pop();
        depth -= 1;
    }
    Ok(Below::Inside(here))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn resolved(root: &Path, path: &str) -> Below {
        resolve_below(root, Path::new(path), &mut |_| false)
            .unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// A folder to write to, with a folder `outside` beside it. `None`
    /// where the system makes no links for this user.
    fn folders() -> Option<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let root = dir.path().join("root");
        for folder in ["root/a/b", "root/lib", "outside"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap_or_else(|e| panic!("{e}"));
        }
        super::super::symlink(Path::new("lib"), &root.join("lib64")).ok()?;
        Some((dir, root))
    }

    fn link(target: impl AsRef<Path>, at: impl AsRef<Path>) {
        super::super::symlink(target.as_ref(), at.as_ref()).unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn a_way_is_followed_as_long_as_it_stays_below() {
        let Some((_dir, root)) = folders() else {
            return;
        };
        assert_eq!(resolved(&root, "a/b/c"), Below::Inside(root.join("a/b/c")));
        assert_eq!(resolved(&root, ""), Below::Inside(root.clone()));
        assert_eq!(
            resolved(&root, "lib64/x"),
            Below::Inside(root.join("lib/x"))
        );
        link("../../lib64/new/./deep", root.join("a/b/far"));
        assert_eq!(
            resolved(&root, "a/b/far/x"),
            Below::Inside(root.join("lib/new/deep/x")),
            "through a second link, to what does not exist yet"
        );
        for path in ["../x", "a/../../x", "/x"] {
            assert!(resolve_below(&root, Path::new(path), &mut |_| true).is_err());
        }
    }

    #[test]
    fn a_link_that_leads_out_is_named() {
        let Some((dir, root)) = folders() else {
            return;
        };
        let outside = dir.path().join("outside");
        link("../outside", root.join("up"));
        link(&outside, root.join("absolute"));
        // Read as text this one stays inside: `a/b/top` is followed first.
        link("../..", root.join("a/b/top"));
        link("a/b/top/../outside", root.join("chain"));
        link("round", root.join("round"));
        for name in ["up", "absolute", "chain", "round"] {
            let at = root.join(name);
            assert_eq!(
                resolved(&root, &format!("{name}/x")),
                Below::Outside(at.clone())
            );
            assert_eq!(resolved(&root, name), Below::Outside(at));
        }
        // A link through it is stopped where it leaves.
        link("up/deeper", root.join("via"));
        assert_eq!(resolved(&root, "via/x"), Below::Outside(root.join("up")));
    }

    #[test]
    fn a_trusted_link_is_followed_and_what_comes_after_stays_there() {
        let Some((dir, root)) = folders() else {
            return;
        };
        let outside = dir.path().join("outside");
        link(&outside, root.join("mine"));
        link("../root", outside.join("back"));
        let mut mine = |at: &Path| at == root.join("mine");
        let real = fs::canonicalize(&outside).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            resolve_below(&root, Path::new("mine/new/x"), &mut mine).ok(),
            Some(Below::Inside(real.join("new/x")))
        );
        assert_eq!(
            resolve_below(&root, Path::new("mine/back/x"), &mut mine).ok(),
            Some(Below::Outside(real.join("back")))
        );
        link("nowhere", root.join("dangling"));
        assert_eq!(
            resolve_below(&root, Path::new("dangling/x"), &mut |_| true).ok(),
            Some(Below::Outside(root.join("dangling")))
        );
    }
}
