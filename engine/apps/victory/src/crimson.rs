//! Local-only bridge from CrimsonRun to the integrated D3D12 runtime.
//! Play and prewarm get the same settings. Neither path calls an SDK downloader.
use std::{collections::BTreeMap, env, path::PathBuf, process::Command};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use crimson_profiles::Tier;

mod session_log;

#[derive(Parser)]
struct Defaults {
    #[command(flatten)]
    play: crate::play::Play,
}

#[derive(Clone, Copy, Debug)]
struct Plan {
    tier: Tier,
    original: bool,
    fps: u8,
    frames: u8,
}

impl Plan {
    fn new(tier: Tier) -> Self {
        Self { tier, original: false, fps: tier.render_limit(), frames: 1 }
    }

    fn read() -> Result<Self> {
        let mut plan = match env::var("CRIMSON_PORTABLE_CONSOLE").as_deref() {
            Ok("series-s") => Self::new(Tier::Low),
            Ok("series-x") if on("CRIMSON_PORTABLE_SERIES_X_1080P") => Self::new(Tier::Medium),
            Ok("series-x") => Self {
                original: env::var("CRIMSON_PORTABLE_DYNAMIC_SERIES_X").as_deref() == Ok("0"),
                ..Self::new(Tier::High)
            },
            Ok(other) => anyhow::bail!("Unknown console {other}"),
            Err(_) => Self::new(probe()?),
        };
        if let Ok(n) = env::var("CRIMSON_FRAME_GEN") {
            plan.frames = n.parse()?;
            ensure!((1..=6).contains(&plan.frames), "Invalid frame multiplier");
        }
        if let Ok(n) = env::var("CRIMSON_FRAME_RATE_LIMIT") {
            plan.fps = n.parse()?;
            ensure!(matches!(plan.fps, 0 | 30 | 40 | 60), "Invalid frame cap");
        }
        Ok(plan)
    }

    fn settings(self, prewarm: bool) -> BTreeMap<String, String> {
        let args = Defaults::parse_from(["crimson", "--dlss", "off", "--fg-type", "dlss"]);
        let menu = [
            ("VICTORY_MENU_CONSOLE".into(), self.tier.console().into()),
            ("VICTORY_MENU_RES".into(), if self.original { "4k" } else { "1080to1440" }.into()),
            ("VICTORY_MENU_FPS".into(), if self.fps == 0 { "1000".into() } else { self.fps.to_string() }),
            ("VICTORY_MENU_RT".into(), "off".into()),
        ];
        let (mut settings, _) = crate::play::settings(&args.play, &menu, None);
        let mut set = |k: &str, v: &str| { settings.insert(k.to_owned(), v.to_owned()); };
        if self.fps == 0 {
            set("VICTORY_FRAME_INTERVAL_MS", "0");
        }
        // Keep stock UI and map textures (VIctory's quality rules).
        set("VICTORY_TEXTURE_QUALITY", match self.tier {
            Tier::Low => "half", Tier::Medium => "medium", Tier::High => "full",
        });
        if self.tier == Tier::Medium { set("VICTORY_NATIVE_SIZE", "1920x1080"); }
        // Let the shader compiler own the reflection / probe list. EXACT64=1
        // offers ordered LDS only to skipped kernels that exhaust the exact fast paths.
        // Apply identical compiler switches when warming and playing.
        set("VICTORY_EXACT64", "1");
        set("VICTORY_PRESSURE_RELATIVE", "1");
        set("VICTORY_SIM_MAX_STEP_MS", if env::var("CRIMSON_SIM_MAX_STEP_MS").as_deref() == Ok("0") { "0" } else { "100" });
        set("VICTORY_ALIAS_TARGETS", "0");
        set("VICTORY_PIPELINE_WAIT_DEADLINE", "1");
        set("VICTORY_CRIMSON_CHILD", "1");
        set("VICTORY_FRAME_CHAIN", "0");
        set("VICTORY_CAPTURE_ON_REQUEST", "1");
        set("VICTORY_MNK", "1");
        set("VICTORY_NATIVE_MOUSE", "1");
        set("VICTORY_MOUSE_CAPTURE", "1");
        set("VICTORY_MOUSE_STICK", "1");
        set("VICTORY_HUD_SIDE", "right");
        set("VICTORY_ADVISOR", "0");
        set("VICTORY_PANEL", "0");
        set("VICTORY_CRIMSON_HUD", match env::var("CRIMSON_HUD").as_deref() {
            Ok("0") => "0", Ok("2") => "2", _ => "1",
        });
        set("VICTORY_SHARPEN", &percent("CRIMSON_SHARPEN", 0, 0, 100).to_string());
        set("VICTORY_SHADOW_LIFT", &(0.30 * percent("CRIMSON_SHADOW_LIFT", 0, 0, 100)).to_string());
        set("VICTORY_MOUSE_SENS", &(0.0015 * percent("CRIMSON_MOUSE_SPEED", 100, 25, 300)).to_string());
        set("VICTORY_KEY_STICK_MENU", &percent("CRIMSON_MAP_SPEED", 50, 10, 100).to_string());
        set("VICTORY_VEHICLE_AUTO_CENTER", if on("CRIMSON_VEHICLE_CENTER") { "1" } else { "0" });
        set("VICTORY_CONTROLS", "keyboard");
        set("VICTORY_DUALSENSE", "0");
        set("VICTORY_GENERIC_PADS", "0");
        set("VICTORY_PIPELINE_BOOK", "1");
        if self.frames > 1 && !prewarm {
            set("VICTORY_FRAMEGEN", "1");
            set("VICTORY_FRAMEGEN_X", &self.frames.to_string());
            set("VICTORY_MENU_FRAMEGEN", &self.frames.to_string());
            set("VICTORY_DLSS_MODE", "quality");
            set("VICTORY_TEXTURE_ROOM_PERCENT", "80");
            set("VICTORY_TEX_PARK_LESS_MB", "2300");
            set("VICTORY_FRAMEGEN_ROOM_RESERVE", "1");
        }
        settings
    }
}

fn on(key: &str) -> bool {
    env::var(key).as_deref() == Ok("1")
}

fn percent(name: &str, default: u16, lo: u16, hi: u16) -> f64 {
    env::var(name).ok().and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(default).clamp(lo, hi) as f64 / 100.0
}

fn warm_arguments(all: bool, workers: usize) -> Vec<String> {
    let mut args = vec!["warm".into(), "--jobs".into(), workers.to_string()];
    if !all { args.push("--used".into()); }
    args
}

fn probe() -> Result<Tier> {
    let (pc, missing) = crimson_profiles::detect();
    if let Some(reason) = missing { anyhow::bail!("{}", reason.message()); }
    let (tier, why) = crimson_profiles::recommend(&pc);
    println!("Crimson | {tier:?} | {why:?} | {pc:?}");
    Ok(tier)
}

fn directory(key: &str, default: PathBuf) -> Result<PathBuf> {
    match env::var_os(key).filter(|s| !s.is_empty()) {
        Some(path) => Ok(std::path::absolute(path)?),
        None => Ok(default),
    }
}

pub(crate) fn launch() -> Result<bool> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let prewarm = match args.as_slice() {
        [] => false,
        [opt] if opt == "play" => false,
        [opt] if opt == "--prewarm" || opt == "--prewarm-all" => true,
        [opt] if opt == "--recommend" => {
            let plan = Plan::read()?;
            println!("{plan:?}");
            for (name, value) in plan.settings(false) { println!("{name}={value}"); }
            return Ok(true);
        }
        _ => return Ok(false),
    };
    if prewarm && env::var_os("CRIMSONRUN_PREWARM_HANDSHAKE").is_some() {
        use std::io::Read;
        let mut ready = [0];
        std::io::stdin().read_exact(&mut ready)?;
        ensure!(ready == [1], "Prewarm was cancelled.");
    }
    let exe = env::current_exe()?;
    let folder = directory("CRIMSON_GAME_DIR", exe.parent().context("engine directory")?.into())?;
    let title = folder.join("game_scarlett_master.exe");
    ensure!(title.is_file(), "Select a game folder containing game_scarlett_master.exe.");
    let plan = Plan::read()?;
    ensure!(plan.frames == 1 || plan.tier == Tier::Low, "Frame generation requires Series S with the bundled runtime.");
    let local = PathBuf::from(env::var_os("LOCALAPPDATA").context("Local AppData")?);
    let home = directory("CRIMSON_HOME", local.join("crimson"))?;
    let cache = directory("CRIMSON_CACHE_DIR", home.join("fusion/cache"))?;
    let data = crimson_profiles::data_root(&local, &folder, env::var_os("CRIMSON_DATA_DIR").as_deref());
    if !prewarm {
        std::fs::create_dir_all(&data).with_context(|| format!("Cannot create {}", data.display()))?;
    }
    let mut settings = plan.settings(prewarm);
    let flag = |v| if v { "1" } else { "0" }.to_string();
    settings.insert("VICTORY_FULLSCREEN".into(), flag(on("CRIMSON_BORDERLESS")));
    settings.insert("VICTORY_MOUSE_INVERT_Y".into(), flag(on("CRIMSON_MOUSE_INVERT_Y")));
    let streamline = directory("CRIMSON_STREAMLINE_DIR", folder.join("crimson-nvidia-fg-runtime/Streamline"))?;
    if !prewarm && plan.frames > 1 {
        ensure!(streamline.join("sl.interposer.dll").is_file(), "Local Streamline files missing.");
    }
    println!("Crimson fusion | {:?} | {} | textures {} | {} FPS cap | FG {}", plan.tier,
        plan.tier.console(), settings["VICTORY_TEXTURE_QUALITY"], plan.fps, if prewarm { 1 } else { plan.frames });
    let child = || {
        let mut cmd = Command::new(&exe);
        // Do not inherit old game presets, mod loaders or shared cache switches.
        for (name, _) in env::vars_os() {
            if name.to_string_lossy().to_ascii_uppercase().starts_with("VICTORY_") { cmd.env_remove(name); }
        }
        cmd.current_dir(&folder).envs(&settings)
            .env("VICTORY_HOME", home.join("fusion"))
            .env("VICTORY_CACHE_DIR", &cache)
            .env("VICTORY_DATA_DIR", &data)
            .env("VICTORY_GAME_DIR", &folder)
            .env("VICTORY_CRIMSON_BINDINGS", &folder)
            .env("VICTORY_LOG", "info").env("RUST_LOG", "info");
        if let Some(name) = env::var_os("CRIMSON_ADAPTER") { cmd.env("VICTORY_ADAPTER", name); }
        for (src, dest) in [("CRIMSON_KEYS","VICTORY_KEYS"), ("CRIMSON_KEYS_FILE","VICTORY_KEYS_FILE"), ("CRIMSON_CAPTURE","VICTORY_CAPTURE")] {
            if let Some(value) = env::var_os(src) { cmd.env(dest, value); }
        }
        if !prewarm && plan.frames > 1 {
            cmd.env("VICTORY_STREAMLINE_DIR", &streamline);
        }
        cmd
    };
    if prewarm {
        let jobs = crimson_profiles::preparation_workers(false);
        let status = child().arg("shaders").arg(folder.join("shaders.rpf"))
            .args(["--jobs", &jobs.to_string()]).status()?;
        ensure!(status.success(), "Shader preparation ended with {status}");
        let jobs = crimson_profiles::preparation_workers(true);
        let all = args.first().is_some_and(|a| a == "--prewarm-all");
        println!("Crimson pipeline scope: {}", if all { "all known" } else { "previously used" });
        let book = cache.join("pipelines/known-pipelines.bin");
        if !book.metadata().is_ok_and(|m| m.len() > 0) {
            println!("Crimson: no pipeline records yet. Play once and repeat preparation.");
            return Ok(true);
        }
        let status = child().args(warm_arguments(all, jobs as usize)).status()?;
        ensure!(status.success(), "Pipeline preparation ended with {status}");
    } else {
        let mut cmd = child();
        cmd.arg("run").arg(&title).args(["--execute", "--console", plan.tier.console()]);
        let status = session_log::run(&mut cmd, &home, &[&folder, &cache, &data, &home])?;
        ensure!(status.success(), "Crimson ended with {status}");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_receives_three_distinct_plans_for_play_and_prewarm() {
        for (tier, texture) in [(Tier::Low, "half"), (Tier::Medium, "medium"), (Tier::High, "full")] {
            let plan = Plan::new(tier);
            let s = plan.settings(false);
            assert_eq!(s, plan.settings(true));
            assert_eq!(s["VICTORY_EXACT64"], "1");
            assert_eq!(s["VICTORY_PRESSURE_RELATIVE"], "1");
            assert_eq!(s["VICTORY_TEXTURE_QUALITY"], texture);
            assert_eq!(s["VICTORY_MENU_CONSOLE"], tier.console());
            assert_eq!(s["VICTORY_MENU_FPS"], tier.render_limit().to_string());
            assert_eq!(s["VICTORY_TEX_PARK"], "1");
            assert_eq!(s["VICTORY_ALIAS_TARGETS"], "0");
            assert_eq!(s.contains_key("VICTORY_NATIVE_SIZE"), tier == Tier::Medium);
            assert_eq!(s.contains_key("VICTORY_RENDER_1080P"), tier != Tier::Low);
            assert!(!s.contains_key("VICTORY_FRAMEGEN"));
        }
    }
    #[test]
    fn mouse_look_is_fixed_and_hardware_pads_are_excluded() {
        let settings = Plan::new(Tier::Low).settings(false);
        for key in ["VICTORY_NATIVE_MOUSE", "VICTORY_MOUSE_CAPTURE", "VICTORY_MNK"] {
            assert_eq!(settings[key], "1");
        }
        assert_eq!(settings["VICTORY_CONTROLS"], "keyboard");
        assert_eq!(settings["VICTORY_HUD_SIDE"], "right");
    }
    #[test]
    fn full_warm_keeps_progress_and_native_60_uses_a_real_frame_interval() {
        assert_eq!(warm_arguments(true, 2), ["warm", "--jobs", "2"]);
        assert_eq!(warm_arguments(false, 2), ["warm", "--jobs", "2", "--used"]);
        let plan = Plan { fps: 60, ..Plan::new(Tier::Low) };
        let settings = plan.settings(false);
        assert_eq!(settings["VICTORY_FRAME_INTERVAL_US"], "16667");
        assert!(!settings.contains_key("VICTORY_FRAMEGEN"));
    }
    #[test]
    fn launcher_caps_use_the_runtime_frame_clock() {
        for (fps, us) in [(30, "33333"), (40, "25000"), (60, "16667")] {
            let plan = Plan { fps, ..Plan::new(Tier::Low) };
            let settings = plan.settings(false);
            assert_eq!(settings["VICTORY_FRAME_INTERVAL_US"], us);
            assert!(!settings.contains_key("VICTORY_FRAME_INTERVAL_MS"));
        }
        let plan = Plan { fps: 0, ..Plan::new(Tier::Low) };
        assert_eq!(plan.settings(false)["VICTORY_FRAME_INTERVAL_MS"], "0");
    }

    #[test]
    fn prewarm_never_loads_frame_generation() {
        let plan = Plan { frames: 2, ..Plan::new(Tier::Low) };
        assert_eq!(plan.settings(false)["VICTORY_FRAMEGEN_X"], "2");
        assert!(!plan.settings(true).contains_key("VICTORY_FRAMEGEN"));
    }
}
