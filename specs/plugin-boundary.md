# Rick — Plugin boundary

Status: accepted by Serge on 2026-12-28, three days after his eight decisions (§12). Binding in the same way as SPEC.md; where the two disagree, the question goes into the pull request. It takes the place of `QUESTIONS.md 81`. Phases 1 to 4 (§13) are done, and what phase 5 builds is released with 0.7.0: every plugin that ships as a library of its own is behind the C interface and has a version of its own, and the old loader and the shared kernel libraries are gone. The previewers for text, code, pictures and PDF, the local file system and the core actions are part of the binary and stay so. One thing is missing: phase 5 is done only when Serge says *stable from here* (issue 395), so the grace of §8 has not begun and the boundary may still change. Numbers marked *proposed* are open.

Related: specs/plugins.md, specs/core-types.md, specs/architecture.md, specs/plugin-distribution.md, specs/system-integration.md

## 1. Purpose and scope

One build of a plugin serves many releases of Rick. Updating Rick no longer means rebuilding, publishing and downloading every plugin, and a plugin can have a release of its own. On the way the extension interface becomes more general: Rick stops knowing its plugins by name.

In scope: what crosses the library boundary, how it may change over time, the plugin manifest, which services a plugin gets from the host, when plugins are loaded, and how the plugins of today move over.

Out of scope: a WASM host, plugins in a process of their own, permissions that are enforced, a store for third-party plugins, replacing a loaded plugin without a restart. The design keeps the first three possible (§11).

## 2. Where it stood

Up to 0.6.2, and why it changed:

- A plugin shared `types`, `runtime` and `ext` with the binary as Rust dynamic libraries. Rust has no stable binary layout, so the host refused a plugin whose `rick`, `toolchain` or `api_version` was not its own. In practice a build of a plugin loaded in one build of Rick.
- `API_VERSION` did not cover all of the contract. Until 2026-12-25 `ext` re-exported the whole of `platform`, and on 2026-12-02 the method `watch_accent` of a platform trait was replaced (`32175d8`) while the API version stayed at 25. The check on `rick` was what protected a release.
- The contract holds types that exist only inside one Rust build: ids and labels as `&'static str`, closures (`Form.preview`, `Selector.matches`, `Continuation`), borrowed returns (`text_layer`, `columns`), trait objects, and types of `tokio`, `futures` and `smallvec`.
- On 2026-11-18 a C ABI was put aside, because it rewrites the `ext` boundary and every plugin while the API still moves. Since then versions 23 to 26 only added to the contract, as 22 had three days earlier. Version 27, the first part of phase 1, replaced two methods, and the rest of phase 1 changed more. §4 answers the first objection: the traits stay.
- Release 0.6.2 carried 36 plugin packages, about 276 MB.

What was not general enough:

- **Rick knew plugins by name.** Until 2026-12-25 it chose a plugin's icon, a provider's section and the archive job's icon that way. It gave their actions their icons and their places in the menus by id or group name as well. It also handed a rename of several entries, the console of a script, the start of an AppImage and Enter in the Trash to four actions it knew by id; each declares that role now. What is left: `app/src/integration.rs` runs the installer's command `install-rick`, and `app/src/thumbnails.rs` names `preview-office`, whose thumbnails are drawn one at a time.
- **Three form models.** Until 2026-12-25 `SettingKind`, `ConnectionFieldKind` and `FieldKind` described the same fields three times. Since then there is `FieldKind` alone.
- **Contributions that are no extension point.** Virtual locations and connectors count as `provider`; settings and commands count as nothing. The points still count so; the list of contributions in `plugin.toml` (§7) names virtual locations, settings and commands by kinds of their own, but no connectors.

## 3. Principles

1. **The Rust traits stay the interface a plugin author writes against.** What changes is what crosses the library boundary.
2. **One way to call, two ways to carry.** A call is a name with typed arguments (§6). What is large or comes in thousands lies in fixed C structures the arguments point to (§5). Nothing is encoded or decoded.
3. **Adding never breaks.** A plugin built against an older protocol loads in a newer Rick.
4. **The host knows kinds, not plugins.** Whatever Rick shows for a plugin, the plugin has declared.
5. **Fast paths stay in the binary.** The local file system, the text, code, image and PDF previewers and the core actions remain compiled in and never cross the boundary.
6. **Speed is measured before the plugins move** (§10).

## 4. The shape

```
plugin code ── ext traits ── SDK adapter ══ C interface ══ host adapter ── ext traits ── app
                 (one library file)                          (the binary)
```

- **`plugin-abi`** — the C structures (§5), the names, arguments and types of the calls (§6), the protocol version, and the safe wrappers through which both sides read the structures and make the calls. No other content.
- **`plugin-sdk`** — what a plugin depends on: the `ext` traits, linked into the plugin, the adapter that answers calls by calling them, and the plugin side of jobs, logging, translations and settings.
- **`plugins-native`** — has the host adapter: for every contribution an object that implements the `ext` trait by calling the plugin. To `app` a plugin and a built-in look the same.

The adapters hide what cannot cross. A closure becomes a handle that is called back; a borrowed return is copied and kept by the adapter; an id that arrives as text is interned as `ProviderId::intern` does today; a stream becomes a series of events. So most plugin code is expected to stay as it is; what must change first is listed in §7.

The boundary runs both ways. A previewer reads a file through a provider the host lends it, with the limit and the progress the host put around it, so the host answers the same provider calls it makes.

A plugin has its own copy of the standard library, of `tokio` where it uses it, and of the crates it needs. With that goes what the shared libraries did silently, and the SDK does it in the open:

- **Jobs** belong to the host. Starting one is a call that returns its id at once, so the pane is booked before the action returns. The SDK reports progress, pause and the result.
- **Cancel and pause are pushed into the plugin**, which checks a flag in its own memory. A check never crosses.
- **Threads.** The plugin's `tokio` runtime has one thread and starts on first use, so a plugin that is never asked to do anything asynchronous has none. Blocking work goes to the host's pool. That one thread carries everything a remote plugin has under way, so what looks harmless counts as well: opening a key file, reading the system's certificates, signing.
- **Translations** are looked up by the host, `t!` included, so the chosen language and the user's own files hold for every plugin.
- **Logging and notices** (`tracing`, `ext::attention`) are forwarded; records below the host's log level are dropped before they cross.

## 5. The C interface

A plugin library exports one function. The name carries the generation of the C interface and never changes within it:

```c
const RickPlugin *rick_plugin_entry_v1(const RickHost *host);
```

Each side offers the other the same few functions:

| Function | What it does |
| --- | --- |
| `call` | A named call on an object, answered before it returns |
| `start` | A named call that takes time; answered later through `event` |
| `event` | An answer to a `start`: an item of a stream, progress, the result or an error. Also *changed*, by which an object says that what it answered before is out of date |
| `cancel` | Asks a started call to end; its last event says *cancelled* |
| `credit` | Says how many more stream items the receiver takes |
| `release` | Gives an object handle back |

The host offers two more, because they are called too often or too early for a name: the progress of a job, and running a function of the plugin on the host's pool.

**The structures.** They hold what is large or comes in thousands. All others of the contract's types travel as arguments (§6).

| Structure | Carries |
| --- | --- |
| Entries | A batch of a listing, search hits, the result of `stat`, the entries to decorate, a selection |
| Decorations | Badges, tints and cells for a batch of entries |
| Action context, availability | One context for all actions of a plugin, and one answer for each of them |
| Frame, document state | Pixels or text of a page, and what else changed with it |
| Terminal screen, table rows, archive rows, document nodes | What the preview and a console show |
| Rows of a form's preview | One per selected entry, on every key |
| Hunks and rows of a comparison | The differences of two texts, the entries of two folders |
| Buffer | Bytes of a file, pixels, pictures: memory with an owner |
| Error, progress, change of a folder | As in `types` |

Phase 2 defined those the gate of §10 measures; the others came with the first plugin that needed them, in phase 3. Protocol 2 came with the icon, markup, archive, 3D and media previews: table rows, archive rows, document nodes, the toggles and pointer gestures of a document, its playback as an object of its own whose few numbers are plain arguments, the message about a missing library, and at registration the config folder and the settings. The actions brought the rows of a form's preview, a comparison with its hunks and rows, forms, undo and redo, the rest of an action after its form, the user's terminal, and the questions of a job about names that are taken: each is an item of the job's call, answered by a call of its own. The search plugins brought search indexes, and that a translation file is with Rick before the plugin goes on registering: a connector that finds nothing to connect to says so while the plugin still registers. The remaining plugins brought the rest: a provider's writes, transfers and watches; connectors with their dialogue, their test and their state; questions to the user; commands; a decorator's panel, timelines and *changed*; an action that leads to a location, to rows to select or to a text that comes later; buttons and the choice of a part in a document, and its own picture for the Icons view.

What the SDK does not carry it refuses when the plugin registers it, with its name. What cannot be known at registration, the question of a job about something that failed, ends the job instead of looking like an answer of the user. A preview that draws with the GPU itself (`Frame::External`) cannot cross and is answered *unsupported*.

**How a structure grows:**

- A structure that is passed by itself begins with its size. The reader takes what both sides know, and what the writer did not have reads as zero.
- Zero means *not given*. Where zero is also a value, such as the size of an empty file, a volume or *no*, a flag in the same structure says that the field was given. Enumerations are numbered from 1.
- An element of an array has no size of its own. The array carries the distance from one element to the next. The reader steps by it and takes no more than it from each element; the rest reads as zero.
- A field is only added at the end. None is removed, moved or given another meaning.
- A structure has no hidden padding: a gap, at the end too, is a named field that is written as zero. A gap is never reused, so every new field makes the structure larger.
- Only five small structures lie inside others, and they are frozen for good: bytes (pointer and length), a location, an entry id, a buffer and the head of an array. Any other structure is pointed to.

**What may cross:**

- Only integers, floating point numbers, pointers with a length and function pointers. No Rust type, no C++ type, no string that ends at a zero byte. All platforms of Rick are 64-bit and little-endian, and the contract says so.
- **Text is UTF-8, a path is bytes**, and the two are different types. On Unix a path is the raw bytes, on Windows WTF-8. That is what `OsStr` uses inside with every compiler so far, so the adapters hand its bytes on; Rust does not promise it, and should it change, the side built with that compiler converts.
- The I/O kinds of an error have Rick's own numbers, since Rust's have none. They must survive, because Rick acts on them: *not found* means that a name is free, *unsupported* that Rick does the work itself.
- The ids of local files are part of the contract, too. A search plugin builds them itself, and selection and badges match by them.
- The receiver checks what Rust checked before: lengths, UTF-8, the size of a frame against its width and height, numbers of an enumeration.

**Memory.** What is passed into `call`, `start` or `event` is lent until that function returns, and the receiver copies what it keeps. Only a buffer and an object handle can be kept; each is given back through its own release. The answer of a `call` belongs to the caller, who frees it whole and once through the function that came with it. Bytes to be written are handed to a started call as a buffer and never borrowed, because a cancelled job drops its memory at once.

**Threads and time:**

- Any function may be called from any thread. No side holds a lock while it calls the other, since the other may call back before it returns.
- `event`, `credit` and `cancel` only note what they were told and return. From inside them neither side sends an event or credit, or makes or starts a named call; giving back a handle or a buffer is allowed.
- Every named call has one of three kinds, written down with it. *Immediate:* returns without waiting. *Blocking:* may take long, and is only called from a worker thread; `render` is one. *Started:* answered through events.
- A document handle is never used by two calls at once. The playback of a document is a handle of its own and may be used while a frame is drawn.
- The caller chooses the number of a started call, never uses one twice, and notes it before `start`. If `start` answers with an error, no event follows; otherwise exactly one last event does. An event may arrive before the `start` or the action that caused it has returned, and may cross with a `release`: the receiver looks the number or handle up and drops what it does not know. `cancel` is sent only after `start` has returned; for a call that has ended it does nothing.
- Nothing unwinds across the boundary. Each side catches its panics and answers with an error; the host then marks the plugin as failed, as it does for a panic in `register` today.
- A library whose entry point has run stays mapped (`QUESTIONS.md 85`).

**Reading, writing, ending:**

- Bytes of a file are asked for with a maximum and never sent ahead, so nothing is downloaded that nobody reads.
- A batch of entries holds at most 1,024. A stream starts with credit for one; the credit for the next is given when the pane has taken the last one, not when it has arrived. Only the items of a stream use credit, so progress, *changed* and the last event are always sent. A watch without credit keeps no queue: it sends one *list again* when it has credit.
- Finishing a written file and giving up on it are two different calls. `release` without the first gives up. A write hands over at most 1 MiB, and the next one waits until it was taken.
- What a provider can do depends on the protocol as well: Rick asks a plugin of an older one for nothing its protocol lacks, and offers the user only what is left.
- An error crosses with its kind and its text, and without the number the system gave it.
- A dropped stream or future cancels its call. A copy or transfer that was cancelled before it began is not asked for. A cancelled `open` of a preview waits for the plugin's last event, since the work takes memory until then. Once it is open, the document hears of a cancel through a call of its own (`document.cancel`), also while a page is drawn. A cancelled job shows as cancelled when the plugin's last event arrives, or after 10 seconds without it (*proposed*); later events of that call are ignored, and handles and buffers in them given back.

## 6. Calls and how they change

A call has a name, such as `connector.update`, and a list of arguments. An argument is a C structure: a key, a type, two marks and a value. The answer is a list of the same kind.

- **Types:** nothing, yes/no, whole numbers with and without sign, floating point, text, bytes, path, time, location, object handle, one of the structures of §5, a list of values, and a record, which is a list of arguments. Lists and records make forms, settings and connections possible without a second format.
- **The mark *must be understood*.** An unknown argument is normally skipped. For some that would be wrong: a search that skips *no hidden files* shows them, and a removal that skips *to the trash* deletes for good. The sender marks these, and a receiver that does not know one answers *unsupported*.
- **The mark *secret*.** Such a value is never logged.
- An enumeration travels as its name in an argument and as a number in a structure.

The protocol has one version, a whole number that starts at 1 and goes up by one with every addition. What may change without breaking anyone:

- **A new argument** has a new key. Its absence means what the call meant before it existed. A handle or a buffer is sent in a new argument or field only to a side whose protocol has it, since a receiver cannot give back what it does not know.
- **A new call** has a new name. A side that does not know it answers *unknown call*, and the adapter does what the trait's default does today.
- **A new structure, or a field at the end of one** (§5).
- **A new variant** of an enumeration is sent only to a side whose protocol has it. Every enumeration also names what an unknown variant is read as: an unknown field of a form as a line of text, unknown content of a preview as the text `render` gives. Where no reading is harmless, as for what an action answers, that is written down and the variant is refused; where one can be missing, as an action's place in the menu, it is passed over.
- A name or key is never used again, never changes its type or meaning, and nothing is removed within a generation. An argument a call has had from the start goes on being sent, also beside one that says more. A receiver that misses one that is not marked optional answers with an error before it does anything, and never assumes a value.

Each side tells the other the protocol it speaks when the plugin is loaded, so both can hold to these rules.

**What is asked often is kept by the host.** A call is expected to be cheap (§10), but the UI asks many things on every frame. The host adapter therefore keeps the answers:

- Ids, columns, scopes, titles, shortcuts and labels come once, at registration. A label may depend on the language and on nothing else.
- The state of a connection, the availability of a search index and the info panel's section are kept until the plugin says *changed*. An answer is not kept when *changed* arrived while it was being asked for; it is asked for again. The section is dropped as well when Rick tells the decorator to forget a folder.
- Whether a decorator applies to a location is asked when the folder is listed, and kept until it is listed again or the decorator says *changed*. (Protocol 1 asks each time; it is one small call per frame.)
- Whether its actions apply is asked when a context menu, the application menu or the command list opens, and again when what it is about changes under it: the selection and its rows, the folder, or that of the other pane. It is not asked in every frame, since the question brings the whole selection. Here it is the menu that keeps the answers, not the adapter, which does not know when one opens. An answer that changes for another reason shows when the menu is opened again. (The menu of a row of the side panel has no selection and asks each time.)
- The answers to opening a document, to setting a control, to choosing a part and to drawing a frame or the picture for the Icons view each say which of the document's facts changed: sections, status, controls, content, text. Only those come along with the answer; after a call that failed Rick asks for them. A document whose content the pane lays out itself never draws a frame.
- A terminal's screen is asked for with the number of the last one, and *unchanged* is an answer.

**The check in CI.** The structures with their size and the position of every field, and the names, keys, types and variants of the calls, are written to a committed file. A test fails when a line of it changes or goes; adding a line without raising the protocol version fails too.

**A real break** is still possible, and rare. It is a new generation, `rick_plugin_entry_v2`, and the host keeps the adapter for the generation before for as long as §8 promises. The protocol number goes on across generations; a plugin of a new generation has a `protocol_min` no lower than the first number of that generation.

## 7. The manifest and the contributions

`plugin.toml` says everything Rick needs to show about a plugin before its code is loaded.

- **`protocol` and `protocol_min`** take the place of `rick`, `toolchain` and `api_version` as what decides: the protocol the plugin was built with and the oldest it can work with. `rick` and `toolchain` stay as information. A plugin without them is of the kind before this interface; it is refused since phase 5, and its `rick` says what it was built for.
- **Unknown keys are ignored**, so an older Rick reads the manifest of a newer plugin and can say what is wrong with it. Rick does so since 2026-12-25. Rick 0.6.2 and older refuse a file with an unknown key and show only the plugin's name and that it was built for another Rick.
- **`icon`** — a name from the icon set, as `places.toml` stores one. Without it the plugin gets the puzzle piece.
- *(done)* **Contributions** are one list (§12, decision 8), each with a kind and what the UI shows before loading: actions with id, label, icon, group, the group's icon, place in the menu, default shortcut and what Rick hands over to it (a rename of several entries, a script's console, the start of a program, a restore from the Trash); providers with id and section (`network`, `cloud` or none); virtual locations; previewers with the file extensions they claim; decorators with their columns; search indexes; commands; settings. A kind Rick does not know is ignored and named in the Extensions dialogue.
- The markers, the connection titles and the other triggers of `specs/plugin-distribution.md` §5 stay. `permissions` *(done)*, what the plugin says it uses, is what the trust check of `specs/system-integration.md` §9 shows.
- *(done)* Labels are translation keys, and the plugin's translation files lie beside the manifest, so a label is right before the code is loaded.
- `cargo xtask bundle` writes the file from the extension as today; nobody maintains it by hand.

In `ext` itself:

- *(done)* **One field model** for settings, connections and action forms. The three dialogues keep their look; only the types behind them become one.
- *(done, but for naming an icon)* **A job carries its kind** (copy, move, archive, download, other) and may name an icon. Its title is only for reading.
- *(done)* **A source's properties** are one structure a provider answers for a location: the preview limit, *Always preview*, and what comes later. It replaces the two `remote_preview_…` methods.
- *(done)* A provider's section comes from its manifest entry, and the two lists in `vfs-rick` go.

**What the boundary needs from the traits.** Found by going through the contract and its callers on 2026-12-25. Each was done before the first plugin that needs it moved (§13):

- *(done)* `Decorator::decorate` runs on the UI thread and gets every entry of the folder, again after each change. The host hands the entries over in pieces and looks at its time budget in between, and a decorator that does not look at them says so and gets none; ZFS is one.
- *(done)* `Action::availability` gets a way to be asked once for all actions of a plugin, and a menu keeps the answers while it is open (§6).
- *(done)* `Frame::Rgba` and the pictures of a document get a pixel type that can own foreign memory. With `Arc<[u8]>` every video frame is copied once more.
- *(done)* `Grid::cells` is asked for the visible rows and not for each cell.
- *(done)* `HeaderIcon::Glyph` takes an icon's name. Git's clone dialogue passes the code point of the icon font, which ties the plugin to one version of that font.
- *(settled)* `Error::Unsupported` keeps its fixed text. One that arrives from a plugin is kept for the life of the process like an id, up to 4,096 different ones of 256 bytes, so the type did not have to change.
- *(done)* `Connector`, `SearchIndex` and `Decorator`, for its panel, get a way to say *changed*. Before, the UI asked them again and again, and the ZFS panel, for one, never said that its job had ended.
- *(done)* `PreviewDoc::transport` gives the playback as an object of its own that can be used while a frame is drawn, and not as a borrow of the document.
- *(done)* The terminal, SSH and 3D preview plugins read their settings through `SettingsStore` and not from the file.
- *(done)* Places that wait inside an immediate call stop doing so: Git's log, blame and add, and the clipboard read of its clone; SVN's log, which asks the server, and its add before a commit; Git and SVN looking for the work tree in `applies_to`; the installer reading the volumes and removing an orphaned folder; SSH reading its files in `schema`, `update` and `source_properties`; ZFS asking `zfs` for its file systems and snapshots; Compress collecting its sources; Rename reading the folder on every key.

## 8. Compatibility

- The host has `PROTOCOL`, what it speaks, and `PROTOCOL_MIN`, the oldest it still serves. A plugin loads when its `protocol_min` is at most the host's `PROTOCOL` and its `protocol` is at least the host's `PROTOCOL_MIN`.
- A plugin that is too new is refused with *Needs a newer Rick*, one that is too old with *Built for an older Rick*, both before the library is opened.
- **The promise** (§12, decision 3). What does not touch the boundary never asks for a rebuild, and neither does an addition to it: within a generation `PROTOCOL_MIN` does not rise. After a real break the release that brings the new generation and the one after it still serve the generation before; then it may go, and a plugin not rebuilt by then is refused as too old. This grace begins when phase 5 is done (§12, decision 6). Until then a break is a new generation, too, but the one before may go at once.
- **Plugins of others** (§12, decision 5) are allowed: anyone may build one, and it falls under the trust on first use of `specs/system-integration.md` §9 *(done)*: Rick asks before it loads one, and until the user allows it, it is not loaded. That the boundary may still change until phase 5 is done is said in the SDK's documentation and in the plugin's row in the Extensions dialogue. The SDK is not published to crates.io before that.
- **The registry.** A build fits when its platform is this platform and its protocol range fits, in place of the comparison of `app_version`. The index needs both numbers; it is specified in `Open-Breach/trebuchet`, `docs/spec.md`, and changes there. Every Rick released before phase 4 goes on reading `app_version`, as one exact release. The builds made for those releases stay in the index as they are, for as long as they are served. A build of the new kind names an `app_version` only where that release can load it.
- **Versions.** A plugin has its own version and is published when it changed. A release of Rick publishes no plugin that did not change. The packages of a deb or rpm depend on a range of `rick` in place of exactly one version.
- **Helpers.** `rick-zfs` is shipped with Rick and called by `ext-zfs`, so it is part of the contract between the two: its command line only grows, too. It is written down in `crates/ext-zfs/rick-zfs.txt`, and tests on both sides hold the code to it. The same holds for any later helper.
- **The proof** *(done)*. `.github/kept-plugins.txt` names the plugins every new Rick has to load and use: those of the first release of each protocol that is still served, as they were published. Tier 2 fetches them on every platform, loads them all and has one of each kind do its work: a previewer, a provider, a search index, a decorator and an action. While a protocol is in no release, plugins built from a commit that speaks it stand in.
- What a plugin still needs a rebuild for: using something new, a fix of its own, another platform, and a real break once its grace is over.

## 9. Services and loading

**Host services** *(done)*. A plugin gets a short list, `ext::Host`, and not `platform`. From what the plugins use today: the trash, secrets, the config and home folders, the volumes, running a program detached and as administrator, the terminal, and reading the clipboard. Prompts, name conflicts, settings, jobs, logging, translations, notifications and notices in the Extensions dialogue are there as today. A service the host lacks answers *not supported*. What is pure computation or a plain file system call — paths, the file system, helper processes, the 7-Zip binding, the SSH agent's socket — is the crate `sys`, which the SDK can link without the desktop's libraries behind it. `platform` re-exports it for the kernel, answers the services (`platform::lend`) and so lies above `ext`.

**Loading** *(done)*. Every enabled plugin is loaded at the start, on a thread of its own beside the one that makes the window. That thread loads the plugins and then makes the application, with all of them registered; the window stays hidden until its first frame, which waits for the thread. So the window waits for the plugins only where they take longer than it does itself, and nothing in Rick ever sees a plugin missing that is about to come. A command line that a plugin may have a say in loads the plugins first and only then makes the window, if it comes to one: `--help`, `--version`, `--list-plugins`, a bare word (it may be a plugin's command), a `rick://` URL, and what the parser refuses.

The draft proposed to open no library before the first frame, to load them after it, and at once on first use. That is not done, because the measurement does not ask for it: on Linux x64 with the default set of 18 plugins and a software renderer (2026-12-27, the median of 25 starts), window and application were up after 73 ms with everything one after the other and after 67 ms side by side; without any plugin it was 66 and 61 ms. What would be left to win there is about 6 ms, and the price is that badges, menu entries, previews, suggestions and the questions Rick asks at its start would have to do without the plugins for some frames. What is not measured: the same start on macOS and Windows, where loading the default set takes 25 to 34 ms and 11 ms, and about 270 ms at the first start after its files were written (bench run of 2026-12-27).

Two parts are there either way:

- **The registry takes contributions after the start.** Badges, columns and menu entries of a plugin that arrives late appear without a restart. This is also what lets *Install* take effect at once, where the id was not loaded in this run; replacing a loaded plugin still needs a restart. *Install* does so (`specs/plugin-distribution.md` §7 and §8), and so does *Allow* on the question about a plugin of others: the job hands the folder to the plugin host, which makes the checks of the start. A plugin waits for the next start when its id was loaded in this run, when its library was opened at all, since a library stays in the process, or when another folder has its id, since the start says which of the two wins.
- **A tab waits for its plugin.** Before, a restored tab whose provider was missing was sent to Home. A tab whose provider is declared by an enabled plugin shows its loading state until the plugin is there, and falls back to Home, with a note, only when the plugin fails. While it waits, the session keeps the tab's own location.

## 10. What it costs, and the gate

A measurement of 2026-12-25 on Linux x64, outside Rick, all on one machine: 200,000 entries in batches of 1,000, handed over and turned back into owned Rust values, the median of nine runs.

| | 200,000 entries | One batch of 1,000 | Size |
| --- | --- | --- | --- |
| Cloning the entries, for comparison | 12 ms | 0.05 ms | |
| **C structures (§5)** | 16 ms | 0.06 ms | 36 MB |
| CBOR, numbered fields | 45 ms | 0.21 ms | 23 MB |
| Protobuf | 53 ms | 0.26 ms | 26 MB |
| MessagePack, named fields | 75 ms | 0.36 ms | 36 MB |

A named call with eight arguments (§6), four of them texts that the receiver copies, took 0.0001 ms, within one binary and without a list as its answer.

Today a batch is moved and not copied, so the whole 16 ms is new. The table covers the handing over and nothing else. Not measured: loading, memory, the size of the plugins, many small calls through the whole adapter, video.

What a start costs today, the baseline: the benchmark `startup-plugins` (`BENCHMARKS.md`) starts Rick with the default set loaded from `plugins/`. Measured on the bench runners on 2026-12-25, a start took 17.5 ms to the first stable frame on Linux, 57.2 ms on macOS and 16.2 ms on Windows; loading the plugins was 4.2, 10.7 and 4.6 ms of it.

**The gate after phase 2.** No plugin a user depends on is moved before these hold on Linux, macOS and Windows (*all proposed*):

| Measured | Limit |
| --- | --- |
| `startup` and `session-start` | their targets of today |
| A start with as many probe plugins as the default set has, old and new kind compared, loaded up front and in the background | measured first; the limit is set from the result |
| 200,000 entries listed by a plugin, over the same listing today | 100 ms more in total; the first batch within 100 ms |
| The availability of 100 actions with 10,000 entries selected, a full context menu | 2 ms |
| One piece of entries decorated by a plugin, on the UI thread | 2 ms, and no frame waits for more than one |
| A terminal of 200 × 50 cells, redrawn on every frame | 1 ms |
| A video frame of 1920 × 1080 handed over | 2 ms |
| Memory of one idle plugin, and the size of its file | recorded, judged by Serge |
| An idle window | no CPU |

If they had not held, the work would have stopped there. One did not, by 0.05 ms on Windows (the actions of a full context menu), and the work went on all the same; the numbers are in `BENCHMARKS.md`.

## 11. Risks and what stays possible

- **A native plugin can still take Rick down.** A crash in a plugin is a crash of the process. The boundary does not change that, nor what a plugin may touch.
- **A plugin is larger than before**, since it carries what it shared. The three kernel libraries and the shared standard library went in exchange.
- **One entry point for each library.** The bundler builds the plugins apart from the binary, with the feature that gives each its entry point. A plugin that links another one (the e-book preview the markup preview, *Compress* the archives) is built in a run of its own before it, since the library would otherwise have two entry points. A plugin names every feature of its libraries that it needs: those the rest of the workspace turns on do not reach it.
- **Unsafe code** is allowed in `platform`, in `sys`, which was cut out of it, and, for the loader, in `plugins-native`; the host adapter there uses the wrappers of `plugin-abi`. The C interface needs it in `plugin-abi` and in the thin layer of the SDK too (§12, decision 4). `specs/engineering.md` says so.
- **Two copies of one library.** `pdfium-render` guards pdfium with a lock of its own. The binary (PDF) and the Office plugin each carry a copy, so two locks guard one loaded pdfium. That is so today and stays so; it needs a lock the host lends, or one user of pdfium.
- **macOS ends a process with too many libraries.** It has 512 keys for data of a thread, and each library that has such data takes one. That is far above what Rick loads, and a run of the tests that loaded every plugin in every test reached it.
- **An action that asks a question runs twice**, once to ask and once with the answer. That is so today; the SDK's documentation has to say it, since a plugin author elsewhere will not expect it.
- **WASM and a plugin in its own process** cannot follow a pointer into Rick's memory. The names, arguments and rules stay the same for them, but the values would have to be copied over, which needs an encoding after all. Nothing is built for them now.

## 12. Decisions

Made by Serge on 2026-12-25.

1. **The boundary is a hybrid.** Fixed C structures that only grow at their end carry what is large or comes in thousands; everything else is a typed argument of a call by name. Not chosen: messages for everything, because each has to be encoded and decoded; `abi_stable` or a crate like it, because the contract would follow that crate's own versions; WASM, because it does not fit the plugins that need GStreamer, pdfium, the GPU or a terminal; and leaving it.
2. **No message format and no new dependency.** The arguments of a named call are an array of C structures. CBOR through `minicbor` and Protobuf through `prost` are not needed, and `deny.toml` stays as it is.
3. **A short time for old plugins** (§8). A plugin may have to be rebuilt after a real break of the boundary, and must not have to be for a change that does not touch it.
4. **Unsafe code** is also allowed in `plugin-abi` and in one module of `plugin-sdk`, so a plugin author writes none.
5. **Plugins from outside the workspace are allowed** from the start, with the plain statement that the boundary may still change until phase 5 is done.
6. **The grace for old plugins begins when phase 5 is done** (§8). Not chosen: from the first release with a plugin of the new kind, because old paths would be carried while the boundary is still moving.
7. **The question before a third-party plugin loads** (`specs/system-integration.md` §9) is built in phase 4, and in any case before the SDK is published.
8. **The contributions are one list told apart by `kind`** (§7). Not chosen: a table for each kind, because an older Rick could not tell a new kind from any other unknown key and so could not name it.

## 13. Phases

One issue each, in this order.

1. *(done)* **The contract cleaned up** (issue 391) (§7 without the protocol numbers and *What the boundary needs from the traits*; the services and late registration of §9). Useful by itself; the boundary stayed the one before.
2. *(done)* **The boundary proven** (issue 392) (§4 to §6, §10, and for the new kind the protocol numbers of §7 and the load check of §8) with `plugin-probe` and `ext-preview-hex`, ending at the gate.
3. *(done)* **The plugins moved** (issue 393), a few at a time, both loaders side by side, each after the changes of §7 it needs.
4. *(done)* **Releases and the registry** (issue 394) (the rest of §8): plugins with versions of their own, old packages tested against every new Rick, and the question before a third-party plugin loads (`specs/system-integration.md` §9).
5. *(built; done when Serge says that the promise of §8 begins)* **The old loader removed** (issue 395), with the shared kernel libraries and the global `prefer-dynamic`.

With the acceptance `SPEC.md` got its row, and `specs/plugins.md`, `specs/plugin-distribution.md`, `specs/core-types.md`, `specs/architecture.md`, `specs/engineering.md` and `specs/open.md` were brought in line.
