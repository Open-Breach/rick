# ext-zfs — English, the fallback language.

zfs-menu = ZFS
zfs-name-empty = enter a name
zfs-name-character = “{ $character }” is not allowed in a snapshot name
zfs-name-too-long = the name is too long

zfs-versions-of = Versions of { $name }

zfs-zfs = ZFS
zfs-browse-snapshots = Browse snapshots
zfs-back-to-live-folder = Back to live folder
zfs-versions = Versions
zfs-no-snapshot-holds-folder = no snapshot contains this folder
zfs-reading-snapshots = reading the snapshots of this folder
zfs-select-one-file = select one file first
zfs-restore = Restore
zfs-select-items-to-restore = select what to restore first
zfs-restore-confirm = Restore from snapshot { $snapshots } to:
    { $items }
zfs-restore-replaces = These live items will be moved to the trash and replaced by their snapshot version:
    { $items }
zfs-restoring = Restore { $count ->
    [one] one item
   *[other] { $count } items
} from a snapshot
zfs-not-restored = Not restored, the live item could not be moved to the trash or copied:
    { $items }
zfs-create-snapshot = Create snapshot
zfs-create-snapshot-of = Create a snapshot of { $dataset }
zfs-create = Create
zfs-snapshot-name = Snapshot name
zfs-include-children = Include child datasets
zfs-creating = Create snapshot { $name }
zfs-snapshot-exists = A snapshot named { $name } exists already; nothing was changed.
zfs-rename-snapshot = Rename snapshot
zfs-rename = Rename
zfs-renaming = Rename snapshot { $name }
zfs-select-one-snapshot = select one snapshot first
zfs-destroy-snapshot = Destroy snapshot
zfs-select-snapshots = select snapshots first
zfs-destroy-confirm = Destroy these snapshots? This cannot be undone.
    { $names }
zfs-destroying = Destroy { $count ->
    [one] one snapshot
   *[other] { $count } snapshots
}
zfs-snapshot-busy = { $name } is held or has dependent clones and was kept: { $reason }
zfs-run-as-administrator = Run as administrator?
zfs-run-as-administrator-ok = Run as administrator
zfs-permission-denied-ask = ZFS refused “{ $name }” for lack of permission. Run it once more as administrator?
zfs-as-administrator = { $name } (as administrator)
zfs-permission-denied = Permission denied; nothing was changed.
zfs-needs-permission = You lack the rights for this on { $dataset }, and no administrator prompt is available. An administrator can grant them with:
    { $command }
zfs-reading = Read ZFS info of { $dataset }
zfs-dataset = Dataset
zfs-snapshots = Snapshots
zfs-newest-snapshot = Newest snapshot
zfs-loading = Loading…
zfs-source-local = local
zfs-source-inherited = inherited from { $dataset }
zfs-source-default = default
zfs-source-received = received
zfs-edit-properties = Edit ZFS properties…
zfs-edit-title = Properties of { $dataset }
zfs-edit-apply = Apply
zfs-edit-changes = Changes
zfs-edit-inherit = Inherit ({ $value })
zfs-edit-default = default
zfs-edit-size-hint = none, a size like 50G, or empty: { $inherit }
zfs-edit-not-a-size = { $value } is not a size: use none or a number with K, M, G, T or P
zfs-edit-below-used = { $property } is below the space already used ({ $used })
zfs-edit-nothing-changed = Nothing changed
zfs-edit-written-from-now-on = New compression, copies and record size apply to data written from now on.
zfs-edit-reading = Read the properties of { $dataset }
zfs-edit-applying = Change the properties of { $dataset }
zfs-property-failed = { $properties }: { $reason }
zfs-restored-copy-at = { $error }; the restored copy is at { $path }
zfs-not-installed = the zfs command is not installed
zfs-no-snapshot-of-folder = no snapshot holds this folder
zfs-not-in-snapshot = not inside a snapshot
zfs-not-in-snapshot-list = not in a snapshot list
zfs-no-dataset = the folder is in no ZFS dataset
zfs-one-file = select one file
zfs-one-snapshot = select one snapshot
zfs-some-snapshots = select snapshots
zfs-restore-outside = only entries inside a snapshot restore
zfs-restore-whole = a whole snapshot is not restored over its dataset
zfs-restore-root = nothing to restore over the root
zfs-restore-no-trash = restoring needs the platform's trash
zfs-exited = zfs exited with code { $code }
zfs-stopped = zfs exited with a signal

# The plugin itself, in the Extensions dialogue and the settings.
plugin-zfs-name = ZFS
plugin-zfs-description = Shows the snapshots of OpenZFS datasets as read-only folders, lists the versions of a file, restores from a snapshot, manages snapshots and edits a dataset's safe properties.
