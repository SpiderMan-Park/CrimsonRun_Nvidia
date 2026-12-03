//! The launch contract for the adjacent Crimson portable executable.

use std::fs;
use std::path::{Path, PathBuf};

use crimsonrun_core::library::Library;
use crimsonrun_core::model::{
    EnvVar, Game, NewGame, CrimsonConsole, CrimsonLaunchOptions, CrimsonSeriesXOutput,
};
use serde::{Deserialize, Serialize};

use crate::crimson_portable;
use crimson_profiles::{Hardware, HardwareRequirement, Reason, Tier};
#[cfg(test)]
use crimson_profiles::{Display, GraphicsAdapter, frame_generation_limit};

const ENGINES: &[&str] = crimson_portable::ENGINE_NAMES;
const TITLE: &str = "game_scarlett_master.exe";
const SPLASH: &str = "xbs_splash.png";
const FRAME_GEN: &str = "CRIMSON_FRAME_GEN";
const GPU_PREFERENCE: &str = "CRIMSON_GPU_PREFERENCE";
const STREAMLINE_DIR: &str = "CRIMSON_STREAMLINE_DIR";
const GAME_FILES: &[&str] = &[TITLE, "MicrosoftGame.config", "data.rpf", "common.rpf", "shaders.rpf"];
// Windows can report a little less than the installed 8 GB VRAM or 32 GB RAM.
const VRAM_WARNING_BYTES: u64 = 7680 << 20;
const RAM_WARNING_BYTES: u64 = 31 << 30;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Low,
    Medium,
    High,
    #[serde(alias = "smooth", alias = "native")]
    Custom,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModeRequest {
    #[default]
    #[serde(alias = "smooth", alias = "native")]
    Auto,
    Low,
    Medium,
    High,
    Custom,
}

impl ModeRequest {
    pub fn preset(self) -> Option<Mode> {
        match self {
            Self::Auto => None,
            Self::Low => Some(Mode::Low),
            Self::Medium => Some(Mode::Medium),
            Self::High => Some(Mode::High),
            Self::Custom => Some(Mode::Custom),
        }
    }
}

impl From<Tier> for Mode {
    fn from(tier: Tier) -> Self {
        match tier {
            Tier::Low => Self::Low,
            Tier::Medium => Self::Medium,
            Tier::High => Self::High,
        }
    }
}

#[derive(Serialize)]
pub struct Presets {
    low: CrimsonLaunchOptions,
    medium: CrimsonLaunchOptions,
    high: CrimsonLaunchOptions,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QualityIdentity {
    pub engine: String,
    pub device_id: [u32; 4],
    pub driver: i64,
    pub output: [u32; 2],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HardwareRequirements {
    blockers: Vec<HardwareRequirement>,
    low_vram: bool,
    low_system_memory: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    hardware: Hardware,
    requirements: HardwareRequirements,
    pub last_good: Option<crate::crimson_diagnostics::LastGood>,
    executable: Option<PathBuf>,
    pub banner: Option<PathBuf>,
    missing_game_files: Vec<&'static str>,
    missing_runtime_files: Vec<&'static str>,
    pub frame_generation_available: bool,
    pub frame_generation_supported: bool,
    pub frame_generation_limit: u8,
    pub custom_options_available: bool,
    pub presets: Presets,
    pub recommended_mode: Mode,
    #[serde(skip)]
    pub(crate) quality_identity: Option<QualityIdentity>,
    reason: Reason,
}

pub fn adjacent_directory() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let launcher = std::env::current_exe().ok()?;
    let folder = launcher.parent()?;
    usable_file(&folder.join(TITLE)).then(|| folder.to_path_buf())
}

pub fn is_crimson(game: &Game) -> bool {
    cfg!(windows) && is_engine_in(&game.install_dir, &game.executable)
}

pub fn is_engine_in(folder: &Path, executable: &Path) -> bool {
    executable
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| ENGINES.iter().any(|engine| name.eq_ignore_ascii_case(engine)))
        && executable.parent().is_some_and(|parent| same_path(parent, folder))
}

impl Status {
    pub fn machine_key(&self) -> String {
        let pc = &self.hardware;
        let gpu = pc.gpu.as_ref().map(|gpu| (gpu.name.as_str(), gpu.dedicated_bytes));
        serde_json::to_string(&(gpu, &pc.cpu_name, pc.logical_cores, pc.memory_bytes))
            .expect("hardware fields are serializable")
    }

    pub(crate) fn apply_history(&mut self, game_id: &str, runs: &crate::crimson_diagnostics::RunBook) {
        let machine = self.machine_key();
        if !self.custom_options_available { return; }
        let Some(identity) = &self.quality_identity else { return };
        self.last_good = runs.last_preset(game_id, &machine, identity);
        let (mut tier, mut reason) = crimson_profiles::recommend(&self.hardware);
        loop {
            let selected = match tier {
                Tier::Low => self.presets.low, Tier::Medium => self.presets.medium, Tier::High => self.presets.high,
            };
            let evidence = runs.preset_result(game_id, &machine, identity, selected);
            match evidence {
                Some(signal @ (Reason::RecentSlow | Reason::RecentFailure)) if tier.lower().is_some() => {
                    tier = tier.lower().expect("lower preset exists");
                    reason = signal;
                }
                Some(Reason::Measured) if !matches!(reason, Reason::RecentSlow | Reason::RecentFailure) => {
                    reason = Reason::Measured;
                    break;
                }
                _ => break,
            }
        }
        self.recommended_mode = tier.into();
        self.reason = reason;
    }

    pub(crate) fn launch_plan(
        &self, game: &Game, requested: Option<ModeRequest>,
    ) -> Result<(Mode, CrimsonLaunchOptions), String> {
        let (mode, options) = self.selected_options(game, requested)?;
        validate_options(options, self.frame_generation_limit)?;
        Ok((mode, options))
    }

    pub(crate) fn prewarm_plan(
        &self, game: &Game, requested: Option<ModeRequest>,
    ) -> Result<(Mode, CrimsonLaunchOptions), String> {
        let (mode, options) = self.selected_options(game, requested)?;
        Ok((mode, options.without_frame_generation()))
    }

    fn selected_options(
        &self, game: &Game, requested: Option<ModeRequest>,
    ) -> Result<(Mode, CrimsonLaunchOptions), String> {
        let mode = requested.and_then(ModeRequest::preset).unwrap_or(self.recommended_mode);
        let options = match mode {
            Mode::Low => self.presets.low,
            Mode::Medium => self.presets.medium,
            Mode::High => self.presets.high,
            Mode::Custom => game.crimson_launch_options
                .ok_or("Save a custom launch configuration first.")?,
        };
        Ok((mode, options))
    }

    pub fn adapter_name(&self) -> Option<String> {
        self.hardware.gpu.as_ref().map(|gpu| gpu.name.clone())
    }
}

fn prior_environment_key(key: &str) -> Option<String> {
    let (prefix, suffix) = key.split_at_checked(8)?;
    prefix.eq_ignore_ascii_case("CRIMSON_").then(|| format!("VICTORY_{suffix}"))
}

fn same_environment_key(left: &str, current: &str) -> bool {
    let left = left.trim();
    left.eq_ignore_ascii_case(current)
        || prior_environment_key(current).is_some_and(|old| left.eq_ignore_ascii_case(&old))
}

pub fn portable_env(game: &Game, key: &str) -> Option<String> {
    let configured = |name: &str| game.env.iter().rev()
        .find(|var| var.key.trim().eq_ignore_ascii_case(name))
        .map(|var| var.value.clone());
    let previous = prior_environment_key(key);
    configured(key)
        .or_else(|| previous.as_deref().and_then(configured))
        .or_else(|| std::env::var(key).ok())
        .or_else(|| previous.and_then(|old| std::env::var(old).ok()))
}

fn local_root(game: &Game) -> Option<PathBuf> {
    portable_env(game, "LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute())
}

fn data_root(game: &Game) -> Option<PathBuf> {
    // Ignore inherited settings from unrelated standalone engines.
    let configured = game.env.iter().rev()
        .find(|var| var.key.trim().eq_ignore_ascii_case("CRIMSON_DATA_DIR"))
        .map(|var| std::ffi::OsString::from(&var.value))
        .or_else(|| std::env::var_os("CRIMSON_DATA_DIR"));
    Some(crimson_profiles::data_root(&local_root(game)?, &game.install_dir, configured.as_deref()))
}

pub fn saves_dir(game: &Game) -> Option<PathBuf> {
    if !is_crimson(game) { return None; }
    let xml = fs::read_to_string(game.install_dir.join("MicrosoftGame.config")).ok()?;
    let id = xml.split_once("<TitleId>")?.1.split_once("</TitleId>")?.0.trim();
    let id = u32::from_str_radix(id, 16).ok().filter(|&id| id != 0)?;
    Some(data_root(game)?.join(format!("{id:08X}")).join("saves"))
}

/// Import only a save explicitly associated with this library entry. The
/// existence of another runtime's "data" directory is never a selection rule.
fn ensure_save_folder(game: &Game, dir: &Path) -> Result<(), String> {
    let local = local_root(game).ok_or("Local AppData is unavailable.")?;
    let default_root = crimson_profiles::data_root(&local, &game.install_dir, None);
    if !dir.exists()
        && let Some(old) = game.save_dir.as_deref().filter(|path| path.is_dir())
        && let Ok(title_saves) = dir.strip_prefix(&default_root)
        && ["victory-scarlett", "VIctory", "darner"].iter()
            .any(|name| same_path(old, &local.join(name).join("data").join(title_saves)))
    {
        crimsonrun_core::saves::adopt(old, dir).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(dir).map_err(|e| format!("{} · {e}", dir.display()))?;
    tempfile::tempfile_in(dir).map_err(|e| format!("{} · {e}", dir.display()))?;
    Ok(())
}

/// Count distinct committed storyline containers for the supported title.
pub(crate) fn story_slots(dir: &Path) -> Result<usize, String> {
    let mut slots = std::collections::BTreeSet::new();
    for entry in walkdir::WalkDir::new(dir).min_depth(4).max_depth(4) {
        let version = entry.map_err(|e| e.to_string())?;
        if !version.file_type().is_dir()
            || version.file_name().to_str().and_then(|n| n.strip_prefix('v'))
                .and_then(|n| n.parse::<u64>().ok()).is_none()
        { continue; }
        let Some(slot) = version.path().parent() else { continue };
        let Some(name) = slot.file_name().and_then(|s| s.to_str()) else { continue };
        if name.starts_with("SARC") && ["manifest", "0", "1"].iter().all(|n| usable_file(&version.path().join(n))) {
            slots.insert(slot.to_owned());
        }
    }
    Ok(slots.len())
}

pub fn import(library: &mut Library, folder: &Path) -> Result<Game, String> {
    let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
    let existing = library
        .games()
        .iter()
        .find(|game| is_crimson(game) && same_path(&game.install_dir, &folder))
        .cloned();
    let executable = prepare_portable(&folder)?;

    if let Some(mut game) = existing {
        if !same_path(&game.executable, &executable) {
            game = library
                .update(&game.id, |game| game.executable = executable)
                .map_err(|error| error.to_string())?;
        }
        return register_saves(library, game);
    }

    let game = library
        .add(NewGame {
            name: "Grand Theft Auto VI".into(),
            install_dir: folder,
            executable,
            launch_args: String::new(),
        })
        .map_err(|error| error.to_string())?;
    register_saves(library, game)
}

pub(crate) fn register_saves(library: &mut Library, game: Game) -> Result<Game, String> {
    let Some(dir) = saves_dir(&game) else { return Ok(game) };
    ensure_save_folder(&game, &dir)?;
    let obsolete = game.crimson_launch_options.is_some_and(|o| o.mfg_unlocker);
    if !obsolete && game.save_dir.as_ref() == Some(&dir) { return Ok(game); }
    library.update(&game.id, |entry| {
        entry.save_dir = Some(dir);
        if obsolete {
            entry.crimson_launch_options = entry.crimson_launch_options.map(|o| o.without_frame_generation());
        }
    }).map_err(|error| error.to_string())
}

pub fn status(game: Option<&Game>) -> Result<Status, String> {
    let game = game.filter(|game| is_crimson(game));
    let executable = match game {
        Some(game) if usable_file(&game.install_dir.join(TITLE)) => {
            Some(prepare_portable(&game.install_dir)?)
        }
        _ => None,
    };
    let (hardware, missing_requirement) = detect_hardware();
    let requirements = check_requirements(&hardware, supports_processor(game), missing_requirement);
    let (missing_game_files, missing_runtime_files) = game
        .map(|game| {
            (
                missing_files(&game.install_dir, GAME_FILES),
                crate::nvidia_streamline::missing(&streamline_dir(&game.install_dir)),
            )
        })
        .unwrap_or_default();
    let runtime_ready = game.is_some() && missing_runtime_files.is_empty();
    let engine = executable.as_deref().and_then(crimson_portable::planned_engine_hash);
    let custom_options_available = engine.is_some();
    let quality_identity = (|| {
        let gpu = hardware.gpu.as_ref()?;
        let display = hardware.display.as_ref()?;
        Some(QualityIdentity {
            engine: engine?,
            device_id: gpu.device_id,
            driver: gpu.driver?,
            output: [display.width, display.height],
        })
    })();
    let gpu_limit = hardware.gpu.as_ref().map_or(1, |gpu| gpu.frame_generation_limit);
    let frame_generation_limit = if runtime_ready || crate::nvidia_streamline::embedded() { gpu_limit } else { 1 };
    let frame_generation_supported = frame_generation_limit > 1;
    let (tier, reason) = crimson_profiles::recommend(&hardware);
    let recommended_mode = tier.into();
    let saved = game.and_then(|g| g.crimson_launch_options);
    Ok(Status {
        frame_generation_available: runtime_ready && frame_generation_supported,
        frame_generation_supported,
        frame_generation_limit,
        custom_options_available,
        presets: Presets {
            low: configured(Tier::Low, saved, frame_generation_limit),
            medium: configured(Tier::Medium, saved, frame_generation_limit),
            high: configured(Tier::High, saved, frame_generation_limit),
        },
        hardware,
        requirements,
        last_good: None,
        executable,
        banner: game.and_then(installation_banner),
        missing_game_files,
        missing_runtime_files,
        recommended_mode,
        quality_identity,
        reason,
    })
}

pub fn validate_installation<'a>(stored: &Game, current: &'a Status) -> Result<&'a Path, String> {
    if !is_crimson(stored) {
        return Err("Select a Crimson game folder first.".into());
    }
    let executable = current
        .executable
        .as_deref()
        .ok_or("Crimson was not found in that folder.")?;
    if !current.missing_game_files.is_empty() {
        return Err(format!("Missing game files: {}", current.missing_game_files.join(", ")));
    }
    if let Some(requirement) = current.requirements.blockers.first() {
        return Err(requirement.message().into());
    }

    Ok(executable)
}

fn preset_options(console: CrimsonConsole, frame_generation: u8) -> CrimsonLaunchOptions {
    CrimsonLaunchOptions {
        console,
        series_x_output: CrimsonSeriesXOutput::Dynamic1440,
        frame_generation,
        mfg_unlocker: false,
        frame_rate_limit: 0,
        borderless: false,
        legacy_mouse: (), tuning: None,
        mouse_invert_y: false,
    }
}

pub(crate) fn tier_options(tier: Tier) -> CrimsonLaunchOptions {
    CrimsonLaunchOptions {
        frame_rate_limit: tier.render_limit(),
        series_x_output: if tier == Tier::Medium {
            CrimsonSeriesXOutput::Performance1080
        } else {
            CrimsonSeriesXOutput::Dynamic1440
        },
        ..preset_options(if tier == Tier::Low { CrimsonConsole::SeriesS } else { CrimsonConsole::SeriesX }, 1)
    }
}

/// Graphics presets remain automatic even when a player edits input or the HUD.
pub(crate) fn configured(tier: Tier, saved: Option<CrimsonLaunchOptions>, frame_generation_limit: u8) -> CrimsonLaunchOptions {
    let mut result = tier_options(tier);
    if let Some(saved) = saved && let Some(tuning) = saved.tuning {
        result.borderless = saved.borderless;
        result.mouse_invert_y = saved.mouse_invert_y;
        result.tuning = Some(tuning);
        if tier == Tier::High && let Some(high) = tuning.high_preset {
            result.console = high.console;
            result.frame_generation = high.frame_generation.clamp(1, frame_generation_limit.max(1));
        }
        if !tuning.auto_limit {
            result.frame_rate_limit = saved.frame_rate_limit;
        }
    }
    result
}

pub(crate) fn validate_options(options: CrimsonLaunchOptions, max_frames: u8) -> Result<(), String> {
    if options.mfg_unlocker {
        return Err("Select a standard NVIDIA frame generation multiplier.".into());
    }
    if !(1..=max_frames).contains(&options.frame_generation) {
        return Err("This NVIDIA frame generation multiplier is unavailable on this GPU.".into());
    }
    let t = options.tuning.unwrap_or_default();
    if t.high_preset.is_some_and(|high| !(1..=6).contains(&high.frame_generation)) {
        return Err("Select a standard NVIDIA frame generation multiplier.".into());
    }
    if t.hud > 2 || t.sharpen > 100 || t.shadow_lift > 100
        || !(10..=100).contains(&t.map_speed) || !(25..=300).contains(&t.mouse_speed) {
        return Err("Display or mouse setting out of range.".into());
    }
    if !matches!(options.frame_rate_limit, 0 | 30 | 40 | 60) {
        return Err("Choose a supported frame rate limit.".into());
    }
    Ok(())
}

/// Uses the same settings for the preview, game launch and cache preparation.
pub fn launch_game(stored: &Game, mode: Mode, options: CrimsonLaunchOptions, current: &Status) -> Result<Game, String> {
    let executable = validate_installation(stored, current)?;
    validate_options(options, current.frame_generation_limit)?;
    if options.frame_generation > 1 && !current.frame_generation_available {
        return Err("Frame generation is unavailable on this installation.".into());
    }

    let mut game = stored.clone();
    game.executable = executable.to_path_buf();
    game.launch_args.clear();
    game.working_dir = Some(game.install_dir.clone());
    let flag = |on| if on { "1".into() } else { "0".into() };
    let tuning = options.tuning.unwrap_or_default();
    let mut overrides = vec![
        (FRAME_GEN, options.frame_generation.to_string()),
        ("CRIMSON_HIGH_PRESET", flag(mode == Mode::High)),
        ("CRIMSON_WINDOWS_SCHEDULER", flag(current.hardware.cpu_name.as_deref().is_some_and(
            |name| name.split_ascii_whitespace().any(|word| word.eq_ignore_ascii_case("i9-13900K"))
        ))),
        ("CRIMSON_PORTABLE_CONSOLE", match options.console {
            CrimsonConsole::SeriesS => "series-s".into(),
            CrimsonConsole::SeriesX => "series-x".into(),
        }),
        ("CRIMSON_PORTABLE_DYNAMIC_SERIES_X", flag(options.series_x_output == CrimsonSeriesXOutput::Dynamic1440)),
        ("CRIMSON_PORTABLE_SERIES_X_1080P", flag(options.console == CrimsonConsole::SeriesX
            && options.series_x_output == CrimsonSeriesXOutput::Performance1080)),
        ("CRIMSON_BORDERLESS", flag(options.borderless)),
        ("CRIMSON_FRAME_RATE_LIMIT", options.frame_rate_limit.to_string()),
        ("CRIMSON_HUD", tuning.hud.to_string()),
        ("CRIMSON_SHARPEN", tuning.sharpen.to_string()),
        ("CRIMSON_SHADOW_LIFT", tuning.shadow_lift.to_string()),
        ("CRIMSON_VEHICLE_CENTER", flag(tuning.vehicle_center)),
        ("CRIMSON_MAP_SPEED", tuning.map_speed.to_string()),
        ("CRIMSON_MOUSE_SPEED", tuning.mouse_speed.to_string()),
        ("CRIMSON_MOUSE_INVERT_Y", flag(options.mouse_invert_y)),
        (GPU_PREFERENCE, "1".into()),
        (STREAMLINE_DIR, streamline_dir(&game.install_dir).to_string_lossy().into_owned()),
    ];
    if current.custom_options_available {
        // Pin the same device that supplied the recommendation on hybrid PCs.
        if let Some(name) = current.adapter_name() {
            overrides.push(("CRIMSON_ADAPTER", name));
        }
        overrides.push(("CRIMSON_GAME_DIR", game.install_dir.to_string_lossy().into_owned()));
        let root = data_root(&game).ok_or("Local AppData is unavailable.")?;
        overrides.push(("CRIMSON_DATA_DIR", root.to_string_lossy().into_owned()));
        game.save_dir = saves_dir(&game);
        if let Some(value) = portable_env(&game, "CRIMSON_CACHE_DIR") {
            overrides.push(("CRIMSON_CACHE_DIR", value));
        }
    }
    game.env.retain(|var| {
        !overrides.iter().any(|(key, _)| same_environment_key(&var.key, key))
    });
    game.env.extend(overrides.into_iter().map(|(key, value)| EnvVar { key: key.into(), value }));
    Ok(game)
}

fn installation_banner(game: &Game) -> Option<PathBuf> {
    let banner = game.install_dir.join(SPLASH);
    let resolved = fs::canonicalize(&banner).ok()?;
    (same_path(resolved.parent()?, &game.install_dir) && usable_file(&resolved)).then_some(banner)
}

fn usable_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|info| info.is_file() && info.len() > 0)
}

pub(crate) fn find_engine(folder: &Path) -> Option<PathBuf> {
    let path = folder.join(crimson_portable::ENGINE_NAME);
    usable_file(&path).then_some(path)
}

fn prepare_portable(folder: &Path) -> Result<PathBuf, String> {
    if !usable_file(&folder.join(TITLE)) {
        return Err("The Crimson game executable is missing from that folder.".into());
    }

    let canonical = folder.join(crimson_portable::ENGINE_NAME);
    if !canonical.exists() {
        crimson_portable::install_engine(&canonical)?;
    }
    if crimson_portable::planned_engine_hash(&canonical).is_none() {
        return Err("Crimson.exe is unrecognized. It was left untouched. Move it out of the game folder to use the bundled engine.".into());
    }
    Ok(canonical)
}

fn missing_files(folder: &Path, files: &'static [&'static str]) -> Vec<&'static str> {
    files
        .iter()
        .copied()
        .filter(|file| !usable_file(&folder.join(file)))
        .collect()
}

pub fn streamline_dir(folder: &Path) -> PathBuf {
    folder.join("crimson-nvidia-fg-runtime").join("Streamline")
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) if cfg!(windows) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn check_requirements(
    hardware: &Hardware,
    cpu_supported: bool,
    graphics_requirement: Option<HardwareRequirement>,
) -> HardwareRequirements {
    let mut blockers = Vec::new();
    if !cpu_supported {
        blockers.push(HardwareRequirement::Avx2);
    }
    blockers.extend(graphics_requirement);
    HardwareRequirements {
        blockers,
        low_vram: hardware.gpu.as_ref().is_some_and(|gpu| gpu.dedicated_bytes < VRAM_WARNING_BYTES),
        low_system_memory: (1..RAM_WARNING_BYTES).contains(&hardware.memory_bytes),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn supports_processor(game: Option<&Game>) -> bool {
    const CPU_OVERRIDE: &str = "CRIMSON_SKIP_CPU_CHECK";
    std::arch::is_x86_feature_detected!("avx2")
        || game
            .map_or_else(|| std::env::var(CPU_OVERRIDE).ok(), |game| portable_env(game, CPU_OVERRIDE))
            .as_deref()
            == Some("1")
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn supports_processor(_game: Option<&Game>) -> bool {
    true
}

fn detect_hardware() -> (Hardware, Option<HardwareRequirement>) {
    use sysinfo::{CpuRefreshKind, System};

    let (mut pc, missing) = crimson_profiles::detect();
    let mut system = System::new();
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    pc.cpu_name = system.cpus().first()
        .map(|cpu| cpu.brand().trim().to_owned()).filter(|name| !name.is_empty());
    (pc, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware(name: &str, vram: u64, width: u32, height: u32, refresh_hz: u32) -> Hardware {
        Hardware {
            gpu: Some(GraphicsAdapter {
                name: name.into(),
                dedicated_bytes: vram << 30,
                budget_bytes: Some((vram << 30) * 9 / 10),
                frame_generation_limit: frame_generation_limit(name),
                device_id: [0; 4],
                driver: None,
            }),
            cpu_name: None,
            logical_cores: 28,
            memory_bytes: 64 << 30,
            available_bytes: Some(32 << 30),
            commit_bytes: Some(40 << 30),
            display: Some(Display {
                width,
                height,
                refresh_hz: Some(refresh_hz),
            }),
        }
    }

    #[test]
    fn warns_about_low_memory_without_blocking_launch() {
        let mut pc = hardware("NVIDIA GeForce RTX 5060", 8, 1920, 1080, 60);
        pc.gpu.as_mut().unwrap().dedicated_bytes = 7800 << 20;
        pc.memory_bytes = 32500 << 20;
        let result = check_requirements(&pc, true, None);
        assert!(!result.low_vram);
        assert!(!result.low_system_memory);
        assert!(result.blockers.is_empty());

        pc.gpu.as_mut().unwrap().dedicated_bytes = 6 << 30;
        pc.memory_bytes = 16 << 30;
        let result = check_requirements(&pc, true, None);
        assert!(result.low_vram);
        assert!(result.low_system_memory);
        assert!(result.blockers.is_empty());
    }

    #[test]
    fn distinguishes_an_inconclusive_probe_from_missing_hardware_features() {
        let mut pc = hardware("NVIDIA GeForce RTX 3060", 12, 1920, 1080, 60);
        pc.gpu = None;
        pc.memory_bytes = 0;
        let unknown = check_requirements(&pc, true, None);
        assert!(unknown.blockers.is_empty());
        assert!(!unknown.low_vram);
        assert!(!unknown.low_system_memory);

        let unsupported = check_requirements(&pc, false, Some(HardwareRequirement::MeshShaders));
        assert_eq!(unsupported.blockers, [HardwareRequirement::Avx2, HardwareRequirement::MeshShaders]);
    }

    #[test]
    fn old_mouse_preference_is_absorbed_and_new_controls_survive_tier_changes() {
        let mut v = serde_json::to_value(tier_options(Tier::Low)).unwrap();
        v["mouseLook"] = false.into();
        let mut options: CrimsonLaunchOptions = serde_json::from_value(v).unwrap();
        assert!(serde_json::to_value(options).unwrap().get("mouseLook").is_none());
        let mut t = crimsonrun_core::model::ClientTuning { hud: 2, ..Default::default() };
        options.tuning = Some(t);
        let high = configured(Tier::High, Some(options), 6);
        assert_eq!(high.tuning, Some(t));
        assert_eq!(high.frame_rate_limit, 60);
        t.auto_limit = false;
        options.tuning = Some(t);
        assert_eq!(configured(Tier::Medium, Some(options), 6).frame_rate_limit, 30);
        options.tuning.as_mut().unwrap().map_speed = 9;
        assert!(validate_options(options, 1).is_err());
    }

    #[test]
    fn three_first_run_plans_need_no_optional_runtime() {
        for tier in [Tier::Low, Tier::Medium, Tier::High] {
            let options = tier_options(tier);
            assert_eq!(options.frame_rate_limit, tier.render_limit());
            assert_eq!(options.frame_generation, 1);
            assert!(!options.mfg_unlocker);
            assert!(validate_options(options, 1).is_ok());
        }
        assert_eq!(tier_options(Tier::Low).console, CrimsonConsole::SeriesS);
        assert_eq!(tier_options(Tier::Medium).series_x_output, CrimsonSeriesXOutput::Performance1080);
        assert_eq!(tier_options(Tier::High).series_x_output, CrimsonSeriesXOutput::Dynamic1440);
    }

    #[test]
    fn high_preset_remembers_its_console_and_multiplier_without_changing_other_presets() {
        use crimsonrun_core::model::{ClientTuning, HighPreset};
        let mut saved = tier_options(Tier::Medium);
        for console in [CrimsonConsole::SeriesS, CrimsonConsole::SeriesX] {
            for frame_generation in 1..=6 {
                saved.tuning = Some(ClientTuning { high_preset: Some(HighPreset { console, frame_generation }), ..Default::default() });
                let high = configured(Tier::High, Some(saved), 6);
                assert_eq!(configured(Tier::High, Some(saved), 2).frame_generation, frame_generation.min(2));
                assert_eq!((high.console, high.frame_generation, high.frame_rate_limit), (console, frame_generation, 60));
                for tier in [Tier::Low, Tier::Medium] {
                    let profile = configured(tier, Some(saved), 6);
                    assert_eq!(profile.console, tier_options(tier).console);
                    assert_eq!(profile.frame_generation, 1);
                }
            }
        }
    }

    #[test]
    fn validation_rejects_incompatible_generation_and_limits() {
        let mut options = preset_options(CrimsonConsole::SeriesS, 1);
        options.frame_rate_limit = 30;
        options.borderless = true;
        assert!(validate_options(options, 1).is_ok());

        options.frame_generation = 3;
        assert!(validate_options(options, 2).is_err());
        assert!(validate_options(options, 6).is_ok());
        options.console = CrimsonConsole::SeriesX;
        for multiplier in 2..=6 {
            options.frame_generation = multiplier;
            assert!(validate_options(options, 6).is_ok());
            assert_eq!(validate_options(options, 2).is_ok(), multiplier == 2);
        }
        options.frame_generation = 1;
        options.frame_rate_limit = 25;
        assert!(validate_options(options, 6).is_err());
    }

    #[test]
    fn frame_generation_recommendation_uses_hardware_capability() {
        assert_eq!(frame_generation_limit("NVIDIA RTX 5000 Ada Generation"), 1);
        assert_eq!(frame_generation_limit("NVIDIA GeForce RTX 4090"), 2);
        assert_eq!(frame_generation_limit("NVIDIA GeForce RTX 5060 Laptop GPU"), 6);
    }

    #[test]
    fn rejects_obsolete_unlocker_even_on_a_card_with_native_multi_frame_support() {
        let mut options = preset_options(CrimsonConsole::SeriesS, 4);
        assert!(validate_options(options, 6).is_ok());
        options.mfg_unlocker = true;
        assert!(validate_options(options, 6).is_err());
    }

    #[test]
    fn explicit_cache_selection_overrides_the_automatic_recommendation() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        let executable = temp.path().join(crimson_portable::ENGINE_NAME);
        fs::write(&executable, b"engine fixture").unwrap();
        let mut game = library.add(NewGame {
            name: "Fixture".into(),
            install_dir: temp.path().to_path_buf(),
            executable,
            launch_args: String::new(),
        }).unwrap();
        let mut status = status(None).unwrap();
        status.frame_generation_limit = 2;
        for old in ["smooth", "native"] {
            let request: ModeRequest = serde_json::from_value(serde_json::json!(old)).unwrap();
            assert!(request.preset().is_none());
        }
        for (request, tier) in [
            (ModeRequest::Low, Tier::Low), (ModeRequest::Medium, Tier::Medium), (ModeRequest::High, Tier::High),
        ] {
            let expected = (tier.into(), tier_options(tier));
            status.recommended_mode = tier.into();
            assert_eq!(status.launch_plan(&game, None).unwrap(), expected);
            assert_eq!(status.prewarm_plan(&game, Some(request)).unwrap(), expected);
        }
        let mut custom = status.presets.high;
        custom.series_x_output = CrimsonSeriesXOutput::Original;
        custom.frame_rate_limit = 30;
        game.crimson_launch_options = Some(custom);
        assert_eq!(status.launch_plan(&game, Some(ModeRequest::Custom)).unwrap().1, custom);
    }

    #[cfg(windows)]
    #[test]
    fn prewarm_accepts_a_saved_mfg_preset_without_a_presentation_runtime() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join(crimson_portable::ENGINE_NAME);
        fs::write(&executable, b"engine fixture").unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        let mut game = library.add(NewGame {
            name: "Fixture".into(), install_dir: temp.path().to_owned(),
            executable: executable.clone(), launch_args: String::new(),
        }).unwrap();
        let saved = CrimsonLaunchOptions {
            mfg_unlocker: true, frame_rate_limit: 30, ..preset_options(CrimsonConsole::SeriesS, 4)
        };
        game.crimson_launch_options = Some(saved);
        let mut current = status(None).unwrap();
        current.executable = Some(executable);
        current.requirements.blockers.clear();
        current.frame_generation_available = false;
        current.frame_generation_limit = 1;
        let custom = Some(ModeRequest::Custom);
        assert!(current.launch_plan(&game, custom).is_err());
        let (mode, offline) = current.prewarm_plan(&game, custom).unwrap();
        assert_eq!(mode, Mode::Custom);
        assert_eq!(offline, CrimsonLaunchOptions { frame_generation: 1, mfg_unlocker: false, ..saved });
        current.hardware.cpu_name = Some("13th Gen Intel(R) Core(TM) i9-13900K".into());
        let prepared = launch_game(&game, mode, offline, &current).unwrap();
        assert_eq!(portable_env(&prepared, "CRIMSON_WINDOWS_SCHEDULER").as_deref(), Some("1"));
        assert_eq!(portable_env(&prepared, FRAME_GEN).as_deref(), Some("1"));
        assert_eq!(game.crimson_launch_options, Some(saved));
        current.frame_generation_limit = 6;
        assert!(current.launch_plan(&game, custom).is_err());
    }

    #[cfg(all(windows, crimson_embedded_engine))]
    #[test]
    fn importing_the_same_folder_preserves_its_library_entry() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        fs::write(temp.path().join(TITLE), b"title fixture").unwrap();
        let first = import(&mut library, temp.path()).unwrap();
        let second = import(&mut library, &temp.path().join(".")).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(library.games().len(), 1);
    }

    #[cfg(all(windows, crimson_embedded_engine))]
    #[test]
    fn imports_a_game_without_writing_a_second_bindings_file() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        let game_dir = temp.path().join("game");
        fs::create_dir(&game_dir).unwrap();
        let launcher = game_dir.join("CrimsonRun.exe");
        fs::write(&launcher, b"launcher fixture").unwrap();

        assert!(import(&mut library, &game_dir).is_err());
        assert_eq!(fs::read_dir(&game_dir).unwrap().count(), 1);
        fs::write(game_dir.join(TITLE), b"title fixture").unwrap();

        let game = import(&mut library, &game_dir).unwrap();
        let executable = game_dir.join(ENGINES[0]);
        assert_eq!(game.executable, executable);
        assert!(crimson_portable::is_bundled_engine(&executable));
        let bindings = game_dir.join("bindings.ini");
        assert!(!bindings.exists());
        let status = status(Some(&game)).unwrap();
        assert_eq!(status.executable.as_deref(), Some(game.executable.as_path()));
        assert!(!bindings.exists());
        assert!(crimson_portable::planned_keyboard_profile(&executable));
    }

    #[cfg(windows)]
    #[test]
    fn managed_save_location_does_not_depend_on_other_engines() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("local");
        let install = dir.path().join("game");
        let old = local.join("VIctory/data/7952987A/saves");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("Crimson.exe"), "fixture").unwrap();
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("slot"), "first").unwrap();
        fs::write(install.join("MicrosoftGame.config"), "<TitleId>7952987A</TitleId>").unwrap();
        let mut library = Library::open(dir.path().join("library.json")).unwrap();
        let mut g = library.add(NewGame {
            name: "test".into(), install_dir: install.clone(), executable: install.join("Crimson.exe"),
            launch_args: String::new(),
        }).unwrap();
        g.env.push(EnvVar {key: "LOCALAPPDATA".into(), value: local.to_string_lossy().into_owned()});
        g.env.push(EnvVar {key: "CRIMSON_DATA_DIR".into(), value: String::new()});
        let target = local.join("crimson/data/7952987A/saves");
        assert_eq!(saves_dir(&g).unwrap(), target);
        ensure_save_folder(&g, &target).unwrap();
        assert!(!target.join("slot").exists());
        fs::remove_dir(&target).unwrap();
        g.save_dir = Some(old.clone());
        ensure_save_folder(&g, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("slot")).unwrap(), "first");
        fs::write(target.join("slot"), "new").unwrap();
        ensure_save_folder(&g, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("slot")).unwrap(), "new");
        assert_eq!(fs::read_to_string(old.join("slot")).unwrap(), "first");
        g.env.last_mut().unwrap().value = "isolated".into();
        let other = saves_dir(&g).unwrap();
        assert_eq!(other, install.join("isolated/7952987A/saves"));
        ensure_save_folder(&g, &other).unwrap();
        assert!(!other.join("slot").exists());
        for name in ["SettingsProfileSettings", "Player", "SARC0015"] {
            let v = other.join(format!("u/game/{name}~test/v1"));
            fs::create_dir_all(&v).unwrap();
            for file in ["0","1","manifest"] {
                fs::write(v.join(file), "blob").unwrap();
            }
        }
        assert_eq!(story_slots(&other).unwrap(), 1);
        assert_eq!(story_slots(&target).unwrap(), 0);
    }

    /// Read-only input. The destination must be a fresh directory in a test workspace.
    #[test]
    #[ignore = "requires a story slot produced by an isolated game run"]
    fn story_backup_round_trip() {
        use crimsonrun_core::saves::{self, BackupReason};
        let source = PathBuf::from(std::env::var_os("CRIMSON_SAVE_FIXTURE").unwrap());
        let fresh = PathBuf::from(std::env::var_os("CRIMSON_RESTORE_FIXTURE").unwrap());
        assert!(story_slots(&source).unwrap() > 0);
        assert!(fresh.is_absolute() && !fresh.exists());
        fs::create_dir(&fresh).unwrap();
        let backup_root = fresh.join("backups");
        let dest = fresh.join("crimson/data/7952987A/saves");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("before"), b"previous").unwrap();
        let record = saves::backup(&source, &backup_root, BackupReason::AfterSession).unwrap().unwrap();
        let before = saves::restore(&backup_root, &record.id, &dest).unwrap().unwrap();
        assert_eq!(before.reason, BackupReason::BeforeRestore);
        assert!(!dest.join("before").exists());
        assert_eq!(story_slots(&source).unwrap(), story_slots(&dest).unwrap());
        let verified = saves::backup(&dest, &backup_root, BackupReason::Manual).unwrap().unwrap();
        assert_eq!(verified.fingerprint, record.fingerprint);
        println!("Verified {} files, {} bytes", verified.files, verified.bytes);
    }

    #[cfg(windows)]
    #[test]
    fn refuses_an_unknown_canonical_without_touching_it() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(TITLE), b"title").unwrap();
        let path = dir.path().join(ENGINES[0]);
        fs::write(&path, b"unknown").unwrap();
        assert!(prepare_portable(dir.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), b"unknown");
    }

    #[cfg(all(windows, crimson_embedded_engine))]
    #[test]
    fn ignores_older_executors_and_preserves_custom_bindings() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        let engine = temp.path().join(ENGINES[1]);
        let bindings = temp.path().join("bindings.ini");
        fs::write(temp.path().join(TITLE), b"title fixture").unwrap();
        fs::write(&engine, b"custom executor").unwrap();
        fs::write(&bindings, b"custom bindings").unwrap();

        let game = import(&mut library, temp.path()).unwrap();
        assert_eq!(game.executable, temp.path().join(ENGINES[0]));
        assert!(crimson_portable::is_bundled_engine(&game.executable));
        assert_eq!(fs::read(engine).unwrap(), b"custom executor");
        assert_eq!(fs::read(bindings).unwrap(), b"custom bindings");
    }
}
