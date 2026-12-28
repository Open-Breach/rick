//! Rick's build tasks, run as `cargo xtask <task>` through the alias in
//! `.cargo/config.toml`.
//!
//! `bundle [--release] [--features <spec>]` builds the whole workspace and
//! lays out `target/<profile>/bundle/` (QUESTIONS.md 84): the `rick`
//! binary, the kernel dylibs and the `libstd` they need beside it, pdfium
//! when the PDF previewer's `library` setting (`preview-pdf.toml` in the
//! config directory) names it, `licenses/` with the licence texts of the
//! two that come with them (`licenses/pdfium/`, the texts a pdfium build
//! carries beside its library, and `licenses/rust/`, the standard
//! library's notices from the toolchain; see [`pdfium_licenses`] and
//! [`std_notices`]), the Visual
//! C++ runtime's libraries beside the binary when `RICK_VCRUNTIME_DIR`
//! names the toolset's redistributable folder (Windows: every module of
//! the bundle imports them, and a machine without the Visual C++
//! Redistributable has none),
//! `plugins/<id>/plugin.toml` with the plugin's translation files in
//! `locales/` and the library for every plugin crate (an `ext-*` member
//! built as a `cdylib`) whose manifest names this platform,
//! the GStreamer runtime into the media plugin's folder
//! `plugins/preview-media/` when `RICK_GSTREAMER_DIR` names it (macOS and
//! Windows; Linux uses the system's; see [`gstreamer`]),
//! and the 7-Zip library (`7z.so` / `7z.dll`, LGPL) with its licence into
//! `plugins/vfs-archive/` beside the archive plugin when
//! `RICK_SEVENZIP_DIR` names the directory holding it (SPEC.md
//! "Third-party libraries"; `.github/scripts/sevenzip.sh` fills one);
//! a plugin built for other platforms only (the Spotlight connector on
//! Linux) is left out and said so (QUESTIONS.md 121). `--features` is
//! handed to the build as is (`--features ext-preview-media/gstreamer`
//! turns playback on). Running `rick` from there finds every plugin with
//! nothing copied by hand, and the release workflow archives the same
//! directory.
//!
//! `package [--release]` makes the plugin packages from that bundle
//! (specs/plugin-distribution.md §4): one `<id>-<version>-<platform>.rkp`
//! in `target/<profile>/packages/` per separate plugin the bundle holds,
//! and `plugins-<platform>.json` beside them, the manifest the registry's
//! publisher reads. A plugin is separate when its crate says so under
//! `[package.metadata.rick]`; the platform is the one the task itself was
//! built for, named as the release names its archives (`linux-x64`). It
//! builds nothing: `bundle` comes first. The work is the library's
//! [`package`] module, which the tests run on real plugins.
//!
//! `readme` brings `README.md` up to the release the workspace's version
//! names (specs/readme.md, *Rules for the release*), in the release pull
//! request: the test `readme` of the `tests` crate writes the version, the
//! Features list and the Install section from what the extensions
//! register (`RICK_README_WRITE`), the screenshot harness renders the
//! README's window in Light and Dark and the two pictures are copied to
//! `docs/screenshots/`, and the same test then checks the page. The
//! pictures need a wgpu adapter; a software one will do.
//!
//! `boundary [--release] [--features <spec>]` builds the plugins behind the
//! C interface (specs/plugin-boundary.md) and the probe into
//! `target/boundary/` and prints their libraries; see [`xtask::boundary`].
//! The bundle takes those plugins from there.
//!
//! The bundle task builds with `--workspace --exclude xtask --lib --bins
//! --examples` (every library, binary and example of every member but this
//! one: the one build flavour the tests use too, QUESTIONS.md 81) and runs the workspace's own
//! `rick-plugin-manifest` to write the manifests, so that it depends on no
//! kernel crate itself: a build of a smaller package set would rewrite the
//! shared libraries for another feature set.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use xtask::{Result, boundary, package};

/// The list of what is Rick's in the folder it runs from, the installer's
/// own file: the bundle is held against it.
#[path = "../../ext-installer/src/own_files.rs"]
mod own_files;

const KERNEL_DYLIBS: [&str; 3] = ["types", "runtime", "ext"];
const PDFIUM_FILES: [&str; 3] = ["libpdfium.so", "libpdfium.dylib", "pdfium.dll"];
/// The 7-Zip library's names, and the plugin it travels beside.
const SEVENZIP_FILES: [&str; 2] = ["7z.so", "7z.dll"];
const SEVENZIP_PLUGIN: &str = "vfs-archive";
/// The plugin the GStreamer runtime travels with: it lies in this plugin's
/// folder, so the plugin's package holds it.
const GSTREAMER_PLUGIN: &str = "preview-media";
/// The licence file beside the library in `RICK_SEVENZIP_DIR`, and its
/// name in the bundle.
const SEVENZIP_LICENSE: (&str, &str) = ("License.txt", "7-Zip-License.txt");
/// The bundle's folder for the licence texts of what it ships that Cargo
/// does not know and that brings its own: `licenses/pdfium/` and
/// `licenses/rust/`.
const LICENSES_DIR: &str = "licenses";
/// The standard library's notices in a toolchain, below its sysroot: the
/// library's own licence and those of the crates it is built from.
const STD_NOTICES: &str = "share/doc/rust/COPYRIGHT-library.html";
/// How the names of the Visual C++ runtime's libraries start: the C and
/// C++ runtimes (`vcruntime140.dll`, `vcruntime140_1.dll`, `msvcp140.dll`),
/// the concurrency runtime, OpenMP and C++/CX.
const VCRUNTIME_PREFIXES: [&str; 5] = ["vcruntime", "msvcp", "concrt", "vcomp", "vccorlib"];
/// The manifest helper's exit code for a plugin built for other platforms.
const NOT_FOR_THIS_PLATFORM: i32 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("bundle") => bundle(&args[1..]),
        Some("package") => packages(&args[1..]),
        Some("boundary") => behind_the_boundary(&args[1..]),
        Some("readme") if args.len() == 1 => readme(),
        _ => Err(
            "usage: cargo xtask bundle [--release] [--features <spec>]\n       \
             cargo xtask package [--release] [--published <index>]\n       \
             cargo xtask boundary [--release] [--features <spec>]\n       cargo xtask readme"
                .into(),
        ),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // A build tool reports to the terminal.
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Builds the plugins behind the C interface and prints their libraries.
fn behind_the_boundary(args: &[String]) -> Result<()> {
    let (release, features) = build_options(args)?;
    let crates: Vec<&str> = boundary::PLUGINS
        .into_iter()
        .chain(boundary::FIXTURES)
        .collect();
    for library in boundary::build(Path::new("."), &crates, features.as_deref(), release)? {
        println!("{}", library.display());
    }
    Ok(())
}

/// Whether `args` ask for a release build, and the features they turn on.
fn build_options(args: &[String]) -> Result<(bool, Option<String>)> {
    let mut release = false;
    let mut features = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--release" => release = true,
            "--features" => {
                features = Some(
                    args.next()
                        .ok_or("--features takes the features to enable")?
                        .clone(),
                );
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    Ok((release, features))
}

fn bundle(args: &[String]) -> Result<()> {
    let (release, features) = build_options(args)?;
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());

    // One build of every library, binary and example in the workspace,
    // with the dev-dependency features the tests build with: the one
    // flavour every other command of this repository builds. A target
    // selection builds only what it names, so the libraries and binaries
    // are named with the examples. xtask itself stays out: `cargo run -p
    // xtask` built it with its own feature set, and a rebuild would
    // replace the running binary, which Windows refuses.
    let mut build = Command::new(&cargo);
    build.args([
        "build",
        "--workspace",
        "--exclude",
        "xtask",
        "--lib",
        "--bins",
        "--examples",
    ]);
    if release {
        build.arg("--release");
    }
    if let Some(features) = &features {
        build.args(["--features", features]);
    }
    run(&mut build)?;

    let meta = metadata(&cargo)?;
    let profile_dir = meta
        .target_dir
        .join(if release { "release" } else { "debug" });
    let out = profile_dir.join("bundle");
    if out.exists() {
        std::fs::remove_dir_all(&out)?;
    }
    let plugins_dir = out.join("plugins");
    std::fs::create_dir_all(&plugins_dir)?;

    copy(&profile_dir.join(exe("rick")), &out)?;
    // The privileged helper lives beside the binary, where Rick looks for
    // it (`platform::perms::helper_path`).
    copy(&profile_dir.join(exe("rick-perms")), &out)?;
    for name in KERNEL_DYLIBS {
        copy(&profile_dir.join(dylib(name)), &out)?;
    }
    let std_libs = libstd(&cargo)?;
    for lib in &std_libs {
        copy(lib, &out)?;
    }
    std_notices(&rustc_print(&cargo, "sysroot")?, &out)?;
    pdfium(&out)?;
    if let Some(dir) = std::env::var_os("RICK_VCRUNTIME_DIR") {
        vcruntime(Path::new(&dir), &out)?;
    }

    // The helper links the kernel dylibs and libstd dynamically, like every
    // artifact of the build, and xtask runs under the library path cargo
    // set for xtask's own profile (debug, whatever `--release` the bundle
    // got), so a release bundle's helper looked for libext.so in
    // target/debug and the Linux release builds stopped there (release.yml
    // run 42546356745). Its search path is the bundle's profile directory,
    // cargo's deps directory beside it and the toolchain's library
    // directory, ahead of what the variable held.
    let helper = profile_dir.join(exe("rick-plugin-manifest"));
    for (crate_name, library) in
        plugin_libraries(&meta, &profile_dir, features.as_deref(), release)?
    {
        let mut command = Command::new(&helper);
        with_library_path(&mut command, &profile_dir, &std_libs)?;
        let output = command.arg(&library).arg(&plugins_dir).output()?;
        if output.status.code() == Some(NOT_FOR_THIS_PLATFORM) {
            println!(
                "plugin from {crate_name}: {}; not bundled",
                String::from_utf8_lossy(&output.stderr)
                    .trim()
                    .trim_start_matches("rick-plugin-manifest: ")
            );
            continue;
        }
        if !output.status.success() {
            return Err(format!(
                "{} failed for {}: {}",
                helper.display(),
                library.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        println!(
            "plugin {id}: {} from {crate_name}",
            plugins_dir.join(&id).display()
        );
    }
    // The ZFS plugin's privileged helper goes beside the binary, where the
    // plugin looks for it (`ext_zfs::helper::path`), wherever the plugin
    // itself was bundled.
    if plugins_dir.join("zfs").is_dir() {
        copy(&profile_dir.join(exe("rick-zfs")), &out)?;
    }
    bundled_gstreamer(&plugins_dir)?;
    match std::env::var_os("RICK_SEVENZIP_DIR") {
        Some(dir) => sevenzip(Path::new(&dir), &plugins_dir)?,
        None => println!("7-zip: RICK_SEVENZIP_DIR not set; the library is not bundled"),
    }
    own_files_only(&out)?;
    println!("bundle: {}", out.display());
    Ok(())
}

/// The library of each plugin crate. One that has moved behind the C
/// interface comes from a build of its own; the one of the workspace's build
/// shares the kernel libraries.
fn plugin_libraries(
    meta: &Metadata,
    profile_dir: &Path,
    features: Option<&str>,
    release: bool,
) -> Result<Vec<(String, PathBuf)>> {
    let moved = boundary::build(&meta.workspace_root, &boundary::PLUGINS, features, release)?;
    let moved: Vec<_> = boundary::PLUGINS.iter().zip(moved).collect();
    let libraries = meta.plugin_crates.iter().map(|name| {
        let library = match moved.iter().find(|(moved, _)| *moved == name) {
            Some((_, library)) => library.clone(),
            None => profile_dir.join(dylib(&name.replace('-', "_"))),
        };
        (name.clone(), library)
    });
    Ok(libraries.collect())
}

/// On Linux, every entry at the top of the bundle is one the installer's
/// list names (`crates/ext-installer/src/own_files.rs`): *Install to the
/// standard location* copies only those, so a file a later version adds
/// stops the bundle here until it is listed, instead of being left out of
/// every install without a word (issue 335).
fn own_files_only(out: &Path) -> Result<()> {
    if std::env::consts::OS != "linux" {
        return Ok(());
    }
    let mut unlisted = Vec::new();
    for entry in std::fs::read_dir(out)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !own_files::is_ricks(&name, entry.file_type()?.is_dir()) {
            unlisted.push(name);
        }
    }
    if unlisted.is_empty() {
        return Ok(());
    }
    unlisted.sort();
    Err(format!(
        "bundle: {} at the top of the bundle not on the list of Rick's own files in \
         crates/ext-installer/src/own_files.rs; an install from the folder would leave it out",
        unlisted.join(", ")
    )
    .into())
}

/// `cargo xtask package [--release] [--published <index>]`: the packages of
/// the separate plugins of the bundle in `target/<profile>/bundle/`, and
/// their manifest, into `target/<profile>/packages/`, which is emptied first.
/// `index` is the registry's `index.json`; a plugin it has in the version of
/// the bundle gets no package.
fn packages(args: &[String]) -> Result<()> {
    let mut release = false;
    let mut index = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--release" => release = true,
            "--published" => index = Some(rest.next().ok_or("--published names a file")?),
            _ => return Err("usage: cargo xtask package [--release] [--published <index>]".into()),
        }
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let meta = metadata(&cargo)?;
    let profile_dir = meta
        .target_dir
        .join(if release { "release" } else { "debug" });
    let plugins_dir = profile_dir.join("bundle").join("plugins");
    if !plugins_dir.is_dir() {
        return Err(format!(
            "no bundle at {}: run `cargo xtask bundle{}` first",
            profile_dir.join("bundle").display(),
            if release { " --release" } else { "" }
        )
        .into());
    }
    let out = profile_dir.join("packages");
    if out.exists() {
        std::fs::remove_dir_all(&out)?;
    }
    // The task is built for the machine it runs on, and so is the bundle:
    // the platform is this build's own.
    let os = std::env::consts::OS;
    let platform = package::platform_name(os, std::env::consts::ARCH);
    let published = match index {
        Some(file) => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            package::Published::read(&text, &platform, env!("CARGO_PKG_VERSION"))
                .map_err(|e| format!("{file}: {e}"))?
        }
        None => package::Published::default(),
    };
    let made = package::write(
        &plugins_dir,
        &out,
        &platform,
        os,
        env!("CARGO_PKG_VERSION"),
        &meta.separate,
        &published,
    )?;
    for package in &made {
        println!(
            "package {}: {} ({} bytes)",
            package.id,
            out.join(&package.file).display(),
            package.size
        );
    }
    println!(
        "packages: {} in {}, listed in {}",
        made.len(),
        out.display(),
        package::manifest_name(&platform)
    );
    Ok(())
}

/// The test of the `tests` crate that writes and checks the README's
/// regenerated parts, and the one of the screenshot harness that renders
/// its two pictures: each with its module, the file it is in, since the
/// crate's tests are one binary.
const README_TEST: &str = "readme::the_regenerated_parts_are_what_the_release_registers";
const README_SCREENSHOTS: &str = "screenshots::screenshots_of_the_readme";
/// Where the README's pictures live, from the workspace's root.
const README_PICTURES: &str = "docs/screenshots";

fn readme() -> Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let meta = metadata(&cargo)?;

    // The version, the Features list and the Install section.
    let mut write = Command::new(&cargo);
    write
        .args(["test", "-p", "tests", "--test", "main", "--", "--exact"])
        .arg(README_TEST)
        .env("RICK_README_WRITE", "1");
    run(&mut write)?;

    // The two pictures, from the harness's folder into the repository.
    let mut shoot = Command::new(&cargo);
    shoot
        .args(["test", "-p", "tests", "--features", "screenshots"])
        .args(["--test", "main", "--", "--ignored", "--exact"])
        .arg(README_SCREENSHOTS);
    run(&mut shoot)?;
    let pictures = meta.workspace_root.join(README_PICTURES);
    std::fs::create_dir_all(&pictures)?;
    for scheme in ["light", "dark"] {
        let from = meta
            .target_dir
            .join("screenshots")
            .join(format!("{}-readme-{scheme}.png", std::env::consts::OS));
        let to = pictures.join(format!("readme-{scheme}.png"));
        std::fs::copy(&from, &to).map_err(|e| format!("copying {}: {e}", from.display()))?;
        println!("readme: {}", to.display());
    }

    // The page as it now stands, held against the spec and the code.
    let mut check = Command::new(&cargo);
    check.args(["test", "-p", "tests", "--test", "main", "--", "readme::"]);
    run(&mut check)?;
    println!(
        "readme: {} is up to date",
        meta.workspace_root.join("README.md").display()
    );
    Ok(())
}

/// Copies the 7-Zip library and its licence from `dir` into the archive
/// plugin's folder, where the plugin looks for it first after its setting.
fn sevenzip(dir: &Path, plugins_dir: &Path) -> Result<()> {
    let target = plugins_dir.join(SEVENZIP_PLUGIN);
    std::fs::create_dir_all(&target)?;
    let library = SEVENZIP_FILES
        .iter()
        .map(|file| dir.join(file))
        .find(|path| path.is_file())
        .ok_or_else(|| format!("no {} in {}", SEVENZIP_FILES.join(" or "), dir.display()))?;
    copy(&library, &target)?;
    let (source, name) = SEVENZIP_LICENSE;
    let license = dir.join(source);
    if license.is_file() {
        std::fs::copy(&license, target.join(name))
            .map_err(|e| format!("copying {}: {e}", license.display()))?;
    } else {
        println!("7-zip: no {source} beside the library; the licence is not bundled");
    }
    println!("7-zip: {} into {}", library.display(), target.display());
    Ok(())
}

/// Copies the pdfium library the PDF previewer's setting names into the
/// bundle, beside the binary; says so when the setting is unset or names
/// nothing that is there.
fn pdfium(out: &Path) -> Result<()> {
    match pdfium_setting() {
        Some(path) if path.is_file() => {
            copy(&path, out)?;
            match path.parent() {
                Some(dir) => pdfium_licenses(dir, out),
                None => Ok(()),
            }
        }
        Some(path) if path.is_dir() => {
            for file in PDFIUM_FILES {
                let candidate = path.join(file);
                if candidate.is_file() {
                    copy(&candidate, out)?;
                }
            }
            pdfium_licenses(&path, out)
        }
        Some(path) => {
            println!(
                "pdfium: the PDF previewer's setting names {}, which is not there; not bundled",
                path.display()
            );
            Ok(())
        }
        None => {
            println!(
                "pdfium: no `library` in {}; not bundled (set it in Rick's settings, or write \
                 the file, to ship the library beside the binary)",
                config_dir().join("preview-pdf.toml").display()
            );
            Ok(())
        }
    }
}

/// Copies the licence texts a pdfium build carries into the bundle's
/// `licenses/pdfium/`. A build of `bblanchon/pdfium-binaries`, the one the
/// release downloads, has them beside the folder that holds the library
/// (`lib/`, on Windows `bin/`): `LICENSE`, pdfium's own, and `licenses/`
/// with one text for each library built into it: the font, image and
/// Unicode libraries among them. They are copied from the build the
/// library came from, so the texts are those of the binary that ships. A
/// library with no `LICENSE` there, the system's or one built by hand, is
/// bundled without them, and the task says so.
fn pdfium_licenses(library_dir: &Path, out: &Path) -> Result<()> {
    let root = library_dir.parent().unwrap_or(library_dir);
    let license = root.join("LICENSE");
    if !license.is_file() {
        println!(
            "pdfium: no LICENSE beside {}; its licence texts are not bundled",
            library_dir.display()
        );
        return Ok(());
    }
    let target = out.join(LICENSES_DIR).join("pdfium");
    std::fs::create_dir_all(&target)?;
    copy(&license, &target)?;
    let libraries = root.join("licenses");
    let count = if libraries.is_dir() {
        copy_matching(&libraries, &target, |_| true)?
    } else {
        0
    };
    println!(
        "pdfium: its licence and those of {count} libraries built into it, into {}",
        target.display()
    );
    Ok(())
}

/// Copies the notices of the standard library into the bundle's
/// `licenses/rust/`. The bundle ships that library as `libstd`, and the
/// toolchain that built it carries its notices below `sysroot` as
/// [`STD_NOTICES`]: the library's own licence and those of the crates it
/// is built from, written by the Rust project for that very release. A
/// toolchain without the file is said so and the bundle has none.
fn std_notices(sysroot: &Path, out: &Path) -> Result<()> {
    let notices = sysroot.join(STD_NOTICES);
    if !notices.is_file() {
        println!(
            "libstd: no {} in the toolchain; its notices are not bundled",
            notices.display()
        );
        return Ok(());
    }
    let target = out.join(LICENSES_DIR).join("rust");
    std::fs::create_dir_all(&target)?;
    copy(&notices, &target)
}

/// Rick's config directory on this machine, as `platform::ConfigDir`
/// computes it: `$XDG_CONFIG_HOME/rick` (or `~/.config/rick`) on Linux,
/// `~/Library/Application Support/Rick` on macOS, `%APPDATA%\Rick` on
/// Windows.
fn config_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    match std::env::consts::OS {
        "macos" => home
            .join("Library")
            .join("Application Support")
            .join("Rick"),
        "windows" => std::env::var_os("APPDATA")
            .map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
            .join("Rick"),
        _ => std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| home.join(".config"), PathBuf::from)
            .join("rick"),
    }
}

/// The PDF previewer's `library` setting: the path the user (or CI) wrote
/// into `preview-pdf.toml`, a file or the directory holding it.
fn pdfium_setting() -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir().join("preview-pdf.toml")).ok()?;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("library"))?;
    let (_, value) = line.split_once('=')?;
    let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// Copies the GStreamer runtime `RICK_GSTREAMER_DIR` names, when it names
/// one, into the media plugin's folder of the bundle's `plugins_dir`.
fn bundled_gstreamer(plugins_dir: &Path) -> Result<()> {
    match std::env::var_os("RICK_GSTREAMER_DIR") {
        Some(dir) => gstreamer(
            Path::new(&dir),
            &plugins_dir.join(GSTREAMER_PLUGIN),
            std::env::consts::OS,
        ),
        None => Ok(()),
    }
}

/// Copies the GStreamer runtime at `dir` into `plugin_dir`, the media
/// plugin's folder in a bundle for `os`, so that the plugin's package
/// holds it and the plugin finds it wherever its folder lies: beside the
/// binary or in the per-user plugins folder (specs/plugin-distribution.md
/// §4).
///
/// macOS: the libraries into `gstreamer/lib/` and the elements into
/// `gstreamer/lib/gstreamer-1.0/`. The plugin's library has a run path to
/// `gstreamer/lib/` beside itself, every library and element of the
/// official runtime has one to `../lib` and `..` of its own place, and
/// GStreamer looks for its elements in `gstreamer-1.0/` beside its
/// library; so the layout of the runtime is kept, with the folder that
/// holds the libraries named `lib`.
///
/// Windows: the DLLs into the plugin's folder itself, beside the plugin's
/// library, and the elements into `lib/gstreamer-1.0/`, where GStreamer
/// looks for them from a library that is in neither a `bin` nor a `lib`
/// folder. Windows does not search a library's own folder for what it
/// links, so the plugin host names the folder to the loader when it
/// loads the plugin (`plugins_native::Host`).
///
/// The plugin scanner is not copied on either platform: a package holds
/// no program, since *Install from file…* writes none, and GStreamer then
/// reads its elements in the process itself. Linux uses the system
/// GStreamer and copies nothing.
fn gstreamer(dir: &Path, plugin_dir: &Path, os: &str) -> Result<()> {
    let (libraries, suffix, elements) = match os {
        "macos" => {
            let lib = plugin_dir.join("gstreamer").join("lib");
            (
                (dir.join("lib"), lib.clone()),
                "dylib",
                lib.join("gstreamer-1.0"),
            )
        }
        "windows" => (
            (dir.join("bin"), plugin_dir.to_path_buf()),
            "dll",
            plugin_dir.join("lib").join("gstreamer-1.0"),
        ),
        other => {
            println!("gstreamer: {other} uses the system runtime; nothing bundled");
            return Ok(());
        }
    };
    let (from, to) = libraries;
    let mut count = copy_matching(&from, &to, |name| {
        Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(suffix))
    })?;
    count += copy_matching(&dir.join("lib").join("gstreamer-1.0"), &elements, |name| {
        Path::new(name).extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("dylib")
                || e.eq_ignore_ascii_case("so")
                || e.eq_ignore_ascii_case("dll")
        })
    })?;
    if count == 0 {
        return Err(format!("no GStreamer runtime files found under {}", dir.display()).into());
    }
    println!(
        "gstreamer: {count} files from {} into {}",
        dir.display(),
        plugin_dir.display()
    );
    Ok(())
}

/// Copies the Visual C++ runtime's libraries from `dir` — the toolset's
/// redistributable folder, `VC\Redist\MSVC\<version>\x64\Microsoft.VC143.CRT`
/// of the Visual Studio that built Rick — beside the binary, where Windows
/// looks first for every library the process loads. `rick.exe`, the kernel
/// libraries, every plugin and the GStreamer runtime import them, and a
/// machine without the Visual C++ Redistributable has none: the 0.3.0
/// archive stopped there with "VCRUNTIME140.dll was not found".
fn vcruntime(dir: &Path, out: &Path) -> Result<()> {
    let count = copy_matching(dir, out, is_vcruntime)?;
    if count == 0 {
        return Err(format!("no Visual C++ runtime libraries in {}", dir.display()).into());
    }
    println!("vcruntime: {count} files from {}", dir.display());
    Ok(())
}

/// Whether `name` is a library of the Visual C++ runtime: a `.dll` whose
/// name starts as one of [`VCRUNTIME_PREFIXES`] followed by the toolset's
/// number, whatever the case.
fn is_vcruntime(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".dll") else {
        return false;
    };
    VCRUNTIME_PREFIXES.iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// Copies the regular files of `from` whose name `keep` accepts into `to`
/// (created), skipping symbolic links (the framework's version-less
/// aliases, which would double the size); returns how many.
fn copy_matching(from: &Path, to: &Path, keep: impl Fn(&str) -> bool) -> Result<usize> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) => {
            println!("{}: {error}; skipped", from.display());
            return Ok(0);
        }
    };
    std::fs::create_dir_all(to)?;
    let mut count = 0;
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() || !meta.is_file() || !keep(&name) {
            continue;
        }
        copy(&path, to)?;
        count += 1;
    }
    Ok(count)
}

/// What `cargo metadata` tells about the workspace.
struct Metadata {
    workspace_root: PathBuf,
    target_dir: PathBuf,
    /// The `ext-*` members built as a `cdylib`: the plugins.
    plugin_crates: Vec<String>,
    /// Those of them that are separate plugins on this platform
    /// (`[package.metadata.rick]`, [`package::is_separate`]), each as its
    /// library's file name spells the crate: `ext_git`.
    separate: BTreeSet<String>,
}

fn metadata(cargo: &std::ffi::OsStr) -> Result<Metadata> {
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let target_dir = json["target_directory"]
        .as_str()
        .ok_or("cargo metadata: no target_directory")?;
    let mut plugin_crates = Vec::new();
    let mut separate = BTreeSet::new();
    for package in json["packages"].as_array().into_iter().flatten() {
        let Some(name) = package["name"].as_str() else {
            continue;
        };
        let is_cdylib = package["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|target| {
                target["crate_types"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|kind| kind == "cdylib")
            });
        if name.starts_with("ext-") && is_cdylib {
            plugin_crates.push(name.to_owned());
            let mark = &package["metadata"]["rick"]["separate"];
            if package::is_separate(mark, std::env::consts::OS)
                .map_err(|e| format!("{name}, [package.metadata.rick]: {e}"))?
            {
                separate.insert(name.replace('-', "_"));
            }
        }
    }
    plugin_crates.sort();
    let workspace_root = json["workspace_root"]
        .as_str()
        .ok_or("cargo metadata: no workspace_root")?;
    Ok(Metadata {
        workspace_root: PathBuf::from(workspace_root),
        target_dir: PathBuf::from(target_dir),
        plugin_crates,
        separate,
    })
}

/// A directory the compiler of the build names with `--print <what>`:
/// `target-libdir`, `sysroot`.
fn rustc_print(cargo: &std::ffi::OsStr, what: &str) -> Result<PathBuf> {
    // `CARGO` is the real binary inside the toolchain; its sibling `rustc`
    // is the compiler the build used. Fall back to the one on the path.
    let rustc = Path::new(cargo)
        .parent()
        .map(|dir| dir.join(exe("rustc")))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(exe("rustc")));
    let output = Command::new(&rustc).args(["--print", what]).output()?;
    if !output.status.success() {
        return Err(format!("{} --print {what} failed", rustc.display()).into());
    }
    Ok(PathBuf::from(
        String::from_utf8_lossy(&output.stdout).trim(),
    ))
}

/// The `libstd` the build links dynamically, from the toolchain cargo
/// belongs to.
fn libstd(cargo: &std::ffi::OsStr) -> Result<Vec<PathBuf>> {
    let libdir = rustc_print(cargo, "target-libdir")?;
    let prefix = format!("{}std-", std::env::consts::DLL_PREFIX);
    let mut found: Vec<PathBuf> = std::fs::read_dir(&libdir)?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with(&prefix) && n.ends_with(std::env::consts::DLL_SUFFIX)
            })
        })
        .collect();
    found.sort();
    if found.is_empty() {
        return Err(format!(
            "no {prefix}*{} in {}",
            std::env::consts::DLL_SUFFIX,
            libdir.display()
        )
        .into());
    }
    Ok(found)
}

/// Gives `command`, a program of `profile_dir` built with
/// `-C prefer-dynamic`, the dynamic library search path it needs: the
/// profile directory (the uplifted kernel dylibs), cargo's `deps` beside it,
/// the directories of `libstd` and, when `RICK_GSTREAMER_DIR` names a
/// GStreamer runtime, its `lib` and `bin` (the media plugin built with its
/// `gstreamer` feature names the libraries through `@rpath` on macOS, which
/// only the `rick` binary's run path resolves), ahead of what the variable
/// holds. Every platform's variable is set; the loader reads the one it
/// knows.
///
/// On macOS that is the fallback path, as cargo sets it. The loader looks in
/// `DYLD_LIBRARY_PATH` first, for the file name alone and even for a library
/// opened by its full path: the manifest helper, given a plugin behind the C
/// interface in `target/boundary/`, got the one of the same name in the
/// profile directory, and the bundle held the library of one kind with the
/// `plugin.toml` of the other (full.yml run 52017732659).
fn with_library_path(command: &mut Command, profile_dir: &Path, libstd: &[PathBuf]) -> Result<()> {
    let mut dirs: Vec<PathBuf> = vec![profile_dir.to_path_buf(), profile_dir.join("deps")];
    for lib in libstd {
        if let Some(dir) = lib.parent()
            && !dirs.iter().any(|known| known == dir)
        {
            dirs.push(dir.to_path_buf());
        }
    }
    if let Some(gstreamer) = std::env::var_os("RICK_GSTREAMER_DIR") {
        for sub in ["lib", "bin"] {
            let dir = Path::new(&gstreamer).join(sub);
            if dir.is_dir() {
                dirs.push(dir);
            }
        }
    }
    for var in ["LD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH", "PATH"] {
        let mut paths = dirs.clone();
        if let Some(existing) = std::env::var_os(var) {
            paths.extend(std::env::split_paths(&existing));
        }
        command.env(var, std::env::join_paths(paths)?);
    }
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} failed with {status}").into())
    }
}

fn copy(from: &Path, to_dir: &Path) -> Result<()> {
    let name = from
        .file_name()
        .ok_or_else(|| format!("no file name: {}", from.display()))?;
    std::fs::copy(from, to_dir.join(name))
        .map_err(|e| format!("copying {}: {e}", from.display()))?;
    Ok(())
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn dylib(name: &str) -> String {
    format!(
        "{}{name}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own under the system's temporary one, removed
    /// when it goes out of scope.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rick-xtask-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{e}"));
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, name).unwrap_or_else(|e| panic!("{e}"));
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// On macOS a folder in `DYLD_LIBRARY_PATH` wins over the full path a
    /// library is opened by, so the manifest helper read another library
    /// than the one it was given.
    #[test]
    fn the_search_path_does_not_win_over_a_library_s_full_path() {
        let mut command = Command::new("helper");
        with_library_path(&mut command, Path::new("profile"), &[])
            .unwrap_or_else(|e| panic!("{e}"));
        let value = |name: &str| {
            let mut set = command.get_envs().filter(|(key, _)| *key == name);
            set.next().and_then(|(_, value)| value)
        };
        assert_eq!(value("DYLD_LIBRARY_PATH"), None);
        for name in ["LD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH", "PATH"] {
            let first = value(name).and_then(|dirs| std::env::split_paths(dirs).next());
            assert_eq!(first.as_deref(), Some(Path::new("profile")), "{name}");
        }
    }

    /// The marks of the workspace's own crates (specs/plugin-distribution.md
    /// §4): fifteen separate plugins everywhere, and the media previewer with
    /// them on macOS and Windows, where the GStreamer runtime travels with
    /// it.
    #[test]
    fn the_workspace_marks_its_separate_plugins() {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let meta = metadata(&cargo).unwrap_or_else(|e| panic!("{e}"));
        let mut expected: BTreeSet<String> = [
            "ext_git",
            "ext_svn",
            "ext_zfs",
            "ext_ssh",
            "ext_vfs_s3",
            "ext_vfs_azure",
            "ext_vfs_gcs",
            "ext_preview_office",
            "ext_preview_3d",
            "ext_preview_psd",
            "ext_preview_data",
            "ext_preview_raw",
            "ext_preview_heic",
            "ext_preview_mail",
            "ext_preview_notebook",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        if std::env::consts::OS != "linux" {
            expected.insert("ext_preview_media".to_owned());
        }
        assert_eq!(meta.separate, expected);
        // Every one of them is a plugin crate, and the rest are the
        // default set.
        let plugins: BTreeSet<String> = meta
            .plugin_crates
            .iter()
            .map(|name| name.replace('-', "_"))
            .collect();
        assert!(meta.separate.is_subset(&plugins), "{:?}", meta.separate);
        assert!(plugins.contains("ext_vfs_trash") && !meta.separate.contains("ext_vfs_trash"));
    }

    /// A GStreamer installation as the official packages lay it out.
    fn runtime(root: &Scratch, libraries: &str, suffix: &str) {
        for dir in [
            libraries,
            "lib/gstreamer-1.0",
            "libexec/gstreamer-1.0",
            "lib/pkgconfig",
        ] {
            std::fs::create_dir_all(root.0.join(dir)).unwrap_or_else(|e| panic!("{e}"));
        }
        for file in [
            format!("{libraries}/gstreamer-1.0-0.{suffix}"),
            format!("{libraries}/glib-2.0-0.{suffix}"),
            format!("{libraries}/gst-launch-1.0"),
            format!("lib/gstreamer-1.0/gstcoreelements.{suffix}"),
            "lib/gstreamer-1.0/gstcoreelements.pdb".to_owned(),
            "libexec/gstreamer-1.0/gst-plugin-scanner".to_owned(),
            "lib/pkgconfig/gstreamer-1.0.pc".to_owned(),
        ] {
            std::fs::write(root.0.join(file), "x").unwrap_or_else(|e| panic!("{e}"));
        }
    }

    /// Every file under `dir`, as its path below it with `/` between the
    /// names, sorted.
    fn tree(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir)
                .unwrap_or_else(|e| panic!("{e}"))
                .filter_map(std::result::Result::ok)
            {
                let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.path().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, "", &mut out);
        out.sort();
        out
    }

    /// A file at `path` below `root`, its folders made on the way.
    fn put(root: &Path, path: &str) {
        let file = root.join(path);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{e}"));
        }
        std::fs::write(&file, path).unwrap_or_else(|e| panic!("{e}"));
    }

    /// The licence texts a pdfium build carries beside its library go into
    /// the bundle with it: pdfium's own and one per library built into it,
    /// from the layout of the build the release downloads, whether the
    /// library sits in `lib/` or, as on Windows, in `bin/`.
    #[test]
    fn pdfium_s_licence_texts_go_into_the_bundle_with_its_library() {
        for folder in ["lib", "bin"] {
            let build = Scratch::new(&format!("pdfium-build-{folder}"));
            let out = Scratch::new(&format!("pdfium-out-{folder}"));
            put(&build.0, &format!("{folder}/libpdfium.so"));
            put(&build.0, "LICENSE");
            put(&build.0, "licenses/freetype.txt");
            put(&build.0, "licenses/libjpeg_turbo.md");
            put(&build.0, "include/fpdfview.h");

            pdfium_licenses(&build.0.join(folder), &out.0).unwrap_or_else(|e| panic!("{e}"));

            assert_eq!(
                tree(&out.0),
                [
                    "licenses/pdfium/LICENSE",
                    "licenses/pdfium/freetype.txt",
                    "licenses/pdfium/libjpeg_turbo.md",
                ],
                "{folder}"
            );
            let text = std::fs::read_to_string(out.0.join("licenses/pdfium/freetype.txt"))
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(text, "licenses/freetype.txt", "the build's own text");
        }
    }

    /// A pdfium with no `LICENSE` beside its folder, the system's or one
    /// built by hand, is bundled as before and brings no `licenses/`; a
    /// build with the licence and no folder of others brings the one text.
    #[test]
    fn a_pdfium_without_licence_texts_is_bundled_without_them() {
        let build = Scratch::new("pdfium-bare");
        let out = Scratch::new("pdfium-bare-out");
        put(&build.0, "lib/libpdfium.so");
        pdfium_licenses(&build.0.join("lib"), &out.0).unwrap_or_else(|e| panic!("{e}"));
        assert!(tree(&out.0).is_empty(), "{:?}", tree(&out.0));

        put(&build.0, "LICENSE");
        pdfium_licenses(&build.0.join("lib"), &out.0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tree(&out.0), ["licenses/pdfium/LICENSE"]);
    }

    /// The standard library's notices go into the bundle from the
    /// toolchain that built it, and a toolchain without them leaves the
    /// bundle as it is.
    #[test]
    fn the_standard_library_s_notices_come_from_the_toolchain() {
        let sysroot = Scratch::new("sysroot");
        let out = Scratch::new("sysroot-out");
        std_notices(&sysroot.0, &out.0).unwrap_or_else(|e| panic!("{e}"));
        assert!(tree(&out.0).is_empty(), "{:?}", tree(&out.0));

        put(&sysroot.0, STD_NOTICES);
        put(&sysroot.0, "share/doc/rust/COPYRIGHT.html");
        std_notices(&sysroot.0, &out.0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tree(&out.0), ["licenses/rust/COPYRIGHT-library.html"]);
    }

    /// The toolchain this workspace pins has the notices where the task
    /// looks for them: a release would otherwise ship `libstd` without.
    #[test]
    fn the_pinned_toolchain_carries_the_standard_library_s_notices() {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let sysroot = rustc_print(&cargo, "sysroot").unwrap_or_else(|e| panic!("{e}"));
        let notices = sysroot.join(STD_NOTICES);
        let text = std::fs::read_to_string(&notices)
            .unwrap_or_else(|e| panic!("{}: {e}", notices.display()));
        assert!(
            text.contains("Rust Standard Library"),
            "{}",
            notices.display()
        );
    }

    /// Issue 250, item 5: the GStreamer runtime lies in the media plugin's
    /// folder, laid out so that the plugin and GStreamer itself find it
    /// from there, and nothing of it beside the binary.
    #[test]
    fn the_gstreamer_runtime_goes_into_the_media_plugin_s_folder() {
        let bundle = Scratch::new("gst-bundle");
        let plugin = bundle.0.join("plugins").join(GSTREAMER_PLUGIN);

        // macOS: the framework's `lib`, kept as `gstreamer/lib` with the
        // elements in `gstreamer-1.0` beside the libraries.
        let framework = Scratch::new("gst-macos");
        runtime(&framework, "lib", "dylib");
        gstreamer(&framework.0, &plugin, "macos").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            tree(&bundle.0),
            [
                "plugins/preview-media/gstreamer/lib/glib-2.0-0.dylib",
                "plugins/preview-media/gstreamer/lib/gstreamer-1.0-0.dylib",
                "plugins/preview-media/gstreamer/lib/gstreamer-1.0/gstcoreelements.dylib",
            ]
        );

        // Windows: the DLLs of `bin` beside the plugin's library, the
        // elements where GStreamer looks from there.
        std::fs::remove_dir_all(&plugin).unwrap_or_else(|e| panic!("{e}"));
        let installed = Scratch::new("gst-windows");
        runtime(&installed, "bin", "dll");
        gstreamer(&installed.0, &plugin, "windows").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            tree(&bundle.0),
            [
                "plugins/preview-media/glib-2.0-0.dll",
                "plugins/preview-media/gstreamer-1.0-0.dll",
                "plugins/preview-media/lib/gstreamer-1.0/gstcoreelements.dll",
            ]
        );

        // Linux uses the system's: nothing is copied. A folder that holds
        // no runtime stops the bundle.
        std::fs::remove_dir_all(&plugin).unwrap_or_else(|e| panic!("{e}"));
        gstreamer(&installed.0, &plugin, "linux").unwrap_or_else(|e| panic!("{e}"));
        assert!(!plugin.exists());
        let empty = Scratch::new("gst-empty");
        assert!(gstreamer(&empty.0, &plugin, "windows").is_err());
    }

    #[test]
    fn the_visual_c_runtime_is_told_by_its_libraries_names() {
        for name in [
            "vcruntime140.dll",
            "VCRUNTIME140_1.DLL",
            "msvcp140.dll",
            "msvcp140_atomic_wait.dll",
            "concrt140.dll",
            "vcomp140.dll",
            "vccorlib140.dll",
        ] {
            assert!(is_vcruntime(name), "{name}");
        }
        // Not the import libraries and symbols beside them, not the
        // Universal C Runtime, which is Windows' own, and no other DLL.
        for name in [
            "vcruntime140.pdb",
            "msvcprt.lib",
            "msvcp.dll",
            "vcruntime.dll",
            "ucrtbase.dll",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "kernel32.dll",
            "Microsoft.VC143.CRT.manifest",
        ] {
            assert!(!is_vcruntime(name), "{name}");
        }
    }

    #[test]
    fn the_runtime_s_libraries_land_beside_the_binary_and_a_folder_without_them_is_an_error() {
        let redist = Scratch::new("redist");
        let out = Scratch::new("bundle");
        for name in [
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "msvcp140.dll",
            "readme.txt",
        ] {
            redist.file(name);
        }
        vcruntime(&redist.0, &out.0).unwrap_or_else(|e| panic!("{e}"));
        let mut copied: Vec<String> = std::fs::read_dir(&out.0)
            .unwrap_or_else(|e| panic!("{e}"))
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        copied.sort();
        assert_eq!(
            copied,
            ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]
        );

        // A folder that holds none, and one that is not there: the bundle
        // stops, so a release never goes out without the runtime it was
        // asked to carry.
        let empty = Scratch::new("empty");
        empty.file("readme.txt");
        let error = vcruntime(&empty.0, &out.0).err().map(|e| e.to_string());
        assert!(
            error
                .as_deref()
                .is_some_and(|e| e.starts_with("no Visual C++ runtime libraries in ")),
            "{error:?}"
        );
        assert!(vcruntime(&empty.0.join("missing"), &out.0).is_err());
    }
}
