//! Offline shader and pipeline preparation, tracked separately from play sessions.

use std::{collections::VecDeque, sync::Arc};

use crimsonrun_core::model::{CrimsonLaunchOptions, Game};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::crimson_diagnostics::{SetupProgress, Stage, StartupConsole, StartupProgress};
use crate::{crimson, crimson_portable, sessions, state::AppState};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Pause,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Idle,
    Running,
    Completed,
    Paused,
    Failed,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: Phase,
    options: Option<CrimsonLaunchOptions>,
    lines: VecDeque<String>,
}

pub struct Preparation {
    game_id: String,
    console: Arc<StartupConsole>,
    phase: Phase,
    #[cfg(windows)]
    process: Option<process::PreparationProcess>,
}

impl Preparation {
    fn poll(&mut self) -> Result<(), String> {
        #[cfg(windows)]
        if let Some(process) = &mut self.process
            && let Some(exit) = process.child.try_wait().map_err(|error| error.to_string())?
        {
            self.finish(if exit.success() { Phase::Completed } else { Phase::Failed });
        }
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.poll()?;
        #[cfg(windows)]
        if let Some(process) = &mut self.process {
            process.stop()?;
            self.finish(Phase::Paused);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn finish(&mut self, phase: Phase) {
        if let Some(process) = self.process.take() {
            process.drain();
        }
        self.phase = phase;
    }

    fn status(&self) -> Status {
        let progress = self.console.advance(Stage::Starting);
        Status { phase: self.phase, options: progress.planned_options, lines: progress.lines }
    }
}

pub(crate) fn prepare_assets(
    game: &Game, adapter: Option<&str>, progress: &mut StartupProgress,
    mut report: impl FnMut(&StartupProgress),
) {
    let patch = crate::crimson_cache_patch::pending(game).and_then(|pending| {
        let Some(install) = pending else { return Ok(None) };
        progress.setup = Some(SetupProgress::ShaderCache);
        report(progress);
        install.run().map(Some)
    });
    match patch {
        Ok(Some(recipes)) => progress.lines.push_back(crate::crimson_cache_patch::installed_line(recipes)),
        Ok(None) => {}
        Err(error) => progress.lines.push_back(format!("Graphics cache patch: {error}")),
    }

    let seed = crate::crimson_shader_seed::pending(game, adapter).and_then(|pending| {
        let Some(install) = pending else { return Ok(None) };
        progress.setup = Some(SetupProgress::ShaderCache);
        report(progress);
        install.run().map(Some)
    });
    match seed {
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

pub fn request(
    app: &AppHandle, game_id: &str, action: Option<Action>, mode: Option<crimson::ModeRequest>,
) -> Result<Status, String> {
    let state = app.state::<AppState>();
    let mut preparation = state.cache();
    if let Some(work) = preparation.as_mut() {
        work.poll()?;
    }
    match action {
        Some(Action::Start) => {
            if preparation.as_ref().is_some_and(|work| matches!(work.phase, Phase::Running)) {
                return Err("Cache preparation is already running.".into());
            }
            if state.runs().has_active() {
                return Err("Close Crimson before preparing the graphics cache.".into());
            }
            let game = state.library().get(game_id).map_err(|error| error.to_string())?.clone();
            let mut status = crimson::status(Some(&game))?;
            status.apply_history(&game.id, &state.runs());
            let executable = crimson::validate_installation(&game, &status)?;
            if sessions::engine_is_running(executable) {
                return Err("Close Crimson before preparing the graphics cache.".into());
            }
            if !crimson_portable::prepare_engine(executable)? {
                return Err("Graphics cache preparation needs the Crimson bundled with this launcher.".into());
            }
            let (mode, mut options) = status.launch_plan(&game, mode, true)?;
            // Offline pipeline preparation does not start the presentation runtime.
            options.frame_generation = 1;
            let game = crimson::launch_game(&game, options, &status)?;
            #[cfg(windows)]
            {
                let mut progress = StartupProgress {
                    planned_mode: Some(mode),
                    planned_options: Some(options),
                    ..StartupProgress::default()
                };
                prepare_assets(&game, status.adapter_name().as_deref(), &mut progress, |_| {});
                progress.setup = None;
                let console = Arc::new(StartupConsole::new(progress));
                let process = process::PreparationProcess::start(&game, &console)?;
                *preparation = Some(Preparation {
                    game_id: game_id.to_owned(), console, phase: Phase::Running, process: Some(process),
                });
            }
            #[cfg(not(windows))]
            {
                let _ = game;
                return Err("Graphics cache preparation is available on Windows.".into());
            }
        }
        Some(Action::Pause) => {
            if let Some(work) = preparation.as_mut().filter(|work| work.game_id == game_id) {
                work.pause()?;
            }
        }
        None => {}
    }
    Ok(preparation.as_ref().filter(|work| work.game_id == game_id).map_or_else(Status::default, Preparation::status))
}

#[cfg(windows)]
mod process {
    use std::io::Write;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Stdio};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    use crimsonrun_core::{launch, model::Game};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    use windows::core::PCWSTR;

    use super::StartupConsole;

    pub struct PreparationProcess {
        pub child: Child,
        job: OwnedHandle,
        readers: [JoinHandle<()>; 2],
    }

    impl PreparationProcess {
        pub fn start(game: &Game, console: &Arc<StartupConsole>) -> Result<Self, String> {
            let result = (|| -> Result<Self, Box<dyn std::error::Error>> {
                // Keep the entire compiler tree attached to the launcher. The executable
                // waits on stdin until the tree is assigned and both logs are being drained.
                let job = unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0) };
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let handle = HANDLE(job.as_raw_handle());
                unsafe {
                    SetInformationJobObject(handle, JobObjectExtendedLimitInformation,
                        (&raw const limits).cast(), size_of_val(&limits) as u32)?;
                }
                let mut child = launch::command(game, None)?
                    .arg("--prewarm")
                    .env("CRIMSONRUN_PREWARM_HANDSHAKE", "1")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
                    .spawn()?;
                let readers = (|| -> Result<_, Box<dyn std::error::Error>> {
                    unsafe { AssignProcessToJobObject(handle, HANDLE(child.as_raw_handle()))? };
                    let stdout = console.drain(child.stdout.take().expect("piped stdout"))?;
                    let stderr = console.drain(child.stderr.take().expect("piped stderr"))?;
                    child.stdin.take().expect("piped stdin").write_all(&[1])?;
                    Ok([stdout, stderr])
                })();
                match readers {
                    Ok(readers) => Ok(Self { child, job, readers }),
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        Err(error)
                    }
                }
            })();
            result.map_err(|error| error.to_string())
        }

        pub fn stop(&mut self) -> Result<(), String> {
            unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) }.map_err(|error| error.to_string())?;
            self.child.wait().map_err(|error| error.to_string())?;
            Ok(())
        }

        pub fn drain(self) {
            drop(self.job);
            for reader in self.readers {
                let _ = reader.join();
            }
        }
    }
}
