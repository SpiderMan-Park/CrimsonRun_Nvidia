//! Start the adjacent title with the Crimson preset or a matched graphics test.

use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::UNIX_EPOCH,
};

use anyhow::{Context, Result, ensure};
use crimson_core::compat;

mod session_log;

const CRIMSON_DEFAULTS: &str = include_str!("../../../scripts/crimson-defaults.env");
const LAUNCH_OVERRIDES: &[&str] = &[
    "CRIMSON_TEXTURE_NO_WAIT",
    "CRIMSON_LATE_TEXTURE_RECHECK",
    "CRIMSON_TEXTURE_ROOM_PERCENT",
    "CRIMSON_TITLE_PREWARM_COUNT",
    "CRIMSON_MOUSE_LOOK",
    "CRIMSON_MOUSE_SENS",
    "CRIMSON_MOUSE_INVERT_Y",
    "CRIMSON_MNK_BINDINGS",
    "CRIMSON_KBM_LAYOUT",
    "CRIMSON_PC_PROMPTS",
    "CRIMSON_ACTION_TRACE",
    "CRIMSON_WATER_LIGHT",
    "CRIMSON_WATER_TILE_PAIRS",
    "CRIMSON_WATER_TILE_BATCH_CUT",
    "CRIMSON_CLOUD_TILE_ATOMICS",
    "CRIMSON_HBO_EXCHANGE_SLOTS",
    "CRIMSON_HEAD_MAP_WAIT",
    "CRIMSON_SWEEP_EVERY_MS",
    "CRIMSON_HOST_TEXTURE_SWEEP",
    "CRIMSON_BVH_INPUT_SKIP",
    "CRIMSON_BVH_FAULTS_ALL",
    "CRIMSON_GPU_PREFERENCE",
    "CRIMSON_FRAME_RATE_LIMIT",
    "CRIMSON_BORDERLESS",
    "CRIMSON_CODE_TABLE_AFTER",
    "CRIMSON_FRAMEGEN_REARM",
    "CRIMSON_WINDOWS_BAR_MB",
    "CRIMSON_WIDE_COPY",
    "CRIMSON_PIPELINE_BOOK",
    "CRIMSON_SUBMIT_FRAMES",
    "CRIMSON_UPLOAD_POOL_MB",
    "CRIMSON_CARD_ROOM_FOR_TARGETS_MB",
    "CRIMSON_CARD_BUFFERS_MIN_KB",
    "CRIMSON_WATCH_LARGE_XMEM",
    "CRIMSON_LIBRARY_SAVE_BUSY_S",
    "CRIMSON_CAPTURE",
    "CRIMSON_CAPTURE_FRAMES",
    "CRIMSON_CAPTURE_WORLD",
    "CRIMSON_CAPTURE_WORLD_ALSO",
];
const STREAMLINE_FILES: &[&str] = &[
    "sl.interposer.dll",
    "sl.common.dll",
    "sl.dlss_g.dll",
    "sl.reflex.dll",
    "sl.pcl.dll",
    "nvngx_dlssg.dll",
];
const DEFAULT_FRAME_GENERATION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaunchMode {
    Play,
    Prewarm,
    RenderBaseline,
    RenderRayTracing,
}

impl LaunchMode {
    fn from_args(mut args: impl Iterator<Item = OsString>) -> Option<Self> {
        let first = args.next();
        if args.next().is_some() {
            return None;
        }
        match first.as_deref() {
            None => Some(Self::Play),
            Some(arg) if arg == OsStr::new("--prewarm") => Some(Self::Prewarm),
            Some(arg) if arg == OsStr::new("--render-baseline") => Some(Self::RenderBaseline),
            Some(arg) if arg == OsStr::new("--render-test") => Some(Self::RenderRayTracing),
            _ => None,
        }
    }

    fn rendering_test(self) -> bool {
        matches!(self, Self::RenderBaseline | Self::RenderRayTracing)
    }

    fn apply_preset(self, command: &mut Command) {
        command
            .envs(
                CRIMSON_DEFAULTS
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.starts_with('#'))
                    .filter_map(|line| line.split_once('=')),
            )
            .envs(
                LAUNCH_OVERRIDES
                    .iter()
                    .filter_map(|name| env::var_os(name).map(|value| (*name, value))),
            );
        if self.rendering_test() {
            // Keep the raw comparison independent of the gameplay preset.
            command
                .env("CRIMSON_AMBIENT", "0")
                .env("CRIMSON_AMBIENT_ONCE", "0")
                .env(
                    "CRIMSON_BVH_BUILDER",
                    if self == Self::RenderRayTracing { "1" } else { "0" },
                )
                .env("CRIMSON_BVH_INPUT_SKIP", "0")
                .env("CRIMSON_PROBE_RAYS", "1");
        }
    }
}

fn choose_console(requested_console: Option<&str>, frames: u32, rendering_test: bool) -> Result<(&'static str, &'static str)> {
    if rendering_test {
        return Ok(("series-x", "Series X"));
    }
    match requested_console {
        Some("series-s") => Ok(("series-s", "Series S")),
        Some("series-x") => {
            ensure!(frames == 1, "Series X does not provide the inputs for NVIDIA Frame Generation.");
            Ok(("series-x", "Series X"))
        }
        None if frames > 1 => Ok(("series-s", "Series S")),
        None => Ok(("series-x", "Series X")),
        Some(value) => anyhow::bail!("unrecognized Crimson console preset: {value}"),
    }
}

pub(crate) fn launch_adjacent() -> Result<bool> {
    let Some(mode) = LaunchMode::from_args(env::args_os().skip(1)) else {
        return Ok(false);
    };
    let launcher = env::current_exe().context("locating the Crimson executable")?;
    let title = launcher.with_file_name("game_scarlett_master.exe");
    if !title.is_file() {
        ensure!(
            mode == LaunchMode::Play,
            "place the Crimson executable beside game_scarlett_master.exe for rendering tests"
        );
        return Ok(false);
    }
    if mode == LaunchMode::Prewarm && env::var_os("CRIMSONRUN_PREWARM_HANDSHAKE").is_some() {
        use std::io::Read;
        let mut ready = [0];
        std::io::stdin().read_exact(&mut ready).context("waiting for the launcher to track prewarming")?;
        ensure!(ready == [1], "the launcher did not approve starting prewarming");
    }
    let game_dir = title.parent().context("locating the game directory")?;

    let local = local_appdata()?;
    let crimson = local.join("crimson");
    let cache = directory(
        "CRIMSON_CACHE_DIR",
        compat::existing_dir(
            local.join("crimson").join("cache"),
            [local.join(compat::OLD_PORTABLE_CACHE).join("cache"),
             local.join(compat::OLD_PORTABLE_DATA).join("cache")],
        ),
    )?;
    let saves = save_dir(&local)?;
    let streamline = directory("CRIMSON_STREAMLINE_DIR", streamline_dir(game_dir))?;
    let rendering_test = mode.rendering_test();
    let requested = if !rendering_test {
        env::var("CRIMSON_FRAME_GEN")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(DEFAULT_FRAME_GENERATION)
            .clamp(1, 6)
    } else {
        1
    };
    let ready = STREAMLINE_FILES
        .iter()
        .all(|file| streamline.join(file).is_file());
    let frames = if ready { requested } else { 1 };
    // Series S supplies the motion and depth inputs for DLSS Frame Generation.
    let requested_console = env::var("CRIMSON_PORTABLE_CONSOLE").ok();
    let console_frames = if requested_console.is_some() { requested } else { frames };
    let (console, console_name) =
        choose_console(requested_console.as_deref(), console_frames, rendering_test)?;
    let dynamic_series_x = console == "series-x"
        && !rendering_test
        && env::var_os("CRIMSON_PORTABLE_DYNAMIC_SERIES_X").is_none_or(|value| value != "0");
    if requested > 1 && !ready {
        eprintln!(
            "NVIDIA Frame Generation needs the runtime in {}. Starting Crimson.",
            streamline.display()
        );
    }

    let child = || {
        let mut command = Command::new(&launcher);
        // Match the script preset even if this shell ran an older preset earlier.
        for (key, _) in env::vars_os() {
            let name = key.to_string_lossy();
            let legacy = compat::renamed_variable(&name).is_some();
            let overridden = name.get(..8).is_some_and(|prefix| prefix.eq_ignore_ascii_case("CRIMSON_"))
                && !["CRIMSON_LOG", "CRIMSON_KEYS", "CRIMSON_AUTO_INPUT"]
                    .iter()
                    .any(|keep| name.eq_ignore_ascii_case(keep));
            if legacy || overridden {
                command.env_remove(key);
            }
        }
        mode.apply_preset(&mut command);
        if dynamic_series_x {
            command.env("CRIMSON_PORTABLE_DYNAMIC_SERIES_X", "1");
        }
        command
            .env("CRIMSON_GAME_DIR", game_dir)
            .env("CRIMSON_CACHE_DIR", &cache)
            .env("CRIMSON_DATA_DIR", &saves)
            .env("CRIMSON_STREAMLINE_DIR", &streamline)
            .env("CRIMSON_PORTABLE_CONSOLE", console)
            .env("CRIMSON_FRAME_GEN", frames.to_string())
            .env("CRIMSON_FG_WARMUP_SECONDS", "70")
            .current_dir(game_dir);
        command
    };

    let ray_mode = match mode {
        LaunchMode::RenderRayTracing => "title ray tracing",
        LaunchMode::RenderBaseline => "ray tracing off",
        _ => "one-bounce diffuse lighting estimate",
    };
    println!("Crimson | {console_name} | {ray_mode}");
    if rendering_test {
        println!("Rendering comparison | frame generation off");
    }
    if frames > 1 {
        println!("NVIDIA {frames}x Frame Generation after the first 3D scene warms up.");
    }
    println!("Game:  {}", game_dir.display());
    println!("Cache: {}", cache.display());
    println!("Saves: {}", saves.display());
    let shaders = prepare_shaders(child(), &game_dir.join("shaders.rpf"));
    if mode == LaunchMode::Prewarm {
        shaders?;
        let status = child()
            .env("CRIMSON_WARM_RETRY", "0")
            .args(["warm", "--if-needed"])
            .status()
            .context("starting pipeline prewarming")?;
        check_status(status, "pipeline prewarming")?;
        return Ok(true);
    }
    if let Err(error) = shaders {
        eprintln!(
            "Shader preparation did not finish: {error:#}. Continuing with live compilation."
        );
    }

    let mut game = child();
    game.arg("run")
        .arg(&title)
        .args(["--execute", "--console", console]);
    let status = session_log::run(&mut game, &crimson, &[game_dir, &cache, &saves])
        .context("starting the game")?;
    check_status(status, "the game")?;
    Ok(true)
}

fn directory(key: &str, default: PathBuf) -> Result<PathBuf> {
    match env::var_os(key).filter(|path| !path.is_empty()) {
        Some(path) => std::path::absolute(path).with_context(|| format!("resolving {key}")),
        None => Ok(default),
    }
}

fn local_appdata() -> Result<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .context("locating the user's Local AppData directory")
}

fn save_dir(local: &Path) -> Result<PathBuf> {
    let saves = compat::existing_dir(
        local.join("crimson").join("data"),
        [local.join(compat::OLD_PORTABLE_DATA).join("data"), local.join(compat::OLD_APPDATA).join("data")],
    );
    directory("CRIMSON_DATA_DIR", saves)
}

fn streamline_dir(folder: &Path) -> PathBuf {
    let current = folder.join("crimson-nvidia-fg-runtime").join("Streamline");
    let former = folder.join(compat::OLD_STREAMLINE).join("Streamline");
    let complete = |dir: &Path| STREAMLINE_FILES.iter().all(|name| dir.join(name).is_file());
    if !complete(&current) && complete(&former) { former } else { current }
}

pub(crate) fn import_save(file: &Path) -> Result<()> {
    let launcher = env::current_exe()?;
    let manifest = fs::read_to_string(launcher.with_file_name("MicrosoftGame.config"))
        .context("reading the adjacent game's manifest")?;
    let title = crimson_hle::runtime::Title::from_manifest(&manifest);
    ensure!(title.id != 0, "could not identify the adjacent game's save directory");
    let destination = save_dir(&local_appdata()?)?.join(format!("{:08X}/saves", title.id));
    let slot = crimson_hle::modules::xgamesave::import_ps5_save(file, &destination)
        .context("importing the PS5 save")?;
    println!("Imported save into {slot}.");
    Ok(())
}

pub(crate) fn apply_offline_console() -> Result<()> {
    if let Ok(requested) = env::var("CRIMSON_PORTABLE_CONSOLE") {
        let (console, _) = choose_console(Some(&requested), 1, false)?;
        crimson_hle::console::set(if console == "series-s" {
            crimson_hle::console::Console::SeriesS
        } else {
            crimson_hle::console::Console::SeriesX
        });
    }
    Ok(())
}

fn prepare_shaders(mut command: Command, archive: &Path) -> Result<()> {
    let status = command
        .args(["shaders", "--if-needed"])
        .arg(archive)
        .status()
        .context("starting the shader compiler")?;
    check_status(status, "the shader compiler")
}

/// Run in the child that has the preset and the same host detection as the
/// shader compiler. Input, code and driver changes invalidate its marker.
pub(crate) fn precompile_if_needed(paths: Vec<PathBuf>, jobs: Option<usize>) -> Result<()> {
    let [archive] = paths.as_slice() else {
        anyhow::bail!("shaders --if-needed requires one archive");
    };
    let cfg = crimson_core::Config::load()?;
    let directory = cfg.cache_subdir("shaders")?;
    let fingerprint = crimson_hle::known_pipelines::fingerprint();
    let marker = directory.join(format!(".crimson-portable-precompile-{fingerprint}"));
    let previous = directory.join(compat::PORTABLE_PRECOMPILE_MARKER);
    let previous_keyed = directory.join(format!("{}-{fingerprint}", compat::PORTABLE_PRECOMPILE_MARKER));
    let stamp = format!("{fingerprint}\n{}\n", file_stamp(archive)?);
    for saved in [&marker, &previous_keyed, &previous] {
        let Ok(saved) = fs::read_to_string(saved) else { continue };
        let Some(count) = saved.strip_prefix(&stamp) else { continue };
        if count.is_empty() {
            println!("Reusing shaders prepared for this archive and translator.");
            return Ok(());
        }
        if let Ok(count) = count.trim().parse::<usize>() {
            println!("Reusing {count} shaders prepared for this archive and translator.");
            return Ok(());
        }
    }

    println!("Preparing shaders. This can take a few minutes on the first launch.");
    let cached = crate::translate::precompile(paths, jobs)?;
    if cached > 0 {
        fs::write(&marker, format!("{stamp}{cached}\n"))
            .with_context(|| format!("writing {}", marker.display()))?;
    }
    Ok(())
}

pub(crate) fn file_stamp(path: &Path) -> Result<String> {
    let metadata = path
        .metadata()
        .with_context(|| format!("reading {}", path.display()))?;
    let modified = metadata.modified()?.duration_since(UNIX_EPOCH)?;
    Ok(format!("{}:{}", metadata.len(), modified.as_nanos()))
}

fn check_status(status: ExitStatus, process: &str) -> Result<()> {
    ensure!(status.success(), "{process} exited with {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_render_modes_leave_regular_cli_arguments_to_clap() {
        let mode = |args: &[&str]| LaunchMode::from_args(args.iter().copied().map(OsString::from));
        assert_eq!(mode(&[]), Some(LaunchMode::Play));
        assert_eq!(mode(&["--prewarm"]), Some(LaunchMode::Prewarm));
        assert_eq!(mode(&["--render-baseline"]), Some(LaunchMode::RenderBaseline));
        assert_eq!(mode(&["--render-test"]), Some(LaunchMode::RenderRayTracing));
        assert_eq!(mode(&["--render-test", "extra"]), None);
        assert_eq!(mode(&["run", "title.exe"]), None);
    }

    #[test]
    fn explicit_console_selection_is_independent_of_disabled_frame_generation() {
        assert_eq!(choose_console(Some("series-s"), 1, false).unwrap().0, "series-s");
        assert_eq!(choose_console(Some("series-x"), 1, false).unwrap().0, "series-x");
        assert!(choose_console(Some("series-x"), 2, false).is_err());
        assert_eq!(choose_console(None, 2, false).unwrap().0, "series-s");
        assert_eq!(choose_console(None, 1, false).unwrap().0, "series-x");
        assert_eq!(choose_console(Some("series-s"), 1, true).unwrap().0, "series-x");
    }

    #[test]
    fn gameplay_launch_enables_indoor_lighting() {
        for (mode, expected) in [
            (LaunchMode::Play, ["0.8", "1"]),
            (LaunchMode::RenderBaseline, ["0", "0"]),
            (LaunchMode::RenderRayTracing, ["0", "0"]),
        ] {
            let mut child = Command::new("crimson.exe");
            mode.apply_preset(&mut child);
            let values = child.get_envs().collect::<std::collections::HashMap<_, _>>();
            assert!(!values.contains_key(OsStr::new("CRIMSON_TEXTURE_PASS_MS")));
            assert_eq!(
                ["CRIMSON_AMBIENT", "CRIMSON_AMBIENT_ONCE"].map(|key| values[OsStr::new(key)]),
                expected.map(|value| Some(OsStr::new(value))),
                "{mode:?}",
            );
        }
    }
}
