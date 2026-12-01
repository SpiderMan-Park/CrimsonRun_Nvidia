//! The launch contract for the adjacent Crimson portable executable.

use std::fs;
use std::path::{Path, PathBuf};

use crimsonrun_core::library::Library;
use crimsonrun_core::model::{
    EnvVar, Game, NewGame, CrimsonConsole, CrimsonLaunchOptions, CrimsonSeriesXOutput,
};
use serde::{Deserialize, Serialize};

use crate::crimson_portable;

const ENGINES: &[&str] = crimson_portable::ENGINE_NAMES;
const OLD_APPDATA: &str = "victory-scarlett";
const OLD_CACHE_APPDATA: &str = "victory-scarlett-optimized";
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
    Smooth,
    Native,
    Custom,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModeRequest {
    #[default]
    Auto,
    Smooth,
    Native,
    Custom,
}

impl ModeRequest {
    pub fn preset(self) -> Option<Mode> {
        match self {
            Self::Auto => None,
            Self::Smooth => Some(Mode::Smooth),
            Self::Native => Some(Mode::Native),
            Self::Custom => Some(Mode::Custom),
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Reason {
    SmallerVram,
    Smoothness,
    StableQuality,
    UnsupportedGpu,
    NoGpu,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphicsAdapter {
    name: String,
    dedicated_bytes: u64,
    frame_generation_limit: u8,
    #[serde(skip)]
    device_id: [u32; 4],
    #[serde(skip)]
    driver: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QualityIdentity {
    pub engine: String,
    pub device_id: [u32; 4],
    pub driver: i64,
    pub output: [u32; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    gpu: Option<GraphicsAdapter>,
    cpu_name: Option<String>,
    logical_cores: usize,
    memory_bytes: u64,
    display: Option<Display>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum HardwareRequirement {
    Avx2,
    Direct3d12,
    ShaderModel66,
    MeshShaders,
}

impl HardwareRequirement {
    fn message(self) -> &'static str {
        match self {
            Self::Avx2 => "The CPU does not support AVX2.",
            Self::Direct3d12 => "No graphics adapter supports Direct3D 12 feature level 12_0.",
            Self::ShaderModel66 => "The graphics adapter does not support Shader Model 6.6.",
            Self::MeshShaders => "The graphics adapter does not support mesh shaders.",
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HardwareRequirements {
    blockers: Vec<HardwareRequirement>,
    low_vram: bool,
    low_system_memory: bool,
}

#[derive(Default)]
struct GraphicsProbe {
    adapter: Option<GraphicsAdapter>,
    missing_requirement: Option<HardwareRequirement>,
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
    pub smooth_options: CrimsonLaunchOptions,
    pub quality_options: CrimsonLaunchOptions,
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

pub fn uses_automatic_preset(game: &Game) -> bool {
    is_crimson(game)
        && game.active_profile.is_none()
        && game.launch_args.trim().is_empty()
        && !game.env.iter().any(|var| {
            [FRAME_GEN, GPU_PREFERENCE, STREAMLINE_DIR]
                .iter()
                .any(|key| same_environment_key(&var.key, key))
        })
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
        self.last_good = runs.last_good(game_id, &machine, self.frame_generation_supported);
        if self.custom_options_available
            && self.hardware.gpu.as_ref().is_some_and(|gpu| gpu.dedicated_bytes >= 16 << 30)
            && self.hardware.memory_bytes >= RAM_WARNING_BYTES
            && self.hardware.logical_cores >= 12
            && self.hardware.display.as_ref().is_some_and(|display| display.height.min(display.width) >= 1440)
            && self.quality_identity.as_ref().is_some_and(|identity| {
                runs.stable_quality(game_id, &machine, identity, self.quality_options)
            })
        {
            self.recommended_mode = Mode::Native;
            self.reason = Reason::StableQuality;
        }
    }

    pub(crate) fn launch_plan(
        &self, game: &Game, requested: Option<ModeRequest>, bundled: bool,
    ) -> Result<(Mode, CrimsonLaunchOptions), String> {
        let mode = requested.and_then(ModeRequest::preset).unwrap_or(self.recommended_mode);
        if mode == Mode::Custom && !bundled {
            return Err("Custom configurations require the Crimson bundled with this launcher.".into());
        }
        let options = self.options_for(game, mode)?;
        if !bundled && mode == Mode::Smooth && options.frame_generation == 1 {
            return Ok((Mode::Native, self.quality_options));
        }
        Ok((mode, options))
    }

    fn options_for(&self, game: &Game, mode: Mode) -> Result<CrimsonLaunchOptions, String> {
        let options = match mode {
            Mode::Smooth => self.smooth_options,
            Mode::Native => self.quality_options,
            Mode::Custom => game.crimson_launch_options
                .ok_or("Save a custom launch configuration first.")?,
        };
        validate_options(options, self.frame_generation_limit)?;
        Ok(options)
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

fn installed_directory(primary: PathBuf, earlier: impl IntoIterator<Item = PathBuf>) -> PathBuf {
    if primary.is_dir() {
        return primary;
    }
    earlier.into_iter().find(|path| path.is_dir()).unwrap_or(primary)
}

pub(crate) fn cache_dir(game: &Game) -> Option<PathBuf> {
    portable_env(game, "CRIMSON_CACHE_DIR")
        .filter(|path| !path.is_empty())
        .map(|path| game.install_dir.join(path))
        .or_else(|| {
            let local = PathBuf::from(portable_env(game, "LOCALAPPDATA")?);
            Some(installed_directory(
                local.join("crimson").join("cache"),
                [local.join(OLD_CACHE_APPDATA).join("cache"), local.join(OLD_APPDATA).join("cache")],
            ))
        })
}

pub fn saves_dir(game: &Game) -> Option<PathBuf> {
    if !is_crimson(game) {
        return None;
    }
    let xml = fs::read_to_string(game.install_dir.join("MicrosoftGame.config")).ok()?;
    let id = xml.split_once("<TitleId>")?.1.split_once("</TitleId>")?.0.trim();
    let id = u32::from_str_radix(id, 16).ok().filter(|&id| id != 0)?;
    let local = PathBuf::from(portable_env(game, "LOCALAPPDATA")?.as_str());
    let data = portable_env(game, "CRIMSON_DATA_DIR")
        .filter(|path| !path.is_empty())
        .map(|path| game.install_dir.join(path))
        .unwrap_or_else(|| {
            installed_directory(
                local.join("crimson").join("data"),
                [local.join(OLD_APPDATA).join("data"), local.join("VIctory").join("data")],
            )
        });
    let saves = data.join(format!("{id:08X}")).join("saves");
    saves.is_dir().then_some(saves)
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

fn register_saves(library: &mut Library, game: Game) -> Result<Game, String> {
    if game.save_dir.is_none()
        && let Some(dir) = saves_dir(&game)
    {
        return library
            .update(&game.id, |game| game.save_dir = Some(dir))
            .map_err(|error| error.to_string());
    }
    Ok(game)
}

pub fn status(game: Option<&Game>) -> Result<Status, String> {
    let game = game.filter(|game| is_crimson(game));
    let executable = match game {
        Some(game) if usable_file(&game.install_dir.join(TITLE)) => {
            Some(prepare_portable(&game.install_dir)?)
        }
        Some(game) if usable_file(&game.executable) => Some(game.executable.clone()),
        _ => None,
    };
    let graphics = graphics_adapter();
    let hardware = detect_hardware(graphics.adapter);
    let requirements = check_requirements(&hardware, supports_processor(game), graphics.missing_requirement);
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
    let frame_generation_limit = hardware.gpu.as_ref().map_or(1, |gpu| gpu.frame_generation_limit);
    let frame_generation_supported = frame_generation_limit > 1;
    let (recommended_mode, reason) = recommend(&hardware, custom_options_available);
    Ok(Status {
        frame_generation_available: runtime_ready && frame_generation_supported,
        frame_generation_supported,
        frame_generation_limit,
        custom_options_available,
        smooth_options: if !custom_options_available && !frame_generation_supported {
            preset_options(CrimsonConsole::SeriesX, 1)
        } else {
            preset_options(CrimsonConsole::SeriesS, frame_generation_limit.min(2))
        },
        quality_options: preset_options(CrimsonConsole::SeriesX, 1),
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
        frame_rate_limit: 0,
        borderless: false,
        mouse_look: true,
        mouse_invert_y: false,
    }
}

pub(crate) fn validate_options(options: CrimsonLaunchOptions, max_frames: u8) -> Result<(), String> {
    if !(1..=max_frames).contains(&options.frame_generation) {
        return Err("This NVIDIA frame generation multiplier is unavailable on this GPU.".into());
    }
    if options.console == CrimsonConsole::SeriesX && options.frame_generation > 1 {
        return Err("NVIDIA frame generation requires Series S in Crimson.".into());
    }
    if !matches!(options.frame_rate_limit, 0 | 30 | 40 | 60) {
        return Err("Choose a supported frame rate limit.".into());
    }
    Ok(())
}

/// Uses the same settings for the preview, game launch and cache preparation.
pub fn launch_game(stored: &Game, options: CrimsonLaunchOptions, current: &Status) -> Result<Game, String> {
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
    let overrides = [
        (FRAME_GEN, options.frame_generation.to_string()),
        ("CRIMSON_PORTABLE_CONSOLE", match options.console {
            CrimsonConsole::SeriesS => "series-s".into(),
            CrimsonConsole::SeriesX => "series-x".into(),
        }),
        ("CRIMSON_PORTABLE_DYNAMIC_SERIES_X", flag(options.series_x_output == CrimsonSeriesXOutput::Dynamic1440)),
        ("CRIMSON_BORDERLESS", flag(options.borderless)),
        ("CRIMSON_FRAME_RATE_LIMIT", options.frame_rate_limit.to_string()),
        ("CRIMSON_MOUSE_LOOK", flag(options.mouse_look)),
        ("CRIMSON_MOUSE_INVERT_Y", flag(options.mouse_invert_y)),
        (GPU_PREFERENCE, "1".into()),
        (STREAMLINE_DIR, streamline_dir(&game.install_dir).to_string_lossy().into_owned()),
    ];
    game.env.retain(|var| {
        !overrides.iter().any(|(key, _)| same_environment_key(&var.key, key))
    });
    if crimson_portable::uses_legacy_name(executable) {
        for var in &mut game.env {
            if let Some(old) = prior_environment_key(var.key.trim()) {
                var.key = old;
            }
        }
        game.env.extend(overrides.into_iter().map(|(key, value)| EnvVar {
            key: prior_environment_key(key).unwrap_or_else(|| key.to_owned()), value,
        }));
    } else {
        game.env.extend(overrides.into_iter().map(|(key, value)| EnvVar { key: key.into(), value }));
    }
    Ok(game)
}

fn recommend(hardware: &Hardware, custom_options_available: bool) -> (Mode, Reason) {
    let Some(gpu) = &hardware.gpu else {
        let mode = if custom_options_available { Mode::Smooth } else { Mode::Native };
        return (mode, Reason::NoGpu);
    };
    if gpu.frame_generation_limit == 1 {
        let mode = if custom_options_available { Mode::Smooth } else { Mode::Native };
        return (mode, Reason::UnsupportedGpu);
    }
    if gpu.dedicated_bytes < 12 << 30 {
        return (Mode::Smooth, Reason::SmallerVram);
    }
    (Mode::Smooth, Reason::Smoothness)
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
    ENGINES
        .iter()
        .map(|name| folder.join(name))
        .find(|path| usable_file(path))
}

fn prepare_portable(folder: &Path) -> Result<PathBuf, String> {
    if !usable_file(&folder.join(TITLE)) {
        return Err("The Crimson game executable is missing from that folder.".into());
    }

    let canonical = folder.join(crimson_portable::ENGINE_NAME);
    let executable = if usable_file(&canonical) {
        canonical
    } else if let Some(existing) = find_engine(folder)
        && (!crimson_portable::has_embedded_engine() || !crimson_portable::is_bundled_legacy_engine(&existing))
    {
        existing
    } else {
        crimson_portable::install_engine(&canonical)?;
        if !usable_file(&canonical) {
            return Err("Crimson was not found in that folder.".into());
        }
        canonical
    };
    crimson_portable::ensure_bindings(folder)?;
    Ok(executable)
}

fn missing_files(folder: &Path, files: &'static [&'static str]) -> Vec<&'static str> {
    files
        .iter()
        .copied()
        .filter(|file| !usable_file(&folder.join(file)))
        .collect()
}

pub fn streamline_dir(folder: &Path) -> PathBuf {
    let current = folder.join("crimson-nvidia-fg-runtime").join("Streamline");
    let previous = folder.join("victory-nvidia-fg-runtime").join("Streamline");
    if !crate::nvidia_streamline::missing(&current).is_empty() && crate::nvidia_streamline::missing(&previous).is_empty() {
        previous
    } else {
        current
    }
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

fn detect_hardware(gpu: Option<GraphicsAdapter>) -> Hardware {
    use sysinfo::{CpuRefreshKind, System};

    let mut system = System::new();
    system.refresh_memory();
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    Hardware {
        gpu,
        cpu_name: system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_owned())
            .filter(|name| !name.is_empty()),
        logical_cores: system.cpus().len(),
        memory_bytes: system.total_memory(),
        display: current_display(),
    }
}

#[cfg(windows)]
fn current_display() -> Option<Display> {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    use windows::core::PCWSTR;

    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: DEVMODEW is sized and writable. A null device selects the current display.
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }
        .as_bool()
        .then_some(Display {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            refresh_hz: (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency),
        })
}

#[cfg(not(windows))]
fn current_display() -> Option<Display> {
    None
}

#[cfg(windows)]
fn graphics_adapter() -> GraphicsProbe {
    use windows::core::Interface;
    use windows::Win32::Graphics::{
        Direct3D::D3D_FEATURE_LEVEL_12_0,
        Direct3D12::{D3D12CreateDevice, ID3D12Device},
        Dxgi::{
            CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS,
            DXGI_ERROR_NOT_FOUND, DXGI_ERROR_UNSUPPORTED, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
        },
    };

    let mut complete = true;
    // SAFETY: all interfaces come from DXGI, and D3D12 receives a valid device out pointer.
    // Match the engine's high-performance D3D12 adapter selection, including on hybrid laptops.
    unsafe {
        let factory: IDXGIFactory6 = match CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) {
            Ok(factory) => factory,
            Err(_) => return GraphicsProbe::default(),
        };
        for index in 0.. {
            let adapter: IDXGIAdapter1 = match factory.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => {
                    return GraphicsProbe {
                        adapter: None,
                        missing_requirement: complete.then_some(HardwareRequirement::Direct3d12),
                    };
                }
                Err(_) => return GraphicsProbe::default(),
            };
            let Ok(desc) = adapter.GetDesc1() else {
                complete = false;
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            if let Err(error) = D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                complete &= error.code() == DXGI_ERROR_UNSUPPORTED;
                continue;
            }
            let Some(device) = device else {
                complete = false;
                continue;
            };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .trim()
                .to_owned();
            return GraphicsProbe {
                adapter: Some(GraphicsAdapter {
                    frame_generation_limit: if desc.VendorId == 0x10de { frame_generation_limit(&name) } else { 1 },
                    name,
                    dedicated_bytes: desc.DedicatedVideoMemory as u64,
                    device_id: [desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision],
                    driver: if complete {
                        adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok().filter(|version| *version != 0)
                    } else {
                        None
                    },
                }),
                // If an earlier adapter could not be tested, it might actually be selected.
                missing_requirement: if complete { graphics_requirement(&device) } else { None },
            };
        }
    }
    GraphicsProbe::default()
}

#[cfg(windows)]
fn graphics_requirement(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> Option<HardwareRequirement> {
    use windows::Win32::Foundation::E_INVALIDARG;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_DATA_D3D12_OPTIONS7, D3D12_FEATURE_DATA_SHADER_MODEL,
        D3D12_FEATURE_SHADER_MODEL, D3D12_MESH_SHADER_TIER_NOT_SUPPORTED, D3D_SHADER_MODEL_6_6,
    };

    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
    // SAFETY: the query receives the writable structure of its documented size.
    let result = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, (&raw mut model).cast(), size_of_val(&model) as u32)
    };
    let missing_shader_model = match result {
        Ok(()) => model.HighestShaderModel.0 < D3D_SHADER_MODEL_6_6.0,
        // An older D3D12 runtime returns E_INVALIDARG for a shader model it does not know.
        Err(error) => error.code() == E_INVALIDARG,
    };
    if missing_shader_model {
        return Some(HardwareRequirement::ShaderModel66);
    }

    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    // SAFETY: the query receives the writable structure of its documented size.
    let result = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS7, (&raw mut options).cast(), size_of_val(&options) as u32)
    };
    let missing_mesh_shaders = match result {
        Ok(()) => options.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED,
        Err(error) => error.code() == E_INVALIDARG,
    };
    missing_mesh_shaders.then_some(HardwareRequirement::MeshShaders)
}

#[cfg(not(windows))]
fn graphics_adapter() -> GraphicsProbe {
    GraphicsProbe::default()
}

#[cfg(any(windows, test))]
fn frame_generation_limit(name: &str) -> u8 {
    let upper = name.to_ascii_uppercase();
    let Some(model) = upper
        .strip_prefix("NVIDIA GEFORCE RTX ")
        .or_else(|| upper.strip_prefix("GEFORCE RTX "))
        .and_then(|model| model.split_whitespace().next())
    else {
        return 1;
    };
    match model.parse::<u16>() {
        Ok(4000..=4999) => 2,
        Ok(5000..=5999) => 6,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware(name: &str, vram: u64, width: u32, height: u32, refresh_hz: u32) -> Hardware {
        Hardware {
            gpu: Some(GraphicsAdapter {
                name: name.into(),
                dedicated_bytes: vram << 30,
                frame_generation_limit: frame_generation_limit(name),
                device_id: [0; 4],
                driver: None,
            }),
            cpu_name: None,
            logical_cores: 28,
            memory_bytes: 64 << 30,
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
    fn recommends_smoothness_for_8gb_and_high_refresh() {
        assert_eq!(
            recommend(&hardware("NVIDIA GeForce RTX 5060", 8, 1920, 1080, 60), true),
            (Mode::Smooth, Reason::SmallerVram)
        );
        assert_eq!(
            recommend(&hardware("NVIDIA GeForce RTX 4090", 24, 3840, 2160, 120), true),
            (Mode::Smooth, Reason::Smoothness)
        );
    }

    #[test]
    fn a_large_gpu_and_60hz_display_alone_do_not_promote_the_quality_preset() {
        assert_eq!(
            recommend(&hardware("NVIDIA GeForce RTX 4090", 24, 3840, 2160, 60), true),
            (Mode::Smooth, Reason::Smoothness)
        );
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
        assert!(validate_options(options, 6).is_err());
        options.frame_generation = 1;
        options.frame_rate_limit = 25;
        assert!(validate_options(options, 6).is_err());
    }

    #[test]
    fn frame_generation_recommendation_uses_hardware_capability() {
        assert_eq!(
            recommend(&hardware("NVIDIA GeForce RTX 3090", 24, 2560, 1440, 144), true),
            (Mode::Smooth, Reason::UnsupportedGpu)
        );
        assert_eq!(
            recommend(&hardware("NVIDIA GeForce RTX 5060 Laptop GPU", 8, 1920, 1080, 144), true),
            (Mode::Smooth, Reason::SmallerVram)
        );
        assert_eq!(frame_generation_limit("NVIDIA RTX 5000 Ada Generation"), 1);
        assert_eq!(frame_generation_limit("NVIDIA GeForce RTX 4090"), 2);
        assert_eq!(frame_generation_limit("NVIDIA GeForce RTX 5060 Laptop GPU"), 6);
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
        status.recommended_mode = Mode::Smooth;
        status.frame_generation_limit = 2;
        status.smooth_options = preset_options(CrimsonConsole::SeriesS, 2);
        assert_eq!(status.launch_plan(&game, None, true).unwrap().1.console, CrimsonConsole::SeriesS);
        assert_eq!(status.launch_plan(&game, Some(ModeRequest::Native), true).unwrap().1, status.quality_options);

        let mut custom = status.quality_options;
        custom.series_x_output = CrimsonSeriesXOutput::Original;
        custom.frame_rate_limit = 30;
        game.crimson_launch_options = Some(custom);
        assert_eq!(status.launch_plan(&game, Some(ModeRequest::Custom), true).unwrap().1, custom);
    }

    #[cfg(windows)]
    #[test]
    fn importing_the_same_folder_preserves_its_library_entry() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        fs::write(temp.path().join(TITLE), b"title fixture").unwrap();
        fs::write(temp.path().join(ENGINES[0]), b"engine fixture").unwrap();
        let first = import(&mut library, temp.path()).unwrap();
        let second = import(&mut library, &temp.path().join(".")).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(library.games().len(), 1);
    }

    #[cfg(all(windows, crimson_embedded_engine))]
    #[test]
    fn imports_a_game_with_only_the_launcher_and_restores_missing_bindings() {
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
        let expected = include_bytes!("../assets/crimson-portable/bindings.ini");
        assert_eq!(&fs::read(&bindings).unwrap(), expected);
        fs::remove_file(&bindings).unwrap();
        let status = status(Some(&game)).unwrap();
        assert_eq!(status.executable.as_deref(), Some(game.executable.as_path()));
        assert_eq!(&fs::read(&bindings).unwrap(), expected);
    }

    #[cfg(windows)]
    #[test]
    fn uses_an_existing_executor_and_custom_bindings() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("library.json")).unwrap();
        let engine = temp.path().join(ENGINES[1]);
        let bindings = temp.path().join("bindings.ini");
        fs::write(temp.path().join(TITLE), b"title fixture").unwrap();
        fs::write(&engine, b"custom executor").unwrap();
        fs::write(&bindings, b"custom bindings").unwrap();

        let game = import(&mut library, temp.path()).unwrap();
        assert_eq!(game.executable, engine);
        assert!(!temp.path().join(ENGINES[0]).exists());
        assert_eq!(fs::read(engine).unwrap(), b"custom executor");
        assert_eq!(fs::read(bindings).unwrap(), b"custom bindings");
    }
}
