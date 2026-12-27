//! The `kition` command line in this installation, for other AI apps (`kition_api::KitionCommand`):
//! where the packager put it (`src-tauri/scripts/bundled-command.mjs`), and which process puts it in
//! the Kition home. That is Windows' installer, by the argument [`PLACE_FLAG`], and on every start the
//! process with the main window; a workspace window's process does so only when the person asks for it
//! there. Windows' uninstaller has it taken away, by [`REMOVE_FLAG`]; macOS and Linux have no
//! uninstaller, and the settings page says to turn it off first. Nothing of it happens while
//! `one_install` is off.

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
/// Takes the command away and ends: `Kition --kition-remove-command`. What an app is using stays, and so
/// does the command of another installed Kition; no failure keeps Kition from being uninstalled.
pub const REMOVE_FLAG: &str = "--kition-remove-command";
/// The installer and the uninstaller wait for it: all of it takes no longer than ten seconds.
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

/// Does what [`PLACE_FLAG`] or [`REMOVE_FLAG`] in `args` asks, `true`; `false` when neither is there. The
/// installer and the uninstaller wait for it, so a Kition that brings no command says so and ends before
/// the app's `context` is built.
pub fn flagged(args: &[String], context: impl FnOnce() -> tauri::Context<tauri::Wry>) -> bool {
    flagged_in(args, one_install, context)
}

fn flagged_in(
    args: &[String],
    brings: impl FnOnce() -> bool,
    context: impl FnOnce() -> tauri::Context<tauri::Wry>,
) -> bool {
    let asked = |flag: &str| args.iter().any(|arg| arg == flag);
    let (place_it, remove_it) = (asked(PLACE_FLAG), asked(REMOVE_FLAG));
    if !place_it && !remove_it {
        return false;
    }
    if !brings() {
        println!("this Kition brings no kition command");
        return true;
    }
    if let Ok(env) = DesktopEnv::resolve(args) {
        crate::init_logging(&env.log_file);
    }
    if place_it {
        place(&context());
    } else {
        remove(&context());
    }
    true
}

/// [`REMOVE_FLAG`]: what the uninstaller's log gets is the answer.
fn remove(context: &tauri::Context<tauri::Wry>) {
    let command = command(context.package_info(), &[], false);
    let removed = command
        .as_ref()
        .map(|command| command.uninstall(INSTALLER_PATIENCE));
    match removed {
        Some(Ok(true)) => {
            println!("the kition command is taken away");
            // No Kition comes back to delete it.
            for file in command.iter().flat_map(KitionCommand::stays) {
                println!(
                    "an AI app is still using it: once the app is closed, {} can be deleted",
                    file.display()
                );
            }
        }
        Some(Ok(false)) => println!("the kition command is or may be another Kition's and stays"),
        Some(Err(error)) => println!("the kition command is not all taken away: {error}"),
        None => println!("there is no kition command to take away"),
    }
}

/// [`PLACE_FLAG`]: what the installer's log gets is the answer. Kition's own log has the reason.
fn place(context: &tauri::Context<tauri::Wry>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kition_that_brings_no_command_ends_without_building_the_app() {
        let context = || -> tauri::Context<tauri::Wry> { panic!("the app's context was built") };
        let args = |word: &str| ["Kition", word].map(str::to_owned);
        for flag in [PLACE_FLAG, REMOVE_FLAG] {
            assert!(flagged_in(&args(flag), || false, context), "{flag}");
        }
        assert!(!flagged_in(&args("notes.md"), || true, context));
    }
}
