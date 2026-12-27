# ext-git

`ext-git` is the Git extension, one manifest with three contributions: a
Decorator that shows status badges on entries and the branch with its
ahead/behind counts, read through gix and cached per work tree until the
`.git` directory or the work tree changes, which work tree holds a folder
being looked up in the background; the "Git" action group (Commit,
Stash, Stash pop, Pull, Push, Checkout branch, Discard changes, Show log,
Blame), available only inside a work tree and run through the `git`
command line, with *Git clone…*, which is offered on any local folder and
on a pane's empty area: a form for the URL, which takes a Git URL from
the clipboard through the field's clipboard rule (`clone::URL_RULE`) and
is written with the path of a local repository when the clipboard holds
one, the one case the action reads the clipboard for itself, with branch,
depth and submodules as options,
and `git clone` as a job that passes on git's progress and stops git when
it is cancelled; and an info panel section with the branch and the last
commit.
It is the reference plugin: the crate builds as a `cdylib` that
`plugins-native` loads from `plugins/git/` (`crates/plugins-native/README.md`
walks through the pattern), and as an `rlib` for the binary's opt-in `git`
feature and the tests. It ships behind the C interface
(specs/plugin-boundary.md): `cargo xtask boundary` builds it with the
feature `boundary`. It may depend on `ext`, `types` and `sys`, and with
`boundary` on `plugin-sdk`; `rick` (behind `git`) and `tests` link it, and
the plugin host loads it.
