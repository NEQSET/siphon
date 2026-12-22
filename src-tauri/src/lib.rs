//! Backend of Siphon. The window (in /src) calls the commands
//! registered at the bottom of this file; all real downloading is done
//! by yt-dlp and ffmpeg running as separate programs.

mod channel;
mod download;
mod leftovers;
mod lookups;
mod net;
mod paths;
mod proc;
mod settings;
mod stats;
mod tools;
mod update;
mod ytdlp;

use paths::AppPaths;
use serde_json::Value;
use tauri::{Manager, State, WindowEvent};

/// How many channel listings may ask YouTube at the same moment.
const LISTINGS_AT_ONCE: usize = 2;

pub struct AppState {
    pub paths: AppPaths,
    pub jobs: download::Jobs,
    pub lookups: lookups::Lookups,
    pub setup_lock: tokio::sync::Mutex<()>,
    /// One slot for each channel listing that may run at a time.
    pub listing_slots: tokio::sync::Semaphore,
}

/// The saved download list, so unfinished items survive a restart.
#[tauri::command]
fn load_queue(state: State<'_, AppState>) -> Value {
    std::fs::read(state.paths.queue_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

#[tauri::command]
fn save_queue(state: State<'_, AppState>, queue: Value) -> Result<(), String> {
    std::fs::create_dir_all(&state.paths.config).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&queue).map_err(|e| e.to_string())?;
    std::fs::write(state.paths.queue_file(), json).map_err(|e| e.to_string())
}

/// The finished downloads that go with the saved download list, so a batch
/// that was interrupted comes back whole and its stats can still be saved.
#[tauri::command]
fn load_finished(state: State<'_, AppState>) -> Value {
    std::fs::read(state.paths.finished_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

#[tauri::command]
fn save_finished(state: State<'_, AppState>, rows: Value) -> Result<(), String> {
    std::fs::create_dir_all(&state.paths.config).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
    std::fs::write(state.paths.finished_file(), json).map_err(|e| e.to_string())
}

/// The uninstaller that the installer put next to the program. A copy that
/// was never installed, such as one built from the source, has none.
fn uninstaller() -> Option<std::path::PathBuf> {
    let program = std::env::current_exe().ok()?;
    let path = program.parent()?.join("uninstall.exe");
    path.is_file().then_some(path)
}

/// Whether the settings can offer to uninstall this copy.
#[tauri::command]
fn can_uninstall() -> bool {
    uninstaller().is_some()
}

/// Open the uninstaller and close Siphon, which it cannot remove while it
/// runs. The uninstaller asks once more before it removes anything.
#[tauri::command]
fn uninstall_app(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let Some(path) = uninstaller() else {
        return Err("This copy of Siphon was not installed, so there is no uninstaller. Delete its folder instead.".into());
    };
    state.jobs.kill_all();
    state.lookups.kill_all();
    tools::stop_update();
    std::process::Command::new(&path)
        .spawn()
        .map_err(|e| format!("Could not open the uninstaller: {e}"))?;
    app.exit(0);
    Ok(())
}

/// Show the download folder in File Explorer.
#[tauri::command]
fn open_download_folder(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let (_, dir) = settings::download_folder(&app, &state.paths)?;
    std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Whether this is the copy from the ZIP file, which is replaced by hand
/// instead of updating itself.
#[tauri::command]
fn is_portable() -> bool {
    paths::portable_data().is_some()
}

#[tauri::command]
fn opened_from_zip() -> bool {
    paths::opened_from_zip()
}

/// Open the page with the newest version in the browser.
#[tauri::command]
fn open_releases_page() -> Result<(), String> {
    tauri_plugin_opener::open_url("https://github.com/NEQSET/siphon/releases/latest", None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Some(data) = paths::portable_data() {
        // The window's own data would otherwise go into the user's profile.
        // SAFETY: nothing else runs yet that could be reading the environment.
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", data.join("window")) };
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Finds and installs new versions of Siphon (see update.rs).
            app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
            app.manage(update::PendingUpdate::default());
            if paths::portable_data().is_some() {
                // Tauri makes this folder for the window's data, which is kept elsewhere
                // here. Goes only when it is empty.
                if let Ok(unused) = app.path().app_local_data_dir() {
                    let _ = std::fs::remove_dir(unused);
                }
            }
            let paths = AppPaths::resolve(app.handle())?;
            // What earlier updates left in the temporary folder goes now, off to the side.
            let product = app.config().product_name.clone().unwrap_or_default();
            std::thread::spawn(move || leftovers::remove_old_update_folders(&product));
            app.manage(AppState {
                paths,
                jobs: download::Jobs::default(),
                lookups: lookups::Lookups::default(),
                setup_lock: tokio::sync::Mutex::new(()),
                listing_slots: tokio::sync::Semaphore::new(LISTINGS_AT_ONCE),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Don't leave yt-dlp running in the background after the window closes.
            if let WindowEvent::Destroyed = event {
                let state = window.state::<AppState>();
                state.jobs.kill_all();
                state.lookups.kill_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            tools::tools_present,
            tools::init_tools,
            tools::check_updates,
            settings::get_settings,
            settings::save_settings,
            ytdlp::analyze,
            channel::list_channel,
            lookups::cancel_lookup,
            download::start_download,
            download::cancel_download,
            download::discard_partials,
            stats::save_stats,
            load_queue,
            save_queue,
            load_finished,
            save_finished,
            open_download_folder,
            can_uninstall,
            uninstall_app,
            is_portable,
            opened_from_zip,
            open_releases_page,
            update::app_version,
            update::check_app_update,
            update::install_app_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
