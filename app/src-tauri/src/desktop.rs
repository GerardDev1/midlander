//! Desktop-only parts of the shell: native menus, windows, and scripts
//! opened from Finder or Explorer.
//!
//! Every menu item here does something. Items for features that aren't built
//! yet are left out rather than shown disabled or as placeholders.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::menu::{AboutMetadataBuilder, Menu, MenuBuilder, MenuItem, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::script::{kind_of, read_script};

/// Menu items whose state follows the document, and whether it has unsaved changes.
pub struct Shell {
    /// Enabled only while a script is open (Close, Save, Format…).
    pub doc_items: Vec<MenuItem<Wry>>,
    pub undo: MenuItem<Wry>,
    pub redo: MenuItem<Wry>,
    pub dirty: Mutex<bool>,
}

/// Scripts the system asked Midlander to open (double-clicked in Finder or
/// Explorer, dropped on the Dock icon, "Open With"). They wait here until the
/// interface is listening, so a script that launches the app isn't lost.
#[derive(Default)]
pub struct OpenRequests {
    pub ready: Mutex<bool>,
    pub pending: Mutex<Vec<PathBuf>>,
}

pub fn send_script(app: &AppHandle, path: &Path) {
    let _ = match read_script(path) {
        Ok(script) => app.emit("script-opened", script),
        Err(message) => app.emit("script-open-failed", message),
    };
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn request_open(app: &AppHandle, path: PathBuf) {
    let Some(requests) = app.try_state::<OpenRequests>() else { return };
    if *requests.ready.lock().unwrap() {
        send_script(app, &path);
    } else {
        requests.pending.lock().unwrap().push(path);
    }
}

/// Script files among command-line arguments (how Windows passes a double-clicked file).
pub fn scripts_in_args<I: IntoIterator<Item = String>>(args: I) -> Vec<PathBuf> {
    args.into_iter()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| kind_of(p).is_some())
        .collect()
}

pub fn emit_menu(app: &AppHandle, id: &str) {
    let _ = app.emit("menu", id);
}

pub fn has_unsaved_changes(app: &AppHandle) -> bool {
    app.try_state::<Shell>().map(|s| *s.dirty.lock().unwrap()).unwrap_or(false)
}

pub fn item(app: &AppHandle, id: &str, text: &str, accel: Option<&str>, enabled: bool) -> tauri::Result<MenuItem<Wry>> {
    let mut b = MenuItemBuilder::with_id(id, text).enabled(enabled);
    if let Some(a) = accel {
        b = b.accelerator(a);
    }
    b.build(app)
}

pub fn build_menu(app: &AppHandle) -> tauri::Result<(Menu<Wry>, Shell)> {
    let mac = cfg!(target_os = "macos");
    let about = AboutMetadataBuilder::new()
        .name(Some("Midlander"))
        .version(Some(app.package_info().version.to_string()))
        .comments(Some("A desktop screenwriting application."))
        .build();

    // File
    let close = item(app, "close", "Close", Some("CmdOrCtrl+W"), false)?;
    let save = item(app, "save", "Save", Some("CmdOrCtrl+S"), false)?;
    let save_as = item(app, "save-as", "Save As…", Some("Shift+CmdOrCtrl+S"), false)?;
    let mut file = SubmenuBuilder::new(app, "File")
        .item(&item(app, "new", "New", Some("CmdOrCtrl+N"), true)?)
        .item(&item(app, "open", "Open…", Some("CmdOrCtrl+O"), true)?)
        .separator()
        .item(&close)
        .item(&save)
        .item(&save_as);
    if !mac {
        file = file.separator().item(&item(app, "quit", "Exit", None, true)?);
    }

    // Edit
    let undo = item(app, "undo", "Undo", Some("CmdOrCtrl+Z"), false)?;
    let redo = item(app, "redo", "Redo", Some(if mac { "Shift+Cmd+Z" } else { "Ctrl+Y" }), false)?;
    let select_all = item(app, "select-all", "Select All", Some("CmdOrCtrl+A"), false)?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .item(&undo)
        .item(&redo)
        .separator()
        .cut()
        .copy()
        .paste()
        .separator()
        .item(&select_all);

    let view = SubmenuBuilder::new(app, "View")
        .item(&item(app, "zoom-in", "Zoom In", Some("CmdOrCtrl+="), true)?)
        .item(&item(app, "zoom-out", "Zoom Out", Some("CmdOrCtrl+-"), true)?)
        .item(&item(app, "zoom-reset", "Zoom 100%", Some("Alt+Shift+CmdOrCtrl+0"), true)?);

    // Format: the elements in Fade In's order and shortcuts, then text styles.
    let elements = [
        ("element-1", "Scene Heading", "CmdOrCtrl+1"),
        ("element-2", "Action", "CmdOrCtrl+2"),
        ("element-3", "Character", "CmdOrCtrl+3"),
        ("element-4", "Parenthetical", "CmdOrCtrl+4"),
        ("element-5", "Dialogue", "CmdOrCtrl+5"),
        ("element-6", "Transition", "CmdOrCtrl+6"),
        ("element-7", "Shot", "CmdOrCtrl+7"),
        ("element-0", "Unformatted Text", "CmdOrCtrl+0"),
    ];
    let mut format_items = Vec::new();
    for (id, text, accel) in elements {
        format_items.push(item(app, id, text, Some(accel), false)?);
    }
    let marks = [("bold", "Bold", "CmdOrCtrl+B"), ("italic", "Italic", "CmdOrCtrl+I"), ("underline", "Underline", "CmdOrCtrl+U")];
    let mut mark_items = Vec::new();
    for (id, text, accel) in marks {
        mark_items.push(item(app, id, text, Some(accel), false)?);
    }
    let mut format = SubmenuBuilder::new(app, "Format");
    for i in &format_items {
        format = format.item(i);
    }
    format = format.separator();
    for i in &mark_items {
        format = format.item(i);
    }

    let mut menu = MenuBuilder::new(app);
    if mac {
        let app_menu = SubmenuBuilder::new(app, "Midlander")
            .about(Some(about.clone()))
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .item(&item(app, "quit", "Quit Midlander", Some("Cmd+Q"), true)?)
            .build()?;
        menu = menu.item(&app_menu);
    }
    menu = menu.item(&file.build()?).item(&edit.build()?).item(&view.build()?).item(&format.build()?);
    if mac {
        // Full screen is left out: Fade In uses Option+Enter for it, and the
        // full-screen modes are built with the interface (Phase 4).
        let window = SubmenuBuilder::new(app, "Window").minimize().maximize().build()?;
        menu = menu.item(&window);
    } else {
        let help = SubmenuBuilder::new(app, "Help").about(Some(about)).build()?;
        menu = menu.item(&help);
    }

    let mut doc_items = vec![close, save, save_as, select_all];
    doc_items.extend(format_items);
    doc_items.extend(mark_items);
    Ok((menu.build()?, Shell { doc_items, undo, redo, dirty: Mutex::new(false) }))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_scripts_among_launch_arguments() {
        let args = ["midlander", "--flag", "C:\\Scripts\\Draft.midlander", "notes.txt", "/x/Old.FADEIN"].map(String::from);
        assert_eq!(
            scripts_in_args(args),
            vec![PathBuf::from("C:\\Scripts\\Draft.midlander"), PathBuf::from("/x/Old.FADEIN")]
        );
        // The program's own path is never treated as a script.
        assert!(scripts_in_args(["/Apps/x.midlander".to_string()]).is_empty());
    }
}
