//! The integration tests of the workspace, as one test binary.
//!
//! Each file beside this one is a module of it. One binary instead of one
//! per file: one link instead of sixty-five, and the tests of all files run
//! side by side on the machine's cores, where the binaries ran one after
//! another. A new test file is added here as a module; cargo does not pick
//! it up by itself (`autotests = false` in `Cargo.toml`).
//!
//! One file's tests are run with its module's name as the filter:
//! `cargo test -p tests --test main -- listing::`.
//!
//! The tests share a process, and with it what the application has once
//! per process. Two cases so far. A test that changes such a thing for
//! everybody, the interface language, or reads one that others change, the
//! Tracker connector's attention report, runs in a process of its own
//! (`tests::alone`). Tests that need the same such thing for themselves,
//! LibreOffice, take turns (`#[serial_test::serial(key)]`, one key per thing); a turn keeps them
//! apart from each other only, not from the tests without the attribute.

mod about;
mod actions;
mod address_bar;
mod app;
mod app_menu;
mod available;
mod boundary;
mod boundary_cloud;
mod boundary_commands;
mod boundary_costs;
mod boundary_installer;
mod boundary_parts;
mod boundary_previews;
mod boundary_providers;
mod boundary_ssh;
mod boundary_zfs;
mod check_plugins;
mod chrome;
mod clipboard_chords;
mod closeout;
mod cloud;
mod copy;
mod copy_buttons;
mod desktop_background;
mod desktop_entry;
mod dnd;
mod extensions;
mod file_list;
mod fixture;
mod footer;
mod form_clipboard;
mod git;
mod grouping;
mod hash;
mod install_dialog;
mod installer;
mod integration;
mod integration_dialog;
mod integration_linux;
mod integration_settings;
mod jobs;
mod kept;
mod late;
mod launching;
mod list_input;
mod list_view;
mod listing;
mod locales;
mod media_folders;
mod menus;
mod mount_linux;
mod narrow_panes;
mod omarchy_theme;
mod opening;
mod other_scripts;
mod panel_look;
mod panes;
mod paste_conflict;
mod permissions;
mod plugins;
mod preview;
mod preview_3d;
mod preview_data;
mod preview_ebook;
mod preview_font;
mod preview_heic;
mod preview_icons;
mod preview_mail;
mod preview_notebook;
mod preview_pane;
mod preview_parts;
mod preview_psd;
mod preview_raw;
mod preview_sheet;
mod previewers;
mod properties;
mod providers;
mod readme;
mod real_chords;
mod registry;
mod release_verify;
mod remote_cap;
mod remote_providers;
mod removed_media;
mod replace;
mod screenshots;
mod search;
mod session;
mod settings_window;
mod shortcuts;
mod side_panel;
mod small_items;
mod ssh;
mod startup;
mod suggestions;
mod svn;
mod system_accent;
mod system_clipboard;
mod system_scheme;
mod tabs;
mod thumbnails;
mod timeline;
mod titlebar;
mod tracker_missing;
mod trash;
mod ui;
mod view_options;
mod vpath;
mod weights;
mod window_geometry;
mod workspaces;
mod zfs;
