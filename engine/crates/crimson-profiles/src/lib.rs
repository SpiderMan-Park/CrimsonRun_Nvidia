//! Capacity-based first-run choices. Performance evidence is local to the launcher.
use serde::{Deserialize, Serialize};

mod probe;
pub use probe::{detect, frame_generation_limit};

/// The launcher and the renderer must agree even before the first save exists.
/// A relative override is relative to the game, never the process's working directory.
/// The presence of a different runtime's directory must not change this default.
pub fn data_root(
    local: &std::path::Path,
    game: &std::path::Path,
    configured: Option<&std::ffi::OsStr>,
) -> std::path::PathBuf {
    match configured.filter(|path| !path.is_empty()) {
        Some(path) => game.join(path),
        None => local.join("crimson").join("data"),
    }
}

const GIB: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tier {
    Low,
    Medium,
    High,
}

impl Tier {
    /// Limit on rendered frames. Independent of frame generation and display cadence.
    pub const fn render_limit(self) -> u8 {
        match self { Self::Low => 30, Self::Medium => 40, Self::High => 60 }
    }

    pub fn lower(self) -> Option<Self> {
        match self {
            Self::High => Some(Self::Medium),
            Self::Medium => Some(Self::Low),
            Self::Low => None,
        }
    }

    pub fn console(self) -> &'static str {
        if self == Self::Low {
            "series-s"
        } else {
            "series-x"
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Incomplete,
    SmallGpu,
    Budget,
    HostLimit,
    MemoryPressure,
    DisplaySize,
    MidRange,
    AmpleResources,
    Measured,
    RecentSlow,
    RecentFailure,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsAdapter {
    pub name: String,
    pub dedicated_bytes: u64,
    pub budget_bytes: Option<u64>,
    pub frame_generation_limit: u8,
    #[serde(skip)]
    pub device_id: [u32; 4],
    #[serde(skip)]
    pub driver: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<GraphicsAdapter>,
    pub cpu_name: Option<String>,
    pub logical_cores: usize,
    pub memory_bytes: u64,
    pub available_bytes: Option<u64>,
    pub commit_bytes: Option<u64>,
    pub display: Option<Display>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HardwareRequirement {
    Avx2,
    Direct3d12,
    ShaderModel66,
    MeshShaders,
}

impl HardwareRequirement {
    pub fn message(self) -> &'static str {
        match self {
            Self::Avx2 => "The CPU does not support AVX2.",
            Self::Direct3d12 => "No graphics adapter supports Direct3D 12 feature level 12_0.",
            Self::ShaderModel66 => "The graphics adapter does not support Shader Model 6.6.",
            Self::MeshShaders => "The graphics adapter does not support mesh shaders.",
        }
    }
}

/// Half a GiB of tolerance accounts for driver-reserved VRAM. The separate
/// budget and free-memory tests still use the actual byte counts.
pub fn recommend(pc: &Hardware) -> (Tier, Reason) {
    use Tier::*;
    let Some(gpu) = &pc.gpu else {
        return (Low, Reason::Incomplete);
    };
    if gpu.dedicated_bytes == 0 || pc.logical_cores == 0 || pc.memory_bytes == 0 {
        return (Low, Reason::Incomplete);
    }
    if gpu.dedicated_bytes < 10 * GIB - GIB / 2 {
        return (Low, Reason::SmallGpu);
    }
    if pc.available_bytes.is_some_and(|n| n < 10 * GIB)
        || pc.commit_bytes.is_some_and(|n| n < 18 * GIB)
    {
        return (Low, Reason::MemoryPressure);
    }
    if gpu.budget_bytes.is_some_and(|n| n < 8 * GIB) {
        return (Low, Reason::Budget);
    }
    if pc.memory_bytes < 23 * GIB || pc.logical_cores < 8 {
        return (Low, Reason::HostLimit);
    }
    let lines = pc
        .display
        .as_ref()
        .map(|d| d.height.min(d.width))
        .unwrap_or(0);
    if (1..1080).contains(&lines) {
        return (Low, Reason::DisplaySize);
    }
    if gpu.dedicated_bytes < 16 * GIB - GIB / 2 {
        return (Medium, Reason::MidRange);
    }
    if pc.memory_bytes < 31 * GIB || pc.logical_cores < 12 {
        return (Medium, Reason::HostLimit);
    }
    if lines == 0
        || gpu.budget_bytes.is_none()
        || pc.available_bytes.is_none()
        || pc.commit_bytes.is_none()
    {
        return (Medium, Reason::Incomplete);
    }
    if lines < 1440 {
        return (Medium, Reason::DisplaySize);
    }
    if gpu.budget_bytes.is_some_and(|n| n < 12 * GIB) {
        return (Medium, Reason::Budget);
    }
    if pc.available_bytes.is_some_and(|n| n < 16 * GIB)
        || pc.commit_bytes.is_some_and(|n| n < 24 * GIB)
    {
        return (Medium, Reason::MemoryPressure);
    }
    (High, Reason::AmpleResources)
}

/// Leave CPU time to the desktop and a working reserve for the OS. Driver
/// compilation uses separate processes and needs more headroom per worker.
pub fn preparation_workers(pipelines: bool) -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let free = probe::memory_sample().map(|m| m.commit.min(m.physical));
    workers(cores, free, pipelines)
}

fn workers(cores: usize, available: Option<u64>, pipelines: bool) -> usize {
    let (max, per_worker) = if pipelines {
        (6, 2 * GIB)
    } else {
        (16, GIB / 2)
    };
    let memory = available.map_or(4, |b| {
        (b.saturating_sub(2 * GIB) / per_worker).min(max as u64) as usize
    });
    cores
        .saturating_sub((cores / 4).max(1))
        .min(memory)
        .clamp(1, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop(vram: u64) -> Hardware {
        Hardware {
            gpu: Some(GraphicsAdapter {
                name: "Test adapter".into(),
                dedicated_bytes: vram * GIB - (64 << 20),
                budget_bytes: Some(vram * GIB * 9 / 10),
                frame_generation_limit: 1,
                device_id: [0; 4],
                driver: None,
            }),
            memory_bytes: 32500 << 20,
            available_bytes: Some(21 * GIB),
            commit_bytes: Some(28 * GIB),
            logical_cores: 12,
            display: Some(Display {
                width: 2560,
                height: 1440,
                refresh_hz: Some(144),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn first_run_uses_all_three_tiers_even_without_frame_generation() {
        for (gb, tier) in [
            (6, Tier::Low),
            (8, Tier::Low),
            (10, Tier::Medium),
            (12, Tier::Medium),
            (16, Tier::High),
            (24, Tier::High),
        ] {
            assert_eq!(recommend(&desktop(gb)).0, tier);
        }
    }

    #[test]
    fn bottlenecks_win_over_nameplate_capacity() {
        use Tier::*;
        let mut pc = desktop(24);
        pc.gpu.as_mut().unwrap().budget_bytes = Some(8 * GIB - 1);
        assert_eq!(recommend(&pc), (Low, Reason::Budget));
        pc.gpu.as_mut().unwrap().budget_bytes = Some(8 * GIB);
        assert_eq!(recommend(&pc), (Medium, Reason::Budget));
        pc.gpu.as_mut().unwrap().budget_bytes = Some(12 * GIB);
        assert_eq!(recommend(&pc).0, High);
        pc.logical_cores = 6;
        assert_eq!(recommend(&pc), (Low, Reason::HostLimit));
        pc.logical_cores = 10;
        assert_eq!(recommend(&pc), (Medium, Reason::HostLimit));
        pc.logical_cores = 16;
        pc.memory_bytes = 16 * GIB;
        assert_eq!(recommend(&pc), (Low, Reason::HostLimit));
        pc.memory_bytes = 32 * GIB;
        pc.commit_bytes = Some(10 * GIB);
        assert_eq!(recommend(&pc), (Low, Reason::MemoryPressure));
        pc.commit_bytes = Some(32 * GIB);
        pc.available_bytes = Some(15 * GIB);
        assert_eq!(recommend(&pc), (Medium, Reason::MemoryPressure));
    }

    #[test]
    fn missing_probes_and_small_screens_never_pick_high() {
        assert_eq!(
            recommend(&Hardware::default()),
            (Tier::Low, Reason::Incomplete)
        );
        let mut pc = desktop(16);
        pc.display.as_mut().unwrap().width = 1080;
        assert_eq!(recommend(&pc), (Tier::Medium, Reason::DisplaySize));
        pc.display.as_mut().unwrap().width = 720;
        assert_eq!(recommend(&pc).0, Tier::Low);
        pc.display = None;
        assert_eq!(recommend(&pc), (Tier::Medium, Reason::Incomplete));
        pc.gpu.as_mut().unwrap().dedicated_bytes = 0;
        assert_eq!(recommend(&pc).0, Tier::Low);
    }

    #[test]
    fn worker_limits_respect_cpu_and_commit() {
        assert_eq!(workers(1, None, false), 1);
        assert_eq!(workers(28, Some(0), true), 1);
        assert_eq!(workers(28, Some(6 * GIB), true), 2);
        assert_eq!(workers(28, Some(6 * GIB), false), 8);
        assert_eq!(workers(8, Some(24 * GIB), false), 6);
        assert_eq!(workers(28, Some(40 * GIB), false), 16);
    }
}
