//! Midlander's shell: window, native menus and file access, for the desktop
//! (macOS, Windows, Linux) and Android.
//!
//! The screenplay model, editing, .fadein parsing and pagination all live in
//! the TypeScript packages. This side only does what a webview can't: native
//! menus, the Open and Save dialogs, and reading and writing files.
//!
//! On Android there are no menus (the interface shows its own toolbar), and
//! files are opened and saved through the system's file picker, which hands
//! over content:// addresses rather than paths.

#[cfg(desktop)]
mod desktop;
mod script;

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use script::{RawScript, SavedScript};

#[cfg(desktop)]
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct MenuState {
    open: bool,
    dirty: bool,
    can_undo: bool,
    can_redo: bool,
}

fn emit_result(app: &AppHandle, result: Result<RawScript, String>) {
    let _ = match result {
        Ok(script) => app.emit("script-opened", script),
        Err(message) => app.emit("script-open-failed", message),
    };
}

#[tauri::command]
fn open_script(app: AppHandle) {
    let handle = app.clone();
    #[allow(unused_mut)]
    let mut dialog = app.dialog().file().add_filter("Screenplays", &["midlander", "fadein"]);
    #[cfg(desktop)]
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_file(move |picked| {
        let Some(picked) = picked else { return }; // cancelled
        #[cfg(desktop)]
        let result = picked
            .into_path()
            .map_err(|e| format!("That file couldn't be opened: {e}"))
            .and_then(|p| script::read_script(&p));
        #[cfg(mobile)]
        let result = mobile::read_picked(&handle, picked);
        emit_result(&handle, result);
    });
}

/// Used when a file is dragged onto the window.
#[tauri::command]
fn load_script(path: String) -> Result<RawScript, String> {
    #[cfg(desktop)]
    return script::read_script(Path::new(&path));
    #[cfg(mobile)]
    return Err(format!("{path} can't be opened this way on this device."));
}

/// Saves the script. With no path (a new script, or one opened from Fade In),
/// asks where to save it first. Returns None if the person cancels.
#[tauri::command]
async fn save_script(app: AppHandle, path: Option<String>, suggested_name: String, json: String) -> Result<Option<SavedScript>, String> {
    #[cfg(desktop)]
    {
        let target = match path {
            Some(p) => PathBuf::from(p),
            None => {
                let mut dialog = app
                    .dialog()
                    .file()
                    .add_filter("Midlander script", &["midlander"])
                    .set_file_name(suggested_name);
                if let Some(window) = app.get_webview_window("main") {
                    dialog = dialog.set_parent(&window);
                }
                let Some(picked) = dialog.blocking_save_file() else { return Ok(None) };
                script::midlander_path(picked.into_path().map_err(|e| e.to_string())?)
            }
        };
        script::write_midlander(&target, &json).map_err(|e| format!("{} couldn't be saved: {e}", script::file_name(&target)))?;
        Ok(Some(SavedScript { name: script::file_name(&target), path: target.to_string_lossy().into_owned() }))
    }
    #[cfg(mobile)]
    {
        mobile::save(&app, path, suggested_name, &json)
    }
}

#[tauri::command]
fn set_menu_state(app: AppHandle, state: MenuState) -> Result<(), String> {
    #[cfg(desktop)]
    {
        let shell = app.state::<desktop::Shell>();
        for item in &shell.doc_items {
            item.set_enabled(state.open).map_err(|e| e.to_string())?;
        }
        shell.undo.set_enabled(state.open && state.can_undo).map_err(|e| e.to_string())?;
        shell.redo.set_enabled(state.open && state.can_redo).map_err(|e| e.to_string())?;
        *shell.dirty.lock().unwrap() = state.open && state.dirty;
    }
    #[cfg(mobile)]
    let _ = (app, state); // No menus on Android.
    Ok(())
}

/// Called by the interface once unsaved changes have been dealt with.
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Called by the interface once it is listening for opened scripts.
#[tauri::command]
fn shell_ready(app: AppHandle, requests: State<'_, OpenRequests>) {
    *requests.ready.lock().unwrap() = true;
    #[cfg(desktop)]
    {
        let pending: Vec<PathBuf> = std::mem::take(&mut *requests.pending.lock().unwrap());
        // Midlander shows one script at a time, so only the last one asked for is opened.
        if let Some(path) = pending.last() {
            desktop::send_script(&app, path);
        }
    }
    #[cfg(mobile)]
    let _ = app;
}

#[cfg(desktop)]
use desktop::OpenRequests;

#[cfg(mobile)]
#[derive(Default)]
struct OpenRequests {
    ready: std::sync::Mutex<bool>,
}

#[cfg(mobile)]
mod mobile {
    //! Android: files come from and go to the system file picker.

    use std::io::Write;

    use tauri::AppHandle;
    use tauri_plugin_dialog::{DialogExt, FilePath};
    use tauri_plugin_fs::{FsExt, OpenOptions};

    use crate::script::{self, RawScript, SavedScript};

    pub fn read_picked(app: &AppHandle, picked: FilePath) -> Result<RawScript, String> {
        let location = picked.to_string();
        let bytes = app.fs().read(picked).map_err(|e| format!("That file couldn't be opened: {e}"))?;
        let hint = script::kind_of(std::path::Path::new(&script::name_from_uri(&location)));
        let mut raw = script::parse_script(script::name_from_uri(&location), location.clone(), &bytes, hint)?;
        raw.name = script::display_name(&location, raw.kind);
        Ok(raw)
    }

    pub fn save(app: &AppHandle, path: Option<String>, suggested_name: String, json: &str) -> Result<Option<SavedScript>, String> {
        if let Some(p) = path {
            // Saving back to a script opened from the file picker. Android may
            // only have given read access: then ask where to save instead.
            if let Ok(target) = p.parse::<FilePath>() {
                if let Ok(saved) = write_to(app, target, &suggested_name, json) {
                    return Ok(Some(saved));
                }
            }
        }
        let dialog = app.dialog().file().add_filter("Midlander script", &["midlander"]).set_file_name(&suggested_name);
        let Some(target) = dialog.blocking_save_file() else { return Ok(None) };
        write_to(app, target, &suggested_name, json).map(Some)
    }

    fn write_to(app: &AppHandle, target: FilePath, suggested_name: &str, json: &str) -> Result<SavedScript, String> {
        let location = target.to_string();
        let name = script::name_from_uri(&location);
        if name.to_ascii_lowercase().ends_with(".fadein") {
            return Err("Midlander only saves Midlander (.midlander) scripts.".into());
        }
        let bytes = script::midlander_bytes(json)?;
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        let mut file = app.fs().open(target, opts).map_err(|e| format!("The script couldn't be saved: {e}"))?;
        file.write_all(&bytes).map_err(|e| format!("The script couldn't be saved: {e}"))?;
        let _ = file.sync_all();
        let shown = if script::kind_of(std::path::Path::new(&name)).is_some() { name } else { suggested_name.to_string() };
        Ok(SavedScript { name: shown, path: location })
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();

    // On Windows and Linux, double-clicking a script while Midlander is running
    // starts a second copy; it hands the file to the running one and quits.
    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
        for path in desktop::scripts_in_args(args) {
            desktop::request_open(app, path);
        }
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));

    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_fs::init());

    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .manage(OpenRequests::default())
        .invoke_handler(tauri::generate_handler![open_script, load_script, save_script, set_menu_state, quit_app, shell_ready]);

    #[cfg(desktop)]
    let builder = builder
        .setup(|app| {
            let (menu, shell) = desktop::build_menu(app.handle())?;
            app.set_menu(menu)?;
            app.manage(shell);
            // A script double-clicked to launch Midlander (Windows and Linux pass it as an argument).
            for path in desktop::scripts_in_args(std::env::args()) {
                desktop::request_open(app.handle(), path);
            }
            Ok(())
        })
        // Every menu command is carried out by the interface, which knows about
        // unsaved changes and the selection.
        .on_menu_event(|app, event| desktop::emit_menu(app, event.id().as_ref()))
        .on_window_event(|window, event| {
            // Closing the window with unsaved changes asks first (the interface decides).
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if desktop::has_unsaved_changes(window.app_handle()) {
                    api.prevent_close();
                    desktop::emit_menu(window.app_handle(), "close-window");
                }
            }
        });

    let app = builder.build(tauri::generate_context!()).expect("error while starting Midlander");

    app.run(|_app, _event| {
        #[cfg(desktop)]
        match _event {
            // Quitting another way (e.g. from the Dock) also asks about unsaved changes.
            tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                if desktop::has_unsaved_changes(_app) {
                    api.prevent_exit();
                    desktop::emit_menu(_app, "quit");
                }
            }
            // macOS: a script double-clicked in Finder, dropped on the Dock icon or opened with "Open With".
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Opened { urls } => {
                for url in urls {
                    if let Ok(path) = url.to_file_path() {
                        if script::kind_of(&path).is_some() {
                            desktop::request_open(_app, path);
                        }
                    }
                }
            }
            _ => {}
        }
    });
}
