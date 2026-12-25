# Rick — Plugin boundary

Status: **draft of 2026-12-24, waiting for Serge's review. Not binding.** Phase 1 (§7 and the services and late registration of §9) is being built since 2026-12-25; it changes nothing at the library boundary. Until the draft is accepted, `QUESTIONS.md 81` and `specs/plugin-distribution.md` §2.4 and §3 stand, and nothing else here is built. Numbers marked *proposed* and everything under *Decisions to make* (§12) are open.

Related: specs/plugins.md, specs/core-types.md, specs/architecture.md, specs/plugin-distribution.md, specs/system-integration.md

## 1. Purpose and scope

One build of a plugin serves many releases of Rick. Updating Rick no longer means rebuilding, publishing and downloading every plugin, and a plugin can have a release of its own. On the way the extension interface becomes more general: Rick stops knowing its plugins by name.

In scope: what crosses the library boundary, how it may change over time, the plugin manifest, which services a plugin gets from the host, when plugins are loaded, and how the plugins of today move over.

Out of scope: a WASM host, plugins in a process of their own, permissions that are enforced, a store for third-party plugins, replacing a loaded plugin without a restart. The design keeps the first three possible (§11).

## 2. Where it stands

- A plugin shares `types`, `runtime` and `ext` with the binary as Rust dynamic libraries. Rust has no stable binary layout, so the host refuses a plugin whose `rick`, `toolchain` or `api_version` is not its own. In practice a build of a plugin loads in one build of Rick.
- `API_VERSION` does not cover all of the contract. `ext` re-exports the whole of `platform`, and on 2026-12-02 the method `watch_accent` of a platform trait was replaced (`32175d8`) while the API version stayed at 25. The check on `rick` is what protects a release today.
- The contract holds types that exist only inside one Rust build: ids and labels as `&'static str`, closures (`Form.preview`, `Selector.matches`, `Continuation`), borrowed returns (`text_layer`, `columns`), trait objects, and types of `tokio`, `futures` and `smallvec`.
- On 2026-11-18 a C ABI was put aside, because it rewrites the `ext` boundary and every plugin while the API still moves. Since then versions 23 to 26 only added to the contract, as 22 had three days earlier. §4 answers the first objection: the traits stay.
- Release 0.6.2 carries 36 plugin packages, about 276 MB.

What is not general enough:

- **Rick knows plugins by name.** `icons::for_plugin` and `icons::for_decorator` choose an icon from the plugin's id, `vfs_rick::CLOUD_PROVIDERS` and `NETWORK_PROVIDERS` list `s3`, `azure`, `gcs` and `ssh`, and `operations::job_glyph` recognises an archive job by the first English word of its title.
- **Three form models.** `SettingKind`, `ConnectionFieldKind` and `FieldKind` describe the same fields three times.
- **Hooks for one case.** `Provider::remote_preview_cap` and `remote_preview_always` each answer one question about a source.
- **Contributions that are no extension point.** Virtual locations and connectors are counted as `provider`; settings and commands are counted as nothing.

## 3. Principles

1. **The Rust traits stay the interface a plugin author writes against.** What changes is what crosses the library boundary.
2. **The C part is small and frozen.** Everything that will change lives in messages, which have rules for changing (§6).
3. **Adding never breaks.** A plugin built against an older protocol loads in a newer Rick.
4. **The host knows kinds, not plugins.** Whatever Rick shows for a plugin, the plugin has declared.
5. **Fast paths stay in the binary.** The local file system, the text, code, image and PDF previewers and the core actions remain compiled in and never cross the boundary.
6. **Speed is measured before the plugins move** (§10).

## 4. The shape

```
plugin code ── ext traits ── SDK adapter ══ C interface, messages ══ host adapter ── ext traits ── app
                 (one library file)                                     (the binary)
```

- **`plugin-abi`** — the frozen C structures (§5). No other content.
- **`plugin-protocol`** — the messages, their field numbers and the protocol version (§6). Plain data.
- **`plugin-sdk`** — what a plugin depends on: the `ext` traits, linked into the plugin, the adapter that answers messages by calling them, and the plugin side of jobs, logging, translations and settings.
- **`plugins-native`** — gains the host adapter: for every contribution an object that implements the `ext` trait by sending messages. To `app` a plugin of the new kind, a plugin of the old kind and a built-in look the same.

The adapters hide what cannot cross. A closure becomes a handle that is called back; a borrowed return is copied and kept by the adapter; an id that arrives as text is interned as `ProviderId::intern` does today; a stream becomes a series of messages. So most plugin code is expected to stay as it is; the exceptions are found in phase 2 and listed there.

A plugin has its own copy of the standard library, of `tokio` where it uses it, and of the crates it needs. Its jobs still belong to the host: the SDK reports start, progress, pause, cancel and result, so they appear in the operations drawer as today. Its runtime starts on first use, so a plugin that is never asked to do anything asynchronous has no threads.

## 5. The C interface

A plugin library exports one function. The name carries the generation of the C interface and never changes within it:

```c
const RickPlugin *rick_plugin_entry_v1(const RickHost *host);
```

Both structures begin with their size, so later fields can be appended and an older side sees that they are not there. Each side offers the other the same few functions:

| Function | What it does |
| --- | --- |
| `call` | A method on an object, answered at once: method number, object handle, request bytes, reply buffer |
| `start` | The same for a call that takes time; answered later through `event` |
| `event` | An answer to a `start`: an item of a stream, progress, the result or an error |
| `cancel` | Ends a started call; its last event says *cancelled* |
| `credit` | Says how many more stream items the receiver takes, so a slow pane does not fill the memory |
| `release` | Gives an object handle back |

Rules:

- Only integers, pointers with a length and function pointers cross. No Rust type, no C++ type, no string that ends at a zero byte.
- A buffer is freed by the side that made it, through the function it came with.
- Nothing unwinds across the boundary. Each side catches its panics and answers with an error; the host then marks the plugin as failed, as it does for a panic in `register` today.
- Any function may be called from any thread. `call` is for methods that answer at once and never wait for I/O; the protocol says for each method which of the two it is.
- **Large data does not go through messages.** Pixels of a preview, video frames, the bytes of a file being read or written and pictures in a document are passed as buffers beside the message.
- A library whose entry point has run stays mapped (`QUESTIONS.md 85`).

## 6. Messages and how they change

A message is a record of numbered fields in CBOR (§12, decision 2). The protocol has one version, a whole number that starts at 1 and goes up by one with every addition.

What may change without breaking anyone:

- **A new field** has a new number and is optional. Its absence means what the message meant before the field existed. Unknown fields are skipped.
- **A new method** has a new number. A side that does not know it answers *unknown method*, and the adapter does what the trait's default does today.
- **A new variant** of an enumeration is sent only to a side whose protocol has it. Every enumeration also names what an unknown variant is read as, as `Content` falls back to the text that `render` gives.
- A number is never used again, a field never changes its type or meaning, and nothing is removed within a generation.

Each side tells the other the protocol it speaks when the plugin is loaded, so both can hold to these rules.

**The check in CI.** The protocol's fields, methods and variants are written to a committed file. A test fails when a line of it changes or goes; adding a line without raising the protocol version fails too.

**A real break** is still possible, and rare. It is a new generation, `rick_plugin_entry_v2`, and the host keeps the adapter for the generation before for as long as §8 promises.

## 7. The manifest and the contributions

`plugin.toml` says everything Rick needs to show about a plugin before its code is loaded.

- **`protocol` and `protocol_min`** take the place of `rick`, `toolchain` and `api_version` as what decides: the protocol the plugin was built with and the oldest it can work with. `rick` and `toolchain` stay as information.
- **Unknown keys are ignored**, so an older Rick reads the manifest of a newer plugin and can say what is wrong with it. Today an unknown key makes the file unreadable.
- **`icon`** — a name from the icon set, as `places.toml` stores one. Without it the plugin gets the puzzle piece.
- **Contributions** are a list, each with a kind and what the UI shows before loading: actions with id, label, group and default shortcut; providers with id and section (`network`, `cloud` or none); virtual locations; previewers with the file extensions they claim; decorators with their columns; search indexes; commands; settings. A kind Rick does not know is ignored and named in the Extensions dialogue.
- Labels are translation keys, and the plugin's translation files lie beside the manifest, so a label is right before the code is loaded.
- `cargo xtask bundle` writes the file from the extension as today; nobody maintains it by hand.

In `ext` itself:

- **One field model** for settings, connections and action forms. The three dialogues keep their look; only the types behind them become one.
- **A job carries its kind** (copy, move, archive, download, other) and may name an icon. Its title is only for reading.
- **A source's properties** are one structure a provider answers for a location: the preview limit, *Always preview*, and what comes later. It replaces the two `remote_preview_…` methods.
- A provider's section comes from its manifest entry, and the two lists in `vfs-rick` go.

## 8. Compatibility

- The host has `PROTOCOL`, what it speaks, and `PROTOCOL_MIN`, the oldest it still serves. A plugin loads when its `protocol_min` is at most the host's `PROTOCOL` and its `protocol` is at least the host's `PROTOCOL_MIN`.
- A plugin that is too new is refused with *Needs a newer Rick*, one that is too old with *Built for an older Rick*, both before the library is opened.
- **The promise** (*proposed*, §12 decision 3): until 1.0 every release serves every protocol since 1. From 1.0 on, a protocol is served for at least a year after its successor.
- **The registry.** A build fits when its platform is this platform and its protocol range fits, in place of the comparison of `app_version`. The index needs both numbers; it is specified in `Open-Breach/trebuchet`, `docs/spec.md`, and changes there. Rick 0.6 and older go on reading `app_version`, so the index carries both for as long as they are served.
- **Versions.** A plugin has its own version and is published when it changed. A release of Rick publishes no plugin that did not change. The packages of a deb or rpm depend on a range of `rick` in place of exactly one version.
- **Helpers.** `rick-zfs` is shipped with Rick and called by `ext-zfs`, so it is part of the contract between the two: its command line only grows, too. The same holds for any later helper.
- What a plugin still needs a rebuild for: using something new, a fix of its own, and another platform.

## 9. Services and loading

**Host services.** A plugin gets a short list and not `platform`. From what the plugins use today: the trash, secrets, the config and home folders, the volumes, running a program detached and as administrator, the terminal, and permissions. Prompts, settings, jobs, logging, the language in use and notifications are there as today. A service the host lacks answers *not supported*. What is pure computation or a plain file system call — `platform::paths`, `platform::fs`, `platform::process`, the 7-Zip binding, the SSH agent's socket — moves to where the SDK can link it, without the desktop's libraries behind it.

**Loading.**

1. *At start* Rick reads the manifests and has every action, shortcut, setting, location and file type. No library is opened for the first frame.
2. *After the first frame* the libraries are loaded in the background, those the open tabs need first.
3. *On first use* a plugin is loaded at once if the background has not come to it: an action is run, a file it claims is selected, its location is opened, its command is called.

Whether step 2 and 3 are worth it is decided by the measurement of phase 2: where loading everything up front costs a few milliseconds, Rick goes on doing that. Two parts are built either way:

- **The registry takes contributions after the start.** Badges, columns and menu entries of a plugin that arrives late appear without a restart. This is also what lets *Install* take effect at once, where the id was not loaded in this run; replacing a loaded plugin still needs a restart.
- **A tab waits for its plugin.** Today a restored tab whose provider is missing is sent to Home. A tab whose provider is declared by an enabled plugin shows its loading state until the plugin is there, and falls back to Home, with the note it has today, only when the plugin fails. While it waits, the session keeps the tab's own location.

## 10. What it costs, and the gate

A measurement of 2026-12-24 on Linux x64, outside Rick: 200,000 entries in batches of 1,000, written and read back, the median of nine runs.

| | 200,000 entries | One batch of 1,000 | Size |
| --- | --- | --- | --- |
| A plain copy, as today | 20 ms | 0.09 ms | |
| CBOR, numbered fields | 73 ms | 0.36 ms | 23 MB |
| Protobuf | 103 ms | 0.51 ms | 26 MB |
| MessagePack, named fields | 131 ms | 0.62 ms | 36 MB |

It covers the encoding and nothing else. Not measured: loading, memory, the size of the plugins, many small calls, video.

**The gate after phase 2.** No plugin a user depends on is moved before these hold on Linux, macOS and Windows (*all proposed*):

| Measured | Limit |
| --- | --- |
| `startup` and `session-start` | their targets of today |
| A start with the default set, old and new kind compared | measured first; the limit is set from the result |
| 200,000 entries listed by a plugin, over the same listing today | 100 ms more in total; the first batch within 100 ms |
| 100 `availability` calls, a full context menu | 2 ms |
| A video frame of 1920 × 1080 handed over | 2 ms |
| Memory of one idle plugin, and the size of its file | recorded, judged by Serge |
| An idle window | no CPU |

If they do not hold, the work stops there, phase 1 is kept, and the boundary stays as it is.

## 11. Risks and what stays possible

- **A native plugin can still take Rick down.** A crash in a plugin is a crash of the process. The boundary does not change that, nor what a plugin may touch.
- **A plugin gets larger**, since it carries what it shared before. The three kernel libraries and the shared standard library go in exchange, once the last plugin has moved.
- **Two loaders for a while.** During phase 3 both kinds load side by side. They are built with different compiler flags (`prefer-dynamic`), so the bundler builds them in separate runs.
- **Unsafe code** is allowed in `platform` and, for the loader, in `plugins-native`. The C interface needs it in `plugin-abi` and in the thin layer of the SDK too (§12, decision 4).
- **WASM and a plugin in its own process** can carry the same messages over another transport. Nothing is built for them now.

## 12. Decisions to make

1. **The boundary.** *Recommended:* a small C interface with messages. Otherwise `abi_stable` or a crate like it, which is faster but mirrors every type and ties the contract to that crate's own versions; WASM, which adds a sandbox but does not fit the plugins that need GStreamer, pdfium, the GPU or a terminal; or leaving it.
2. **The message format.** *Recommended:* CBOR with numbered fields through `minicbor`, the fastest and smallest above. It is a new dependency under the BlueOak-1.0.0 licence, which `deny.toml` does not allow yet, so this needs a yes to both. Otherwise Protobuf through `prost` (Apache-2.0), slower but with a schema any language can read.
3. **How long an old plugin works.** *Recommended:* the promise of §8. A shorter one means fewer old paths in the host.
4. **Where unsafe code may be.** *Recommended:* `plugin-abi` and one module of `plugin-sdk`, so a plugin author writes none.
5. **Plugins from outside the workspace.** This design makes them possible. *Recommended:* publish nothing and promise nothing until phase 5 is done.

## 13. Phases

One issue each, in this order.

1. **The contract cleaned up** (issue 391) (§7, the services and late registration of §9). Useful by itself; the boundary stays the one of today.
2. **The boundary proven** (issue 392) (§4 to §6, §10) with `plugin-probe` and `ext-preview-hex`, ending at the gate.
3. **The plugins moved** (issue 393), a few at a time, both loaders side by side.
4. **Releases and the registry** (issue 394) (§8): plugins with versions of their own, and old packages tested against every new Rick.
5. **The old loader removed** (issue 395), with the shared kernel libraries and the global `prefer-dynamic`.

When this draft is accepted, `SPEC.md` gets its row, and `specs/plugins.md`, `specs/plugin-distribution.md`, `specs/core-types.md`, `specs/architecture.md` and `specs/open.md` are brought in line with it in the same pull request.
