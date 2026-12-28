//! Rick, a god-like file manager: the binary.
//!
//! Wires the native platform, the local provider, the built-in operations,
//! the previewers compiled in as features and the plugins found beside the
//! binary and in the config directory into the `app`, and runs the egui
//! shell. The command line ([`cli`], specs/system-integration.md §4):
//! `rick --version` prints the build's details — the text the About
//! dialog's *Copy details* copies (specs/about-dialog.md) — and exits;
//! `rick --list-plugins` prints the table the Extensions screen shows and
//! exits; `rick [<path>…]` opens each folder in a tab of its own, the
//! working directory without any; `rick --activate [<path>…]` is the
//! desktop entry's form (specs/app-icons.md): its `%U` passes what the
//! launcher hands over, and without anything a click only brings the
//! window forward; `rick reveal <file>…` opens the
//! files' folders; `--new-window` puts them in a window of their own;
//! `rick <command> <args…>` runs a plugin's subcommand, and `--help` lists
//! the core and plugin commands.
//!
//! One Rick runs per user session and config directory
//! (specs/system-integration.md §3, [`instance`]): a launch first hands
//! its command line to the Rick already running on the endpoint the
//! platform names for the config directory (`--config-dir <dir>` picks
//! another, so two installs coexist), prints the reply and exits with the
//! instance's status, within a second; only when nothing listens does it
//! bind the endpoint and open the window itself.
//!
//! On Windows it is a program with a window, so that Explorer opens no
//! console beside it; started from a terminal it prints there all the
//! same (`platform::process::attach_console`).

// The attribute says nothing to the other platforms' linkers.
#![windows_subsystem = "windows"]

use std::cell::Cell;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use anyhow::Context as _;
use platform::{Activation as _, ConfigDir as _, SingleInstance as _};
use plugins_native::{Host, Options, PluginStatus};
use rick::{cli, instance};

/// What this binary knows about its own build, for the About dialog and
/// `--version`: the values `build.rs` records, the toolchain the plugin
/// host was built with, the contributors, the component list of the
/// release beside the binary (read in the background), and the
/// licence lists of the plugins loaded from outside the release's folder.
fn build(exe: &Path, plugins: &[app::Plugin]) -> ui_egui::about::Build {
    let plugins_dir = exe
        .parent()
        .map(|dir| dir.join(plugins_native::PLUGINS_DIR));
    ui_egui::about::Build {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: env!("RICK_GIT_HASH").to_owned(),
        target: env!("RICK_TARGET").to_owned(),
        date: env!("RICK_BUILD_DATE").to_owned(),
        toolchain: plugins_native::HOST_TOOLCHAIN.to_owned(),
        contributors: include_str!(env!("RICK_CONTRIBUTORS")),
        roles: include_str!(env!("RICK_CONTRIBUTOR_ROLES")),
        third_party: ui_egui::about::ThirdParty::read_beside(exe),
        plugin_licences: ui_egui::about::load_plugin_licences(plugins, plugins_dir.as_deref()),
        plugins_dir,
    }
}

/// The extensions compiled in, one per enabled feature.
// Each push sits behind its feature, which `vec![]` cannot express.
#[allow(clippy::vec_init_then_push)]
fn built_ins() -> Vec<Arc<dyn ext::Extension>> {
    let mut extensions: Vec<Arc<dyn ext::Extension>> = Vec::new();
    #[cfg(feature = "preview-text")]
    extensions.push(Arc::new(ext_preview_text::TextPreview::new()));
    #[cfg(feature = "preview-code")]
    extensions.push(Arc::new(ext_preview_code::CodePreview::new()));
    #[cfg(feature = "preview-image")]
    extensions.push(Arc::new(ext_preview_image::ImagePreview::new()));
    #[cfg(feature = "preview-pdf")]
    extensions.push(Arc::new(ext_preview_pdf::PdfPreview::new()));
    #[cfg(feature = "preview-hex")]
    extensions.push(Arc::new(ext_preview_hex::HexPreview::new()));
    #[cfg(feature = "preview-office")]
    extensions.push(Arc::new(ext_preview_office::OfficePreview::new()));
    #[cfg(feature = "preview-media")]
    extensions.push(Arc::new(ext_preview_media::MediaPreview::new()));
    #[cfg(feature = "preview-archive")]
    extensions.push(Arc::new(ext_preview_archive::ArchivePreview::new()));
    #[cfg(feature = "preview-markup")]
    extensions.push(Arc::new(ext_preview_markup::MarkupPreview::new()));
    #[cfg(feature = "preview-3d")]
    extensions.push(Arc::new(ext_preview_3d::Preview3d::new()));
    #[cfg(feature = "preview-psd")]
    extensions.push(Arc::new(ext_preview_psd::PsdPreview::new()));
    #[cfg(feature = "preview-icons")]
    extensions.push(Arc::new(ext_preview_icons::IconsPreview::new()));
    #[cfg(feature = "preview-sheet")]
    extensions.push(Arc::new(ext_preview_sheet::SheetPreview::new()));
    #[cfg(feature = "preview-font")]
    extensions.push(Arc::new(ext_preview_font::FontPreview::new()));
    #[cfg(feature = "preview-ebook")]
    extensions.push(Arc::new(ext_preview_ebook::EbookPreview::new()));
    #[cfg(feature = "preview-data")]
    extensions.push(Arc::new(ext_preview_data::DataPreview::new()));
    #[cfg(feature = "preview-raw")]
    extensions.push(Arc::new(ext_preview_raw::RawPreview::new()));
    #[cfg(feature = "preview-heic")]
    extensions.push(Arc::new(ext_preview_heic::HeicPreview::new()));
    #[cfg(feature = "preview-mail")]
    extensions.push(Arc::new(ext_preview_mail::MailPreview::new()));
    #[cfg(feature = "preview-notebook")]
    extensions.push(Arc::new(ext_preview_notebook::NotebookPreview::new()));
    #[cfg(feature = "git")]
    extensions.push(Arc::new(ext_git::GitExtension::new()));
    #[cfg(feature = "vfs-trash")]
    extensions.push(Arc::new(ext_vfs_trash::TrashExtension::new()));
    #[cfg(feature = "vfs-archive")]
    extensions.push(Arc::new(ext_vfs_archive::ArchiveExtension::new()));
    #[cfg(feature = "svn")]
    extensions.push(Arc::new(ext_svn::SvnExtension::new()));
    #[cfg(feature = "zfs")]
    extensions.push(Arc::new(ext_zfs::ZfsExtension::new()));
    #[cfg(feature = "search-walk")]
    extensions.push(Arc::new(ext_search_walk::WalkExtension::new()));
    #[cfg(feature = "search-windows")]
    extensions.push(Arc::new(ext_search_windows::WindowsSearchExtension::new()));
    #[cfg(feature = "search-spotlight")]
    extensions.push(Arc::new(ext_search_spotlight::SpotlightExtension::new()));
    #[cfg(feature = "search-tracker")]
    extensions.push(Arc::new(ext_search_tracker::TrackerExtension::new()));
    #[cfg(feature = "search-baloo")]
    extensions.push(Arc::new(ext_search_baloo::BalooExtension::new()));
    #[cfg(feature = "ssh")]
    extensions.push(Arc::new(ext_ssh::SshExtension::new()));
    #[cfg(feature = "vfs-s3")]
    extensions.push(Arc::new(ext_vfs_s3::S3Extension::new()));
    #[cfg(feature = "vfs-azure")]
    extensions.push(Arc::new(ext_vfs_azure::AzureExtension::new()));
    #[cfg(feature = "vfs-gcs")]
    extensions.push(Arc::new(ext_vfs_gcs::GcsExtension::new()));
    #[cfg(feature = "action-compress")]
    extensions.push(Arc::new(ext_action_compress::CompressExtension::new()));
    #[cfg(feature = "action-compare")]
    extensions.push(Arc::new(ext_action_compare::CompareExtension::new()));
    #[cfg(feature = "action-terminal")]
    extensions.push(Arc::new(ext_action_terminal::TerminalExtension::new()));
    #[cfg(feature = "action-rename")]
    extensions.push(Arc::new(ext_action_rename::RenameExtension::new()));
    #[cfg(feature = "installer")]
    extensions.push(Arc::new(ext_installer::InstallerExtension::new()));
    extensions
}

/// The arguments the launch itself acts on, before any instance is asked;
/// everything else is the instance's, parsed by [`cli`] with the loaded
/// plugins' commands known, so a plugin's option never fails here.
#[derive(Debug, Default, PartialEq, Eq)]
struct Launch {
    /// `--version`.
    version: bool,
    /// `--list-plugins`.
    list_plugins: bool,
    /// `--config-dir <dir>`.
    config_dir: Option<PathBuf>,
    /// Everything else, for the instance: the paths, the subcommands,
    /// `--new-window`, `--help`.
    rest: Vec<OsString>,
}

/// Splits the command line into what the launch does itself and what it
/// hands the instance.
///
/// # Errors
///
/// `--config-dir` without a directory.
fn launch(args: &[OsString]) -> Result<Launch, String> {
    let mut launch = Launch::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--version" || arg == "-V" {
            launch.version = true;
        } else if arg == "--list-plugins" {
            launch.list_plugins = true;
        } else if arg == "--config-dir" {
            let dir = args
                .next()
                .filter(|d| !d.is_empty())
                .ok_or_else(|| "--config-dir takes a directory".to_owned())?;
            launch.config_dir = Some(PathBuf::from(dir));
        } else if let Some(dir) = arg
            .to_str()
            .and_then(|a| a.strip_prefix("--config-dir="))
            .filter(|d| !d.is_empty())
        {
            launch.config_dir = Some(PathBuf::from(dir));
        } else {
            launch.rest.push(arg.clone());
        }
    }
    Ok(launch)
}

fn main() -> ExitCode {
    platform::process::attach_console();
    match run() {
        Ok(code) => code,
        Err(error) => {
            // The console was left if the window was on its way.
            platform::process::attach_console();
            // The binary's own report of why it stopped.
            let _ = writeln!(std::io::stderr().lock(), "rick: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Prints a reply's text where it belongs and turns its status into the
/// process's exit code.
fn exit_with(status: i32, text: Option<String>) -> anyhow::Result<ExitCode> {
    if let Some(text) = text {
        if status == 0 {
            writeln!(std::io::stdout().lock(), "{text}").context("writing the reply")?;
        } else {
            writeln!(std::io::stderr().lock(), "{text}").context("writing the reply")?;
        }
    }
    Ok(u8::try_from(status).map_or(ExitCode::FAILURE, ExitCode::from))
}

// The launch's own arguments, the handover or the endpoint, then the plugins
// and the application: on a thread beside the window, or before it where a
// plugin has a say in the command line.
#[allow(clippy::too_many_lines)]
fn run() -> anyhow::Result<ExitCode> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let launch = match launch(&args) {
        Ok(launch) => launch,
        Err(message) => {
            return exit_with(
                instance::USAGE,
                Some(format!("rick: {message}\n\n{}", cli::help(&[]))),
            );
        }
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let platform = Arc::new(platform::Native::new());
    let config_dir = launch
        .config_dir
        .clone()
        .unwrap_or_else(|| platform.config_dir());

    // One Rick per user and config directory: a running one takes the
    // command line and this launch exits with its status; none, and this
    // launch holds the endpoint from here on.
    let cwd = std::env::current_dir().context("the working directory")?;
    let for_instance: Vec<String> = launch
        .rest
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // `--version` and `--list-plugins` print and exit once the plugins are
    // known: the version text lists them with their status.
    let listener = if launch.list_plugins || launch.version {
        None
    } else {
        let endpoint = platform.instance_endpoint(&config_dir);
        // The instance may take the foreground for the window it opens.
        platform.allow_activation();
        match instance::hand_over(&endpoint, for_instance.clone(), cwd.clone()).with_context(
            || format!("the single-instance endpoint {}", endpoint.path().display()),
        )? {
            instance::Outcome::Exit { status, text } => return exit_with(status, text),
            instance::Outcome::Become(listener) => Some(listener),
        }
    };

    let built_ins = built_ins();
    // The question queue the plugins ask the user through (a host key, a
    // passphrase), and the settings they declared: one of each for the
    // plugins and the app alike.
    let prompts = ext::Prompts::new();
    let ext_settings = Arc::new(app::ExtSettings::new(&config_dir));

    // The plugins: beside the binary and per user, minus the ids rick.toml
    // disables. A settings file that does not read leaves every plugin
    // enabled; the app reports the file itself.
    let settings = app::settings::load(&config_dir.join(app::SETTINGS_FILE)).unwrap_or_default();
    let exe = std::env::current_exe().context("the binary's own path")?;
    // Which of the user's plugins may be loaded: those of the registry and
    // those the user allowed, as long as their folders do not change.
    let trust = app::trust::Trust::new(
        &config_dir.join(app::plugins::PLUGINS_DIR),
        settings.plugins.allowed,
        &match &launch.config_dir {
            Some(dir) => dir.join(app::CACHE_DIR),
            None => platform::cache_dir(),
        },
    );
    let options = Options {
        dirs: Options::dirs(&exe, &config_dir),
        disabled: settings.plugins.disabled,
        compiled_in: built_ins
            .iter()
            .map(|e| e.manifest().id.0.to_owned())
            .collect(),
        platform: Some(platform.clone()),
        prompts: Some(Arc::clone(&prompts)),
        settings: Some(Arc::clone(&ext_settings) as Arc<dyn ext::SettingsStore>),
        trusted: Some(Arc::new(move |id, folder| trust.allows(id, folder))),
    };
    let ui = Arc::new(ui_egui::EguiHost::new());
    let parts = Parts {
        platform: Arc::clone(&platform),
        ui: Arc::clone(&ui),
        built_ins,
        prompts,
        ext_settings,
        exe,
        config_dir: launch.config_dir.clone(),
        cwd,
    };
    let alone = if launch.version || launch.list_plugins {
        None
    } else {
        cli::parse_without_plugins(&for_instance, &parts.cwd)
    };
    let activated_by_bus = alone == Some(cli::Parsed::Service);
    let coming = if let Some(parsed) = alone {
        // The plugins load and the application is made on a thread of its
        // own, while this one makes the window (specs/plugin-boundary.md
        // §9). The host restricts where libraries are looked for before it
        // loads the first; that must not wait for the thread, since the
        // window loads libraries too, the graphics driver say.
        if let Err(error) = platform::loader::restrict_search() {
            tracing::warn!(%error, "the search for libraries is not restricted");
        }
        Coming::start(move || parts.application(Host::load(&options), options, parsed))?
    } else {
        // What a plugin may have a say in waits for the plugins, and what
        // needs no window ends here.
        let host = Host::load(&options);
        if launch.version {
            let rows = rows(&host);
            let details = ui_egui::about::details(&build(&parts.exe, &rows), &rows);
            writeln!(std::io::stdout().lock(), "{details}").context("writing the version")?;
            return Ok(ExitCode::SUCCESS);
        }
        if launch.list_plugins {
            write!(std::io::stdout().lock(), "{}", table(host.plugins()))
                .context("writing the plugins table")?;
            return Ok(ExitCode::SUCCESS);
        }
        // The command line, with the plugins' commands known. The help
        // needs no window; a command line the parser refuses ends here
        // with its message.
        let specs: Vec<ext::CommandSpec> = parts
            .built_ins
            .iter()
            .cloned()
            .chain(host.extensions())
            .flat_map(|e| e.manifest().commands.iter().copied())
            .collect();
        let parsed = match cli::parse(&for_instance, &parts.cwd, &specs) {
            Ok(cli::Parsed::Help(text) | cli::Parsed::Version(text)) => {
                return exit_with(0, Some(text));
            }
            Ok(parsed) => parsed,
            Err(cli::Usage(text)) => return exit_with(instance::USAGE, Some(text)),
        };
        match parts.application(host, options, parsed)? {
            Prepared::Exit(code) => return Ok(code),
            ready @ Prepared::Ready(_) => Coming::Here(ready),
        }
    };

    // The endpoint, served for as long as the window is open: a second
    // launch's command line runs on the UI thread between two frames.
    let (externals, receiver) = app::external_channel();
    let endpoint = listener.as_ref().map(|l| l.endpoint().clone());
    // "Show in folder" from other apps (specs/system-integration.md
    // §7.1): the instance owns org.freedesktop.FileManager1 when the item
    // is set up, when the bus itself started this launch, and from the
    // moment a later launch says the bus is asking.
    let bus: Bus = Arc::new(tokio::sync::Mutex::new(None));
    let take_name: instance::OnService = {
        let bus = Arc::clone(&bus);
        let externals = externals.clone();
        Arc::new(move || serve_bus(&bus, &externals))
    };
    let show_in_folder_is_set_up = settings
        .integration
        .record(platform::integration::Item::ShowInFolder)
        .is_some_and(|record| record.state == model::ItemState::SetUp);
    if listener.is_some() && (activated_by_bus || show_in_folder_is_set_up) {
        take_name();
    }
    let serving: Serving = Arc::new(Mutex::new(listener.map(|listener| {
        instance::serve(listener, externals.clone(), Some(Arc::clone(&take_name)))
    })));
    let relaunch = endpoint.clone().map(|endpoint| {
        relauncher(
            endpoint,
            Arc::clone(&serving),
            Arc::clone(&bus),
            take_name,
            externals,
            launch.config_dir.clone(),
        )
    });
    // Why there was no application for the window, or how the launch ends
    // without one.
    let ended = Cell::new(None);
    let result = ui_egui::run(
        "Rick",
        platform,
        settings.window.frame,
        || match coming.wait() {
            Ok(Prepared::Ready(ready)) => Some(*ready),
            Ok(Prepared::Exit(code)) => {
                ended.set(Some(Ok(code)));
                None
            }
            Err(error) => {
                ended.set(Some(Err(error)));
                None
            }
        },
        ui,
        Some(receiver),
        relaunch,
    )
    .context("the window could not be opened");
    // As at the start, the process must not end in the middle of a library's
    // own start: a load that runs is waited for, and none begins after it.
    if let Some(host) = HOST.get() {
        std::mem::forget(host.lock().unwrap_or_else(PoisonError::into_inner));
    }
    let serving = serving
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    // A relaunch that handed the endpoint to the installed copy left no
    // task behind, and the endpoint is the new instance's now.
    if let Some(serving) = serving {
        serving.abort();
        if let Some(endpoint) = endpoint {
            endpoint.unbind();
        }
    }
    ended
        .take()
        .unwrap_or_else(|| result.map(|()| ExitCode::SUCCESS))
}

/// The application the window waits for.
enum Coming {
    /// Made already.
    Here(Prepared),
    /// Being made on a thread.
    Started(Thread),
}

/// The thread that makes the application. Dropped without a
/// [`wait`](Coming::wait), because no window came up, it is waited for as
/// well: the process must not end in the middle of a library's own start.
struct Thread(Option<JoinHandle<anyhow::Result<Prepared>>>);

impl Coming {
    /// Has `make` make the application on a thread of its own.
    fn start(
        make: impl FnOnce() -> anyhow::Result<Prepared> + Send + 'static,
    ) -> anyhow::Result<Self> {
        let thread = std::thread::Builder::new()
            .name("start".to_owned())
            .spawn(make)
            .context("the thread that makes the application")?;
        Ok(Self::Started(Thread(Some(thread))))
    }

    /// The application, once it is made.
    fn wait(self) -> anyhow::Result<Prepared> {
        match self {
            Self::Here(prepared) => Ok(prepared),
            // A panic was reported where it happened, like any other.
            Self::Started(mut thread) => thread
                .0
                .take()
                .and_then(|thread| thread.join().ok())
                .context("the application could not be made")?,
        }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            // Whatever came of it, no window shows it.
            let _ = thread.join();
        }
    }
}

/// What the application is made of besides the plugins and the command
/// line.
struct Parts {
    platform: Arc<platform::Native>,
    ui: Arc<ui_egui::EguiHost>,
    built_ins: Vec<Arc<dyn ext::Extension>>,
    prompts: Arc<ext::Prompts>,
    ext_settings: Arc<app::ExtSettings>,
    exe: PathBuf,
    /// `--config-dir`.
    config_dir: Option<PathBuf>,
    cwd: PathBuf,
}

/// What came of [`Parts::application`].
enum Prepared {
    /// The application, with the build's details for the About dialog.
    Ready(Box<(ui_egui::about::Build, app::App)>),
    /// The command line asked for something that ends the launch.
    Exit(ExitCode),
}

/// The plugins. The loaded libraries stay mapped for the process lifetime:
/// every contribution the application holds points into them. Locked while a
/// plugin that came after the start is loaded.
static HOST: OnceLock<Mutex<Host>> = OnceLock::new();

impl Parts {
    /// The application with the plugins of `host`, after what `parsed`, the
    /// command line, asks of it.
    fn application(
        self,
        host: Host,
        options: Options,
        parsed: cli::Parsed,
    ) -> anyhow::Result<Prepared> {
        let rows = rows(&host);
        let build = build(&self.exe, &rows);
        let mut extensions = self.built_ins;
        extensions.extend(host.extensions());
        let host = HOST.get_or_init(|| Mutex::new(host));

        // The first folder of a plain `rick <folder>…` is the start location:
        // a tab in the restored session's focused window, or the one tab when
        // there is no session to restore; the rest is applied once the app is
        // up, as a second launch's would be.
        let (start, parsed) = match parsed {
            cli::Parsed::Open {
                mut targets,
                new_window: false,
            } => {
                // A `rick://` URL is resolved once the app is up, like the
                // rest; a plain first folder is the start location.
                let start = match targets.first() {
                    Some(cli::Target::Path(_)) => match targets.remove(0) {
                        cli::Target::Path(path) => Some(path),
                        cli::Target::Url(_) => None,
                    },
                    _ => None,
                };
                (
                    start,
                    cli::Parsed::Open {
                        targets,
                        new_window: false,
                    },
                )
            }
            other => (None, other),
        };
        if let Some(start) = &start {
            tracing::info!(start = %start.display(), "starting");
        } else {
            tracing::info!("starting");
        }

        let mut app = app::App::with_services(
            app::Config {
                platform: self.platform,
                ui: self.ui,
                extensions,
                config_dir: self.config_dir.clone(),
                start: start.as_deref().map(instance::location),
            },
            self.prompts,
            self.ext_settings,
            // Every plugin is loaded by now, or refused.
            Vec::new(),
        );
        // The cache is the platform's own for a Rick on the platform's config
        // directory, and stays inside the config directory `--config-dir`
        // names, so that such a Rick shares nothing with the user's own.
        if self.config_dir.is_none() {
            app.set_cache_dir(platform::cache_dir());
        }
        // Which asks about those that are not allowed, with the hashes of the
        // cache directory.
        app.set_plugins(rows);
        app.set_plugin_loader(Arc::new(move |folder, terms| {
            let mut host = host.lock().unwrap_or_else(PoisonError::into_inner);
            let options = Options {
                disabled: terms.disabled,
                trusted: Some(Arc::new(move |id, folder| terms.trust.allows(id, folder))),
                ..options.clone()
            };
            let (plugin, loaded) = host.add(folder, &options)?;
            Some(app::Arrived {
                plugin: row(&plugin),
                extension: loaded.map(|plugin| plugin as Arc<dyn ext::Extension>),
            })
        }));
        // The plugin registry of this build, with the key compiled into it:
        // only the binary turns it on.
        app.use_build_registry();
        app.set_plugin_protocols(plugins_native::HOST_PROTOCOLS);
        // A Rick a package manager installed says so in a file beside it,
        // and then takes its separate plugins from that package manager.
        app.set_packaging(app::plugins::Packaging::beside(&self.exe));
        // The rest of the command line before the first frame; a new tab
        // reports nothing the UI would miss (its listing arrives through the
        // app's polling like the start location's), and a plugin command's
        // reply has nobody to print it, so it is logged.
        let mut events = Vec::new();
        let reply = instance::apply(&mut app, &mut events, parsed, &self.cwd, None);
        if reply.status != 0 {
            return exit_with(reply.status, reply.text).map(Prepared::Exit);
        }
        if let Some(text) = reply.text {
            writeln!(std::io::stdout().lock(), "{text}").context("writing the reply")?;
        }
        // Everything a command line prints is printed: the window does not
        // end with the terminal it was started from.
        platform::process::leave_console();
        if !events.is_empty() {
            tracing::debug!(count = events.len(), "events of the start-up tabs dropped");
        }
        Ok(Prepared::Ready(Box::new((build, app))))
    }
}

/// The task that serves the single-instance endpoint, while this process
/// is the instance.
type Serving = Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>;

/// `org.freedesktop.FileManager1` on the session bus, while this process
/// owns or waits for the name. Held while the name is being asked for,
/// so two askers end with one connection.
type Bus = Arc<tokio::sync::Mutex<Option<platform::file_manager::Service>>>;

/// Takes `org.freedesktop.FileManager1` on the session bus, unless this
/// process has it already; its calls run against the application like a
/// second launch's command line. Without a session bus nothing is
/// served, which is logged and no error: the rest of Rick does not need
/// the bus.
fn serve_bus(bus: &Bus, externals: &app::ExternalSender) {
    let bus = Arc::clone(bus);
    let on_call = instance::bus_calls(externals.clone());
    runtime::handle().spawn(async move {
        let mut slot = bus.lock().await;
        if slot.is_some() {
            return;
        }
        match platform::file_manager::serve(None, on_call).await {
            Ok(service) => *slot = Some(service),
            Err(error) => {
                tracing::debug!(%error, "org.freedesktop.FileManager1 is not served");
            }
        }
    });
}

/// What continues Rick from the copy it was installed to
/// (specs/system-integration.md §6.1), by the single instance's rules:
/// this process stops serving and frees the endpoint, starts the
/// installed binary on the same config directory, and exits once the new
/// process answers as the instance. Should it not answer, this process
/// takes the endpoint back, stays, and says so.
fn relauncher(
    endpoint: platform::instance::Endpoint,
    serving: Serving,
    bus: Bus,
    take_name: instance::OnService,
    externals: app::ExternalSender,
    config_dir: Option<PathBuf>,
) -> ui_egui::Relaunch {
    Arc::new(move |binary: &Path| {
        let binary = binary.to_path_buf();
        let endpoint = endpoint.clone();
        let serving = Arc::clone(&serving);
        let bus = Arc::clone(&bus);
        let take_name = Arc::clone(&take_name);
        let externals = externals.clone();
        let mut args: Vec<OsString> = Vec::new();
        if let Some(dir) = &config_dir {
            args.push("--config-dir".into());
            args.push(dir.clone().into_os_string());
        }
        runtime::handle().spawn(async move {
            let running = serving
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(running) = running {
                running.abort();
                // The listener is gone when the task is.
                let _ = running.await;
            }
            endpoint.unbind();
            // The bus name goes with the endpoint: the installed copy is
            // the file manager from here on.
            let had_name = bus.lock().await.take().is_some();
            let outcome =
                instance::relaunch(&endpoint, &binary, &args, instance::RELAUNCH_PATIENCE).await;
            match outcome {
                Ok(()) => {
                    externals.send(Box::new(|app, _events| app.request_exit()));
                }
                Err(error) => {
                    tracing::warn!(%error, binary = %binary.display(), "not relaunched");
                    if had_name {
                        take_name();
                    }
                    match endpoint.bind().await {
                        Ok(listener) => {
                            *serving.lock().unwrap_or_else(PoisonError::into_inner) = Some(
                                instance::serve(
                                    listener,
                                    externals.clone(),
                                    Some(Arc::clone(&take_name)),
                                ),
                            );
                        }
                        Err(error) => {
                            tracing::warn!(%error, "the single-instance endpoint was not taken back");
                        }
                    }
                    let text = ext::t!(
                        "integration-relaunch-failed",
                        path = binary.display().to_string(),
                        error = error.to_string()
                    );
                    externals.send(Box::new(move |_app, events| {
                        events.push(app::Event::Notify {
                            level: ext::Level::Error,
                            text,
                        });
                    }));
                }
            }
        });
    })
}

/// The plugins as the Extensions screen lists them.
fn rows(host: &Host) -> Vec<app::Plugin> {
    host.plugins().iter().map(row).collect()
}

/// A plugin as the Extensions screen lists it.
fn row(plugin: &plugins_native::Plugin) -> app::Plugin {
    app::Plugin {
        id: plugin.id.clone(),
        name: plugin.name.clone(),
        description: plugin.description.clone(),
        icon: plugin.icon.clone(),
        version: plugin.version.clone(),
        points: plugin.points,
        previews: plugin.previews.clone(),
        markers: plugin.markers.clone(),
        connections: plugin
            .connections
            .iter()
            .filter_map(|kind| {
                Some(app::ConnectionKind {
                    section: ext::ConnectionSection::named(&kind.section)?,
                    title: kind.title.clone(),
                })
            })
            .collect(),
        unknown_kinds: plugin.unknown_kinds.clone(),
        permissions: plugin.permissions.clone(),
        status: match &plugin.status {
            PluginStatus::Loaded => app::PluginStatus::Loaded,
            PluginStatus::Disabled => app::PluginStatus::Disabled,
            PluginStatus::Untrusted => app::PluginStatus::Untrusted,
            PluginStatus::Refused(reason) => app::PluginStatus::Refused(reason.clone()),
        },
        path: plugin.dir.clone(),
        built_in: plugin.source == plugins_native::Source::BesideBinary,
        removed: false,
    }
}

/// The table `--list-plugins` prints: one header, one row per plugin found,
/// columns padded to their widest cell.
fn table(plugins: &[plugins_native::Plugin]) -> String {
    let header = ["id", "name", "version", "points", "status", "path"];
    let rows: Vec<[String; 6]> = plugins
        .iter()
        .map(|p| {
            [
                p.id.clone(),
                p.name.clone(),
                p.version.clone(),
                p.points.to_string(),
                match &p.status {
                    PluginStatus::Loaded => "loaded".to_owned(),
                    PluginStatus::Disabled => "disabled".to_owned(),
                    PluginStatus::Untrusted => "not allowed".to_owned(),
                    PluginStatus::Refused(reason) => format!("refused: {reason}"),
                },
                p.dir.display().to_string(),
            ]
        })
        .collect();
    let mut widths: Vec<usize> = header.iter().map(|h| h.len()).collect();
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let line = |cells: &[&str]| -> String {
        let mut out = String::new();
        for (i, (cell, width)) in cells.iter().zip(&widths).enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            if i + 1 == cells.len() {
                out.push_str(cell);
            } else {
                // Writing into a String cannot fail.
                let _ = write!(out, "{cell:<width$}");
            }
        }
        out.trim_end().to_owned() + "\n"
    };
    let mut out = line(&header);
    for row in &rows {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        out.push_str(&line(&cells));
    }
    if rows.is_empty() {
        out.push_str("(no plugins found)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The build's details `crates/rick/build.rs` records for the About
    /// dialog (specs/about-dialog.md): a `YYYY-MM-DD` date, a target
    /// triple, and the contributors' names one per line in a file the
    /// binary embeds, empty outside a checkout (QUESTIONS.md 258).
    #[test]
    fn the_build_records_its_date_target_and_contributors() {
        let date = env!("RICK_BUILD_DATE");
        assert_eq!(date.len(), 10, "{date}");
        let digits: Vec<bool> = date.chars().map(|c| c.is_ascii_digit()).collect();
        assert!(digits[0] && digits[1] && digits[2] && digits[3], "{date}");
        assert_eq!(&date[4..5], "-", "{date}");
        assert!(
            digits[5] && digits[6] && date[7..8] == *"-" && digits[8] && digits[9],
            "{date}"
        );
        let target = env!("RICK_TARGET");
        assert!(target.split('-').count() >= 3, "{target}");
        let names = include_str!(env!("RICK_CONTRIBUTORS"));
        for name in names.lines() {
            assert_eq!(name, name.trim());
            assert_ne!(name, "");
        }
        // The roles file is there, text, and empty until CONTRIBUTORS.md exists.
        let roles = include_str!(env!("RICK_CONTRIBUTOR_ROLES"));
        assert!(roles.lines().all(|line| line.len() < 10_000));
    }

    /// The launch's own arguments come out, the rest stays for the
    /// instance (`--help` among it, since only the instance knows every
    /// command); `--config-dir` takes a directory either way.
    #[test]
    fn the_launch_takes_its_own_arguments_and_keeps_the_rest() {
        let parsed = launch(&[
            "--config-dir".into(),
            "/c".into(),
            "--new-window".into(),
            "x".into(),
            "--help".into(),
        ])
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(parsed.config_dir, Some(PathBuf::from("/c")));
        assert_eq!(parsed.rest, ["--new-window", "x", "--help"]);
        assert!(!parsed.version && !parsed.list_plugins);
        let parsed =
            launch(&["--config-dir=/d".into(), "-V".into()]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(parsed.config_dir, Some(PathBuf::from("/d")));
        assert!(parsed.version);
        let parsed = launch(&["--list-plugins".into()]).unwrap_or_else(|e| panic!("{e}"));
        assert!(parsed.list_plugins);
        assert!(launch(&["--config-dir".into()]).is_err());
    }
}
