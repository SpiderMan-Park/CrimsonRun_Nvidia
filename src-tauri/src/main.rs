// Release builds are GUI programs: no console window behind the launcher.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(dev, not(debug_assertions), not(test)))]
compile_error!("Build the release with Tauri CLI so the launcher embeds its frontend.");

mod artwork;
mod commands;
mod details;
mod discord;
mod firewall;
#[cfg(windows)]
mod launcher_scale;
mod nvidia_streamline;
#[cfg(windows)]
mod offline;
mod releases;
mod savedb;
mod crimson;
mod crimson_cache;
mod crimson_controls;
mod crimson_diagnostics;
mod crimson_portable;
mod sessions;
mod shortcuts;
mod state;
mod system;

use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::state::AppState;

fn main() {
    // A panic must never vanish silently: record it in the log before the process ends.
    std::panic::set_hook(Box::new(|info| {
        log::error!("CrimsonRun crashed: {info}");
        eprintln!("CrimsonRun crashed: {info}");
    }));

    #[cfg(windows)]
    let smoke = std::env::args_os().any(|arg| arg == "--check-offline-runtime");
    #[cfg(windows)]
    if let Err(error) = offline::prepare(smoke) {
        if !smoke { offline::report(&error); }
        eprintln!("{error}");
        std::process::exit(1);
    }
    let context = tauri::generate_context!();
    #[cfg(windows)]
    if smoke {
        if let Err(error) = offline::smoke_test(context) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let builder = tauri::Builder::default();

    #[cfg(desktop)]
    let builder = {
        let builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
                // A second launch from a game shortcut starts that game in the CrimsonRun already open;
                // any other second launch focuses its window.
                if let Some(id) = shortcuts::requested_game(args) {
                    let _ = app.emit(commands::PLAY_EVENT, id);
                } else if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }))
            .plugin(tauri_plugin_deep_link::init())
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec![system::START_HIDDEN_ARG]),
            ))
            .plugin(tauri_plugin_global_shortcut::Builder::new().build());
        if releases::updates_configured(context.config()) {
            builder.plugin(tauri_plugin_updater::Builder::new().build())
        } else {
            builder
        }
    };

    let result = builder
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .max_file_size(2_000_000)
                .build(),
        )
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(tauri_plugin_window_state::StateFlags::POSITION)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                match window.scale_factor() {
                    Ok(scale_factor) => launcher_scale::sync(&window, scale_factor),
                    Err(error) => log::warn!("could not read the launcher window DPI: {error}"),
                }
            }
            let state = match AppState::load() {
                Ok(state) => state,
                Err(e) => {
                    // Without its data folder CrimsonRun cannot run; say why instead of vanishing.
                    log::error!("could not open the data folder: {e}");
                    app.dialog()
                        .message(format!(
                            "CrimsonRun could not open its data folder.\n\n{e}\n\nCheck that the drive is \
                             available and that you have permission to write to it."
                        ))
                        .title("CrimsonRun could not start")
                        .kind(MessageDialogKind::Error)
                        .blocking_show();
                    return Err(e);
                }
            };
            // Artwork lives in CrimsonRun's data folder; only that folder is served to the UI.
            app.asset_protocol_scope().allow_directory(&state.paths.artwork, true)?;
            // Opened from a game shortcut or a crimsonrun:// link: start that game once the window is ready.
            *state.launch_request() = shortcuts::requested_game(std::env::args());
            let needs_save_database = state
                .library()
                .games()
                .iter()
                .any(|game| !crimson::is_crimson(game));
            app.manage(state);

            #[cfg(desktop)]
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // Make crimsonrun:// links open this copy of CrimsonRun (installed builds register it too).
                #[cfg(any(windows, target_os = "linux"))]
                if let Err(e) = app.deep_link().register_all() {
                    log::warn!("could not register crimsonrun:// links: {e}");
                }
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        if let Some(id) = shortcuts::game_from_link(url.as_str()) {
                            let _ = handle.emit(commands::PLAY_EVENT, id);
                        }
                    }
                });
            }

            // Tray icon and the global shortcut from Settings.
            #[cfg(desktop)]
            {
                if let Err(e) = system::create_tray(app.handle()) {
                    log::warn!("could not create the tray icon: {e}");
                }
                let shortcut = app.state::<AppState>().settings().global_shortcut.clone();
                if let Err(e) = system::apply_shortcut(app.handle(), &shortcut) {
                    log::warn!("global shortcut not set: {e}");
                }
            }

            // Crimson resolves its save folder locally. Other library games can use the database.
            if needs_save_database {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = savedb::get(&handle).await;
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(windows)]
            if window.label() == "main"
                && matches!(event, WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Focused(true))
                && let Some(webview) = window.app_handle().get_webview_window("main")
                && let Ok(scale) = webview.scale_factor()
            {
                launcher_scale::sync(&webview, scale);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.app_handle().state::<AppState>();
                let close_to_tray = state.settings().close_to_tray;
                // Keep the console pipes open while the shader compiler is still launching the game.
                if close_to_tray || state.sessions().values().any(|session| {
                    session.startup.as_ref().is_some_and(|startup| !startup.finished())
                }) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::import_crimson,
            commands::crimson_status,
            commands::crimson_save_launch_options,
            commands::crimson_controls,
            commands::crimson_save_controls,
            commands::crimson_runs,
            commands::crimson_cache,
            commands::open_crimson_log,
            commands::find_crimson_saves,
            commands::inspect_folder,
            commands::add_game,
            commands::update_game,
            commands::remove_game,
            commands::set_artwork,
            commands::fetch_artwork,
            commands::launch_game,
            commands::stop_game,
            commands::verify_game,
            commands::create_baseline,
            commands::delete_baseline,
            commands::baseline_info,
            commands::cancel_task,
            commands::save_settings,
            commands::reveal,
            commands::open_data_dir,
            commands::open_link,
            commands::scan_game,
            commands::scan_folder,
            commands::suggest_save_locations,
            commands::list_save_backups,
            commands::crimson_story_slots,
            commands::backup_saves,
            commands::restore_saves,
            commands::check_runtimes,
            commands::install_runtime,
            commands::create_shortcut,
            commands::launch_link,
            commands::take_launch_request,
            commands::fetch_details,
            commands::set_backdrop_image,
            commands::set_offline,
            commands::fetch_changelog,
        ])
        .run(context);

    if let Err(e) = result {
        log::error!("CrimsonRun stopped: {e}");
        eprintln!("CrimsonRun stopped: {e}");
        std::process::exit(1);
    }
}
