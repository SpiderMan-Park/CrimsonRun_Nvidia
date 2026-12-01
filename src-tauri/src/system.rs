//! How CrimsonRun fits into the desktop: the tray icon, starting with the system, the global
//! shortcut that brings it up, and closing to the tray.

use crimsonrun_core::settings::Language;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::commands::PLAY_EVENT;
use crate::state::AppState;

const TRAY_ID: &str = "crimsonrun";
/// Passed when CrimsonRun starts with the system: it then waits in the tray instead of opening.
pub const START_HIDDEN_ARG: &str = "--minimized";

/// Brings the main window to the front.
pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let (open, play, quit) = match state.settings().language {
        Language::English => ("Open CrimsonRun", "Play", "Quit CrimsonRun"),
        Language::SimplifiedChinese => ("打开 CrimsonRun", "启动", "退出 CrimsonRun"),
    };
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "open", open, true, None::<&str>)?)?;

    // The five games played most recently.
    let mut games: Vec<_> = state.library().games().iter().filter(|g| !g.hidden).cloned().collect();
    games.sort_by_key(|g| std::cmp::Reverse(g.last_played.unwrap_or(g.added_at)));
    if !games.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        for game in games.iter().take(5) {
            let title = if game.name.chars().count() > 40 {
                format!("{}…", game.name.chars().take(39).collect::<String>())
            } else {
                game.name.clone()
            };
            menu.append(&MenuItem::with_id(
                app,
                format!("play:{}", game.id),
                format!("{play} {title}"),
                true,
                None::<&str>,
            )?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", quit, true, None::<&str>)?)?;
    Ok(menu)
}

/// Creates the tray icon.
pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("CrimsonRun")
        .menu(&tray_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_window(app),
            "quit" => app.exit(0),
            id => {
                if let Some(game) = id.strip_prefix("play:") {
                    // Show CrimsonRun so any question before Play (a missing runtime) is visible.
                    show_window(app);
                    let _ = app.emit(PLAY_EVENT, game.to_owned());
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Rebuilds the tray menu after the library changes.
pub fn refresh_tray(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), tray_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Registers the global shortcut from Settings, replacing any earlier one.
pub fn apply_shortcut(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    let accelerator = accelerator.trim();
    if accelerator.is_empty() {
        return Ok(());
    }
    let shortcut: Shortcut = accelerator
        .parse()
        .map_err(|_| format!("\"{accelerator}\" is not a key combination CrimsonRun understands."))?;
    manager
        .on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                show_window(app);
            }
        })
        .map_err(|_| format!("{accelerator} is already used by another program. Choose another combination."))
}

/// Turns starting with the system on or off.
pub fn apply_autostart(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let launcher = app.autolaunch();
    let current = launcher.is_enabled().unwrap_or(false);
    if current == enabled {
        return Ok(());
    }
    if enabled { launcher.enable() } else { launcher.disable() }
        .map_err(|e| format!("Could not change starting with the system: {e}"))
}
