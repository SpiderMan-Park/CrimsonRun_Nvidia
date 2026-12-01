//! Starts games and follows them until they close.
//!
//! Many games start through a small bootstrap executable that exits right away and leaves the
//! real game running. So a session lasts while the started process *or any process whose
//! executable lives in the game folder* is alive.

use std::path::Path;
use std::process::Stdio;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crimsonrun_core::launch;
use crimsonrun_core::model::Game;
use crimsonrun_core::now_secs;
use crimsonrun_core::saves::{self, BackupReason};
use crimsonrun_core::settings::LaunchBehavior;
use crimsonrun_core::verify::{self, CheckStatus, VerifyMode};
use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tauri::{AppHandle, Emitter, Manager};

use crate::crimson;
use crate::crimson_diagnostics::{self, Collector, Outcome, SetupProgress, Stage, StartupConsole, StartupProgress};
use crate::state::{AppState, Session};

pub const SESSION_EVENT: &str = "crimsonrun://session";
pub const GAME_EVENT: &str = "crimsonrun://game-updated";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "state")]
pub enum SessionEvent {
    Startup {
        game_id: String,
        progress: StartupProgress,
    },
    Running {
        game_id: String,
        started_at: u64,
    },
    Exited {
        game_id: String,
        seconds: u64,
        exit_code: Option<i32>,
        /// A plain explanation when the exit code points at a known problem.
        exit_hint: Option<String>,
        startup_error: Option<String>,
        stopped: bool,
        game: Option<Box<Game>>,
    },
}

struct CrimsonRun {
    id: String,
    collector: Option<Collector>,
    console: Arc<StartupConsole>,
}

pub fn launch(
    app: &AppHandle,
    id: &str,
    preset: Option<crimson::ModeRequest>,
) -> Result<u64, String> {
    let state = app.state::<AppState>();
    let mut cache = state.cache();
    if state.sessions().contains_key(id) {
        return Err("This game is already running.".into());
    }
    let stored = state.library().get(id).map_err(|e| e.to_string())?.clone();
    let run_id = if preset.is_some() || crimson::uses_automatic_preset(&stored) {
        let mut runs = state.runs();
        if runs.has_active() {
            return Err("A Crimson session is already being tracked.".into());
        }
        if let Some(preparation) = cache.as_mut() {
            preparation.pause()?;
        }
        runs.import_previous(&stored);
        Some(runs.begin(id, preset.and_then(crimson::ModeRequest::preset)))
    } else {
        None
    };
    drop(cache);
    if run_id.is_some() {
        report_startup(app, id, &StartupProgress::default());
    }
    let result = start(app, &stored, preset, run_id.clone());
    if let (Err(error), Some(run_id)) = (&result, &run_id) {
        state.runs().finish(run_id, Outcome::Failed, None, Some(error.clone()), None);
    }
    result
}


fn report_startup(app: &AppHandle, id: &str, progress: &StartupProgress) {
    let _ = app.emit(SESSION_EVENT, SessionEvent::Startup {
        game_id: id.to_owned(),
        progress: progress.clone(),
    });
}

pub(crate) fn engine_is_running(executable: &Path) -> bool {
    let Some(folder) = executable.parent() else { return false };
    let mut system = System::new();
    let refresh = ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
    system.processes().values().any(|process| {
        process.exe().is_some_and(|exe| crimson::is_engine_in(folder, exe))
    })
}

#[cfg(windows)]
fn crimson_game_window(pids: &[Pid], close: bool) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };
    use windows::core::BOOL;

    struct Probe<'a> {
        pids: &'a [Pid],
        close: bool,
        matched: bool,
    }

    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: EnumWindows invokes this callback synchronously with our live probe.
        let probe = unsafe { &mut *(data.0 as *mut Probe<'_>) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if !probe.pids.iter().any(|entry| entry.as_u32() == pid)
            || !unsafe { IsWindowVisible(window) }.as_bool()
        {
            return BOOL(1);
        }
        let mut caption = [0; 512];
        let length = unsafe { GetWindowTextW(window, &mut caption) }.max(0) as usize;
        if crimson_diagnostics::caption_has_frame(&String::from_utf16_lossy(&caption[..length])) {
            // Use the game's ordinary close request so it can finish its cache and save writes.
            probe.matched = !probe.close
                || unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
        }
        BOOL::from(!probe.matched)
    }

    if pids.is_empty() {
        return false;
    }
    let mut probe = Probe { pids, close, matched: false };
    // SAFETY: the probe remains valid through the synchronous enumeration.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM((&mut probe as *mut Probe<'_>) as isize)) };
    probe.matched
}

#[cfg(not(windows))]
fn crimson_game_window(_pids: &[Pid], _close: bool) -> bool {
    false
}

fn prepare_crimson(
    app: &AppHandle,
    game: &Game,
    request: Option<crimson::ModeRequest>,
    run_id: &str,
    progress: &mut StartupProgress,
) -> Result<Game, String> {
    let state = app.state::<AppState>();
    let mut status = crimson::status(Some(game))?;
    status.apply_history(&game.id, &state.runs());
    let executable = crimson::validate_installation(game, &status)?;
    if engine_is_running(executable) {
        return Err("Crimson is already running from this folder.".into());
    }
    let bundled = crate::crimson_portable::prepare_engine(executable)?;

    let explicit = request.and_then(crimson::ModeRequest::preset);
    let mut mode = explicit.unwrap_or(status.recommended_mode);
    if mode == crimson::Mode::Custom && !bundled {
        return Err("Custom configurations require the Crimson bundled with this launcher.".into());
    }
    let mut options = status.options_for(game, mode)?;
    if !bundled && mode == crimson::Mode::Smooth && options.frame_generation == 1 {
        mode = crimson::Mode::Native;
        options = status.quality_options;
    }

    if !crate::crimson_prompts::installed(&game.install_dir) {
        progress.setup = Some(SetupProgress::KeyPrompts);
        report_startup(app, &game.id, progress);
        match crate::crimson_prompts::prepare(&game.install_dir) {
            Ok(true) => {}
            Ok(false) => progress.notice = Some("This game build uses its existing button prompts.".into()),
            Err(error) => {
                progress.notice = Some("The PC prompts could not be installed. Using the current prompts.".into());
                progress.lines.push_back(error);
            }
        }
    }

    if options.frame_generation > 1 && !status.frame_generation_available {
        let directory = crimson::streamline_dir(&game.install_dir);
        progress.setup = Some(SetupProgress::Nvidia);
        report_startup(app, &game.id, progress);
        match crate::nvidia_streamline::install(&directory) {
            Ok(()) => status.frame_generation_available = true,
            Err(error) => {
                progress.lines.push_back(error);
                progress.setup = None;
                if explicit.is_some() {
                    report_startup(app, &game.id, progress);
                    return Err("The NVIDIA components could not be installed. You can launch with frame generation off.".into());
                }
                if bundled {
                    options.frame_generation = 1;
                } else {
                    mode = crimson::Mode::Native;
                    options = status.quality_options;
                }
                progress.notice = Some("The NVIDIA components could not be installed. Starting with frame generation off.".into());
            }
        }
    }

    if bundled {
        let patch = crate::crimson_cache_patch::pending(game).and_then(|pending| {
            let Some(install) = pending else { return Ok(None) };
            progress.setup = Some(SetupProgress::ShaderCache);
            report_startup(app, &game.id, progress);
            install.run().map(Some)
        });
        match patch {
            Ok(Some(recipes)) => progress.lines.push_back(crate::crimson_cache_patch::installed_line(recipes)),
            Ok(None) => {}
            Err(error) => progress.lines.push_back(format!("Graphics cache patch: {error}")),
        }

        let seed = crate::crimson_shader_seed::pending(game, status.adapter_name().as_deref());
        let applied = seed.and_then(|pending| {
            let Some(install) = pending else { return Ok(None) };
            progress.setup = Some(SetupProgress::ShaderCache);
            report_startup(app, &game.id, progress);
            install.run().map(Some)
        });
        match applied {
            Ok(Some(cache)) => progress.lines.push_back(format!(
                "Built-in shader cache available. {} entries added from {}.",
                cache.written, cache.entries
            )),
            Ok(None) => {}
            Err(error) => {
                progress.notice = Some("The built-in shader cache could not be installed. Crimson will prepare shaders normally.".into());
                progress.lines.push_back(error.to_string());
            }
        }
    }

    progress.setup = None;
    progress.planned_mode = Some(mode);
    progress.planned_options = Some(options);
    report_startup(app, &game.id, progress);
    let launch = crimson::launch_game(game, options, &status)?;
    state.runs().planned(run_id, mode, bundled.then_some(options), status.adapter_name(), status.machine_key());
    Ok(launch)
}

fn start(
    app: &AppHandle,
    stored: &Game,
    preset: Option<crimson::ModeRequest>,
    run_id: Option<String>,
) -> Result<u64, String> {
    let state = app.state::<AppState>();
    let id = &stored.id;
    let managed = run_id.is_some();
    let mut progress = StartupProgress::default();
    let game = if let Some(run_id) = &run_id {
        prepare_crimson(app, stored, preset, run_id, &mut progress)?
    } else {
        // The library's chosen launch profile decides its options and executable.
        stored.with_profile(stored.active_profile.as_deref())
    };
    let settings = state.settings().clone();

    if settings.verify_before_launch {
        let report = verify::verify(
            &game,
            &state.paths.baseline(id),
            VerifyMode::Quick,
            &AtomicBool::new(false),
            &|_| {},
        );
        if report.status == CheckStatus::Fail {
            let reason = report
                .checks
                .iter()
                .find(|c| c.status == CheckStatus::Fail)
                .map(|c| c.detail.clone())
                .unwrap_or_default();
            return Err(format!("Verification failed: {reason}"));
        }
    }

    // The first time a game runs with a save folder, keep a copy of the saves it starts from.
    if game.backup_saves
        && let Some(dir) = &game.save_dir
    {
        let backups = state.paths.save_backups(id);
        if saves::list(&backups).is_empty() {
            match saves::backup(dir, &backups, BackupReason::BeforeLaunch) {
                Ok(_) => crate::savedb::mirror_to_cloud(app, &game),
                Err(e) => log::warn!("could not back up saves before launch: {e}"),
            }
        }
    }

    let wine = launch::find_wine(&settings.wine_path);
    let mut command = launch::command(&game, wine.as_deref()).map_err(|e| e.to_string())?;
    // Reserve this check through process creation so two launch requests cannot race.
    let mut sessions = state.sessions();
    if sessions.contains_key(id) {
        return Err("This game is already running.".into());
    }
    if managed && engine_is_running(&game.executable) {
        return Err("Crimson is already running from this folder.".into());
    }
    let run = run_id.map(|id| CrimsonRun {
        id,
        collector: crimson_diagnostics::log_path(&game).map(|path| Collector::new(path, true)),
        console: Arc::new(StartupConsole::new(progress)),
    });
    if run.is_some() {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    let child = match command.spawn() {
        Ok(mut child) => {
            if let Some(run) = &run {
                let stdout = child.stdout.take().expect("piped stdout");
                let stderr = child.stderr.take().expect("piped stderr");
                if let Err(error) = run.console.drain(stdout).and_then(|_| run.console.drain(stderr)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Could not read Crimson's startup output: {error}"));
                }
            }
            Started::Child(child)
        }
        #[cfg(windows)]
        Err(e) if managed && e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) => {
            return Err("Reopen CrimsonRun as administrator to apply the Crimson launch settings.".into());
        }
        // The program asks to run as administrator. Ask Windows, which shows its UAC prompt.
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) => {
            log::info!("{} needs administrator rights, asking Windows", game.name);
            Started::Elevated(
                elevated::spawn(&command).map_err(|reason| format!("{} could not start: {reason}", game.name))?,
            )
        }
        Err(e) => return Err(spawn_error(&game, &e)),
    };
    let started_at = now_secs();
    let stop = Arc::new(AtomicBool::new(false));
    sessions.insert(
        id.to_owned(),
        Session {
            started_at,
            stop: stop.clone(),
            startup: run.as_ref().map(|run| Arc::clone(&run.console)),
        },
    );
    drop(sessions);
    if let Some(run) = &run {
        state.runs().progress(&run.id, Stage::Starting, None);
    }
    log::info!("launched {} ({})", game.name, game.executable.display());
    let _ = app.emit(
        SESSION_EVENT,
        SessionEvent::Running {
            game_id: id.to_owned(),
            started_at,
        },
    );

    if run.is_none() {
        apply_launch_behavior(app, settings.launch_behavior);
    }

    let app = app.clone();
    thread::Builder::new()
        .name(format!("session-{id}"))
        .spawn(move || follow(app, game, child, started_at, stop, run))
        .map_err(|e| e.to_string())?;
    Ok(started_at)
}

fn apply_launch_behavior(app: &AppHandle, behavior: LaunchBehavior) {
    if let Some(window) = app.get_webview_window("main") {
        match behavior {
            LaunchBehavior::KeepOpen => {}
            LaunchBehavior::Minimize => {
                let _ = window.minimize();
            }
            LaunchBehavior::Hide => {
                let _ = window.hide();
            }
        }
    }
}

pub fn stop(app: &AppHandle, id: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let sessions = state.sessions();
    let session = sessions.get(id).ok_or("This game is not running.")?;
    session.stop.store(true, Ordering::Relaxed);
    Ok(())
}

/// Turns a failed start into a sentence that says what to do.
fn spawn_error(game: &Game, err: &std::io::Error) -> String {
    let name = &game.name;
    let code = err.raw_os_error();
    let reason = match (cfg!(windows), code) {
        (true, Some(2 | 3)) => "its executable is missing. Verify the game files or choose the executable again in Properties.".to_owned(),
        (true, Some(5)) => "Windows denied access to its executable. Your antivirus may have blocked it, or the file is still being copied.".to_owned(),
        (true, Some(193 | 216)) => "its executable is damaged or built for a different kind of computer.".to_owned(),
        (true, Some(740)) => "it needs to run as administrator, and Windows did not allow it.".to_owned(),
        (true, Some(1260)) => "a security policy on this computer blocks it.".to_owned(),
        (true, Some(14001)) => "a runtime it needs is missing. Install the Microsoft Visual C++ Redistributable (x64), often included in the game's _CommonRedist folder.".to_owned(),
        (false, Some(13)) => "its executable is not marked as runnable. Allow it with chmod +x, or check the folder's permissions.".to_owned(),
        (false, Some(8)) => "its executable is not a program this system can run.".to_owned(),
        _ if err.kind() == std::io::ErrorKind::NotFound => "its executable or the program needed to run it is missing.".to_owned(),
        _ => err.to_string(),
    };
    format!("{name} could not start: {reason}")
}

/// Explains the exit codes that mean "the game could not even start properly".
pub fn exit_hint(code: Option<i32>) -> Option<String> {
    let code = code? as u32;
    let hint = match code {
        0xC000_0135 => {
            "A DLL the game needs is missing. Install the Visual C++ and DirectX runtimes, often in the game's _CommonRedist folder."
        }
        0xC000_007B => {
            "A DLL the game loaded is built for the wrong processor (32-bit and 64-bit mixed). Reinstall the game's runtimes."
        }
        0xC000_0142 => "The game failed to initialise. Restart your computer and try again.",
        0xC000_0005 => "The game crashed (access violation). Verify its files and update your graphics driver.",
        0xC000_0409 => "The game stopped itself after detecting a problem. Verify its files.",
        0xC000_001D => "The game uses processor instructions this computer does not support.",
        0xC000_0022 => "Windows denied the game access. Your antivirus may be blocking it.",
        _ => return None,
    };
    Some(hint.to_owned())
}

/// Windows' answer when a program's manifest asks for administrator rights.
#[cfg(windows)]
const ERROR_ELEVATION_REQUIRED: i32 = 740;

/// The process CrimsonRun started: an ordinary child, or one Windows started as administrator.
enum Started {
    Child(std::process::Child),
    #[cfg(windows)]
    Elevated(elevated::Process),
}

impl Started {
    /// `Ok(Some(code))` once the process has ended.
    fn try_wait(&mut self) -> std::io::Result<Option<Option<i32>>> {
        match self {
            Started::Child(child) => child.try_wait().map(|s| s.map(|s| s.code())),
            #[cfg(windows)]
            Started::Elevated(process) => Ok(process.try_wait()),
        }
    }

    fn kill(&mut self) {
        match self {
            Started::Child(child) => {
                let _ = child.kill();
            }
            #[cfg(windows)]
            Started::Elevated(process) => process.kill(),
        }
    }
}

fn follow(
    app: AppHandle,
    game: Game,
    mut child: Started,
    started_at: u64,
    stop: Arc<AtomicBool>,
    mut run: Option<CrimsonRun>,
) {
    let root = path_key(&game.install_dir);
    let crimson = run.as_ref().map(|_| path_key(&game.executable));
    let own_pid = Pid::from_u32(std::process::id());
    let mut system = System::new();
    let mut refresh = ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet);
    if run.is_some() {
        refresh = refresh.with_cmd(UpdateKind::OnlyIfNotSet);
    }
    let mut last_progress: Option<StartupProgress> = None;
    let mut exit_code = None;
    let mut child_alive = true;
    let mut stop_requested = false;
    let mut close_deadline: Option<std::time::Instant> = None;

    // Show the game on Discord while it runs; dropping the presence clears it.
    let presence = {
        let settings = app.state::<AppState>().settings().clone();
        let app_id = if settings.discord_app_id.trim().is_empty() {
            crate::discord::DEFAULT_APP_ID.to_owned()
        } else {
            settings.discord_app_id.clone()
        };
        (settings.discord_presence && game.show_on_discord)
            .then(|| crate::discord::Presence::show(&app_id, &game.name, started_at))
            .flatten()
    };

    loop {
        if child_alive {
            match child.try_wait() {
                Ok(Some(code)) => {
                    child_alive = false;
                    exit_code = code;
                }
                Ok(None) => {}
                Err(_) => child_alive = false,
            }
        }

        system.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
        let related: Vec<Pid> = system
            .processes()
            .iter()
            .filter(|(pid, process)| {
                **pid != own_pid && process.exe().is_some_and(|exe| match &crimson {
                    // Crimson launches a second copy of its own exe. The directory also
                    // contains CrimsonRun and may contain unrelated launchers and tools.
                    Some(engine) => path_key(exe) == *engine,
                    None => is_inside(&root, exe),
                })
            })
            .map(|(pid, _)| *pid)
            .collect();

        if let Some(run) = &mut run {
            if let Some(collector) = &mut run.collector {
                collector.poll();
            }
            let mut stage = run.collector.as_ref().map(|data| data.stage(false)).unwrap_or(Stage::Starting);
            if !run.console.finished() {
                for process in related.iter().filter_map(|pid| system.process(*pid)) {
                    let args = process.cmd();
                    if args.windows(2).any(|pair| (pair[0] == "shaders" || pair[0] == "warm") && pair[1] == "--if-needed") {
                        stage = stage.max(Stage::Preparing);
                    } else if args.get(1).is_some_and(|arg| arg == "run") && args.iter().any(|arg| arg == "--execute") {
                        stage = stage.max(Stage::Loading);
                    }
                }
                let presented = run.collector.as_ref().is_some_and(Collector::presented)
                    || crimson_game_window(&related, false);
                let progress = run.console.advance(if presented { Stage::Rendering } else { stage });
                if last_progress.as_ref() != Some(&progress) {
                    report_startup(&app, &game.id, &progress);
                    last_progress = Some(progress.clone());
                }
                stage = stage.max(progress.stage);
                if progress.stage == Stage::Rendering {
                    run.console.finish();
                    if !stop.load(Ordering::Relaxed) && (child_alive || !related.is_empty()) {
                        let behavior = app.state::<AppState>().settings().launch_behavior;
                        apply_launch_behavior(&app, behavior);
                    }
                }
            } else {
                stage = Stage::Rendering;
            }
            app.state::<AppState>().runs().progress(&run.id, stage, run.collector.as_ref());
        }

        if stop.load(Ordering::Relaxed) {
            if !stop_requested {
                stop_requested = true;
                if run.is_some() && crimson_game_window(&related, true) {
                    close_deadline = Some(std::time::Instant::now() + Duration::from_secs(15));
                }
            }
            if close_deadline.is_none_or(|deadline| std::time::Instant::now() >= deadline) {
                if child_alive {
                    child.kill();
                }
                for pid in &related {
                    if let Some(process) = system.process(*pid) {
                        process.kill();
                    }
                }
            }
        }

        if !child_alive && related.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(if child_alive { 1000 } else { 2000 }));
    }

    drop(presence);
    let ended_at = now_secs();
    let state = app.state::<AppState>();
    let stopped = stop.load(Ordering::Relaxed);
    let mut startup_error = None;
    if let Some(run) = &mut run {
        let early_exit = !run.console.finished() && !stopped;
        let outcome = if stopped {
            Outcome::Stopped
        } else if exit_code == Some(0) && !early_exit {
            Outcome::Completed
        } else {
            Outcome::Failed
        };
        if early_exit {
            let progress = run.console.advance(Stage::Starting);
            if let Some(collector) = &mut run.collector {
                collector.keep_startup_failure(&progress);
            }
            startup_error = exit_hint(exit_code)
                .or_else(|| Some("Crimson closed before it displayed a game frame.".into()));
        }
        run.console.finish();
        state.runs().finish(&run.id, outcome, exit_code, startup_error.clone().or_else(|| exit_hint(exit_code)), run.collector.as_ref());
    }
    state.sessions().remove(&game.id);
    let updated = state
        .library()
        .record_session(&game.id, started_at, ended_at)
        .map_err(|e| log::warn!("could not record play time: {e}"))
        .ok();
    log::info!("{} closed after {}s", game.name, ended_at - started_at);

    // Keep a copy of the saves this session produced. The save folder may have been changed
    // in Properties while the game ran, so use the library's current entry.
    let mut latest = updated.clone().unwrap_or_else(|| game.clone());
    // A first session can create the native save folder. Keep an explicit choice from Properties.
    let found_saves = || crimson::saves_dir(&latest).or_else(|| {
        state.savedb().clone().and_then(|db| crate::savedb::save_dirs(&db, &latest).into_iter().next())
    });
    if latest.save_dir.is_none()
        && let Some(dir) = found_saves()
        && let Ok(found) = state.library().update(&game.id, |g| {
            if g.save_dir.is_none() { g.save_dir = Some(dir); }
        })
    {
        let _ = app.emit(GAME_EVENT, &found);
        latest = found;
    }
    if latest.backup_saves
        && let Some(dir) = &latest.save_dir
    {
        match saves::backup(dir, &state.paths.save_backups(&game.id), BackupReason::AfterSession) {
            Ok(Some(b)) => {
                log::info!("backed up {} save files", b.files);
                crate::savedb::mirror_to_cloud(&app, &latest);
            }
            Ok(None) => {}
            Err(e) => log::warn!("could not back up saves: {e}"),
        }
    }

    let _ = app.emit(
        SESSION_EVENT,
        SessionEvent::Exited {
            game_id: game.id.clone(),
            seconds: ended_at.saturating_sub(started_at),
            exit_code,
            exit_hint: exit_hint(exit_code),
            startup_error,
            stopped,
            game: updated.map(Box::new),
        },
    );

    crate::system::refresh_tray(&app);

    let settings = state.settings().clone();
    if settings.restore_on_exit
        && settings.launch_behavior != LaunchBehavior::KeepOpen
        && let Some(window) = app.get_webview_window("main")
    {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Starting a program as administrator through Windows' UAC prompt.
#[cfg(windows)]
mod elevated {
    use std::ffi::OsStr;
    use std::process::Command;

    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, TerminateProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    /// The started program. Without a handle (Windows does not always give one), CrimsonRun follows
    /// the game through the processes in its folder instead.
    pub struct Process(Option<HANDLE>);

    // SAFETY: a process handle can be waited on and closed from any thread.
    unsafe impl Send for Process {}

    impl Process {
        pub fn try_wait(&mut self) -> Option<Option<i32>> {
            let Some(handle) = self.0 else { return Some(None) };
            // SAFETY: the handle is open until `drop`.
            unsafe {
                if WaitForSingleObject(handle, 0) != WAIT_OBJECT_0 {
                    return None;
                }
                let mut code = 0u32;
                Some(GetExitCodeProcess(handle, &mut code).ok().map(|_| code as i32))
            }
        }

        /// Best effort: Windows may not let CrimsonRun end a program running as administrator.
        pub fn kill(&mut self) {
            if let Some(handle) = self.0 {
                // SAFETY: the handle is open until `drop`.
                unsafe {
                    let _ = TerminateProcess(handle, 1);
                }
            }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            if let Some(handle) = self.0.take() {
                // SAFETY: closed exactly once.
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }

    /// Starts `command` as administrator. Windows shows its UAC prompt first.
    pub fn spawn(command: &Command) -> Result<Process, String> {
        if command.get_envs().next().is_some() {
            log::warn!("environment variables are not passed to a game started as administrator");
        }
        let file = HSTRING::from(command.get_program());
        let parameters = HSTRING::from(join_args(command.get_args()));
        let directory = command.get_current_dir().map(|d| HSTRING::from(d.as_os_str()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            lpDirectory: directory.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` and the strings it points to live until the call returns.
        if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
                "it needs to run as administrator, and the Windows prompt was declined.".to_owned()
            } else {
                format!("Windows could not start it as administrator ({}).", e.message())
            });
        }
        Ok(Process((!info.hProcess.is_invalid()).then_some(info.hProcess)))
    }

    /// Joins arguments into one Windows command line, quoting the way programs parse it back.
    pub(super) fn join_args<'a>(args: impl Iterator<Item = &'a OsStr>) -> String {
        args.map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ")
    }

    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.to_owned();
        }
        let mut out = String::from('"');
        let mut backslashes = 0;
        for c in arg.chars() {
            if c == '\\' {
                backslashes += 1;
                continue;
            }
            let escape = if c == '"' { backslashes * 2 + 1 } else { backslashes };
            out.extend(std::iter::repeat_n('\\', escape));
            out.push(c);
            backslashes = 0;
        }
        out.extend(std::iter::repeat_n('\\', backslashes * 2));
        out.push('"');
        out
    }
}

/// A path in a form that compares the way Windows does: case-insensitive, `\` separated, no
/// trailing separator and no `\\?\` prefix.
fn path_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_owned();
    }
    let trimmed = s.trim_end_matches('\\');
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_owned()
    }
}

fn is_inside(root: &str, path: &Path) -> bool {
    let key = path_key(path);
    key.len() > root.len() && key.starts_with(root) && key.as_bytes()[root.len()] == b'\\'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_events_use_camel_case_fields() {
        let json = serde_json::to_value(SessionEvent::Exited {
            game_id: "g".into(),
            seconds: 3,
            exit_code: Some(1),
            exit_hint: None,
            startup_error: Some("fixture".into()),
            stopped: false,
            game: None,
        })
        .unwrap();
        assert_eq!(json["state"], "exited");
        assert_eq!(json["gameId"], "g");
        assert_eq!(json["exitCode"], 1);
        assert_eq!(json["startupError"], "fixture");
    }

    #[test]
    fn explains_common_exit_codes() {
        assert!(exit_hint(Some(0xC000_0135_u32 as i32)).unwrap().contains("DLL"));
        assert!(exit_hint(Some(0)).is_none());
        assert!(exit_hint(None).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn quotes_arguments_for_an_elevated_start() {
        use std::ffi::OsStr;
        let args = ["-windowed", "-profile=My Save", "", r#"say "hi""#, r"C:\My Games\"];
        assert_eq!(
            elevated::join_args(args.iter().map(OsStr::new)),
            r#"-windowed "-profile=My Save" "" "say \"hi\"" "C:\My Games\\""#
        );
    }

    #[test]
    fn matches_processes_in_the_game_folder() {
        let root = path_key(Path::new(r"C:\Games\Star"));
        assert!(is_inside(&root, Path::new(r"C:\Games\Star\bin\star.exe")));
        assert!(is_inside(&root, Path::new(r"\\?\C:\Games\Star\star.exe")));
        assert!(!is_inside(&root, Path::new(r"C:\Games\Starfield\star.exe")));
        #[cfg(windows)]
        assert!(is_inside(&root, Path::new(r"c:\games\STAR\x.exe")));
    }
}
