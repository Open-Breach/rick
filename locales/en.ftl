# Rick — English, the fallback language. Every key of every language is here.
# Kernel strings: the egui shell, the dialogues, the menus, the core actions.

compare-name = Name
compare-left = Left
compare-right = Right
compare-copy-to-the-right-folder = Copy to the right folder
compare-copy-to-the-left-folder = Copy to the left folder
conflict-replace-file = Replace file?
conflict-replace-folder = Replace folder?
conflict-merge-folder = Merge folder?
conflict-title-counted = { $question } ({ $index } of { $total })
conflict-file-already-in = A file with this name is already in { $folder }
conflict-folder-already-in = A folder with this name is already in { $folder }
conflict-existing-file = Existing file
conflict-new-file = New file
conflict-existing-folder = Existing folder
conflict-new-folder = New folder
conflict-same-for-remaining = { $count ->
    [one] Do the same for the remaining conflict
   *[other] Do the same for the remaining { $count } conflicts
}
conflict-same-for-all-remaining = Do the same for all remaining conflicts
conflict-replace = Replace
conflict-merge = Merge
conflict-keep-both = Keep both
failed-copy = This item could not be copied
failed-move = This item could not be moved
failed-delete = This item could not be deleted
failed-waits = The operation waits for your answer
failed-skip-all = Skip all
skip = Skip
cancel = Cancel
inspector-select-a-file-to-preview = Select a file to preview it here
inspector-copy = Copy
menu-application-menu = Menu
menu-new-window = New window
menu-layouts = Layouts
about-rick = About Rick
update-entry = Update available
update-available = Rick { $version } is available
update-available-packaged = Rick { $version } is available. Update it through your package manager.
update-download = Download
continue-where-i-left-off = Continue where I left off
menu-switch = Switch
menu-set-as-start-layout = Set as start layout
rename-ellipsis = Rename…
delete = Delete
menu-save-layout-as = Save layout as…
open = Open
open-in-new-tab = Open in new tab
properties = Properties
jobs-waiting = Waiting
jobs-done = done
jobs-cancelled = cancelled
jobs-resume = Resume
jobs-pause = Pause
jobs-dismiss = Dismiss
jobs-paused = paused
jobs-cancel = Cancel job
jobs-paused-line = Paused
jobs-running-count = { $count } running
jobs-waiting-count = { $count } waiting
jobs-queued-behind = Queued behind { $job }
jobs-asks-name = { $name } exists; waiting
jobs-asks-failed = { $name }: { $reason }; waiting
jobs-collapse = Collapse the operations
jobs-expand = Expand the operations
overview-connections = Connections
overview-column-name = Name
overview-column-provider = Provider
overview-column-path = Path
overview-column-mount-point = Mount point
overview-column-file-system = File system
overview-column-total = Total
overview-column-used = Used
overview-column-free = Free
overview-column-utilisation = Utilisation
overview-column-removable = Removable
overview-eject = Eject
overview-empty-cloud = No cloud connections yet
overview-empty-cloud-hint = Add an account of an object store to browse it like a folder.
overview-empty-network = Nothing on the network yet
overview-empty-network-hint = Add a host to browse it like a folder. Mounted network drives show here too.
overview-empty-machine = No drive is mounted
overview-empty-no-plugin = No installed plugin adds connections here. The Extensions dialogue lists the ones there are.
overview-yes = Yes
retry = Retry
copy-button-copied = Copied
pane-back = Back
pane-forward = Forward
pane-parent-directory = Parent directory
pane-refresh = Refresh
pane-not-implemented-yet = Not implemented yet
pane-view-mode = View mode
pane-hidden-ancestors = Hidden ancestors
pane-copy-path = Copy path
pane-paste-from-clipboard = Paste from clipboard
pane-clipboard-no-text = The clipboard holds no text
pane-edit-path = Edit path
pane-path-missing = { $path } does not exist here
pane-view-options = View options
pane-drag-pane = Drag pane
pane-view-details = Details
pane-view-list = List
pane-view-icons = Icons
pane-icons-small = Small icons
pane-icons-medium = Medium icons
pane-icons-large = Large icons
pane-show-hidden = Show hidden files
pane-folders-first = Folders first
pane-timeline = Timeline
timeline-now = Now
timeline-read-only = Read-only
timeline-states = { $count ->
    [one] { $count } earlier state
   *[other] { $count } earlier states
}
timeline-reading = Reading earlier states…
timeline-back-to-now = Back to now
timeline-empty = No earlier states of this folder
timeline-no-source = No timeline for this folder
timeline-toggle = Toggle timeline
timeline-date = %a %-d %b, %H:%M
timeline-date-year = %a %-d %b %Y, %H:%M
timeline-point = { $date } · { $label } · { $source }
timeline-missing = { $folder } did not exist then; showing the nearest folder that did.
pane-refresh-now = Refresh now
pane-show-all = Show all
pane-type-folders = Folders
pane-types-all = All
pane-columns = Columns
pane-columns-details-only = The columns are chosen here in the Details view only
pane-file-types = File types
kind-images = Images
kind-documents = Documents
kind-audio = Audio
kind-video = Video
kind-archives = Archives
kind-programs = Programs
kind-code = Code
kind-other = Other
kind-unfold = Show the types of { $kind }
kind-fold = Hide the types of { $kind }
footer-hide-hidden = Hide hidden files
footer-folders = { $count ->
    [one] { $count } folder
   *[other] { $count } folders
}
footer-files = { $count ->
    [one] { $count } file
   *[other] { $count } files
}
footer-of = { $shown } of { $total }
footer-folders-of = { $total ->
    [one] { $shown } of { $total } folder
   *[other] { $shown } of { $total } folders
}
footer-files-of = { $total ->
    [one] { $shown } of { $total } file
   *[other] { $shown } of { $total } files
}
footer-counts = { $folders }, { $files }
footer-counts-size = { $counts } · { $size }
footer-empty = Empty
footer-listing = listing…
footer-selected = { $count } selected · { $size }
footer-selected-unsized = { $count } selected
footer-filter = Filter
footer-subtree = Include subfolders
footer-subtree-on = Searching the subfolders too; click to filter this folder only
footer-subtree-off = Search the subfolders too
list-name = File list
footer-contents = Search inside files
footer-contents-on = Searching for the text inside the files; click to search their names
footer-contents-off = Search for the text inside the files, not in their names
footer-contents-local-only = Searching inside files works in the folders of this computer only
list-column-name = Name
list-column-size = Size
list-column-type = Type
list-column-modified = Modified
list-column-created = Created
list-column-accessed = Accessed
list-column-name-stays = The name always shows
# Group by, in the view options and over the groups of the list.
group-by = Group by
group-by-none = None
group-by-name = Name
group-by-size = Size
group-by-created = Date created
group-by-modified = Date modified
group-by-type = Type
group-details-only = Only the Details view shows groups
group-size-empty = Empty
group-size-tiny = Tiny (under 16 KiB)
group-size-small = Small (under 1 MiB)
group-size-medium = Medium (under 128 MiB)
group-size-large = Large (under 1 GiB)
group-size-huge = Huge (1 GiB and more)
group-date-today = Today
group-date-yesterday = Yesterday
date-day = %b %-d
date-day-year = %b %-d %Y
group-date-week = This week
group-date-month = This month
group-date-earlier = Earlier
group-unknown = Unknown
list-empty-title = This folder is empty
list-empty-hint = Drop files here, or press { $shortcut } for a new folder.
list-no-match = No entries match the filter
list-reading = Reading folder…
list-reading-count = Reading folder… { $count } items so far
preview-load-more = Load more
preview-file-info = File info
preview-modified = Modified
preview-plugin-available = plugin available
suggest-plugin = { $name } plugin
suggest-plugin-does = { $name } plugin — { $description }
suggest-install = Install
suggest-enable = Enable
suggest-not-now = Not now
suggest-never = Don't suggest again
suggest-install-plugin = Install { $name }
suggest-enable-plugin = Enable { $name }
suggest-installed = { $name } is installed. Restart Rick to use it.
suggest-enabled = { $name } is enabled. Restart Rick to use it.
preview-plugin-installed = plugin installed, restart Rick to use it
preview-plugin-enabled = plugin enabled, restart Rick to use it
preview-no-previewer-for = no previewer for .{ $extension }
preview-no-previewer-for-type = no previewer for this type
preview-file-empty = This file is empty
preview-special-not-read = not read for a preview
special-socket = Socket
special-pipe = Pipe
special-char-device = Character device
special-block-device = Block device
preview-no-file-selected = No file selected
preview-loading = Loading preview…
preview-location = Location
preview-preview = Preview
preview-destination = Destination
preview-install = Install
preview-open-destination = Open folder
preview-download = Download { $name }
preview-open-with = Open with…
preview-pin-info = Pin file info
preview-unpin-info = Unpin file info
preview-copy-field = Copy { $field }
preview-show-all-fields = Show all { $count } fields
preview-where-rick-looked = Where Rick looked
preview-column-name = Name
preview-column-type = Type
preview-column-modified = Modified
preview-column-size = Size
preview-column-compressed = Packed
preview-type-folder = Folder
preview-type-link = Link
preview-type-special = Special
preview-type-file = File
preview-encrypted = Encrypted
preview-play = Play
preview-library-needed = Needs { $name }, which was not found
preview-browse = Browse…
preview-retry = Retry
preview-library-choose = Choose the { $name } file
preview-pause = Pause
preview-volume = Volume
preview-copied = Copied { $count } characters
preview-copy-too-large = The text is larger than { $limit }; nothing was copied
preview-more-columns = +{ $count } more columns
preview-always-preview-on = Always preview on { $source }
preview-preview-this-file = Preview this file
preview-not-previewed = Not previewed automatically
preview-over-limit = This file is larger than the { $limit } limit for automatic previews on remote storage. Previewing it downloads the whole file.
preview-downloading = Downloading…  { $read } of { $total }
preview-downloading-some = Downloading…  { $read }
preview-always-preview = Always preview
permissions = Permissions
apply = Apply
revert = Revert
properties-applying = Applying…
properties-system-properties = System properties…
owner = Owner
group = Group
properties-apply-to-enclosed-items = Apply to enclosed items
properties-apply-to-enclosed-detail = Set the same permissions on everything inside
properties-other = Other…
properties-general = General
properties-no-permissions = No permissions can be read for this entry
properties-calculating = Calculating…
properties-folder-summary = { $count ->
    [one] 1 item
   *[other] { $count } items
}, { $size }
properties-location = Location
properties-copy-location = Copy location
properties-target = Target
properties-copy-target = Copy target
properties-resolves-to = Resolves to
properties-missing = Missing
properties-media-type = Media type
properties-link = Link
size = Size
properties-link-size = { $size } (on disk { $on_disk })
properties-contents = Contents
properties-contents-counted = { $count ->
    [one] 1 item
   *[other] { $count } items
}  ·  { $size }
properties-on-disk = On disk
properties-dates = Dates
properties-modified = Modified
properties-accessed = Accessed
properties-created = Created
properties-options = Options
properties-hidden = Hidden
properties-open-target-folder = Open target folder
properties-drive-removable = Removable drive
properties-drive-local = Local drive
properties-drive-network = Network drive
properties-drive-optical = Optical disc
properties-volume = Volume
properties-label = Label
properties-file-system = File system
properties-mount-point = Mount point
properties-copy-mount-point = Copy mount point
properties-drive-letter = Drive letter
properties-copy-drive-letter = Copy drive letter
properties-device = Device
properties-copy-device = Copy device
properties-capacity = Capacity
properties-total = Total
properties-used = Used
properties-free = Free
properties-usage = Usage
properties-flags = Flags
properties-removable = Removable
properties-eject = Eject
properties-ownership = Ownership
properties-access = Access
properties-advanced = Advanced
others = Others
properties-may = { $who }: { $what }
properties-special-bits-off = setuid · setgid · sticky: off
properties-acl = Access control list (ACL)
properties-acl-no-extra = No extra entries
properties-acl-extra = { $count ->
    [one] 1 extra entry
   *[other] { $count } extra entries
}: { $entries }
properties-acl-entries = { $count ->
    [one] 1 entry
   *[other] { $count } entries
}
properties-acl-user = user
properties-acl-group = group
properties-acl-owner = Owner ({ $name })
properties-acl-owning-group = Owning group ({ $name })
properties-acl-mask = Mask
properties-acl-remove = Remove { $name }
properties-acl-user-option = User
add = Add
type-folder = Folder
type-symbolic-link = Symbolic link
type-special-file = Special file
type-executable = Executable file
type-file = File
type-binary = Binary file
type-file-of = { $format } file
type-image = { $format } image
type-video = { $format } video
type-audio = { $format } audio
type-archive = { $format } archive
type-document = { $format } document
read = Read
write = Write
execute = Execute
octal = Octal
remove = Remove
properties-nfsv4-entries-are-removed-here = NFSv4 entries are removed here and added with the server's tools.
properties-user-or-group-name = User or group name
add-entry = Add entry
allow = Allow
properties-group = (group)
properties-inherited = (inherited)
properties-block-inheritance-from-the-parent = Block inheritance from the parent folder
properties-trustee-name = Trustee name
question-remember-in-the-keychain = Remember in the keychain
ok = OK
settings = Settings
settings-default-sort = Default sort
settings-ascending = Ascending
settings-descending = Descending
settings-side-panel = Side panel
settings-show = Show
settings-start-with = Start with
settings-opening-an-archive = Opening an archive
settings-archives-enter = Enter it
settings-archives-system = Open with the system application
settings-spring-loading-delay = Spring-loading delay
settings-after-a-drag = After a drag
settings-theme = Theme
settings-font-size = Font size
settings-date-format = Date format
settings-date-format-desc = How dates are written in the list, the file info and tooltips
settings-date-smart-time = Smart with time
settings-date-smart = Smart without time
settings-date-iso = ISO
settings-date-system = System
settings-behaviour = Behaviour
settings-group-opening = Opening
settings-editor = Editor
settings-editor-desc = The command Open in editor starts, with the files added to it. Empty uses the system's
settings-editor-hint = System default text editor
settings-rename-on-click = Rename on a second click
settings-rename-on-click-desc = A second click on the selected item edits its name. F2 and the context menu always do
settings-registry-check = Look for plugins and updates online
settings-registry-check-desc = Once a day, and when the Available list of the Extensions dialogue is opened, Rick fetches the list of its plugins. It sends its version and nothing else
settings-suggest-plugins = Suggest plugins
settings-suggest-plugins-desc = When a plugin that is not installed would show a file, serve a folder or add a kind of connection, Rick says so there. It reads the plugin list it already has and asks nobody
settings-density = Density
keyboard-shortcuts = Keyboard shortcuts
shortcuts-subtitle = Click a shortcut to change it. Changes apply at once.
shortcuts-all = All
shortcuts-navigation = Navigation
shortcuts-file-operations = File operations
shortcuts-view = View
shortcuts-selection = Selection
shortcuts-panes = Panes & tabs
shortcuts-search = Search
shortcuts-preview = Preview pane
shortcuts-plugin = { $name } · plugin
shortcuts-search-hint = Search actions or press a shortcut
shortcuts-action = Action
shortcuts-shortcut = Shortcut
shortcuts-none = No action matches
shortcuts-not-set = Not set
shortcuts-recording = Press keys…  Esc to cancel
shortcuts-cell = Shortcut for { $action }: { $keys }
shortcuts-also = also: { $action }
shortcuts-reset = Reset to default: { $keys }
shortcuts-reset-of = Reset { $action } to default: { $keys }
shortcuts-reset-all = Reset all to defaults
key-ctrl = Ctrl
key-shift = Shift
key-alt = Alt
key-plus = Plus
key-minus = Minus
key-enter = Enter
key-escape = Escape
key-tab = Tab
key-backspace = Backspace
key-delete = Delete
key-insert = Insert
key-home = Home
key-end = End
key-page-up = PageUp
key-page-down = PageDown
key-up = Up
key-down = Down
key-left = Left
key-right = Right
key-space = Space
rick = Rick
settings-a-god-like-file-manager = A god-like file manager.
extensions = Extensions
settings-no-plugins-found = No plugins found.
extensions-installed = { $count } installed
extensions-enabled = { $count } enabled
extensions-attention = { $count ->
    [one] 1 needs attention
   *[other] { $count } need attention
}
extensions-search-hint = Search extensions
extensions-no-match = No extension matches
extensions-providers = Providers
extensions-previewers = Previewers
extensions-actions = Actions
extensions-search = Search
extensions-decorators = Decorators
extensions-unknown = Not recognised
extensions-provider = Provider
extensions-previewer = Previewer
extensions-action = Action
extensions-decorator = Decorator
extensions-plugin = Plugin
extensions-point-of = { $point }  ·  { $of }
extensions-point-unknown = { $kind } (unknown to this Rick)
extensions-built-in = Built-in plugin
extensions-user = User plugin
extensions-restart = restart
extensions-enable = Enable { $name }
extensions-needs-attention = Needs attention
extensions-refused = Rick did not load this plugin: { $reason }.
extensions-refused-for-rick = Built for Rick { $version }
extensions-refused-unknown-rick = Built for an unknown Rick
extensions-refused-older-rick = Built for an older Rick
extensions-refused-newer-rick = Needs a newer Rick
extensions-refused-shadowed = shadowed by the plugin with the same id at { $path }
extensions-refused-compiled-in = compiled into this binary
extensions-refused-platform = built for { $platforms }, not { $current }
extensions-refused-api = extension API version { $plugin }; this host speaks { $host }
extensions-refused-toolchain = built with `{ $plugin }`; this host with `{ $host }`
extensions-refused-no-library = no library named for { $os }
extensions-refused-library-missing = library missing: { $file }
extensions-refused-not-loaded = the library could not be loaded: { $error }
extensions-refused-no-reason = no reason given
extensions-refused-no-manifest = no plugin.toml
extensions-untrusted = You have not allowed this plugin, or its files have changed since. Rick does not load it.
extensions-allow = Allow…
extensions-missing-library = { $name } was not found, so this plugin cannot show its files. Select one of them in the preview pane for the ways to install it.
extensions-contributes = Contributes
extensions-uses = Uses
extensions-status = Status
extensions-location = Location
extensions-config = Config
extensions-status-loaded = Loaded
extensions-status-disabled = Disabled
extensions-status-untrusted = Not allowed yet; not loaded
extensions-status-installed = Installed; loads at the next start
extensions-status-removed = Removed; gone at the next start
extensions-copy = Copy { $what }
extensions-settings = Settings
extensions-open-folder = Open folder
extensions-remove = Remove
extensions-where = Plugins live in the plugins folder beside the binary and in the config directory; a per-user plugin wins on an id clash.
extensions-install = Install from file…
extensions-install-title = Install a plugin from a file
plugins-package-filter = Rick plugin package
extensions-install-url = Install from URL…
extensions-url-title = Install from URL
extensions-url-subtitle = A plugin package is downloaded and unpacked as a file is
extensions-url-heading = Package address
extensions-url-invalid = Enter the https:// address of a plugin package.
extensions-url-note = Nothing is checked, as for a file.
extensions-packaged = Installed through your package manager
extensions-command = command
# An install from the plugin registry that failed (issue 251).
plugins-download-mismatch = The download did not match the plugin list
plugins-download-failed = The plugin could not be downloaded: { $reason }
plugins-download-redirects = { $url }: more than { $count } redirects
plugins-download-redirect-nowhere = { $url }: a redirect to no address
plugins-address-refused = { $url } was not requested: a plugin package needs an https:// address
plugins-redirect-refused = The download was sent on to { $url }, which was not requested: a plugin package needs an https:// address
plugins-redirect-inward = The download was sent on to { $url }, which was not requested: another machine may not send a download on to this one
# The plugin registry in the Extensions dialogue
# (specs/plugin-distribution.md §6 and §7, issue 251).
extensions-tab-installed = Installed
extensions-tab-available = Available
extensions-tab-available-count = Available { $count }
extensions-available = Available
extensions-install-available = Install
extensions-installing = Installing…
extensions-size = Size
extensions-source = Source
extensions-folders-with = folders with { $names }
extensions-restart-now = Restart now
extensions-not-suggested = Not suggested
extensions-suggest-again = Suggest again
extensions-check-now = Check now
extensions-checking = Looking for plugins…
extensions-list-of = Plugin list of { $date }
extensions-not-set-up = The plugin list is not set up in this build
extensions-pre-release = Rick { $version } is a pre-release. Plugins are published for releases only.
extensions-too-old = The plugins for Rick { $version } are no longer published. Update Rick to install plugins.
extensions-offline = The plugin list could not be fetched.
extensions-check-off = Rick is set not to look for plugins online.
extensions-unverified = The plugin list could not be verified
extensions-newer-rick = This list needs a newer Rick
extensions-unreadable = The plugin list could not be read
extensions-none-available = No further plugins are available for Rick { $version }
extensions-registry-address = The plugin list is read from { $address }.
# Updates (specs/plugin-distribution.md §7, issue 251).
extensions-updates = { $count ->
    [one] 1 update
   *[other] { $count } updates
}
extensions-update = Update
extensions-updating = Updating…
extensions-update-all = Update all
extensions-update-available = Update available
extensions-update-version = Version { $version } is available.
extensions-updates-toast = { $count ->
    [one] 1 plugin has an update
   *[other] { $count } plugins have an update
}
close = Close
shell-restore = Restore
shell-minimise = Minimise
shell-close-window = Close window
shell-toggle-preview-pane = Toggle preview pane
shell-toggle-side-panel = Toggle side panel
shell-browse = Browse…
shell-layout-name-2 = Layout name
shell-this-tab-s-content-is = This tab's content is gone; close it.
shell-new-tab = New tab
shell-all-tabs = All tabs
shell-close-tab = Close tab
shell-drop-for-new-tab = Drop for new tab
dnd-move = Move
shell-dragging-pane = Dragging pane { $title }
shell-dragging-tab = Dragging tab { $title }
shell-preview-tab = Preview
shell-console-tab = Console
shell-compare-tab = Compare
panel-drop-a-folder-here-to = Drop a folder here to add a place.
panel-edit-place = Edit place
panel-title = Title
panel-icon = Icon
icon-folder = FOLDER
icon-folder-open = FOLDER_OPEN
icon-folder-star = FOLDER_STAR
icon-house = HOUSE
icon-desktop = DESKTOP
icon-file-text = FILE_TEXT
icon-files = FILES
icon-image = IMAGE
icon-camera = CAMERA
icon-music-notes = MUSIC_NOTES
icon-film-strip = FILM_STRIP
icon-video-camera = VIDEO_CAMERA
icon-download-simple = DOWNLOAD_SIMPLE
icon-star = STAR
icon-heart = HEART
icon-bookmark = BOOKMARK
icon-flag = FLAG
icon-clock-counter-clockwise = CLOCK_COUNTER_CLOCKWISE
icon-trash = TRASH
icon-briefcase = BRIEFCASE
icon-code = CODE
icon-terminal = TERMINAL
icon-book = BOOK
icon-graduation-cap = GRADUATION_CAP
icon-palette = PALETTE
icon-game-controller = GAME_CONTROLLER
icon-archive = ARCHIVE
icon-gear = GEAR
icon-wrench = WRENCH
icon-rocket = ROCKET
icon-lightbulb = LIGHTBULB
icon-shopping-cart = SHOPPING_CART
icon-globe = GLOBE
icon-cloud = CLOUD
icon-network = NETWORK
icon-desktop-tower = DESKTOP_TOWER
icon-hard-drive = HARD_DRIVE
icon-hard-drives = HARD_DRIVES
icon-usb = USB
icon-disc = DISC

# The list columns, as the Settings screen and the column headers name them,
# and in lower case for the sort labels of the palette.
column-name = Name
column-type = Type
column-date-modified = Date modified
column-date-created = Date created
column-date-accessed = Date accessed
column-size = Size
column-items = Items
column-name-lower = name
column-type-lower = type
column-modified-lower = modified
column-created-lower = created
column-accessed-lower = accessed
column-size-lower = size
column-items-lower = items
settings-theme-system = System
settings-theme-light = Light
settings-theme-dark = Dark
settings-titlebar-colour = Title bar colour
settings-titlebar-colour-desc = The band behind the workspace tabs. Each preset is a light and a dark value; Custom lets you set both.
settings-titlebar-follow-system = Follow system
settings-titlebar-follow-system-tip = The band takes its colour from the system's theme
settings-titlebar-follow-system-none = The desktop has no theme Rick follows: the band is Rick's Dusty rose
settings-titlebar-dusty-rose = Dusty rose
settings-titlebar-warm-grey = Warm grey
settings-titlebar-slate-teal = Slate teal
settings-titlebar-sage = Sage
settings-titlebar-plum = Plum
settings-titlebar-dark-band = Dark band
settings-titlebar-custom = Custom…
settings-titlebar-light-dark = L / D
settings-titlebar-custom-field = Title bar colour, { $scheme }
settings-after-drag-stay = Stay in the folder
settings-after-drag-return = Return to where the drag started
settings-density-compact = Compact
settings-density-comfortable = Comfortable

compare-failed = Could not compare: { $error }
about-version = Version { $version }
panel-open-overview = Open the { $section } overview
panel-fold-section = Fold { $section }
panel-unfold-section = Unfold { $section }
panel-connect-row = Connect…
panel-connect-share = Network share
panel-current-place = Current place
panel-dragging-place = Moving { $title }
panel-add-a-connection = Add { $kind } connection…
panel-connect = Connect
panel-disconnect = Disconnect
volume-share-on = { $share } on { $host }
panel-edit = Edit…
panel-remove-connection = Remove connection
panel-eject-drive = Eject
panel-eject = Eject { $name }
panel-read-only = Read-only
panel-format = Format…
panel-no-disk-utility = No disk utility is installed
overview-no = No
deny = Deny
properties-user = (user)
shell-maximise = Maximise
search-index-did-not-answer = this index did not answer
search-hits-appear-as-the-index-answers = hits appear as the index answers
search-narrow-the-search = narrow the search
search-in-names = Names
search-in-contents = Contents
search-contents-none = No file in the index contains this text
search-contents-needs-an-index = No search index was found on this computer. To search inside the files of a folder, turn on Include subfolders beside the filter at the foot of the list, then Search inside files.
settings-language = Language
settings-language-system = System default
language-name = English
# What stands before the decimals of a number, as in 1.2 MiB.
decimal-mark = .
settings-folders-first = Folders first
settings-show-hidden-files = Show hidden files
settings-show-system-files = Show system files
settings-show-file-extensions = Show file extensions
settings-zebra-stripes = Zebra stripes

# A settings file that could not be read, and what became of it.
config-unread-line = { $path } cannot be read, line { $line }: { $error }
config-unread = { $path } cannot be read: { $error }
config-unread-defaults = Rick started with the defaults and leaves the file as it is. A change you make in Rick replaces it and keeps a copy beside it.
config-unread-kept = Rick goes on with what it had and leaves the file as it is. A change you make in Rick replaces it and keeps a copy beside it.
config-kept = { $name } was replaced. What could not be read is kept as { $copy }.
config-not-saved = { $path } was not saved: { $error }
config-open-file = Open file

# The core actions of the context menu and the palette, and why one is greyed out.
action-copy = Copy
action-cut = Cut
action-paste = Paste
action-duplicate = Duplicate
action-move-to-trash = Move to trash
action-delete-permanently = Delete permanently
action-rename = Rename
action-new-file = New file
action-new-folder = New folder
# The names proposed for what is created, and what the name of a duplicate
# ends in: "report (copy).txt". They are names on the disk: no slash.
name-new-file = New file.txt
name-new-folder = New folder
name-copy = (copy)
name-copy-number = (copy { $number })
action-copy-name = Copy name
action-copy-path = Copy path
action-copy-path-and-name = Copy path and name
action-open = Open with system default
action-open-in-editor = Open in editor
action-browse-contents = Browse contents
action-set-desktop-background = Set as desktop background
run-script-title = Run script?
run-script-edit = Edit
run-script-run = Run
run-disguised-title = Run this program?
run-disguised-text = { $name } is a program, although its name is that of a document, a picture, a recording or an archive. Run it only if you know where it comes from.
run-failed = { $name } could not be started: { $error }
action-reveal = Open in system file manager
action-open-containing-folder = Open containing folder
action-open-containing-folder-in-new-tab = Open containing folder in new tab
action-pin = Pin to side panel
action-unpin = Unpin
action-open-with = Open with…
action-download = Download…
download-to = Download to
action-paste-as-link = Paste as link
action-create-link = Create link…
action-select-by-pattern = Select by pattern…
action-compute-hash = Compute hash…
action-mount = Mount
reason-select-something-first = select something first
reason-not-available-here = Not available in this location
notice-was-removed = { $name } was removed
notice-hidden-not-selected = { $count ->
    [one] 1 hidden item not selected
   *[other] { $count } hidden items not selected
}
pane-connection-lost = Connection lost to { $source }
pane-connection-error = Error
reason-select-an-entry-first = select an entry first
reason-nothing-to-paste = nothing to paste
ops-into-itself = “{ $name }” cannot be put into itself
ops-same-item = “{ $name }” cannot replace itself: both names are the same item
ops-replaces-its-folder = “{ $name }” cannot replace the folder that holds it
ops-name-taken = “{ $name }” exists already and was not replaced
ops-merge-mismatch = “{ $name }” is a file in one folder and a folder in the other; it was left out
ops-left-out = { $count ->
    [one] One item was left out: { $items }
   *[other] { $count } items were left out: { $items }
}
ops-left-out-more = { $items }; and { $count } more
ops-left-out-item = { $path } ({ $reason })
ops-reason-permission = permission denied
ops-reason-not-found = it is not there
ops-reason-no-space = no space is left at the destination
ops-reason-read-only = the file system is read-only
ops-reason-too-large = it is too large for the file system at the destination
ops-reason-name = the destination does not allow this name
ops-reason-special = a socket, a pipe or a device has no content to copy
ops-reason-old-kept = the replaced item could not be removed and is still there
ops-reason-changed = it was added or changed while the rest was moved, and was not removed
ops-reason-copy-gone = its copy was removed before the move was done, so it was not removed
ops-undo-not-empty = “{ $name }” is no longer empty; nothing was removed
ops-undo-gone = “{ $name }” is no longer where it was moved to
ops-undo-other-item = “{ $name }” is not the item that was moved there; it stays
ops-undo-other-link = “{ $name }” is no longer the link that was made; it stays
ops-link-junction-to-folder = a junction points to a folder
ops-link-too-many = too many links with that name
ops-link-not-named = the links could not be named
ops-link-no-folder = name the folder for the link
ops-link-not-here = this location takes no links
ops-copy-too-many = too many copies with that name
ops-only-local = only local entries can be used here
ops-nothing-to-transfer = nothing to transfer
ops-root-not-transferred = a root cannot be moved or copied
ops-clipboard-unknown-location = the clipboard names an unknown location
ops-clipboard-relative-path = the clipboard names a relative path
ops-clipboard-no-item = the clipboard names no file or folder
ops-not-a-background = not an image the desktop takes
ops-undo-place-taken = “{ $name }” was not moved back: its old place is taken
ops-undo-and-more = { $count ->
    [one] { $first } (and { $count } more was not undone)
   *[other] { $first } (and { $count } more were not undone)
}
reason-selection-in-this-folder = the selection is in this folder already
reason-select-one-entry-to-rename = select one entry to rename
reason-only-local-files-open-elsewhere = only local files open in another program
link-symbolic = Symbolic link
link-hard = Hard link
link-junction = Directory junction
link-shortcut = Shortcut (.lnk)

# The Hash dialogue (Compute hash…): one row per algorithm, Copy all, the
# format toggle and the Verify field.
hash-title = File hashes
hash-files = { $count } files
hash-hashing = Hashing…
hash-cancelled = Cancelled
hash-failed = Could not hash: { $error }
hash-copy = Copy { $algorithm }
hash-copy-all = Copy all
hash-done = Done
hash-format = Format
hash-format-hex = hex
hash-format-hex-upper = HEX
hash-format-base64 = Base64
hash-verify = Verify
hash-verify-hint = Paste the expected hash
hash-matches = Matches { $algorithm }
hash-no-match = No match
hash-from-clipboard = from clipboard
hash-incomplete = a file could not be hashed; see the dialogue
menu-copy-as = Copy as
menu-select-all = Select all
menu-refresh = Refresh
menu-calculate-size = Calculate size
# Why "Calculate size" is grey in the command box.
calculate-size-no-folder = No folder on this computer is selected
menu-folder-properties = Folder properties
menu-copy-as-name = Name
menu-copy-as-path = Path
menu-copy-as-path-and-name = Path and name
menu-duplicate-tab = Duplicate tab
menu-duplicate-tab-to-window = Duplicate tab to new window
menu-close-other-tabs = Close other tabs
menu-close-tabs-left = Close tabs to the left
menu-close-tabs-right = Close tabs to the right
menu-close-all-tabs = Close all tabs
menu-reopen-closed-tab = Reopen closed tab
shell-ok = OK
dialog-choose = Choose…
dialog-nothing-to-preview = Nothing to preview
dialog-entries = { $count } entries
dialog-entries-with-problems = { $count } entries, { $problems } with a problem
dialog-copy = Copy
dialog-copy-row = Copy { $row }
dialog-copy-from-to = { $from } → { $to }
dialog-required = { $field } is required
dialog-held-back = Can't { $action }: { $reason }
dialog-and-more = { $reason } and { $count } more
dialog-anyway = { $action } anyway

# The rows of the install dialogue's summary card.
dialog-row-app-files = App files
dialog-row-archive = Archive
dialog-row-checksum = Checksum
dialog-row-command = Command
dialog-row-desktop-entry = Desktop entry
dialog-row-hint = Hint
dialog-row-icon = Icon
dialog-row-main-executable = Main executable
dialog-row-mode = Mode
dialog-row-not-run = Not run
dialog-row-scope = Scope
dialog-row-variable = Variable
dialog-row-warning = Warning

# The Settings window (issue 60).
settings-general = General
settings-view = View
settings-appearance = Appearance
settings-plugins = Plugins
settings-search-placeholder = Search settings
settings-language-desc = The interface's language; the system's by default
settings-group-session = Session
settings-start-with-desc = What Rick opens with: the last session or a saved layout
settings-group-archives = Archives
settings-group-drag = Drag and drop
settings-spring-loading-delay-desc = How long a folder is hovered during a drag before it opens
settings-group-search = Search
settings-search-ignore = Skipped by the subtree search
settings-search-ignore-desc = Names never entered or listed, comma-separated
settings-group-files = Files
settings-folders-first-desc = Folders always stay on top, whatever the sort order
settings-zebra-stripes-desc = Alternate row shading in the details view
settings-group-sorting = Sorting
settings-sort-by = Sort by
settings-order = Order
settings-show-side-panel = Show side panel
settings-position = Position
settings-theme-desc = System follows the desktop's light or dark setting
settings-group-window = Window
settings-window-controls = Window buttons
settings-window-controls-desc = Minimise, maximise and close in the title row. Hide them where the desktop draws its own around the window
settings-window-controls-auto = Automatic
settings-window-controls-shown = Shown
settings-window-controls-hidden = Hidden
settings-system-accent = Follow system colours (experimental)
settings-system-accent-desc = The whole theme on Omarchy, the accent elsewhere. Colours may be harder to read
settings-group-type = Type and spacing
settings-density-desc = Comfortable rows and controls, or Compact ones
settings-milliseconds = { $value } ms
settings-points = { $value } pt
settings-group-interface = Interface
settings-group-colours = Colours

# The About dialog (specs/about-dialog.md, issue 101). The build line, the
# licence texts, the crate names and the copyright lines are data.
about-tagline = a god-like file manager
about-copy-details = Copy details
about-whats-new = What's new
about-whats-new-title = What's new in { $version }
about-website = Website
about-source-code = Source code
about-report-an-issue = Report an issue
about-licence = Licence
about-third-party-licences = Third-party licences
about-components = { $count ->
    [one] { $count } component
   *[other] { $count } components
}
about-not-available = not available in this build
about-loaded-plugins = Loaded plugins
about-plugins-summary = { $count ->
    [one] { $count } plugin
   *[other] { $count } plugins
} · { $third } third-party
about-credits = Credits
about-role-serge = Specification, design and direction
about-role-claude = Implementation through Claude Code, design and spec assistance
about-built-with = Built with egui and eframe, wgpu, pdfium, GStreamer and Phosphor icons. Written largely by an AI coding agent from a human-written specification — use with care.
about-copyright = © 2026 Open-Breach contributors
about-back = Back
about-details-copied = Details copied

about-search-components = Search { $count } components
about-all-licences = All licences
about-bundled-runtimes = Bundled runtimes
about-rust-crates = Rust crates
about-no-matches = No component matches
about-licences-footer = Generated at build time from Cargo.lock by cargo-about · { $count } components, { $types } licence types
about-licences-footer-partial = The crates' list is not available in this build · { $count } components, { $types } licence types
about-export = Export…
about-export-title = Export the third-party licences
about-exported = Exported to { $path }
about-export-failed = Could not export: { $error }
about-export-header = Third-party licences of Rick { $version }
about-export-generated = Generated at build time from Cargo.lock by cargo-about.

cli-url-not-local = { $url } names no folder or file on this computer

# System integration (specs/system-integration.md §6, issue 120): the
# items by the titles of their rows in Settings → Integration.
integration-item-install-location = Install location
integration-item-launcher-entry = App launcher entry
integration-item-default-file-manager = Default file manager
integration-item-show-in-folder = “Show in folder” from other apps
integration-item-rick-command = rick command
integration-item-dock-favourite = Dock favourite
integration-failed = { $item } could not be set up: { $error }
integration-install-unclear = the check did not say where Rick runs from and where it goes
integration-installer-missing = the installer plugin is not loaded
integration-installer-not-started = the installer plugin did not start its install
integration-relaunch-failed = Rick could not be started from { $path }: { $error }

# The integration dialog (specs/system-integration.md §6.2).
integration-dialog-title = Set up Rick on this system
integration-dialog-subtitle = { $system } — a few things are not set up yet
integration-dialog-intro = Choose what Rick may set up. Anything you switch off is not asked again — you can change all of it later in Settings → Integration.
integration-install-for = Install for
integration-scope-user = Just me
integration-scope-system = All users
integration-not-available-yet = Not available yet
integration-row-install-location = Install to the standard location
integration-row-install-location-detail = Copy Rick from { $from } to { $to } and run it from there
integration-row-launcher-entry-detail = Desktop entry and icon, so Rick appears in the application launcher
integration-row-launcher-entry-detail-gnome = Desktop entry and icon, so Rick appears in the Activities overview
integration-row-default-file-manager-detail = Open folders with Rick instead of { $name } (inode/directory)
integration-row-default-file-manager-detail-none = Open folders with Rick (inode/directory)
integration-row-show-in-folder-detail = D-Bus FileManager1 service, used by browsers, chat and download tools
integration-row-rick-command = rick command in the terminal
integration-row-rick-command-detail = Link in { $dir }, plus a shell helper so rick opens the current folder
integration-row-dock-favourite-detail = Pin Rick to the dock
integration-row-dock-favourite-detail-gnome = Pin Rick to the GNOME dash
integration-row-dock-favourite-detail-plasma = Pin Rick to the Plasma task manager
integration-row-dock-favourite-detail-cosmic = Pin Rick to the COSMIC dock
integration-row-dock-favourite-detail-cinnamon = Add Rick to the favourites of the Cinnamon menu
integration-best-effort = Best effort
integration-foreign = { $path } is already there and was not written by Rick
integration-replace = Replace
integration-password-note = Nothing here needs a password. “All users” installs under /opt and asks for it once.
integration-dont-ask = Don’t ask again
integration-not-now = Not now
integration-apply = { $count ->
    [one] Apply 1 item
   *[other] Apply { $count } items
}
integration-applying = Setting up { $item } — { $done } of { $total }
integration-finishing = Finishing…

# Settings → Integration (specs/system-integration.md §6.1).
settings-integration = Integration
integration-checking = checking…
integration-checked-at-start = checked at start, { $time }
integration-checked = checked { $time }
integration-not-checked = not checked yet
integration-check-again = Check again
integration-group-system = This system
integration-group-terminal = Terminal and links
integration-group-startup = Startup
integration-line-install-location = { $path } · current
integration-line-launcher-entry = Desktop entry and icon in { $dir }
integration-line-default-file-manager = Rick opens folders (inode/directory) and rick:// links
integration-line-show-in-folder = D-Bus FileManager1 service
integration-line-rick-command = { $link } → { $target }
integration-line-dock-favourite = Pinned to the dock
integration-line-dock-favourite-gnome = Pinned to the GNOME dash
integration-line-dock-favourite-plasma = Pinned to the Plasma task manager
integration-line-dock-favourite-cosmic = Pinned to the COSMIC dock
integration-line-dock-favourite-cinnamon = Among the favourites of the Cinnamon menu
integration-line-drifted = Was set up by Rick and has been changed or removed since
integration-line-skipped = Skipped in the setup dialog
integration-line-skipped-on = Skipped in the setup dialog on { $date }
integration-record-day = %-d %b
integration-unsupported-desktop = This desktop has no dock Rick knows how to pin to
integration-unsupported-program = Needs { $name }, which is not installed
integration-unsupported-config = { $path } is not there
integration-unsupported-plugin = Needs the { $name } plugin, which is not loaded
integration-pill-set-up = Set up
integration-pill-reset = Reset by system
integration-pill-skipped = Skipped
integration-pill-not-set-up = Not set up
integration-pill-unsupported = Unsupported
integration-restore = Restore
integration-add = Add
integration-action-of = { $action }: { $item }
integration-shell-integration = Shell integration
integration-shell-integration-desc = The console follows the tab’s folder, and cd in the console moves the tab
integration-check-at-startup = Check integration at startup
integration-check-at-startup-desc = Shows the setup dialog when something is missing or was reset
integration-skipped-items = Skipped items
integration-skipped-items-desc = Ask again about items switched off in the setup dialog
integration-reset-choices = Reset choices

# The connection test of the Add connection and Edit dialogues
# (specs/s3-connection.md Part 3).
connection-add = Add
connection-add-title = Add { $provider } connection
connection-edit-title = Edit { $provider } connection
connection-unchanged = Unchanged
connection-needs-name = The connection needs a name.
connection-name-slash = The name cannot contain a slash.
connection-name-taken = A connection called { $name } exists already.
connection-field-required = { $field } needs a value.
connection-field-range = { $field } must be a number from { $min } to { $max }.
connection-none = None
connection-test-heading = Connection test
connection-save = Save
connection-test = Test
connection-test-running = Testing the connection…
connection-test-cancel = Cancel test
connection-check-passed = Passed
connection-check-failed = Failed
connection-check-info = Note
connection-check-not-run = Not run
connection-test-good = The connection works.
connection-test-not-good = The test did not pass, so the connection is not saved yet. Go back to the fields, or save it as it is.
connection-back-to-fields = Back to the fields
connection-save-anyway = Save anyway
job-test-connection = Test connection { $name }

# Network shares the system connects to, and plugged-in drives that are not
# mounted (SPEC.md *This Machine*, *Network file systems*).
job-connect-share = Connect { $name }
job-connecting-share = Connecting to { $name }
job-disconnect-share = Disconnect { $name }
job-disconnecting-share = Disconnecting { $name }
job-mount-drive = Mount { $name }
job-mounting-drive = Mounting { $name }
notice-drive-gone = { $device } is not there any more
share-password-title = Password for { $name }
share-password-refused = That was not accepted.
share-password-text = { $name } asks for a password.
share-password-of = { $name } asks for the password of { $user }.
share-password-guest = Leave it empty to connect as a guest.
share-password-kept-nowhere = Rick hands it to the system and does not keep it.
share-add-title = Add network share
share-address = Address
share-user = User name
share-user-hint = Optional
share-connect = Connect
share-address-note = smb://server/share, \\server\share, nfs://server/export or davs://server/folder
share-problem-empty = The share needs an address.
share-problem-scheme = The address starts with smb://, nfs://, dav:// or davs://, or is written \\server\share.
share-problem-host = The address names no valid server.
share-problem-share = The address names a server and no share on it, as in smb://server/share.
share-problem-password = Leave the password out of the address. It is asked for when the share needs one.
share-problem-path = The folder in the address is not valid.
share-problem-user = That is not a valid user name.
panel-add-share = Add network share…
panel-not-mounted = Not mounted
panel-mount = Mount
panel-mount-hint = Click to mount and open it
overview-column-device = Device
overview-disconnect = Disconnect

# The build line on the About page. The copied details stay English.
about-build-line = { $commit } · { $os } { $arch } · plugin ABI { $abi } · built { $date }

# The compare tab.
compare-comparing = Comparing { $left } with { $right }…
compare-identical = { $left } and { $right } are identical
compare-binary-differ = { $left } and { $right } are binary files and differ
compare-files-identical = The files are identical
compare-changed-lines = { $count } changed lines
compare-same = same
compare-only-right = only on the right
compare-only-left = only on the left
compare-differs = differs
compare-folder = folder
compare-folders-same = The folders hold the same names, sizes and dates
compare-entries-differ = { $count } of { $total } entries differ

# The console.
console-lines-back = { $count } lines back
console-shell-exited = the shell exited with code { $code }

# The progress of an operation.
jobs-size-of = { $done } of { $total }
jobs-items = { $count } items
jobs-items-of = { $done } of { $total } items
jobs-items-per-second = { $count } items/s
jobs-left-under-a-second = less than a second left
jobs-left-seconds = { $count } s left
jobs-left-minutes = { $count } min left
jobs-left-hours = { $count } h left

# The preview pane.
preview-items-selected = { $count } items selected
preview-line-numbers = Line numbers
preview-word-wrap = Word wrap
preview-previous-page = Previous page
preview-next-page = Next page
preview-fit = Fit
preview-showing-first = Showing the first { $shown }
preview-showing-first-of = Showing the first { $shown } of { $total }
preview-part-lost = the task ended without the part
preview-frame-lost = the render task ended without a frame
preview-external-textures = external textures are not supported

# The names of an access control list's rights and entries.
properties-acl-full-control = Full control
properties-acl-modify = Modify
properties-acl-read-and-execute = Read and execute
properties-acl-audit = Audit
properties-acl-alarm = Alarm

# The search box in the title row.
search-hint = Search, or > for commands
search-no-command = No matching command
search-names-none = Nothing by that name here
search-names-none-in-the-index = Nothing by that name here or in the index
search-searching-the-index = Searching the index…
search-more-matches = More matches: keep typing

# The layouts.
menu-start-layout = { $name } (start layout)
shell-save-layout-as = Save layout as
shell-rename-layout = Rename layout { $name }

# The tooltips of the side panel.
panel-connected = connected
panel-not-connected = not connected
panel-free-of = { $free } free of { $total }

# The commands Rick handles itself, as the command search and the
# Keyboard shortcuts dialogue name them.
command-go-to-parent = Go to parent
command-go-to-root = Go to root
command-focus-path-bar = Focus the path bar
command-search-commands = Search commands
command-search-by-name = Search by name
command-invert-selection = Invert selection
command-toggle-focused = Toggle selection of the focused entry
command-context-menu = Open the context menu
command-play-pause = Play / pause media
command-clear-selection = Clear selection / close filter
command-inspect = Inspect
command-undo = Undo
command-redo = Redo
command-next-tab = Next tab
command-previous-tab = Previous tab
command-tab = Tab { $number }
command-move-tab-left = Move tab left
command-move-tab-right = Move tab right
command-split-right = Split right
command-split-down = Split down
command-focus-pane-left = Focus pane to the left
command-focus-pane-right = Focus pane to the right
command-focus-pane-above = Focus pane above
command-focus-pane-below = Focus pane below
command-toggle-hidden = Toggle hidden files
command-toggle-system = Toggle system files
command-toggle-extensions = Toggle file extensions
command-toggle-flatten = Toggle flatten subfolders
command-search-subdirectories = Search in subdirectories
command-view-list = List view
command-view-details = Details view
command-view-tree = Tree view
command-view-icons = Icons view
command-larger-icons = Larger icons
command-smaller-icons = Smaller icons
command-size-columns = Size columns to fit
command-sort-name = Sort by name
command-sort-size = Sort by size
command-sort-modified = Sort by modified
command-sort-type = Sort by type
command-group-name = Group by name
command-group-size = Group by size
command-group-created = Group by date created
command-group-modified = Group by date modified
command-group-type = Group by type
command-clear-grouping = Clear grouping
command-full-screen = Full screen
command-quit = Quit
command-cursor-up = Cursor up
command-cursor-left = Cursor one column left
command-cursor-right = Cursor one column right
command-cursor-down = Cursor down
command-cursor-page-up = Cursor page up
command-cursor-page-down = Cursor page down
command-cursor-first = Cursor to first
command-cursor-last = Cursor to last
command-extend-up = Extend selection up
command-extend-down = Extend selection down
command-extend-page-up = Extend selection a page up
command-extend-page-down = Extend selection a page down
command-extend-first = Extend selection to first
command-extend-last = Extend selection to last
# A saved layout in the command search.
palette-layout = Layout: { $name }

# Notices about layouts, the session and settings
notice-session-not-read = Session file not read: { $error }
notice-start-layout-not-read = Start layout { $name } not read: { $error }
notice-no-last-session = No last session: { $error }
notice-layout-failed = Layout { $name }: { $error }
notice-layout-name = "{ $name }" cannot name a layout
notice-layout-saved = Layout { $name } saved
notice-layout-not-saved = Layout { $name } not saved: { $error }
notice-layout-not-deleted = Layout { $name } not deleted: { $error }
notice-layout-not-renamed = Layout { $name } not renamed: { $error }
notice-ext-settings-not-saved = Settings of { $name } not saved: { $error }
ext-settings-no-such-choice = a choice the setting does not offer
notice-hash-format = Hash format: { $error }
notice-extension-refused = Extension { $name } refused: { $error }

# What became of a step, an action or a file operation
notice-undo-failed = Undo { $step }: { $error }
notice-redo-failed = Redo { $step }: { $error }
notice-no-action = No action { $action }
notice-drop-unanswered = Move or copy? The drop was not answered; nothing was done.
notice-copying = Copying { $name }; a copy cannot be undone
notice-copying-items = Copying { $count } items; a copy cannot be undone
notice-transfer-failed = Transfer: { $error }
notice-copy-failed = Copy failed: { $error }
notice-select-to-inspect = Select an entry to inspect
notice-not-changed = { $name } was not changed: { $error }
notice-entries-not-changed = { $count } entries were not changed; { $name }: { $error }
notice-folder-not-listed = Listing folder: { $error }
list-failed = { $location } could not be listed: { $error }

# Drives and connections
notice-not-mounted = { $path } is not mounted
notice-format-failed = Format { $name }: { $error }
notice-no-connections = No connections for provider { $provider }
notice-connection-name = A connection needs a name without slashes
notice-connection-gone = No { $provider } connection called { $name } to edit
notice-connection-exists = A { $provider } connection called { $name } exists already
notice-field-required = { $field } needs a value

# The names of jobs, and what they say while they run
job-ejecting-drive = Ejecting { $name }
job-add-connection = Add connection { $name }
job-remove-connection = Remove connection { $name }
job-calculate-size = Calculate size of { $name }
job-calculate-sizes = Calculate size of { $count } folders
job-search = Search { $text } in { $location }

# The note of a tab that could not open where it was
note-gone = { $path } no longer exists; opened { $folder }
note-gone-home = { $path } no longer exists; opened Home
note-not-available = { $provider } is not available; opened Home instead of { $path }

# Why a plugin was not installed or removed
plugins-not-a-package = { $path } is not a plugin package: { $error }
plugins-no-folder-name = { $path } names no plugin folder
plugins-not-in-the-folder = { $path } is not in the plugins folder

# What the jobs and the steps to undo are called. One line each: the tests
# of `ops` load the job- lines alone.
job-items = { $count } items
job-undo = Undo { $step }
job-copy = Copy { $what }
job-copy-to = Copy { $what } to { $folder }
job-move = Move { $what }
job-move-to = Move { $what } to { $folder }
job-duplicate = Duplicate { $what }
job-download = Download { $what } to { $folder }
job-rename = Rename { $name } to { $new }
job-new-file = New file { $name }
job-new-folder = New folder { $name }
job-trash = Move to trash { $what }
job-delete = Delete { $what }
job-link = Link { $what } into { $folder }
job-hash = Hash { $what }
job-pin = Pin { $what }
job-unpin = Unpin { $what }
job-mounted-at = Mounted { $name } at { $path }
job-change = Change { $changed } of { $what }
job-change-and = { $first } and { $second }
job-change-owner = owner
job-change-permissions = permissions
job-change-access-list = access list
job-collecting-entries = Collecting entries
job-need-administrator = { $count } entries need the administrator
job-another = another job

# Delete permanently: the question.
delete-permanently-question = Delete { $what }? This cannot be undone.

# Create link… and Paste as link.
link-create-title = Create link to { $what }
link-create = Create
link-create-in = Create the link in
link-kind = Kind of link

# Open with…
open-with-title = Open { $name } with
open-with-title-items = Open { $count } items with
open-with-application = Application
open-with-other = Another program…
open-with-system-default = System default
open-with-file-explorer = File Explorer
open-with-program = Program
open-with-program-hint = a program on the PATH or its full path, for "Another program"
open-with-no-program = name the program to open with
open-with-no-application = no such application
open-with-remember-folders = Remember for folders
open-with-remember-no-extension = Remember for files without an extension
open-with-remember-extension = Remember for .{ $extension } files

# Select by pattern…
select-pattern-title = Select by pattern
select-pattern-select = Select
select-pattern-pattern = Pattern
select-pattern-hint = *.txt or ^report.*\.pdf$
select-pattern-kind = Pattern kind
select-pattern-glob = Glob (* and ?)
select-pattern-regex = Regular expression
select-pattern-mode = Selection
select-pattern-replace = Replace the selection
select-pattern-add = Add to the selection

# The sections of the side panel.
panel-section-machine = This machine
panel-section-network = Network
panel-section-cloud = Cloud

# The places Rick starts with and its own locations.
place-home = Home
place-documents = Documents
place-pictures = Pictures
place-music = Music
place-video = Video
place-downloads = Downloads
place-desktop = Desktop
place-favorites = Favorites
place-recent = Recent
place-trash = Trash
place-machine = This Machine

# What an error says (crate ext, module said).
error-not-found = not found
error-permission-denied = permission denied
error-cancelled = cancelled
error-already-exists = the name is taken already
error-directory-not-empty = the folder is not empty
error-not-a-directory = not a folder
error-is-a-directory = this is a folder, not a file
error-busy = it is in use
error-no-space = no space is left on the drive
error-quota = your quota is used up
error-read-only = the file system is read-only
error-file-too-large = the file is too large for the file system
error-invalid-name = the file system does not allow this name
error-crosses-devices = source and target are on different drives
error-program-runs = the program is running
error-connection-refused = the connection was refused
error-connection-lost = the connection was lost
error-not-connected = there is no connection
error-timed-out = no answer in time
error-unreachable = the network or the computer cannot be reached
error-unexpected-end = the data ends too early
error-out-of-memory = not enough memory
below-clipboard-unreachable = no clipboard is reachable from this session
below-clipboard-kept = another program keeps the clipboard
below-clipboard-silent = the program that owns the clipboard does not answer
below-clipboard-elsewhere = the clipboard names files that are not on this machine
below-clipboard-too-much = the clipboard holds more than Rick reads
below-clipboard-list-unreadable = the clipboard's file list is not readable
below-clipboard-refused = the pasteboard did not take the files
below-no-keychain = no keychain is reachable on this system
below-share-no-backend = the system cannot connect to this kind of share; it takes GVfs with its network backends (the package gvfs-backends, or gvfs-smb and gvfs-nfs)
below-share-no-fuse = the system is connected to the share and shows no folder for it; that takes the FUSE part of GVfs (the package gvfs-fuse)
below-share-no-gio = `gio` was not found, and Rick connects to network shares through nothing else; it comes with GLib (the package libglib2.0-bin or glib2)
below-share-not-ours = this share was not connected by the desktop; the administrator mounted it
below-share-in-use = files on the share are in use
below-share-user-name = the host asks for a user name; give one with the address
below-share-host-silent = the host did not answer in time
below-share-no-support = this system does not connect to network shares
below-share-no-disconnect = this share cannot be disconnected here
below-share-not-connected = the system could not connect to the share
below-share-no-folder = the system connected to the share and named no folder for it
below-share-no-client = Windows reaches this address through no network client of its own; it takes smb:// on the usual port, dav:// and davs://
below-share-no-answer = Windows gave no answer about the share
below-not-a-share = the volume is no network share
below-no-udisksctl = udisks is not installed: `udisksctl` was not found, and Rick mounts through nothing else
below-no-udisks = udisks is not installed, and Rick mounts drives through nothing else (the package udisks2)
below-udisks-silent = udisks did not answer in time
below-mounts-itself = this system mounts drives by itself
below-image-linux = Linux mounts ISO and raw disk images only
below-image-macos = macOS mounts DMG, ISO and raw disk images only
below-image-windows = Windows mounts ISO, VHD and VHDX images only
below-image-no-mount-point = udisksctl mount did not name a mount point
below-image-no-file-system = hdiutil attach mounted no file system of the image
below-image-no-letter = Mount-DiskImage gave the image no drive letter
below-no-drive-letter = the volume has no drive letter
below-no-disk-utility = no disk utility is installed
below-not-removable = only removable media can be ejected
below-trash-root = cannot trash a filesystem root
below-trash-taken = original path is taken
below-trash-no-location = the trash did not report the new location
below-trash-not-recycled = the shell did not recycle the item
below-trash-no-bin = the volume has no Recycle Bin
below-no-terminal = no terminal emulator found; set $TERMINAL
below-terminal-unnamed = no terminal emulator named
below-no-application = no application named
below-no-editor-for-type = no application is registered for the file's type or for plain text
below-no-editor = no text editor is registered
below-desktop-file-incomplete = the desktop file has no name or Exec line
below-exec-empty = the Exec line is empty
below-no-process = no process started
below-no-get-info = Finder refused to show the Get Info window
below-no-background = the background of this desktop cannot be set
below-no-pkexec = pkexec is not installed; running a command as the administrator needs polkit
below-no-helper = the privileged helper rick-perms is not installed beside the binary
below-acl-linux = this file system has POSIX or `NFSv4` ACLs, not this kind
below-acl-macos = this file system has macOS ACLs, not this kind
below-acl-windows = this file system has NTFS permissions, not this kind
below-no-dock = this desktop has no dock Rick knows how to pin to
below-dock-needs-launcher = the dock favourite needs the app launcher entry, which is not set up
below-no-task-manager = Plasma's panels have no task manager
below-no-gsettings-key = gsettings does not have this key
below-default-needs-launcher = the default file manager needs the app launcher entry, which is not set up
below-not-for-all-users = setting Rick up for all users is not available yet
below-needs-installer = the install location is set up by the installer plugin
below-no-integration = this platform has no integration items yet
below-no-provider = no provider mounted for this location
below-special-file = cannot copy a special file
below-same-file = the source and the target are the same file
below-same-item = the source and the target are the same
below-into-itself = the target lies in the folder itself
below-replaces-its-folder = the source lies in the folder it would replace
below-changed-while-moved = something was added or changed while it was moved
below-copy-gone = its copy was removed before the move was done
below-disk-lost = the disk lost something meanwhile
below-still-written = the file is still being written
below-gio-status = gio could not connect ({ $status })
below-not-ricks = { $what } exists and was not written by Rick
below-helper-failed = the privileged helper failed ({ $status }): { $what }
below-exited = { $what } exited with { $status }

# Before a plugin of others is loaded (specs/system-integration.md §9).
plugin-trust-title = Allow the plugin { $name }?
plugin-trust-changed = This is not the plugin you allowed or installed before: its files have changed.
plugin-trust-text = It is in your plugins folder and did not come from the plugin list. A plugin runs as a part of Rick and can do everything you can. Allow it only if you know where it comes from.
plugin-trust-listed = It was installed from the plugin list, but Rick does not know its folder to be as it was installed. A plugin runs as a part of Rick and can do everything you can. Allow it only if you know what happened to it, or remove it and install it again.
plugin-trust-version = Version: { $version }
plugin-trust-file = File: { $file }
plugin-trust-hash = SHA-256: { $hash }
plugin-trust-uses = Uses: { $uses }
plugin-trust-remove = Remove
plugin-trust-allow = Allow
plugin-trust-not-now = Not now
plugin-interface-note = The plugin interface may still change: a later Rick may need this plugin to be built again.
plugin-permissions-note = Declared by the plugin — Rick cannot enforce this for native plugins.
plugin-permission-none = nothing declared
plugin-permission-network = network
plugin-permission-filesystem = files
plugin-permission-credentials = passwords and keys
plugin-permission-programs = other programs
