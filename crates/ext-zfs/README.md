# ext-zfs

`ext-zfs` brings the snapshots of OpenZFS datasets into Rick on Linux. It
finds the dataset a local folder lies in through the `zfs` command line
(longest mount point wins; without `zfs` or outside a dataset it shows
nothing), and registers a read-only provider `zfs` whose root lists the
datasets with snapshots, each dataset its snapshots newest first, and each
snapshot its file tree as it was, read from `.zfs/snapshot/` under the
mount point; a `/~versions/<path>` location lists the snapshots that hold a
different version of one file. The "ZFS" action group opens the snapshots
of the current folder and goes back to the live one, opens a file's
versions, restores entries from a snapshot (a live item it replaces goes
to the trash first), and creates, renames and destroys snapshots as jobs,
offering to run a command once more as administrator when ZFS refuses it
for lack of permission: through the host's elevation prompt, as one
call of the privileged helper `rick-zfs` (module `helper`, binary in
`rick`), which accepts only a snapshot's `snapshot`, `rename` or
`destroy` (and the property editor's `set` and `inherit`) and runs the
system's `zfs`. *Edit ZFS properties…* (module `edit`) changes seven
safe properties of a dataset through a form with a live preview. *Restore* and *Destroy* ask first,
naming the snapshot. A Decorator adds a ZFS
section with the dataset, its snapshots and its main properties to the
info panel. Every call to ZFS goes through the `Zfs` runner trait, which
tests replace with a scripted fake. Specified in `specs/ext-zfs.md`. It
is a plugin (`plugins/zfs/`, manifest platform Linux) that ships behind the
C interface (specs/plugin-boundary.md): `cargo xtask boundary` builds it
with the feature `boundary`. The helper comes with Rick and the plugin by
itself, so the helper's command line is a contract between the two that only
grows; it is written down in `rick-zfs.txt`, which the tests hold the code
to. The crate may depend on `ext`, `types` and `sys`, and with `boundary` on
`plugin-sdk`; `rick` (which builds the helper from it and compiles the
plugin in behind `zfs`) and `tests` link it, and the plugin host loads it.
