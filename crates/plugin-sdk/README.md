# plugin-sdk

`plugin-sdk` is what a plugin behind the C interface is built with
(specs/plugin-boundary.md): the macro `plugin!` declares its entry point and
puts an `ext::Extension` as it is behind the calls of `plugin-abi`, with its
jobs, logging, translations and panics carried over to Rick. Such a plugin
has its own copy of the standard library, `types`, `runtime` and `ext`, so a
library built once keeps working in later releases of Rick. Until phase 5 of
that specification is done the interface may still change, and a plugin may
then have to be built again. The crate may
depend on `types`, `ext` and `plugin-abi`; plugins depend on it, and nothing
of Rick itself does. `unsafe` is in one module, `entry`, each block with a
`// SAFETY:` comment.

## A plugin with it

The code is that of any plugin (`crates/plugins-native/README.md`); the last
line is another one:

```rust
plugin_sdk::plugin!(|| Arc::new(Hello::new()) as Arc<dyn Extension>);
```

It is built apart from the workspace, by `cargo xtask boundary` and for the
bundle, since the
libraries of a workspace build share the kernel crates.

What differs for the plugin:

- A question to the user (`UiHost::confirm`, `prompt`) is answered
  while the plugin waits; it holds no lock that Rick may need meanwhile.
- Its jobs run on a runtime of its own with one thread, `rick-plugin`. Long
  computing belongs on the compute pool, as before.
- Of the services (`ext::Host`) it has the config folder, the user's home,
  the settings, the volumes, starting a program, also as the administrator,
  the user's terminal, and the keychain to read and store a secret; the
  others answer *not supported*.
- What Rick asks of a connector again and again, whether a connection is
  open, is kept until the connector says that it changed
  (`Connector::on_change`).
- A question to the user while a connection opens (`Registry::prompts`) is
  shown by Rick; one that cannot be asked counts as dismissed.
- Of a preview's controls the toggles and the pointer gestures cross;
  another one is left out, and logged.
- It is built with the features that it and the plugins built with it ask
  for, not with those the rest of the workspace turns on in a library both
  use, so it names every feature it needs.
- What the interface has no call for yet is refused when the plugin
  registers, with the name of the contribution.
- A question of a job about something that failed
  (`Conflicts::ask_failed`) is answered with *Cancel* at once, and
  logged; one about a name that is taken reaches the user.
