# plugin-panic

`plugin-panic` is a plugin whose entry point panics instead of registering:
the fixture for the host's promise that a plugin panicking during
registration is caught and reported with its message, and never takes the
host down. `cargo xtask boundary` builds it like every plugin, with the
feature `boundary`, and it is never shipped. It depends on `plugin-sdk` only,
and for that feature; only `tests` uses it, as a library file.
