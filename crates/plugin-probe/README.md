# plugin-probe

`plugin-probe` is the probe plugin: the fixture that proves Rick's plugin
boundary (QUESTIONS.md 81) and stands in for a real plugin in the host's
tests. Built as a `cdylib` beside the test binaries and never shipped, it
registers a Previewer for `*.probe` files whose `open` spawns a job that
reads the file through the host's provider and reports the thread it ran
on, and the action `probe.wait`, a job that runs until it is cancelled from
the job table. Built behind the C interface (the feature `boundary`,
specs/plugin-boundary.md) it also registers what stands in for the plugins
that have not moved: a listing, files that are written, many actions, two
decorators, a terminal, a command, a picture, a document of several parts and
contributions that panic (`stand_in`, `drawer`, `parts`), and connections that
need a secret and ask the user (`connects`). It depends on `ext` and `types` only, like every plugin, and for that feature on
`plugin-sdk`;
only the tests of `plugins-native` and `tests` use it, as a library file.
