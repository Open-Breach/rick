# plugins-native

`plugins-native` is the host for every `ext-*` crate that is not compiled
into the binary. At start it scans `<binary dir>/plugins/` and
`<config dir>/plugins/` (per-user wins on an id clash), reads each plugin's
`plugin.toml`, refuses a plugin that speaks no protocol of this host or is
for another platform, skips the ids `rick.toml` disables
and the per-user plugins the user has not allowed (`Options::trusted`), loads
the rest with `libloading`, calls the one exported entry point with the
services of the host, and hands each plugin to the
application as an extension it registers like a built-in. A plugin that
fails or panics while registering is reported in the plugins table and left
alone, its library kept mapped since code that ran may have registered
itself with the runtime (QUESTIONS.md 85); it never takes the host down. A
plugin shares nothing with the binary (specs/plugin-boundary.md): what the
two say to each other are the calls of `plugin-abi`, and the module
`boundary` puts an adapter in front of each of its contributions, so the
rest of Rick sees an extension like a built-in one. This is one of the few crates besides `platform` and `sys` that
uses `unsafe`, for the loader calls, each with a `// SAFETY:` comment
(QUESTIONS.md 82). It depends on `types`, `ext`, `plugin-abi` and `platform`; `rick`, `tests`
and the bundler's helper `rick-plugin-manifest` (a binary of this crate) use
it.

## How to make a plugin

A plugin is one crate in this workspace whose name starts with `ext-` and
that builds as a library file. `ext-git` is the reference plugin; the pieces
are:

**Cargo.toml.** Depend on `ext`, `types` and `sys` only (SPEC.md "Module
rules"), and on `plugin-sdk` behind the feature `boundary`; build both the
plugin library and a plain library, the latter for tests and
for compiling the plugin into the binary behind a feature:

```toml
[package]
name = "ext-hello"
version = "0.1.0"
edition.workspace = true
license.workspace = true
repository.workspace = true

[lib]
crate-type = ["cdylib", "rlib"]

[features]
boundary = ["dep:plugin-sdk"]

[dependencies]
plugin-sdk = { workspace = true, optional = true }
types = { workspace = true }
ext = { workspace = true }
tracing = { workspace = true }

[lints]
workspace = true
```

**The extension and its entry point.** Implement `ext::Extension` as any
built-in does: a `Manifest` with the id, the name, the crate's version, the
`API_VERSION`, the points it fills and the platforms it runs on, and
`register`, which contributes to the registry it is given. A provider that
serves a virtual location registers it with `reg.view("name", provider)`
(`rick://name`); an extension that needs the desktop (the trash, the config
directory, the keychain) takes `reg.host()`, the services of `ext::Host`, which
the tests fill with `platform::lend` over a `Fake`; plain system calls and
paths it links itself, from the crate `sys`. Then one line declares the entry
point; the macro carries the `#[unsafe(no_mangle)]` allowance, so the crate keeps
`#![deny(unsafe_code)]` (QUESTIONS.md 82, 99). Every plugin exports the same
name, so the line is behind the feature, and no two plugins with it go into
one binary:

```rust
#![deny(unsafe_code)]

use std::sync::Arc;

use ext::{API_VERSION, Capabilities, Extension, Manifest, Platforms, Points, Registry, Version};
use types::{Error, ExtId};

pub struct Hello {
    manifest: Manifest,
}

impl Hello {
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ExtId("hello"),
                name: "Hello",
                description: "Says hello.",
                icon: "STAR",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::ACTION,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                connections: &[],
                commands: &[],
                permissions: &[],
            },
        }
    }
}

impl Extension for Hello {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.action(Arc::new(/* an ext::Action */ todo!()));
        Ok(())
    }
}

#[cfg(feature = "boundary")]
plugin_sdk::plugin!(|| Arc::new(Hello::new()) as Arc<dyn Extension>);
```

The library has its own copy of what it links, `ext` and `types` among it, so
it keeps working in later releases of Rick. What that means for the code is
in `crates/plugin-sdk/README.md`. Log with `tracing` and take tasks from
`ext::JobRunner` and `ext::runtime`: the SDK carries both over to Rick. Spawn
long work through the `JobRunner` an action
receives, and it shows in the operations area and cancels from there.

**The manifest file.** Never written by hand. `cargo xtask bundle` loads the
freshly built library, reads the manifest the entry point registers and
writes `plugins/<id>/plugin.toml` beside a copy of the library:

```toml
id = "hello"
name = "Hello"
description = "Says hello."
icon = "STAR"
version = "0.1.0"
api_version = 31
points = ["action"]
platforms = ["linux", "macos", "windows"]
previews = []
markers = []
rick = "0.7.0"
toolchain = "rustc 1.99.1 (58cf8f9c3 2026-10-13)"
protocol = 2
protocol_min = 1

[library]
linux = "libext_hello.so"
macos = "libext_hello.dylib"
windows = "ext_hello.dll"

[[contributions]]
kind = "action"
id = "hello.say"
label = "hello-say"
icon = "STAR"
place = "open"
shortcut = "Mod+Shift+H"
```

`icon` names the plugin's icon in the Phosphor set; one this Rick does not
know, and none, is drawn as the puzzle piece. A key the host does not know is
passed over, and so is a point or a platform.

`protocol` is the newest protocol the plugin speaks, and `protocol_min` the
oldest, where that is another. They decide: the plugin loads in every Rick
whose range of protocols meets its own, and is refused with *Needs a newer
Rick* or *Built for an older Rick* otherwise, before its library is opened. A
file without them is of a plugin from before the interface, which loaded in
the Rick it was built with alone; it is refused by its key `rick`, with
*Built for Rick 0.5.0*, or without one with *Built for an unknown Rick*. In
any other file `rick`, the version of Rick the plugin was built with,
`toolchain` and `api_version` are for reading only.

The host also refuses the plugin when `platforms` leaves out the current
one, or when the library's manifest disagrees with the file; `cargo xtask
bundle` leaves out a plugin whose `platforms` name other operating systems
only, so a bundle carries the plugins of its own platform (QUESTIONS.md
121). `protocol_min` comes from the macro's second argument,
`plugin_sdk::plugin!(…, protocol_min = 2)`, and is 1 without it: raise it when
the plugin cannot do without something a later protocol brought.

**Where it is listed.** In `deny.toml` like `ext-git`: an entry of its own
(`wrappers = ["rick", "tests"]`), and among the wrappers of `ext`,
`plugin-sdk` and what else of Rick it uses. In `PLUGINS` of
`crates/xtask/src/boundary.rs`, in alphabetical order. And in what a bundle
is checked against, `.github/scripts/check-plugins.sh` and
`crates/tests/tests/check_plugins.rs`.

**Its version.** Every plugin has one of its own, in its crate's
`Cargo.toml`. Raise it with every change of the plugin: a release publishes
the plugins whose version the registry does not have, and stops where a crate
changed and its version did not (`.github/scripts/plugin-versions.sh`). A
change in a crate the plugin links is only reported there, since it need not
concern the plugin.

**What it uses.** `permissions` names what the plugin uses, of
`ext::permission`: `NETWORK`, `FILESYSTEM`, `CREDENTIALS` and `PROGRAMS`. It
is a declaration and nothing is enforced. Rick shows it in the Extensions
dialogue and where it asks about a plugin of others.

**What the plugin contributes.** The `[[contributions]]` say what Rick shows
for the plugin before its library is loaded (specs/plugin-boundary.md §7).
The bundler takes them from what `register` hands the registry, so a plugin
lists nothing twice:

| `kind` | What it says |
| --- | --- |
| `provider` | The id, and the side panel's `section`, `network` or `cloud`, from the manifest's `connections` |
| `location` | The name of a virtual location, `rick://<name>` |
| `decorator` | The `columns`, each with id and label |
| `action` | The id, label, icon and default `shortcut`; the submenu's label (`group`) and `group_icon`, or the `place` among Rick's own entries, `folder`, `open` or `change` (`ext::MenuPlace`); its `role`, what Rick hands over to it, `rename-several`, `console`, `run` or `restore` (`ext::ActionRole`); `app_menu` where the application menu lists it too |
| `previewer` | The file name `extensions`, from the manifest's `previews` |
| `search-index` | That there is one |
| `command` | The name of the subcommand |
| `settings` | The `fields`, each with key, label, type, default and bounds or options |

What does not apply is left out. A label is a translation key, and its texts
lie beside the file: the bundler writes what `register` hands to
`Registry::translations` into `plugins/<id>/locales/<language>.ftl`. A kind
the host does not know is passed over, and the Extensions dialogue names it.
Nothing is shown from the list yet but that: every plugin is still loaded at
start.

**What the plugin is for.** Three lists of the manifest are the plugin's
triggers: what Rick can know about a plugin without having it
(specs/plugin-distribution.md §5). `previews` holds the file name
extensions its previewers claim. `markers` holds the names of an entry
directly inside a folder that make the folder the plugin's business, and
`connections` what the plugin adds to *Connect…* in the side panel, the
section (`ConnectionSection::Network` or `Cloud`) and the title:

```rust
// ext-git
markers: &[".git"],

// ext-vfs-s3
connections: &[ConnectionSpec {
    provider: ProviderId("s3"),
    section: ConnectionSection::Cloud,
    title: "S3",
}],
```

```toml
markers = [".git"]
```

```toml
[[connections]]
provider = "s3"
section = "cloud"
title = "S3"
```

A plugin that has none leaves the lists empty. They land in `plugin.toml`
and in the manifest of the plugin's package. The host hands all three on
with every plugin it found, loaded or not (`Plugin::previews`, `markers`
and `connections`), and Rick suggests a plugin by them: one of the
registry that is not installed, and one that is installed and disabled
from this very file (specs/plugin-distribution.md §8).

**A subcommand of the command line.** A plugin can add `rick <command>
<args…>` (specs/system-integration.md §4): the manifest declares the
command and its help line, `register` adds an `ext::CliCommand` of that
name, and the host dispatches the command to it — in the running Rick
when there is one, so the command works on the window the user sees. The
command runs on the application thread like an action: it answers with
text for the caller's terminal, or with what an action would return (a
job, a form, a view), which the application applies to the focused pane
while the caller gets exit status zero. `ext-installer`'s `rick install
<archive>` opens the install form this way. The manifest's `[[commands]]`
land in `plugin.toml`, so `rick --help` lists them without loading the
plugin:

```rust
use ext::{CliCommand, CliCtx, CliOutcome, CommandSpec, JobRunner, UiHost};

// In the manifest:
//     commands: &[CommandSpec { name: "greet", help: "Say hello to someone" }],

struct Greet;

impl CliCommand for Greet {
    fn name(&self) -> &'static str {
        "greet"
    }
    fn run(&self, ctx: CliCtx, _jobs: &JobRunner, _ui: &dyn UiHost) -> Result<CliOutcome, Error> {
        match ctx.args.as_slice() {
            [name] => Ok(CliOutcome::Text(format!("hello, {name}"))),
            _ => Err(Error::Unsupported("usage: rick greet <name>")),
        }
    }
}

// In `register`:
//     reg.command(Arc::new(Greet));
```

```toml
[[commands]]
name = "greet"
help = "Say hello to someone"
```

A relative path among the arguments resolves against `ctx.cwd`, the
caller's working directory, never the instance's.

**Where it goes.** `cargo xtask bundle` puts the plugin under
`target/<profile>/bundle/plugins/<id>/`, every plugin of the platform, so a
development build has them all. A release splits them
(specs/plugin-distribution.md §4):

- The **default set** is in the archive's `plugins/` directory beside the
  binary. A plugin crate that says nothing is in it.
- A **separate plugin** is published as a package of its own,
  `<id>-<version>-<platform>.rkp`, and is not in the archive. Its crate
  says so in `Cargo.toml`:

  ```toml
  [package.metadata.rick]
  separate = true
  # or, separate on some platforms only:
  # separate = ["macos", "windows"]
  ```

  `cargo xtask package` makes the packages from the bundle
  (`crates/xtask/README.md`).

A library the plugin needs travels in the plugin's folder, so that its
package holds it: the 7-Zip library of the archive plugin, the GStreamer
runtime of the media previewer on macOS and Windows. A library the plugin
loads itself is looked for there by the plugin, and opened by its full
path. One it links has to be found by the system's loader: on macOS the
plugin's library carries a run path relative to itself (`build.rs` of
`ext-preview-media`). Windows never looks in the folder of the library
that asks, so there the host names the folder to the loader
(`platform::loader`, `AddDllDirectory`): when a plugin's library does not
load and its folder holds libraries besides its own, the folder is named
and the library loaded once more, and the folder stays named for the
libraries the plugin's own open later. A plugin that loads the first time
is left alone, the archive plugin among them. The host never changes
Rick's environment for a plugin: nothing goes on the `PATH`, which every
program Rick starts would inherit. From the start of the host on, Windows
looks for libraries beside the binary, in the named folders and in the
system's folder only (`SetDefaultDllDirectories`), no longer in the
current directory or on the `PATH`; a library a plugin opens by name has
to lie in one of those.

A user drops a plugin into the `plugins/` folder beside the binary or into
the per-user one in the config directory (`~/.config/rick/plugins/` on
Linux); the per-user copy wins when both hold the same id. Before a plugin of
the per-user folder is loaded that the registry did not bring, Rick asks:
the question names the library, its SHA-256 and the permissions, and *Allow*
pins the hash of the folder in `rick.toml`. While you work on one, a new
build of it is therefore asked about again; the folder beside the binary is
not. Switching a
plugin off in the Extensions dialogue
writes its id to `[plugins] disabled` in `rick.toml`. The table has two
more keys, for the suggestions of specs/plugin-distribution.md §8:

```toml
[plugins]
disabled = ["svn"]      # found and listed, not loaded
suggest = true          # Suggest plugins, on the Behaviour page
no_suggest = ["git"]    # Don't suggest again; Suggest again takes it back
```

A plugin named in `disabled` is suggested from its own `plugin.toml`,
with *Enable*, where what the user is looking at is what it is for. The
dialogue's
*Install from file…* unpacks a plugin package into the per-user folder: an
`.rkp` file, which is a zip archive of the plugin's folder — the folder
itself, or its contents, in which case the folder takes the package's
name. Nothing is checked at that point; the host judges what it finds, as
for a folder put there by hand.

**After the start.** `Host::add` takes the folder of a plugin that was
installed, or allowed, while Rick runs and makes the checks of the start.
It returns the plugin's row, with the plugin where it was loaded, or
nothing where that is for the next start: a library that was opened stays
in the process, so an id or a library file is opened once in a run, and of
two folders with one id the start says which wins.

**Testing it.** `cargo xtask bundle` then
`target/debug/bundle/rick --list-plugins` prints the table the Extensions
screen shows: id, name, version, points, status (loaded, disabled, or
refused with the reason) and the directory it was loaded from. For a test
that loads the library in-process, see `crates/tests/tests/plugins.rs`,
which installs the fixture plugins into a temporary plugins directory with
`plugins_native::describe` and `Host::load`; the libraries are built as they
ship, by `xtask::boundary`, into `target/boundary/`.
