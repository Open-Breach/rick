# plugin-probe

`plugin-probe` is the probe plugin: the fixture that proves Rick's plugin
boundary (specs/plugin-boundary.md) and stands in for a real plugin in the host's
tests. `cargo xtask boundary` builds it like every plugin, with the feature
`boundary`, and it is never shipped. It
registers a Previewer for `*.probe` files whose `open` spawns a job that
reads the file through the host's provider and reports the thread it ran
on, and the action `probe.wait`, a job that runs until it is cancelled from
the job table. With that feature it also registers what stands in for what
plugins contribute:
a listing, files that are written, many actions, two
decorators, a terminal, a command, a picture, a document of several parts and
contributions that panic (`stand_in`, `drawer`, `parts`), and connections that
need a secret and ask the user (`connects`). It depends on `ext` and `types` only, like every plugin, and for that feature on
`plugin-sdk`;
only `tests` uses it, as a library file and, for what it compares with, as a
crate.
