# ext

`ext` is the one API an extension sees: the five extension-point traits
(`Provider`, `Decorator`, `Action`, `Previewer`, `SearchIndex`), the data they
exchange (`Capabilities`, `ListOptions`, `FsChange`, `Decoration`, `ActionCtx`,
`PreviewDoc`, `Frame`, `Content` with its `Listing`, `Grid`, `Document`
and `MissingLibrary`, `Transport`, `Query` and friends, the slots an
action fills from a job, `Compare` for a tab and `Hashes` for the Hash
dialogue, `Form` with its fields, each a `Field` (text, whole number,
checkbox, choice, secret, folder and file paths, a segmented control,
sections and cards, disclosure cards, a preview marker; a setting and a
field of a connection's dialogue are described by the same type, and the
`field` module says which kinds each of the three draws; a field can be
monospace or required, and can carry a
clipboard rule, a regular expression whose match in the clipboard's text
the field opens with), its `Header`
(an icon, a title, a pill and a subtitle), its footer note and its titled
preview, and `FormLater` with its `Continuation`, the form an action
opens when a job of its finishes and the rest of the action the
application runs with the values through `UiHost::form_later`; an
action's `app_menu` puts it in the burger menu under its extension), the
`Manifest` every extension declares (with `description`, what the
extension does in a sentence or two, which the Extensions dialogue shows;
`previews`, the
file extensions its previewers claim, so the host can say a disabled
plugin is available for a file without loading it, and `commands`, the
subcommands of the `rick` command line it provides, each a `CliCommand`
registered under a declared name and run by the host on the application
thread like an action, with text for the caller's terminal or an action's
outcome for the focused pane), the `Extension` trait
that registers contributions, and the `Registry` that collects them and
refuses manifests of another API version. The registry is also the
extension context: the host builds it with `Registry::with_host`, so
an extension takes the services of `Host` (the trash, the secrets, the
folders, the volumes, starting a program, the terminal, the clipboard's
text) from `Registry::host` while it registers, a service the host lacks
answering *not supported*, reads and writes
the settings it declared through the `SettingsStore` of
`Registry::settings_store` (a previewer keeps the path of the third-party
library it found there), a provider serving a virtual location,
`rick://<name>`,
registers it with `Registry::view`, and a provider reached over a network
registers a `Connector` beside itself (`Registry::connector`): the fields of
its *Add connection…* dialogue and the calls behind *Connect*, *Disconnect*
and *Remove connection* on its rows in the side panel. `Provider` carries
`transfer()` for a move or copy the service does by itself under
`NATIVE_TRANSFER`, `open_read_at()` for a read from an offset and
`source_properties()` for what one source asks of the kernel: the size above
which a whole-file preview waits for *Preview anyway* and whether its *Always
preview* switch is on; `REMOTE` marks a remote-latency provider, whose
files a `Previewer` with `reads() == Reads::Prefix` sees a chunk at a time
with *Load more*. An extension working off the UI thread asks the user
through the `Prompts` the registry lends (`Registry::prompts`): a choice
or a secret, shown by the shell as a dialogue and answered by id. The
`terminal` module is the terminal emulator (`Screen` over `vte`) the
console pane draws, so a plugin can open a console on a stream of its own
(`View::Console`). Every string an extension shows goes through the `t!` lookup
(`i18n`): Fluent files the extension bundles and hands to
`Registry::translations`, the kernel's own from `locales/`, the language
the user chose or the system's, English as the fallback, and a file in the
configuration directory overriding any of it; a label the registry keeps
(a setting's, a connection field's, an info section's) is a `Text` key read
live, so a language change relabels it too. `said` words an error for the
user in that language, the kernel's own kinds, the system's I/O errors and
the reasons of `platform`, `sys` and `vfs`, which know no `t!`. It contains traits and plain
data only, no implementation beyond the registry, the lookup, the emulator
and the `plugin!` macro that declares a plugin library's entry point, and
it re-exports `runtime`, so an extension depends on `ext`, `types` and, for
plain system calls, `sys` alone. It is built as a Rust
dylib that the binary and every plugin library share, so the traits cross
the library boundary as themselves (QUESTIONS.md 81). It depends on
`types` and `runtime`; `platform`, which answers the services, `vfs`,
`vfs-local`, `plugins-native` and every `ext-*` crate depend on it, and the
kernel never depends on an extension.
