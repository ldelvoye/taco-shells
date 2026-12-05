use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use taco_identity::{DEVELOPMENT, Identity, PROGRAMS_PATH};

use crate::build::{Channel, Profile};
use crate::bundle::{self, Options};
use crate::repo;

const INSTALL_DIR_VARIABLE: &str = "TACO_SHELLS_INSTALL_DIR";
const DEFAULT_INSTALL_DIR: &str = "/Applications";

pub fn run() -> Result<(), String> {
    let installed = installed_path(&DEVELOPMENT);
    let options = Options {
        profile: Profile::Release,
        channel: Channel::Development,
        zip: false,
        icon: true,
        drive: false,
        config_dir: None,
    };
    let bundled = bundle::create(&options)?;
    let was_running = is_running(&installed)?;
    put_in_place(&bundled.app, &installed, &DEVELOPMENT)?;
    if was_running {
        println!(
            "{} is still running the build it was started as. Quit and reopen it to run this one.",
            installed.display()
        );
    }
    Ok(())
}

/// Where a channel's app is installed: `/Applications`, or `TACO_SHELLS_INSTALL_DIR`.
pub fn installed_path(identity: &Identity) -> PathBuf {
    let configured = env::var_os(INSTALL_DIR_VARIABLE);
    let install_dir = match configured {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(DEFAULT_INSTALL_DIR),
    };
    install_dir.join(format!("{}.app", identity.application_name))
}

/// Copies `app` over `installed`, moving the copy it replaces to the Trash, where a running app keeps running from it.
pub fn put_in_place(app: &Path, installed: &Path, identity: &Identity) -> Result<(), String> {
    let Some(install_dir) = installed.parent() else {
        return Err(format!("{} has no folder", installed.display()));
    };
    // Staged in the install folder so the final rename stays on one volume and cannot leave half an app.
    let staged = install_dir.join(format!(".taco-shells-install.{}", std::process::id()));
    let mut ditto = Command::new("ditto");
    ditto.arg(app);
    ditto.arg(&staged);
    if let Err(error) = repo::run(&mut ditto) {
        discard(&staged);
        return Err(error);
    }

    let mut trashed = None;
    if installed.exists() {
        let trash_path = trash_path(identity)?;
        if let Err(error) = fs::rename(installed, &trash_path) {
            discard(&staged);
            return Err(format!(
                "could not move {} to {}: {error}",
                installed.display(),
                trash_path.display()
            ));
        }
        trashed = Some(trash_path);
    }

    if let Err(error) = fs::rename(&staged, installed) {
        if let Some(trash_path) = trashed {
            let _ = fs::rename(&trash_path, installed);
        }
        discard(&staged);
        return Err(format!(
            "could not move {} to {}: {error}",
            staged.display(),
            installed.display()
        ));
    }

    println!("installed {}", installed.display());
    Ok(())
}

pub(crate) fn is_running(installed: &Path) -> Result<bool, String> {
    let pattern = format!("{}/{PROGRAMS_PATH}/", installed.display());
    let mut pgrep = Command::new("pgrep");
    // -a: macOS pgrep leaves out its own ancestors, and the app is one when this runs in one of its terminals.
    pgrep.args(["-a", "-f", &pattern]);
    let output = pgrep
        .output()
        .map_err(|error| format!("could not check whether the app runs, pgrep: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "could not check whether the app runs, pgrep failed: {}",
            output.status
        )),
    }
}

fn trash_path(identity: &Identity) -> Result<PathBuf, String> {
    let home = match env::var_os("HOME") {
        Some(home) => home,
        None => return Err("HOME is not set".to_string()),
    };
    let mut date = Command::new("date");
    date.arg("+%Y%m%d-%H%M%S");
    let Some(timestamp) = repo::capture(&mut date) else {
        return Err("date failed".to_string());
    };
    let name = format!("{} {timestamp}.app", identity.application_name);
    Ok(PathBuf::from(home).join(".Trash").join(name))
}

fn discard(staged: &Path) {
    let _ = fs::remove_dir_all(staged);
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    use taco_identity::APP_PROGRAM;

    use super::*;

    const ASKED_ABOUT_VARIABLE: &str = "TACO_XTASK_TEST_ASKED_ABOUT";
    const FOUND_RUNNING: i32 = 10;
    const FOUND_NOTHING: i32 = 11;

    // Run a second time by the stand-in app it writes, with the app's path in the environment: that run is the
    // descendant that asks.
    #[test]
    fn an_app_counts_as_running_to_a_check_started_from_inside_it() {
        if let Some(asked_about) = env::var_os(ASKED_ABOUT_VARIABLE) {
            let running = is_running(Path::new(&asked_about)).unwrap();
            if running {
                std::process::exit(FOUND_RUNNING);
            }
            std::process::exit(FOUND_NOTHING);
        }

        let scratch_name = format!("taco-running-check-test-{}", std::process::id());
        let scratch = env::temp_dir().join(scratch_name);
        let installed = scratch.join("Stand In.app");
        let programs = installed.join(PROGRAMS_PATH);
        fs::create_dir_all(&programs).unwrap();
        let stand_in = programs.join(APP_PROGRAM);
        // The exit after it keeps the shell, whose command line carries the app's path, alive as the parent.
        fs::write(&stand_in, "#!/bin/sh\n\"$@\"\nexit $?\n").unwrap();
        let executable = fs::Permissions::from_mode(0o755);
        fs::set_permissions(&stand_in, executable).unwrap();

        let this_test = "an_app_counts_as_running_to_a_check_started_from_inside_it";
        let mut from_inside = Command::new(&stand_in);
        from_inside.arg(env::current_exe().unwrap());
        from_inside.arg(this_test);
        from_inside.env(ASKED_ABOUT_VARIABLE, &installed);
        from_inside.stdout(Stdio::null());
        let status = from_inside.status().unwrap();
        let _ = fs::remove_dir_all(&scratch);

        assert_eq!(status.code(), Some(FOUND_RUNNING));
    }
}
