# Engineering

Related: specs/architecture.md, specs/plugin-boundary.md

## Engineering guidelines

This spec is written to be implemented by an AI coding agent as well as by people. The rules below are meant to be applied literally.

- **Toolchain.** Rust 2024 edition on the stable toolchain, pinned in `rust-toolchain.toml`. `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` with the pedantic group enabled must pass before any change is considered done.
- **Unsafe.** No `unsafe` outside `platform` and `sys`, the part of it that plugins link too, and what the plugin interface needs: `plugin-abi`, the loader in `plugins-native` and one module of `plugin-sdk`. A plugin's author writes none. Every `unsafe` block carries a `// SAFETY:` comment stating the invariant it relies on.
- **Errors.** Library crates define their error types with `thiserror`; only the `rick` binary uses `anyhow`. Never panic on user data, file content or filesystem state: `unwrap` and `expect` are allowed only where the invariant is provable and commented.
- **Crate discipline.** Every crate has a `README.md` of one paragraph stating its responsibility and the crates it may depend on. The layer order in the architecture section is enforced with `cargo-deny` bans and checked in CI; a dependency that would point upward is a design error, not a shortcut.
- **Logging.** `tracing` everywhere, `println!` and `eprintln!` nowhere outside tests. Spans around every filesystem operation so the performance targets can be measured.
- **Async and threads.** One `tokio` runtime owned by `runtime`, and one of a single thread in each plugin library that needs it, since a library has its own copy of the crate (`specs/plugin-boundary.md` §4); the UI thread never blocks on I/O. CPU-heavy work (sorting, hashing, decoding) goes through `rayon` or a dedicated pool, never on the runtime's worker threads.
- **Tests.** Unit tests next to the code; integration tests in a `tests` crate with a generated 200k-entry fixture that the performance targets are benchmarked against. A bug fix adds a test that fails before the fix.
- **Documentation.** Public items have doc comments; `cargo doc` builds without warnings. Each extension point has a worked example extension in its crate's docs.
- **Commits.** Small, one concern each, conventional-commit messages (`feat(vfs): …`, `fix(ui): …`). Each commit builds and passes tests on its own.
- **The spec wins.** When the code and this document disagree, the document is right until it is changed. Ambiguities or contradictions in the spec are raised as questions in the pull request, and never resolved silently in code.
- **Scope.** Implement what the spec says, nothing more. No speculative abstractions, no extra features, no configuration options the spec does not name.

## Non-goals & open questions

Rick does not implement file systems, mount network shares itself, or bundle a browser engine. A network share is connected by the system, at the user's word. On macOS and Windows the system asks for the password in its own dialogue and Rick never sees it. On Linux, where GVfs makes the connection, Rick asks with its question dialogue, hands the password to `gio` through a pipe, and neither stores nor logs it; left empty where the address names no user, it connects as a guest. Rick builds no file search index of its own. Where the platform has one (Windows Search, Spotlight, Tracker or Baloo on Linux) the search box of the title row queries it, for names and for contents; where none is present, the box searches the current location only, and the live subtree walk described under the GUI finds what lies below it, by name or by contents. The items below need a call before they enter the plan.

All open questions from the first draft are settled (2026-11-05): iSCSI out of scope, RAR extract-only, LibreOffice used when installed and never bundled, TFVC deferred to a plugin, tar and zip read separately, GStreamer on every platform, and "supported file system" means correct basic behaviour in the core — file-system-specific features such as Btrfs subvolumes and ZFS snapshots come later as Decorator extensions. New questions go here as they come up.

**Configuration.** Settings are plain TOML files the user can read, edit and version: a main `rick.toml` plus one file per extension. They live in the platform's standard location — `$XDG_CONFIG_HOME/rick` (usually `~/.config/rick`) on Linux, `~/Library/Application Support/Rick` on macOS, `%APPDATA%\Rick` on Windows. The Settings screen writes the same files; the app watches them and reloads on change: an edited settings file takes effect within 500 ms. `rick.toml` also keeps the icon size chosen last (*View mode* under Functions): the key `icon_size`, one of `small`, `medium`, `large` and `extra_large`, written whenever a size is chosen. It has no row in Settings; without the key, and for a value Rick does not know, it reads as `medium`. A `rick.toml` or `places.toml` that does not parse is never overwritten by a save Rick makes on its own: Rick goes on with what it had, or the defaults at start, and a notice that stays names the file, the line and the error, with *Open file*. A `places.toml` that stops parsing while Rick runs is noticed only when the list is changed next; it is copied then all the same. The first change the user makes copies the file to `<name>.broken-<date>` beside it before replacing it; without the copy it is not replaced. Repaired while Rick runs, the file is read and saving resumes. An unknown name for a single value reads as that value's default, and the rest of the file is read.

**License.** Rick is open source under Apache-2.0: permissive, with an explicit patent grant and contributor protection, and the usual choice in the Rust ecosystem, so plugins and embedders face no friction. Every crate in the workspace carries the same license; a `CONTRIBUTING` note states that contributions are accepted under it.

**Language.** English only for the first releases. User-facing strings still go through one `t!` lookup function from the start, so adding languages later is a translation file, not a code change.
