#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod application;
mod bindings;
mod config;
mod mods;
mod pcsetup;
mod process;
mod runtimes;
mod save_import;
mod settings;
mod system;
mod updater;

use application::Launcher;
use std::{fs, path::Path};
use system::{cpu, hardware};
use tauri::{Manager, WindowEvent};

/// The build's identity (`build.rs`), kept in the executable as
/// `KOVAK-BUILD-ID:<id>;` for scripts/build-release.ps1 to check.
#[used]
static BUILD_ID: &str = concat!("KOVAK-BUILD-ID:", env!("KOVAK_BUILD_ID"), ";");

#[cfg(windows)]
fn window_error_message(error: &str, runtime_available: bool) -> String {
    let mut message = format!("Project Kovak could not open the launcher window.\n\n{error}");
    if !runtime_available {
        message.push_str(
            "\n\nThe launcher uses Microsoft Edge WebView2 to display its interface. \
             Windows could not detect the runtime. Install or repair the Evergreen WebView2 Runtime, \
             then reopen the launcher.\n\nhttps://developer.microsoft.com/en-us/microsoft-edge/webview2/",
        );
    }
    message
}

#[cfg(windows)]
fn show_window_error(error: &tauri::Error) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, w};

    let message = window_error_message(&error.to_string(), tauri::webview_version().is_ok());
    // The webview failed to open, so there is no parent window or web UI to show this error.
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("Project Kovak Launcher"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(all(test, windows))]
#[test]
fn webview_guidance_only_appears_when_runtime_detection_fails() {
    let missing = window_error_message("window creation failed", false);
    assert!(missing.contains("window creation failed"));
    assert!(missing.contains("Evergreen WebView2 Runtime"));
    let other = window_error_message("access denied", true);
    assert!(other.contains("access denied"));
    assert!(!other.contains("WebView2"));
}

fn main() {
    std::hint::black_box(BUILD_ID);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            updater::cleanup_old_launcher();
            let portable = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned))
                .filter(|dir| portable_directory(dir));
            let base = if let Some(dir) = portable {
                dir
            } else {
                app.path().app_config_dir()?
            };
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher::new(base));
            let window = &app.config().app.windows[0];
            let result = tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .build();
            #[cfg(windows)]
            if let Err(error) = &result {
                show_window_error(error);
            }
            result?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if !updater::begin_close() {
                    api.prevent_close();
                    return;
                }
                let _ = window.state::<Launcher>().stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            application::commands::session::bootstrap,
            application::commands::session::hardware_info,
            application::commands::session::check_path,
            application::commands::preferences::save_config,
            application::commands::preferences::load_settings,
            application::commands::preferences::save_settings,
            application::commands::preferences::load_bindings,
            application::commands::preferences::save_bindings,
            application::commands::preferences::reset_bindings,
            application::commands::execution::start_process,
            application::commands::execution::stop_process,
            application::commands::execution::runtime_status,
            application::commands::execution::install_runtimes,
            application::commands::execution::import_runtime,
            application::commands::updates::check_update,
            application::commands::updates::previous_releases,
            application::commands::updates::install_update,
            application::commands::files::open_logs,
            application::commands::files::open_cache,
            application::commands::mods::list_mods,
            application::commands::mods::check_mods_dir,
            application::commands::mods::toggle_mod,
            application::commands::mods::open_mods_folder,
            application::commands::mods::toggle_vise,
            application::commands::mods::toggle_vise_item,
            application::commands::files::open_link,
            application::commands::maintenance::pc_checks,
            application::commands::maintenance::pc_fix,
            application::commands::maintenance::find_saves,
            application::commands::maintenance::import_saves,
        ])
        .run(tauri::generate_context!())
        .expect("Project Kovak Launcher failed to start");
}

fn portable_directory(dir: &Path) -> bool {
    dir.join("launcher-config.json").is_file() || dir.join("kovak-portable.txt").is_file()
}

#[test]
fn portable_mode_accepts_a_marker_or_an_existing_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    assert!(!portable_directory(dir));
    let marker = dir.join("kovak-portable.txt");
    fs::write(&marker, b"").unwrap();
    assert!(portable_directory(dir));
    assert!(!dir.join("launcher-config.json").exists());
    fs::remove_file(&marker).unwrap();
    fs::create_dir(&marker).unwrap();
    assert!(!portable_directory(dir));
    fs::write(dir.join("launcher-config.json"), b"{}").unwrap();
    assert!(portable_directory(dir));
}
