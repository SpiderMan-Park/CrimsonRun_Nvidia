//! The commands the UI can call. Each one is a thin wrapper over `crimsonrun-core`; slow work runs on
//! a blocking thread so the window never stalls.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crimsonrun_core::antivirus::{self, ScanReport, ScanStatus, ScanSummary};
use crimsonrun_core::inspect::{self, FolderInspection};
use crimsonrun_core::manifest::{self, Manifest, Progress};
use crimsonrun_core::model::{Artwork, ArtworkKind, Game, GamePatch, NewGame};
use crimsonrun_core::runtimes::{self, Runtime};
use crimsonrun_core::saves::{self, BackupReason, SaveBackup, SaveLocation};
use crimsonrun_core::settings::Settings;
use crimsonrun_core::verify::{self, VerifyMode, VerifyReport};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::artwork;
use crate::details;
use crate::firewall;
use crate::releases;
use crate::savedb;
use crate::crimson;
use crate::crimson_controls;
use crate::crimson_diagnostics;
use crate::sessions::{self, GAME_EVENT};
use crate::shortcuts::{self, Place};
use crate::state::{self, AppState};
use crate::system;

type CmdResult<T> = Result<T, String>;

const TASK_EVENT: &str = "crimsonrun://task-progress";
/// Asks the interface to start a game (from a shortcut or a crimsonrun:// link).
pub const PLAY_EVENT: &str = "crimsonrun://play-request";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGame {
    game_id: String,
    started_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    games: Vec<Game>,
    settings: Settings,
    running: Vec<RunningGame>,
    data_dir: PathBuf,
    /// Started with the system: stay in the tray instead of opening the window.
    start_hidden: bool,
    /// CrimsonRun ships with its own Discord application ID.
    discord_builtin: bool,
    host_arch: &'static str,
    host_os: &'static str,
    repository: Option<&'static str>,
    updates_configured: bool,
    crimson_game_id: Option<String>,
    adjacent_crimson: bool,
    embedded_engine: bool,
    embedded_nvidia: bool,
    embedded_webview: bool,
}

#[tauri::command]
pub async fn bootstrap(app: AppHandle) -> CmdResult<Bootstrap> {
    tauri::async_runtime::spawn_blocking(move || read_bootstrap(&app))
        .await
        .map_err(err)
}

fn read_bootstrap(app: &AppHandle) -> Bootstrap {
    let state = app.state::<AppState>();
    let (games, crimson_game_id, adjacent_crimson) = {
        let mut library = state.library();
        let adjacent = crimson::adjacent_directory()
            .and_then(|folder| match crimson::import(&mut library, &folder) {
                Ok(game) => Some(game.id),
                Err(error) => {
                    log::warn!("could not add the adjacent Crimson installation: {error}");
                    None
                }
            });
        for game in library.games().to_vec().into_iter().filter(crimson::is_crimson) {
            if let Err(e) = crimson::register_saves(&mut library, game) {
                log::warn!("could not register Crimson saves: {e}");
            }
        }
        let adjacent_crimson = adjacent.is_some();
        let crimson_game_id = adjacent.or_else(|| {
            library.games().iter().find(|game| crimson::is_crimson(game))
                .map(|game| game.id.clone())
        });
        (library.games().to_vec(), crimson_game_id, adjacent_crimson)
    };
    if adjacent_crimson {
        system::refresh_tray(app);
    }
    Bootstrap {
        games,
        settings: state.settings().clone(),
        running: state
            .sessions()
            .iter()
            .map(|(id, s)| RunningGame {
                game_id: id.clone(),
                started_at: s.started_at,
            })
            .collect(),
        data_dir: state.paths.root.clone(),
        start_hidden: std::env::args().any(|a| a == system::START_HIDDEN_ARG),
        discord_builtin: !crate::discord::DEFAULT_APP_ID.is_empty(),
        host_arch: std::env::consts::ARCH,
        host_os: std::env::consts::OS,
        repository: releases::repository(),
        updates_configured: releases::updates_configured(app.config()),
        crimson_game_id,
        adjacent_crimson,
        embedded_engine: crate::crimson_portable::has_embedded_engine(),
        embedded_nvidia: crate::nvidia_streamline::embedded(),
        embedded_webview: cfg!(crimson_offline_runtime),
    }
}

#[tauri::command]
pub async fn import_crimson(app: AppHandle, path: PathBuf) -> CmdResult<Game> {
    tauri::async_runtime::spawn_blocking(move || {
        let game = crimson::import(&mut app.state::<AppState>().library(), &path)?;
        system::refresh_tray(&app);
        Ok(game)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub async fn crimson_status(app: AppHandle, id: Option<String>) -> CmdResult<crimson::Status> {
    let game = id.as_ref().and_then(|id| app.state::<AppState>().library().get(id).ok().cloned());
    let mut status = tauri::async_runtime::spawn_blocking(move || crimson::status(game.as_ref()))
        .await
        .map_err(err)??;
    if let Some(banner) = &status.banner
        && let Err(error) = app.asset_protocol_scope().allow_file(banner)
    {
        log::warn!("could not make the Crimson banner available: {error}");
        status.banner = None;
    }
    if let Some(id) = id {
        status.apply_history(&id, &app.state::<AppState>().runs());
    }
    Ok(status)
}

#[tauri::command]
pub async fn crimson_save_launch_options(
    app: AppHandle, id: String, options: crimsonrun_core::model::CrimsonLaunchOptions,
) -> CmdResult<Game> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let game = state.library().get(&id).map_err(err)?.clone();
        if !crimson::is_crimson(&game) {
            return Err("Select a Crimson game folder first.".into());
        }
        let status = crimson::status(Some(&game))?;
        if !status.custom_options_available {
            return Err("Custom configurations require the Crimson bundled with this launcher.".into());
        }
        crimson::validate_options(options, status.frame_generation_limit)?;
        let saved = state.library().update(&id, |game| game.crimson_launch_options = Some(options)).map_err(err)?;
        Ok(saved)
    }).await.map_err(err)?
}

#[tauri::command]
pub async fn crimson_controls(app: AppHandle, id: Option<String>) -> CmdResult<crimson_controls::Keymap> {
    let game = id.and_then(|id| app.state::<AppState>().library().get(&id).ok().cloned());
    tauri::async_runtime::spawn_blocking(move || crimson_controls::read(game.as_ref()))
        .await.map_err(err)
}

#[tauri::command]
pub async fn crimson_save_controls(
    app: AppHandle, id: String, edit: crimson_controls::Edit,
) -> CmdResult<crimson_controls::Keymap> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    tauri::async_runtime::spawn_blocking(move || crimson_controls::save(&game, edit))
        .await.map_err(err)?
}

#[tauri::command]
pub async fn crimson_runs(app: AppHandle, id: String) -> CmdResult<Vec<crimson_diagnostics::Run>> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    if !crimson::is_crimson(&game) {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut runs = state.runs();
        runs.import_previous(&game);
        runs.recent(&id)
    }).await.map_err(err)
}

#[tauri::command]
pub async fn crimson_cache(
    app: AppHandle, id: String, action: Option<crate::crimson_cache::Action>, mode: Option<crimson::ModeRequest>,
) -> CmdResult<crate::crimson_cache::Status> {
    tauri::async_runtime::spawn_blocking(move || crate::crimson_cache::request(&app, &id, action, mode))
        .await.map_err(err)?
}

#[tauri::command]
pub fn open_crimson_log(app: AppHandle, id: String, run_id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    let path = {
        let runs = state.runs();
        runs.archived_log(&id, &run_id).or_else(|| {
            runs.recent(&id).iter().any(|run| run.id == run_id && run.has_log
                && run.outcome == crimson_diagnostics::Outcome::Active)
                .then(|| crimson_diagnostics::log_path(&game)).flatten()
        })
    }.filter(|path| path.is_file()).ok_or("There is no log for this run yet.")?;
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(err)
}

#[tauri::command]
pub fn find_crimson_saves(app: AppHandle, id: String) -> CmdResult<Game> {
    let state = app.state::<AppState>();
    let mut library = state.library();
    let game = library.get(&id).map_err(err)?.clone();
    crimson::saves_dir(&game).ok_or("Check the TitleId in MicrosoftGame.config before starting the game.")?;
    crimson::register_saves(&mut library, game)
}

#[tauri::command]
pub async fn inspect_folder(path: PathBuf) -> CmdResult<FolderInspection> {
    tauri::async_runtime::spawn_blocking(move || inspect::inspect_folder(&path))
        .await
        .map_err(err)?
        .map_err(|e| format!("Could not read that folder: {e}"))
}

#[tauri::command]
pub async fn add_game(
    app: AppHandle,
    game: NewGame,
    detected: Option<Artwork>,
    scan: Option<ScanSummary>,
) -> CmdResult<Game> {
    let state = app.state::<AppState>();
    let added = state.library().add(game).map_err(err)?;

    let mut stored = Artwork::default();
    if let Some(detected) = detected {
        artwork::import_detected(&state.paths, &added.id, &mut stored, &detected);
    }
    // The folder was virus-scanned before it was added; keep that result with the game.
    let mut added = state
        .library()
        .update(&added.id, |g| {
            g.artwork = stored;
            g.last_scan = scan;
        })
        .map_err(err)?;

    let settings = state.settings().clone();
    // Find the save folder in the background from the save database, and the game's details.
    {
        let (app, id) = (app.clone(), added.id.clone());
        let wants_details =
            !settings.igdb_client_id.trim().is_empty() && !settings.igdb_client_secret.trim().is_empty();
        tauri::async_runtime::spawn(async move {
            detect_save_dir(&app, &id).await;
            if wants_details && let Err(e) = find_details(&app, &id).await {
                log::info!("automatic game details skipped: {e}");
            }
        });
    }
    system::refresh_tray(&app);
    if settings.auto_artwork && !settings.steamgriddb_key.trim().is_empty() {
        match fetch(&app, &added.id, false).await {
            Ok(updated) => added = updated,
            Err(e) => log::info!("automatic artwork skipped: {e}"),
        }
    }
    Ok(added)
}

#[tauri::command]
pub fn update_game(app: AppHandle, id: String, patch: GamePatch) -> CmdResult<Game> {
    let game = {
        let state = app.state::<AppState>();
        let mut library = state.library();
        let mut patch = patch;
        if crimson::is_crimson(library.get(&id).map_err(err)?) {
            patch.save_dir = None; // The engine's data root is authoritative.
        }
        let updated = library.patch(&id, patch).map_err(err)?;
        crimson::register_saves(&mut library, updated)?
    };
    system::refresh_tray(&app);
    Ok(game)
}

#[tauri::command]
pub fn remove_game(app: AppHandle, id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.sessions().contains_key(&id) {
        return Err("Close the game before removing it from your library.".into());
    }
    state.library().remove(&id).map_err(err)?;
    artwork::remove_all(&state.paths, &id);
    manifest::delete(&state.paths.baseline(&id)).map_err(err)?;
    system::refresh_tray(&app);
    Ok(())
}

/// Sets one artwork slot from an image file, or clears it when `source` is `None`.
#[tauri::command]
pub fn set_artwork(
    state: State<'_, AppState>,
    id: String,
    kind: ArtworkKind,
    source: Option<PathBuf>,
) -> CmdResult<Game> {
    state.library().get(&id).map_err(err)?;
    let stored = match source {
        Some(source) => Some(artwork::import(&state.paths, &id, kind, &source)?),
        None => {
            artwork::remove(&state.paths, &id, kind);
            None
        }
    };
    state
        .library()
        .update(&id, |g| g.artwork.set(kind, stored))
        .map_err(err)
}

async fn fetch(app: &AppHandle, id: &str, overwrite: bool) -> CmdResult<Game> {
    let state = app.state::<AppState>();
    let game = state.library().get(id).map_err(err)?.clone();
    let key = state.settings().steamgriddb_key.clone();
    let artwork = artwork::fetch_steamgriddb(
        &state.http,
        &state.paths,
        &key,
        id,
        &game.name,
        &game.artwork,
        overwrite,
    )
    .await?;
    let updated = state.library().update(id, |g| g.artwork = artwork).map_err(err)?;
    let _ = app.emit(GAME_EVENT, &updated);
    Ok(updated)
}

#[tauri::command]
pub async fn fetch_artwork(app: AppHandle, id: String, overwrite: bool) -> CmdResult<Game> {
    fetch(&app, &id, overwrite).await
}

#[tauri::command]
pub async fn launch_game(app: AppHandle, id: String, crimson_mode: Option<crimson::ModeRequest>) -> CmdResult<u64> {
    tauri::async_runtime::spawn_blocking(move || sessions::launch(&app, &id, crimson_mode))
        .await
        .map_err(err)?
}

#[tauri::command]
pub fn stop_game(app: AppHandle, id: String) -> CmdResult<()> {
    sessions::stop(&app, &id)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskProgress<'a> {
    game_id: &'a str,
    task: &'static str,
    progress: Progress,
    /// The task has ended (finished, failed or cancelled); the UI clears its progress bar.
    done: bool,
}

/// Unregisters a task and tells the UI it ended, however it ended.
fn end_task(app: &AppHandle, id: &str, task: &'static str) {
    app.state::<AppState>().tasks().remove(id);
    let _ = app.emit(
        TASK_EVENT,
        TaskProgress {
            game_id: id,
            task,
            progress: Progress {
                done_files: 0,
                total_files: 0,
                done_bytes: 0,
                total_bytes: 0,
            },
            done: true,
        },
    );
}

/// Registers a cancellable task for a game, refusing a second one at the same time.
fn begin_task(state: &AppState, id: &str) -> CmdResult<Arc<AtomicBool>> {
    let mut tasks = state.tasks();
    if tasks.contains_key(id) {
        return Err("CrimsonRun is already checking this game's files.".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    tasks.insert(id.to_owned(), flag.clone());
    Ok(flag)
}

#[tauri::command]
pub async fn verify_game(app: AppHandle, id: String, mode: VerifyMode) -> CmdResult<VerifyReport> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    let baseline = state.paths.baseline(&id);
    let cancel = begin_task(&state, &id)?;

    let emitter = app.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let sink = |progress: Progress| {
            let _ = emitter.emit(
                TASK_EVENT,
                TaskProgress {
                    game_id: &game.id,
                    task: "verify",
                    progress,
                    done: false,
                },
            );
        };
        verify::verify(&game, &baseline, mode, &cancel, &sink)
    })
    .await;
    end_task(&app, &id, "verify");
    let report = report.map_err(err)?;

    if !report.cancelled {
        let summary = report.summary();
        if let Ok(updated) = state.library().update(&id, |g| g.last_verification = Some(summary)) {
            let _ = app.emit(GAME_EVENT, &updated);
        }
    }
    Ok(report)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineInfo {
    files: usize,
    total_bytes: u64,
    generated_at: Option<u64>,
    /// `true` when the game folder ships its own `crimsonrun.manifest.json`, which takes precedence.
    shipped: bool,
}

fn baseline_summary(manifest: &Manifest, shipped: bool) -> BaselineInfo {
    BaselineInfo {
        files: manifest.files.len(),
        total_bytes: manifest.total_bytes(),
        generated_at: manifest.generated_at,
        shipped,
    }
}

#[tauri::command]
pub async fn create_baseline(app: AppHandle, id: String) -> CmdResult<Option<BaselineInfo>> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    let target = state.paths.baseline(&id);
    let cancel = begin_task(&state, &id)?;

    let emitter = app.clone();
    let built = tauri::async_runtime::spawn_blocking(move || {
        let sink = |progress: Progress| {
            let _ = emitter.emit(
                TASK_EVENT,
                TaskProgress {
                    game_id: &game.id,
                    task: "baseline",
                    progress,
                    done: false,
                },
            );
        };
        let manifest = manifest::build(&game.install_dir, &game.name, Some(&game.executable), &cancel, &sink)?;
        if let Some(manifest) = &manifest {
            manifest.save(&target)?;
        }
        Ok::<_, crimsonrun_core::Error>(manifest)
    })
    .await;
    end_task(&app, &id, "baseline");
    let built = built.map_err(err)?.map_err(err)?;
    Ok(built.map(|m| baseline_summary(&m, false)))
}

#[tauri::command]
pub fn delete_baseline(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    manifest::delete(&state.paths.baseline(&id)).map_err(err)
}

#[tauri::command]
pub async fn baseline_info(app: AppHandle, id: String) -> CmdResult<Option<BaselineInfo>> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    let baseline = state.paths.baseline(&id);
    tauri::async_runtime::spawn_blocking(move || {
        let shipped = game.install_dir.join(manifest::MANIFEST_FILE);
        if let Ok(Some(m)) = Manifest::load(&shipped) {
            return Ok(Some(baseline_summary(&m, true)));
        }
        Manifest::load(&baseline)
            .map(|m| m.map(|m| baseline_summary(&m, false)))
            .map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, id: String) {
    if let Some(flag) = state.tasks().get(&id) {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Saves Settings and applies the ones that change the system (the global shortcut, starting
/// with the system). A change the system refuses is undone and reported.
#[tauri::command]
pub fn save_settings(app: AppHandle, settings: Settings) -> CmdResult<Settings> {
    let state = app.state::<AppState>();
    let previous = state.settings().clone();
    let mut settings = settings;
    settings.steamgriddb_key = settings.steamgriddb_key.trim().to_owned();
    settings.igdb_client_id = settings.igdb_client_id.trim().to_owned();
    settings.igdb_client_secret = settings.igdb_client_secret.trim().to_owned();
    settings.discord_app_id = settings.discord_app_id.trim().to_owned();
    settings.global_shortcut = settings.global_shortcut.trim().to_owned();

    let mut problem = None;
    if settings.global_shortcut != previous.global_shortcut
        && let Err(e) = system::apply_shortcut(&app, &settings.global_shortcut)
    {
        settings.global_shortcut = previous.global_shortcut.clone();
        let _ = system::apply_shortcut(&app, &previous.global_shortcut);
        problem = Some(e);
    }
    if settings.start_with_system != previous.start_with_system
        && let Err(e) = system::apply_autostart(&app, settings.start_with_system)
    {
        settings.start_with_system = previous.start_with_system;
        problem = Some(e);
    }
    settings.save(&state.paths.settings).map_err(err)?;
    *state.settings() = settings.clone();
    if settings.language != previous.language {
        system::refresh_tray(&app);
    }
    match problem {
        Some(e) => Err(e),
        None => Ok(settings),
    }
}

/// Uses an image as the window's backdrop and switches the backdrop to it.
#[tauri::command]
pub fn set_backdrop_image(state: State<'_, AppState>, source: PathBuf) -> CmdResult<Settings> {
    let stored = artwork::import_backdrop(&state.paths, &source)?;
    let mut settings = state.settings().clone();
    settings.backdrop_image = stored.display().to_string();
    settings.backdrop = crimsonrun_core::settings::Backdrop::Custom;
    settings.save(&state.paths.settings).map_err(err)?;
    *state.settings() = settings.clone();
    Ok(settings)
}

async fn find_details(app: &AppHandle, id: &str) -> CmdResult<Game> {
    let state = app.state::<AppState>();
    let game = state.library().get(id).map_err(err)?.clone();
    let (client_id, secret) = {
        let s = state.settings();
        (s.igdb_client_id.clone(), s.igdb_client_secret.clone())
    };
    let found = details::fetch(&state.http, &client_id, &secret, &game.name).await?;
    let updated = state.library().update(id, |g| g.details = Some(found)).map_err(err)?;
    let _ = app.emit(GAME_EVENT, &updated);
    Ok(updated)
}

/// Looks the game up on IGDB: description, genres, release date, developer, time to beat.
#[tauri::command]
pub async fn fetch_details(app: AppHandle, id: String) -> CmdResult<Game> {
    find_details(&app, &id).await
}

/// CrimsonRun's release notes, newest first, for the changelog.
#[tauri::command]
pub async fn fetch_changelog(state: State<'_, AppState>) -> CmdResult<Vec<releases::Release>> {
    releases::fetch(&state.http).await
}

/// Blocks or allows the game's internet access with Windows Firewall.
#[tauri::command]
pub async fn set_offline(app: AppHandle, id: String, offline: bool) -> CmdResult<Game> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    tauri::async_runtime::spawn_blocking(move || firewall::set(&game, offline))
        .await
        .map_err(err)??;
    let updated = state.library().update(&id, |g| g.offline = offline).map_err(err)?;
    let _ = app.emit(GAME_EVENT, &updated);
    Ok(updated)
}

pub const SCAN_EVENT: &str = "crimsonrun://scan-finished";

/// Scans a game's code files and records the result. Every finished scan is also announced as
/// an event, so automatic scans after adding a game reach the UI too.
async fn run_scan(app: &AppHandle, id: &str) -> CmdResult<ScanReport> {
    let state = app.state::<AppState>();
    let game = state.library().get(id).map_err(err)?.clone();
    let cancel = begin_task(&state, id)?;
    let emitter = app.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        let sink = |progress: Progress| {
            let _ = emitter.emit(
                TASK_EVENT,
                TaskProgress {
                    game_id: &game.id,
                    task: "scan",
                    progress,
                    done: false,
                },
            );
        };
        antivirus::scan(&game.id, &game.install_dir, &cancel, &sink)
    })
    .await;
    end_task(app, id, "scan");
    let report = report.map_err(err)?;
    if report.status != ScanStatus::Cancelled
        && let Ok(updated) = state.library().update(id, |g| g.last_scan = Some(report.summary()))
    {
        let _ = app.emit(GAME_EVENT, &updated);
    }
    log::info!(
        "virus scan of {id}: {:?}, {} files",
        report.status,
        report.files_scanned
    );
    let _ = app.emit(SCAN_EVENT, &report);
    Ok(report)
}

/// Scans a folder before it becomes a game. `task_id` names the task for progress and
/// cancellation.
#[tauri::command]
pub async fn scan_folder(app: AppHandle, path: PathBuf, task_id: String) -> CmdResult<ScanReport> {
    let state = app.state::<AppState>();
    if !path.is_dir() {
        return Err("That folder no longer exists.".into());
    }
    let cancel = begin_task(&state, &task_id)?;
    let (emitter, id) = (app.clone(), task_id.clone());
    let report = tauri::async_runtime::spawn_blocking(move || {
        let sink = |progress: Progress| {
            let _ = emitter.emit(
                TASK_EVENT,
                TaskProgress {
                    game_id: &id,
                    task: "scan",
                    progress,
                    done: false,
                },
            );
        };
        antivirus::scan(&id, &path, &cancel, &sink)
    })
    .await;
    end_task(&app, &task_id, "scan");
    let report = report.map_err(err)?;
    log::info!(
        "virus scan before adding: {:?}, {} files",
        report.status,
        report.files_scanned
    );
    Ok(report)
}

#[tauri::command]
pub async fn scan_game(app: AppHandle, id: String) -> CmdResult<ScanReport> {
    run_scan(&app, &id).await
}

/// Finds an existing save folder when the game has none set.
async fn detect_save_dir(app: &AppHandle, id: &str) {
    let state = app.state::<AppState>();
    let Ok(game) = state.library().get(id).cloned() else {
        return;
    };
    if game.save_dir.is_some() {
        return;
    }
    let save_dir = if crimson::is_crimson(&game) {
        crimson::saves_dir(&game)
    } else {
        savedb::get(app)
            .await
            .and_then(|db| savedb::save_dirs(&db, &game).into_iter().next())
    };
    if let Some(dir) = save_dir {
        log::info!("save folder found for {}", game.name);
        if let Ok(updated) = state.library().update(id, |g| {
            if g.save_dir.is_none() {
                g.save_dir = Some(dir);
            }
        }) {
            let _ = app.emit(GAME_EVENT, &updated);
        }
    }
}

#[tauri::command]
pub async fn suggest_save_locations(app: AppHandle, id: String) -> CmdResult<Vec<SaveLocation>> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    let db = if crimson::is_crimson(&game) {
        None
    } else {
        savedb::get(&app).await
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut found: Vec<SaveLocation> = db
            .map(|db| savedb::save_dirs(&db, &game))
            .unwrap_or_default()
            .into_iter()
            .map(|dir| saves::location(dir, true))
            .collect();
        if crimson::is_crimson(&game) {
            return crimson::saves_dir(&game).map(|p| saves::location(p, false)).into_iter().collect();
        }
        for guess in saves::suggest_locations(&game.name, &game.install_dir, &state::save_roots()) {
            if !found.iter().any(|f| f.path == guess.path) {
                found.push(guess);
            }
        }
        found
    })
    .await
    .map_err(err)
}

#[tauri::command]
pub async fn list_save_backups(app: AppHandle, id: String) -> CmdResult<Vec<SaveBackup>> {
    let dir = app.state::<AppState>().paths.save_backups(&id);
    tauri::async_runtime::spawn_blocking(move || saves::list(&dir))
        .await
        .map_err(err)
}

fn save_folder(game: &Game) -> CmdResult<PathBuf> {
    if crimson::is_crimson(game) {
        let path = crimson::saves_dir(game).ok_or("Check the TitleId in MicrosoftGame.config before starting the game.")?;
        if game.save_dir.as_ref() != Some(&path) {
            return Err("Reopen the save settings to check the game's current save folder.".into());
        }
        return Ok(path);
    }
    game.save_dir.clone()
        .ok_or_else(|| "Choose the game's save folder first, in Properties > Saves.".to_owned())
}

#[tauri::command]
pub async fn crimson_story_slots(app: AppHandle, id: String) -> CmdResult<usize> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    let path = save_folder(&game)?;
    tauri::async_runtime::spawn_blocking(move || crimson::story_slots(&path)).await.map_err(err)?
}

#[tauri::command]
pub async fn backup_saves(app: AppHandle, id: String) -> CmdResult<Option<SaveBackup>> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    if state.sessions().contains_key(&id) || (crimson::is_crimson(&game) && crate::sessions::engine_is_running(&game.executable)) {
        return Err("Close the game before backing up its saves.".into());
    }
    let source = save_folder(&game)?;
    let target = state.paths.save_backups(&id);
    let backup = tauri::async_runtime::spawn_blocking(move || saves::backup(&source, &target, BackupReason::Manual))
        .await
        .map_err(err)?
        .map_err(err)?;
    savedb::mirror_to_cloud(&app, &game);
    Ok(backup)
}

/// The system runtimes a game needs and whether each is installed.
#[tauri::command]
pub async fn check_runtimes(app: AppHandle, id: String) -> CmdResult<Vec<Runtime>> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    if crimson::is_crimson(&game) { return Ok(Vec::new()); }
    tauri::async_runtime::spawn_blocking(move || runtimes::check(&game.executable, &game.install_dir))
        .await
        .map_err(err)
}

/// Starts a runtime's installer from the game folder, or opens Microsoft's download.
#[tauri::command]
pub async fn install_runtime(app: AppHandle, id: String, runtime_id: String) -> CmdResult<()> {
    let game = app.state::<AppState>().library().get(&id).map_err(err)?.clone();
    let list = tauri::async_runtime::spawn_blocking(move || runtimes::check(&game.executable, &game.install_dir))
        .await
        .map_err(err)?;
    let runtime = list
        .into_iter()
        .find(|r| r.id == runtime_id)
        .ok_or("This runtime is no longer needed.")?;
    let opener = app.opener();
    if let Some(installer) = runtime.installer {
        // Opened through the shell, so Windows asks for administrator rights when it needs them.
        opener.open_path(installer.to_string_lossy(), None::<&str>).map_err(err)
    } else if let Some(url) = runtime.download {
        opener.open_url(url, None::<&str>).map_err(err)
    } else {
        Err("No installer is available for this runtime.".into())
    }
}

/// Creates a desktop or Start menu shortcut that starts the game through CrimsonRun.
#[tauri::command]
pub fn create_shortcut(state: State<'_, AppState>, id: String, place: Place) -> CmdResult<String> {
    let game = state.library().get(&id).map_err(err)?.clone();
    shortcuts::create(&game, place).map(|p| p.display().to_string())
}

#[tauri::command]
pub fn launch_link(id: String) -> String {
    shortcuts::link(&id)
}

/// A game CrimsonRun was opened to start (from a shortcut or link), handed over once.
#[tauri::command]
pub fn take_launch_request(state: State<'_, AppState>) -> Option<String> {
    state.launch_request().take()
}

#[tauri::command]
pub async fn restore_saves(app: AppHandle, id: String, backup_id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.sessions().contains_key(&id) {
        return Err("Close the game before restoring its saves.".into());
    }
    let game = state.library().get(&id).map_err(err)?.clone();
    let target = save_folder(&game)?;
    let backups = state.paths.save_backups(&id);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        // start() holds the same lock through process creation.
        let running = state.sessions();
        if running.contains_key(&id)
            || (crimson::is_crimson(&game) && crate::sessions::engine_is_running(&game.executable))
        {
            return Err("Close the game before restoring its saves.".into());
        }
        saves::restore(&backups, &backup_id, &target).map(|_| ()).map_err(err)
    }).await.map_err(err)?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevealTarget {
    Folder,
    Executable,
    Saves,
}

#[tauri::command]
pub fn reveal(app: AppHandle, id: String, target: RevealTarget) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let game = state.library().get(&id).map_err(err)?.clone();
    let opener = app.opener();
    match target {
        RevealTarget::Folder => opener
            .open_path(game.install_dir.to_string_lossy(), None::<&str>)
            .map_err(err),
        RevealTarget::Executable => opener.reveal_item_in_dir(&game.executable).map_err(err),
        RevealTarget::Saves => opener
            .open_path(save_folder(&game)?.to_string_lossy(), None::<&str>)
            .map_err(err),
    }
}

#[tauri::command]
pub fn open_data_dir(app: AppHandle) -> CmdResult<()> {
    let root = app.state::<AppState>().paths.root.clone();
    app.opener()
        .open_path(root.to_string_lossy(), None::<&str>)
        .map_err(err)
}

/// Opens one of the few web pages the UI links to.
#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> CmdResult<()> {
    let allowed = [
        "https://www.steamgriddb.com/",
        "https://dev.twitch.tv/",
        "https://discord.com/developers/",
    ];
    let repository_link = releases::repository()
        .and_then(|repository| url.strip_prefix(repository))
        .is_some_and(|suffix| matches!(suffix, "" | "/issues/new/choose" | "/releases"));
    if !repository_link && !allowed.iter().any(|prefix| url.starts_with(prefix)) {
        return Err("CrimsonRun only opens its own links.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}
