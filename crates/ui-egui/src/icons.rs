//! Every glyph the shell draws, from the Phosphor icon set through
//! `egui-phosphor`. No Unicode symbol character is used as an icon anywhere,
//! so no glyph can fall back to a box; the test below renders them all.

use egui_phosphor::regular as ph;
use types::{Entry, EntryKind};

/// Back.
pub const BACK: &str = ph::ARROW_LEFT;
/// Forward.
pub const FORWARD: &str = ph::ARROW_RIGHT;
/// Parent directory.
pub const UP: &str = ph::ARROW_UP;
/// Refresh.
pub const REFRESH: &str = ph::ARROW_CLOCKWISE;
/// Copy.
pub const COPY: &str = ph::COPY;
/// A check that passed.
pub const CHECK_PASSED: &str = ph::CHECK_CIRCLE;
/// A check that failed.
pub const CHECK_FAILED: &str = ph::X_CIRCLE;
/// A check that was not run.
pub const CHECK_NOT_RUN: &str = ph::MINUS_CIRCLE;
/// What stopped a dialogue from saving.
pub const SAVE_REFUSED: &str = ph::WARNING_CIRCLE;
/// Close.
pub const CLOSE: &str = ph::X;
/// New tab.
pub const PLUS: &str = ph::PLUS;
/// The burger menu.
pub const MENU: &str = ph::LIST;
/// The search box.
pub const SEARCH: &str = ph::MAGNIFYING_GLASS;
/// Undo; the reset button of a changed shortcut.
pub const UNDO: &str = ph::ARROW_U_UP_LEFT;
/// Redo.
pub const REDO: &str = ph::ARROW_U_UP_RIGHT;
/// Hidden files shown.
pub const HIDDEN_SHOWN: &str = ph::EYE;
/// Hidden files hidden.
pub const HIDDEN_HIDDEN: &str = ph::EYE_SLASH;
/// The side panel.
pub const SIDE_PANEL: &str = ph::SIDEBAR_SIMPLE;
/// The Preview tab and its toggle.
pub const PREVIEW: &str = ph::IMAGE;
/// Window: minimise.
pub const MINIMISE: &str = ph::MINUS;
/// Window: maximise.
pub const MAXIMISE: &str = ph::SQUARE;
/// Window: restore.
pub const RESTORE: &str = ph::CORNERS_OUT;
/// Collapsed breadcrumb ancestors.
pub const COLLAPSED: &str = ph::CARET_DOUBLE_LEFT;
/// Between breadcrumb segments.
pub const SEGMENT: &str = ph::CARET_RIGHT;
/// Dropdown marker.
pub const DROPDOWN: &str = ph::CARET_DOWN;
/// Sorted ascending.
pub const SORT_ASC: &str = ph::SORT_ASCENDING;
/// Sorted descending.
pub const SORT_DESC: &str = ph::SORT_DESCENDING;
/// The List view.
pub const VIEW_LIST: &str = ph::LIST;
/// The Details view.
pub const VIEW_DETAILS: &str = ph::LIST_DASHES;
/// The Tree view.
pub const VIEW_TREE: &str = ph::TREE_STRUCTURE;
/// The Icons view.
pub const VIEW_ICONS: &str = ph::SQUARES_FOUR;
/// The view options button.
pub const VIEW_OPTIONS: &str = ph::SLIDERS_HORIZONTAL;
/// A pane's grab handle.
pub const HANDLE: &str = ph::DOTS_SIX_VERTICAL;
/// The three icon sizes of the view options menu.
pub const ICONS_SMALL: &str = ph::DOTS_NINE;
/// See [`ICONS_SMALL`].
pub const ICONS_MEDIUM: &str = ph::SQUARES_FOUR;
/// See [`ICONS_SMALL`].
pub const ICONS_LARGE: &str = ph::SQUARE;
/// Home.
pub const HOME: &str = ph::HOUSE;
/// Pinned.
pub const PIN: &str = ph::PUSH_PIN;
/// Unpin.
pub const UNPIN: &str = ph::PUSH_PIN_SLASH;
/// Recent.
pub const RECENT: &str = ph::CLOCK_COUNTER_CLOCKWISE;
/// The time slider under the toolbar and its view options entry.
pub const TIMELINE: &str = ph::CLOCK_COUNTER_CLOCKWISE;
/// *Connect…* in the side panel: a new connection.
pub const CONNECT: &str = ph::PLUG;
/// Network.
pub const NETWORK: &str = ph::NETWORK;
/// Trash.
pub const TRASH: &str = ph::TRASH;
/// A folder.
pub const FOLDER: &str = ph::FOLDER;
/// A plain file: the footer's file count, the portal burst's flyers.
pub const FILE: &str = ph::FILE;
/// A location on a provider that is not the local disk.
pub const PROVIDER: &str = ph::HARD_DRIVES;
/// An archive browsed as a location.
pub const ARCHIVE: &str = ph::FILE_ARCHIVE;
/// A link.
pub const LINK: &str = ph::LINK_SIMPLE;
/// Done.
pub const DONE: &str = ph::CHECK;
/// Failed.
pub const FAILED: &str = ph::WARNING;
/// A collapsed tree node.
pub const TREE_CLOSED: &str = ph::CARET_RIGHT;
/// An expanded tree node.
pub const TREE_OPEN: &str = ph::CARET_DOWN;
/// The operations drawer's caret while it is collapsed.
pub const CARET_UP: &str = ph::CARET_UP;
/// The context menu's entries (SPEC.md *Context menu*).
pub const CUT: &str = ph::SCISSORS;
pub const PASTE: &str = ph::CLIPBOARD;
pub const RENAME: &str = ph::PENCIL_SIMPLE;
pub const HASH: &str = ph::HASH;
pub const INSTALL: &str = ph::DOWNLOAD_SIMPLE;
pub const DUPLICATE: &str = ph::COPY_SIMPLE;
pub const SELECT_ALL: &str = ph::SELECTION_ALL;
pub const SELECT_PATTERN: &str = ph::SELECTION;
/// *Format…* of a drive.
pub const FORMAT: &str = ph::ERASER;
pub const COPY_AS: &str = ph::CLIPBOARD_TEXT;
pub const COPY_NAME: &str = ph::TEXT_T;
/// *Open in new tab*.
pub const TAB: &str = ph::TABS;
/// *Close other tabs*, *Close tabs to the left*, *Close tabs to the right*
/// and *Close all tabs*, in the menu of a workspace tab.
pub const CLOSE_OTHERS: &str = ph::ARROWS_IN_LINE_HORIZONTAL;
pub const CLOSE_LEFT: &str = ph::ARROW_LINE_LEFT;
pub const CLOSE_RIGHT: &str = ph::ARROW_LINE_RIGHT;
pub const CLOSE_ALL: &str = ph::X_SQUARE;
pub const NEW_FILE: &str = ph::FILE_PLUS;
pub const NEW_FOLDER: &str = ph::FOLDER_PLUS;
pub const REVEAL: &str = ph::ARROW_SQUARE_OUT;
pub const MOUNT: &str = ph::HARD_DRIVES;
pub const OPEN_WITH: &str = ph::APP_WINDOW;
/// The application menu's entries (SPEC.md *Menu*).
pub const NEW_WINDOW: &str = ph::APP_WINDOW;
pub const LAYOUTS: &str = ph::LAYOUT;
/// The entries of a saved layout, and *Save layout as…*.
pub const LAYOUT_SWITCH: &str = ph::SWAP;
pub const LAYOUT_START: &str = ph::FLAG;
pub const LAYOUT_SAVE: &str = ph::FLOPPY_DISK;
pub const SETTINGS: &str = ph::SLIDERS;
pub const SHORTCUTS: &str = ph::KEYBOARD;
/// An open folder, for the expanded folder tree node.
pub const FOLDER_OPEN: &str = ph::FOLDER_OPEN;
/// Pause a job.
pub const PAUSE: &str = ph::PAUSE;
/// Resume a job.
pub const PLAY: &str = ph::PLAY;
/// The footer's include-subfolders toggle (SPEC.md *Footer*).
pub const SUBTREE: &str = ph::TREE_STRUCTURE;
/// The toggle beside it, for the text inside the files.
pub const CONTENTS: &str = ph::FILE_TEXT;
/// Removable media.
pub const USB: &str = ph::USB;
/// An internal disk.
pub const DISK: &str = ph::HARD_DRIVE;
/// An optical disc.
pub const DISC: &str = ph::DISC;
/// An encrypted entry of an archive listing.
pub const LOCK: &str = ph::LOCK;
/// The rendered view of markup, as opposed to its source.
pub const RENDERED: &str = ph::ARTICLE;
/// The media transport's volume.
pub const VOLUME: &str = ph::SPEAKER_HIGH;
/// The side panel's tree follows the focused pane.
pub const LINKED: &str = ph::LINK_SIMPLE;
/// A console tab.
pub const TERMINAL: &str = ph::TERMINAL_WINDOW;
/// A compare tab, and the arrow between the two folders compared.
pub const COMPARE: &str = ph::ARROWS_LEFT_RIGHT;
/// The Browse… button of a folder field.
pub const BROWSE: &str = ph::FOLDER_OPEN;
/// The side panel's tree is unlinked.
pub const UNLINKED: &str = ph::LINK_SIMPLE_BREAK;
/// Open containing folder.
pub const CONTAINING: &str = ph::ARROW_SQUARE_OUT;
/// Restore from the trash.
pub const UNTRASH: &str = ph::ARROW_COUNTER_CLOCKWISE;
/// Favorites.
pub const STAR: &str = ph::STAR;
/// This Machine.
pub const MACHINE: &str = ph::DESKTOP_TOWER;
/// Cloud.
pub const CLOUD: &str = ph::CLOUD;
/// Eject removable media.
pub const EJECT: &str = ph::EJECT;
/// A drop the panel refuses.
pub const REFUSED: &str = ph::PROHIBIT;
/// The General page of the settings.
pub const GEAR: &str = ph::GEAR;
/// The Behaviour page of the settings.
pub const BEHAVIOUR: &str = ph::CURSOR_CLICK;
/// A plugin without an icon of its own, in the settings' category list.
pub const PLUGIN: &str = ph::PUZZLE_PIECE;
/// A PDF plugin.
pub const FILE_PDF: &str = ph::FILE_PDF;
/// An office-documents plugin.
pub const FILE_DOC: &str = ph::FILE_DOC;
/// A spreadsheet plugin.
pub const FILE_XLS: &str = ph::FILE_XLS;
/// A 3D-models plugin.
pub const CUBE: &str = ph::CUBE;
/// Edit a place.
pub const EDIT: &str = ph::PENCIL_SIMPLE;
/// Add a connection or an account.
pub const ADD: &str = ph::PLUS_CIRCLE;
/// A job waiting for its volume.
pub const WAITING: &str = ph::HOURGLASS;

/// Line numbers in a text preview.
pub const LINE_NUMBERS: &str = ph::LIST_NUMBERS;
/// Word wrap in a text preview.
pub const WRAP: &str = ph::ARROW_U_DOWN_LEFT;
/// Pretty print structured text.
pub const PRETTY_PRINT: &str = ph::BRACKETS_CURLY;
/// Fit a raster to the pane.
pub const FIT: &str = ph::ARROWS_IN;
/// A raster at actual pixels.
pub const ACTUAL_SIZE: &str = ph::FRAME_CORNERS;
/// The File info badge.
pub const INFO: &str = ph::INFO;
/// Group by.
pub const GROUP: &str = ph::ROWS;
/// Calculate size.
pub const CALCULATE: &str = ph::CALCULATOR;
/// *Update available* in the application menu.
pub const UPDATE: &str = ph::ARROW_CIRCLE_UP;
/// The licence row of the About dialog.
pub const DOCUMENT: &str = ph::FILE_TEXT;
/// The source-code row of the About dialog.
pub const CODE: &str = ph::CODE;
/// The app launcher entry among the integration items.
pub const DESKTOP: &str = ph::DESKTOP;
/// *Set as desktop background*, in the context menu and the preview
/// pane's toolbar.
pub const MONITOR: &str = ph::MONITOR;
/// The EXIF badge.
pub const CAMERA: &str = ph::CAMERA;
/// The Git badge.
pub const BRANCH: &str = ph::GIT_BRANCH;
/// The media stream badge.
pub const FILM: &str = ph::FILM_STRIP;
/// A tag list badge.
pub const TAG: &str = ph::TAG;
/// Letter case.
pub const TEXT_CASE: &str = ph::TEXT_AA;
/// Rotate.
pub const ROTATE: &str = ph::ARROWS_CLOCKWISE;
/// Zoom in.
pub const ZOOM_IN: &str = ph::MAGNIFYING_GLASS_PLUS;
/// Zoom out.
pub const ZOOM_OUT: &str = ph::MAGNIFYING_GLASS_MINUS;
/// A wrapped line's continuation mark in the gutter.
pub const CONTINUATION: &str = ph::ARROW_ELBOW_DOWN_RIGHT;

/// The Phosphor icons a place can be given, by name, as the Edit… dialogue
/// offers them: the folder kinds first, then what people keep one click
/// away. The name is what `places.toml` stores.
pub const PICKABLE: &[(&str, &str)] = &[
    ("FOLDER", ph::FOLDER),
    ("FOLDER_OPEN", ph::FOLDER_OPEN),
    ("FOLDER_STAR", ph::FOLDER_STAR),
    ("HOUSE", ph::HOUSE),
    ("DESKTOP", ph::DESKTOP),
    ("FILE_TEXT", ph::FILE_TEXT),
    ("FILES", ph::FILES),
    ("IMAGE", ph::IMAGE),
    ("CAMERA", ph::CAMERA),
    ("MUSIC_NOTES", ph::MUSIC_NOTES),
    ("FILM_STRIP", ph::FILM_STRIP),
    ("VIDEO_CAMERA", ph::VIDEO_CAMERA),
    ("DOWNLOAD_SIMPLE", ph::DOWNLOAD_SIMPLE),
    ("STAR", ph::STAR),
    ("HEART", ph::HEART),
    ("BOOKMARK", ph::BOOKMARK),
    ("FLAG", ph::FLAG),
    ("CLOCK_COUNTER_CLOCKWISE", ph::CLOCK_COUNTER_CLOCKWISE),
    ("TRASH", ph::TRASH),
    ("BRIEFCASE", ph::BRIEFCASE),
    ("CODE", ph::CODE),
    ("TERMINAL", ph::TERMINAL),
    ("BOOK", ph::BOOK),
    ("GRADUATION_CAP", ph::GRADUATION_CAP),
    ("PALETTE", ph::PALETTE),
    ("GAME_CONTROLLER", ph::GAME_CONTROLLER),
    ("ARCHIVE", ph::ARCHIVE),
    ("GEAR", ph::GEAR),
    ("WRENCH", ph::WRENCH),
    ("ROCKET", ph::ROCKET),
    ("LIGHTBULB", ph::LIGHTBULB),
    ("SHOPPING_CART", ph::SHOPPING_CART),
    ("GLOBE", ph::GLOBE),
    ("CLOUD", ph::CLOUD),
    ("NETWORK", ph::NETWORK),
    ("DESKTOP_TOWER", ph::DESKTOP_TOWER),
    ("HARD_DRIVE", ph::HARD_DRIVE),
    ("HARD_DRIVES", ph::HARD_DRIVES),
    ("USB", ph::USB),
    ("DISC", ph::DISC),
];

/// What the icon `name` of [`PICKABLE`] is called in the language in use,
/// from the message `icon-<name>`: `icon-folder-open`.
#[must_use]
pub fn spoken(name: &str) -> String {
    let key = format!("icon-{}", name.to_ascii_lowercase().replace('_', "-"));
    ext::t!(&key)
}

/// The glyph of a Phosphor icon name from [`PICKABLE`]; the folder for a
/// name that is not in the list.
#[must_use]
pub fn named(name: &str) -> &'static str {
    PICKABLE
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(FOLDER, |(_, glyph)| glyph)
}

/// The glyph for an extension's icon name.
#[must_use]
pub fn for_icon(icon: ext::Icon) -> &'static str {
    match icon {
        ext::Icon::Info => INFO,
        ext::Icon::Camera => CAMERA,
        ext::Icon::Branch => BRANCH,
        ext::Icon::Film => FILM,
        ext::Icon::PrettyPrint => PRETTY_PRINT,
        ext::Icon::TextCase => TEXT_CASE,
        ext::Icon::LineNumbers => LINE_NUMBERS,
        ext::Icon::Wrap => WRAP,
        ext::Icon::Fit => FIT,
        ext::Icon::ActualSize => ACTUAL_SIZE,
        ext::Icon::Previous => BACK,
        ext::Icon::Next => FORWARD,
        ext::Icon::Rotate => ROTATE,
        ext::Icon::ZoomIn => ZOOM_IN,
        ext::Icon::ZoomOut => ZOOM_OUT,
        ext::Icon::Rendered => RENDERED,
        // `Tag`, and whatever later versions add.
        _ => TAG,
    }
}

/// The font family of the Phosphor fill weight; `fonts::install` registers
/// it beside the regular weight.
pub const FILL_FAMILY: &str = "phosphor-fill";

/// The file-type icon of an entry: by kind, then by extension.
#[must_use]
pub fn for_entry(entry: &Entry) -> &'static str {
    match entry.kind {
        EntryKind::Dir => FOLDER,
        EntryKind::Symlink { .. } => LINK,
        _ => by_extension(&entry.name),
    }
}

/// How the icon `glyph` of an entry that is content is drawn at `size`
/// (specs/gui-look.md *Icons*): a folder filled and in `accent/usage`,
/// wherever it stands, and everything else as an outline in `other`.
#[must_use]
pub fn content(
    glyph: &str,
    size: f32,
    scheme: &crate::theme::Scheme,
    other: egui::Color32,
) -> (egui::FontId, egui::Color32) {
    if glyph == FOLDER {
        let filled = egui::FontFamily::Name(FILL_FAMILY.into());
        (egui::FontId::new(size, filled), scheme.accent_usage)
    } else {
        (egui::FontId::proportional(size), other)
    }
}

/// The icon for a file name's extension.
#[must_use]
pub fn by_extension(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map_or_default(|(_, e)| e.to_ascii_lowercase());
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "heic"
        | "avif" => ph::FILE_IMAGE,
        "svg" => ph::FILE_SVG,
        "pdf" => ph::FILE_PDF,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "tgz" => ph::FILE_ZIP,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => ph::FILE_VIDEO,
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "m4a" | "aac" | "opus" => ph::FILE_AUDIO,
        "txt" | "log" | "rtf" => ph::FILE_TEXT,
        "md" | "markdown" => ph::MARKDOWN_LOGO,
        "csv" | "tsv" => ph::FILE_CSV,
        "rs" => ph::FILE_RS,
        "ts" | "tsx" => ph::FILE_TS,
        "js" | "jsx" | "mjs" => ph::FILE_JS,
        "py" => ph::FILE_PY,
        "html" | "htm" => ph::FILE_HTML,
        "css" | "scss" => ph::FILE_CSS,
        "c" | "h" => ph::FILE_C,
        "cpp" | "cc" | "hpp" => ph::FILE_CPP,
        "sql" => ph::FILE_SQL,
        "doc" | "docx" | "odt" => ph::FILE_DOC,
        "xls" | "xlsx" | "xlsm" | "ods" => ph::FILE_XLS,
        "ppt" | "pptx" | "odp" => ph::FILE_PPT,
        "json" | "yaml" | "yml" | "toml" | "xml" | "java" | "go" | "rb" | "sh" | "cs" | "swift"
        | "kt" | "php" | "lua" | "vb" | "fs" => ph::FILE_CODE,
        _ => ph::FILE,
    }
}

/// Whether `extension`, in small letters, is that of a programming or data
/// language, going by the icon it is drawn with.
pub(crate) fn is_code(extension: &str) -> bool {
    [
        ph::FILE_RS,
        ph::FILE_TS,
        ph::FILE_JS,
        ph::FILE_PY,
        ph::FILE_HTML,
        ph::FILE_CSS,
        ph::FILE_C,
        ph::FILE_CPP,
        ph::FILE_SQL,
        ph::FILE_CODE,
    ]
    .contains(&by_extension(&format!("x.{extension}")))
}

/// The kinds of file in the *File types* submenu, beside [`FOLDER`],
/// [`OPEN_WITH`] and [`FILE`].
pub const KIND_IMAGE: &str = ph::FILE_IMAGE;
pub const KIND_TEXT: &str = ph::FILE_TEXT;
pub const KIND_AUDIO: &str = ph::FILE_AUDIO;
pub const KIND_VIDEO: &str = ph::FILE_VIDEO;
pub const KIND_ARCHIVE: &str = ph::FILE_ZIP;
pub const KIND_CODE: &str = ph::FILE_CODE;
/// The *File types* entry of the view options.
pub const FILE_TYPES: &str = ph::FUNNEL;

/// The Selection category of the Keyboard shortcuts dialogue.
pub const LIST_CHECKS: &str = ph::LIST_CHECKS;
/// The Panes & tabs category of the Keyboard shortcuts dialogue.
pub const COLUMNS: &str = ph::COLUMNS;

/// The icons a plugin can name beside those of [`PICKABLE`], by the names
/// the Phosphor set gives them: the kinds of file and the tools.
const DECLARABLE: &[(&str, &str)] = &[
    ("ARROWS_LEFT_RIGHT", ph::ARROWS_LEFT_RIGHT),
    ("CUBE", ph::CUBE),
    ("FILE_ARCHIVE", ph::FILE_ARCHIVE),
    ("FILE_DOC", ph::FILE_DOC),
    ("FILE_XLS", ph::FILE_XLS),
    ("FILE_PDF", ph::FILE_PDF),
    ("GIT_BRANCH", ph::GIT_BRANCH),
    ("HASH", ph::HASH),
    ("MAGNIFYING_GLASS", ph::MAGNIFYING_GLASS),
    ("PENCIL_SIMPLE", ph::PENCIL_SIMPLE),
    ("PLAY", ph::PLAY),
    ("PUZZLE_PIECE", ph::PUZZLE_PIECE),
    ("TERMINAL_WINDOW", ph::TERMINAL_WINDOW),
    ("TEXT_AA", ph::TEXT_AA),
    ("WARNING", ph::WARNING),
];

/// A plugin's icon, by the name its manifest declares: the glyph beside
/// the plugin's name in the settings' category list, in the Keyboard
/// shortcuts dialogue and in the Extensions dialogue. A dialogue's header
/// names its glyph the same way. A plugin that names
/// none, or one this Rick does not know, gets the puzzle piece.
#[must_use]
pub fn declared(name: &str) -> &'static str {
    PICKABLE
        .iter()
        .chain(DECLARABLE)
        .find(|(known, _)| *known == name)
        .map_or(PLUGIN, |(_, glyph)| glyph)
}

/// The icon a menu entry or a submenu declares, by the same names; `None`
/// for one that names none, whose slot stays empty.
#[must_use]
pub fn in_menu(name: &str) -> Option<&'static str> {
    (!name.is_empty()).then(|| declared(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_a_place_can_have_is_named() {
        if !crate::german("icons::tests::every_icon_a_place_can_have_is_named") {
            return;
        }
        for (name, _) in PICKABLE {
            assert!(!spoken(name).starts_with("icon-"), "{name}");
        }
        assert_eq!(spoken("FOLDER_OPEN"), "Offener Ordner");
    }

    /// Every icon the shell uses, so the coverage test draws them all.
    const ALL: &[&str] = &[
        BACK,
        FORWARD,
        UP,
        REFRESH,
        COPY,
        CLOSE,
        PLUS,
        MENU,
        UPDATE,
        SEARCH,
        UNDO,
        REDO,
        HIDDEN_SHOWN,
        HIDDEN_HIDDEN,
        SIDE_PANEL,
        PREVIEW,
        MINIMISE,
        MAXIMISE,
        RESTORE,
        COLLAPSED,
        SEGMENT,
        DROPDOWN,
        SORT_ASC,
        SORT_DESC,
        VIEW_LIST,
        VIEW_DETAILS,
        VIEW_TREE,
        VIEW_ICONS,
        HOME,
        PIN,
        UNPIN,
        RECENT,
        NETWORK,
        TRASH,
        FOLDER,
        PROVIDER,
        LINK,
        LINE_NUMBERS,
        WRAP,
        PRETTY_PRINT,
        FIT,
        ACTUAL_SIZE,
        INFO,
        DESKTOP,
        CAMERA,
        BRANCH,
        FILM,
        TAG,
        TEXT_CASE,
        ROTATE,
        ZOOM_IN,
        ZOOM_OUT,
        CONTINUATION,
        DONE,
        FAILED,
        TREE_CLOSED,
        TREE_OPEN,
        CARET_UP,
        CUT,
        PASTE,
        RENAME,
        HASH,
        INSTALL,
        DUPLICATE,
        SELECT_ALL,
        SELECT_PATTERN,
        COPY_AS,
        FORMAT,
        COPY_NAME,
        TAB,
        CLOSE_OTHERS,
        CLOSE_LEFT,
        CLOSE_RIGHT,
        CLOSE_ALL,
        KIND_IMAGE,
        KIND_TEXT,
        KIND_AUDIO,
        KIND_VIDEO,
        KIND_ARCHIVE,
        KIND_CODE,
        FILE_TYPES,
        NEW_FILE,
        NEW_FOLDER,
        REVEAL,
        MOUNT,
        OPEN_WITH,
        NEW_WINDOW,
        LAYOUTS,
        LAYOUT_SWITCH,
        LAYOUT_START,
        LAYOUT_SAVE,
        SETTINGS,
        SHORTCUTS,
        FOLDER_OPEN,
        PAUSE,
        PLAY,
        LOCK,
        RENDERED,
        VOLUME,
        SUBTREE,
        CONTENTS,
        USB,
        DISK,
        DISC,
        LINKED,
        UNLINKED,
        CONTAINING,
        UNTRASH,
        STAR,
        MACHINE,
        CLOUD,
        EJECT,
        REFUSED,
        EDIT,
        ADD,
        WAITING,
        GEAR,
        PLUGIN,
        CONNECT,
        FILE_PDF,
        FILE_DOC,
        FILE_XLS,
        CUBE,
        LIST_CHECKS,
        COLUMNS,
    ];

    #[test]
    fn the_installed_fonts_have_every_icon_the_shell_uses() {
        // kittest fails a frame that renders a missing glyph.
        let text: String = ALL
            .iter()
            .copied()
            .chain(PICKABLE.iter().chain(DECLARABLE).map(|(_, glyph)| *glyph))
            .chain(
                ["a.png", "b.pdf", "c.zip", "d.rs", "e.unknownext", "f"]
                    .iter()
                    .map(|n| by_extension(n)),
            )
            .collect();
        assert_eq!(named("STAR"), STAR);
        assert_eq!(named("nope"), FOLDER);
        assert_eq!(declared("GIT_BRANCH"), BRANCH);
        assert_eq!(declared("CLOUD"), CLOUD);
        assert_eq!(declared("CODE"), CODE);
        assert_eq!(declared("HASH"), HASH);
        assert_eq!(declared("WARNING"), FAILED);
        assert_eq!(declared("nope"), PLUGIN);
        assert_eq!(declared(""), PLUGIN);
        let mut harness = egui_kittest::Harness::new_ui(|ui| {
            ui.label(&text);
        });
        crate::fonts::install(&harness.ctx, platform::Fonts::default());
        harness.run();
    }

    #[test]
    fn file_type_icons_follow_kind_then_extension() {
        assert_eq!(by_extension("photo.JPG"), ph::FILE_IMAGE);
        assert_eq!(by_extension("paper.pdf"), ph::FILE_PDF);
        assert_eq!(by_extension("Makefile"), ph::FILE);
        assert_eq!(by_extension("notes.txt"), ph::FILE_TEXT);
    }
}
