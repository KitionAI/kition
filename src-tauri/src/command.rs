//! The `kition` command line in this installation, for other AI apps (`kition_api::KitionCommand`):
//! where the packager put it (`src-tauri/scripts/bundled-command.mjs`), and which process puts it in
//! the Kition home. That is Windows' installer, by the argument [`PLACE_FLAG`], and on every start the
//! process with the main window; a workspace window's process does so only when the person asks for it
//! there. Nothing of it happens while `one_install` is off.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kition_api::{COMMAND_PATIENCE, CommandState, KitionCommand};
use tauri::utils::PackageInfo;
use tauri::utils::assets::AssetKey;
use tauri::utils::platform::{current_exe, resource_dir};

use crate::env::{DesktopEnv, env_value};

/// Puts the command in place and ends: `Kition --kition-place-command`. It does not matter whether a
/// Kition is open, and no failure is one of the installation's.
pub const PLACE_FLAG: &str = "--kition-place-command";
/// The installer waits for it: all of it takes no longer than ten seconds.
const INSTALLER_PATIENCE: Duration = Duration::from_secs(8);

fn one_install() -> bool {
    kition_core::config::one_install(&|name| Some(env_value(name)))
}

/// The command for the kits of `manifests`; `places`: this process is about to put it in place.
fn command(package: &PackageInfo, manifests: &[String], places: bool) -> Option<KitionCommand> {
    KitionCommand::new(
        program(package)?,
        manifests,
        &package.version.to_string(),
        places,
        // `tauri dev` also builds for release: that Kition is no installed one either.
        cfg!(debug_assertions) || tauri::is_dev(),
    )
}

/// The program's file in this installation. In macOS's app it is beside Kition's own program, where
/// the packager signs it, under a name that is not Kition's in small letters.
fn program(package: &PackageInfo) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return Some(current_exe().ok()?.with_file_name("kition-cli"));
    }
    let resources = resource_dir(package, &tauri::Env::default()).ok()?;
    Some(if cfg!(windows) {
        resources.join("resources").join("bin").join("kition.exe")
    } else {
        resources.join("bin").join("kition")
    })
}

/// At the start of Kition, before its runtime: the runtime tells the page of the command
/// (`kition_api::register_command`), and Kition does not wait until it is in place.
pub fn start(package: &PackageInfo, manifests: &[String], is_workspace_window: bool) {
    if !one_install() {
        return;
    }
    let Some(command) = command(package, manifests, !is_workspace_window) else {
        return;
    };
    let command = Arc::new(command);
    kition_api::register_command(command.clone());
    if !is_workspace_window {
        std::thread::spawn(move || command.settle(COMMAND_PATIENCE));
    }
}

/// [`PLACE_FLAG`]: what the installer's log gets is the answer. Kition's own log has the reason.
pub fn place(context: &tauri::Context<tauri::Wry>, args: &[String]) {
    if !one_install() {
        println!("this Kition brings no kition command");
        return;
    }
    if let Ok(env) = DesktopEnv::resolve(args) {
        crate::init_logging(&env.log_file);
    }
    let assets = context.assets();
    let paths: Vec<String> = assets.iter().map(|(path, _)| path.into_owned()).collect();
    let manifests = crate::bundled_kit_manifests(paths, |path| {
        assets
            .get(&AssetKey::from(path))
            .map(std::borrow::Cow::into_owned)
    });
    let state = command(context.package_info(), &manifests, true)
        .map(|command| command.settle(INSTALLER_PATIENCE));
    match state {
        Some(CommandState::Placed) => println!("the kition command is in place"),
        Some(CommandState::Refused(error)) => {
            println!("the kition command is not in place: {error}");
        }
        Some(CommandState::Off(_)) => println!("the kition command is turned off"),
        Some(CommandState::Left(_, error)) => {
            println!("the kition command is turned off and is still there: {error}");
        }
        Some(CommandState::Placing) | None => println!("the kition command is not in place"),
    }
}
