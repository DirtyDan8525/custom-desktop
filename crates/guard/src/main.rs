//! The guard. It starts the desktop app, and if the app ever crashes it puts the Windows
//! taskbar back first and then starts the app again.
#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    use std::process::Command;

    use cd_core::{logfile, paths::Paths, restart::RestartPolicy, supervise};
    use cd_win::{instance::Instance, taskbar};
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MessageBoxW};
    use windows::core::w;

    let Some(_only_one) = Instance::claim(w!("Local\\CustomDesktop.Guard")) else { return };
    let Some(paths) = Paths::from_env() else { return };
    let marker = paths.taskbar_marker();

    // Left over from a power cut or a guard that was killed.
    taskbar::restore(&marker);

    let _ = paths.create();
    let _ = logfile::start(&paths.log("guard"));

    let Some(app) = std::env::current_exe().ok().map(|exe| exe.with_file_name("custom-desktop.exe")) else {
        return;
    };
    log::info!("guard {} started", env!("CARGO_PKG_VERSION"));

    let ended = supervise::supervise(
        || {
            let mut command = Command::new(&app);
            command.arg("--run");
            command
        },
        RestartPolicy::default(),
        |_| {
            if taskbar::restore(&marker) {
                log::info!("the Windows taskbar was brought back");
            }
        },
    );
    // Also after a normal stop, in case the app was closed before it could tidy up.
    taskbar::restore(&marker);

    match ended {
        Ok(supervise::Ended::Stopped(code)) => log::info!("the desktop app stopped (exit code {code})"),
        failed => {
            log::error!("left off: {failed:?}");
            unsafe {
                MessageBoxW(
                    None,
                    w!(
                        "Custom Desktop kept crashing, so it has been turned off. Your normal Windows taskbar is back.\n\nDetails are in the log files."
                    ),
                    w!("Custom Desktop"),
                    MB_ICONWARNING,
                )
            };
        }
    }
}

#[cfg(not(windows))]
fn main() {}
