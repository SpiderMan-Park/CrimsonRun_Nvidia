//! Host pipelines are made by workers, not by the title thread that first
//! records a draw with them. Translating a shader and the host driver's
//! compile take from milliseconds to seconds each (structurisation of the
//! biggest compute programs ~0.4 s, some driver compiles 3.4 s), and
//! the title's first world frame wants over 1,200 new pipelines: made
//! on its recording threads, that frame took more than 30 s and the
//! title's GPU watchdog ended the run (decision 0007, "Pipelines made off
//! the title's threads").
//!
//! A first use queues the pipeline and waits for it within a budget per
//! frame, so the cheap ones (menus, one-off passes such as a colour-grading
//! bake) are there at once as before; past the budget a draw or dispatch
//! whose pipeline is not ready is dropped, as an untranslated one is.
//!
//! The default non-screen budget is 80 ms per title frame. A pass the title
//! runs only once and whose pipeline takes longer is lost. Passes over the
//! screen (no vertex input, no depth) have workers and a longer budget of
//! their own ([`screen_budget`]): the title fills its lighting tables with
//! such draws once, at the world's first frame, and behind a world's worth of
//! pipelines they were dropped; that run had no lamps and no diffuse light to
//! its end (run textures-d2, the first after a new translation; Belobug
//! 18e57db8 found the same).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{GraphicsState, HostPipeline, TargetFormats};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    /// Taken by a worker from [`Queue::slow`].
    was_slow: AtomicBool,
    made: OnceLock<Option<HostPipeline>>,
    driver_started: OnceLock<Instant>,
    done: (Mutex<()>, Condvar),
    /// What identifies it across runs (shader containers and state), and
    /// whether a draw or dispatch has requested it yet.
    key: String,
    used: AtomicBool,
    /// A non-screen pipeline has already exhausted a wait while compiling.
    missed_wait: AtomicBool,
    /// A pass over the screen ([`GraphicsState::screen_pass`]) or a confirmed
    /// opening-scene / bake producer that must never sit behind cold RT shaders.
    screen: bool,
    /// Confirmed first-scene / bake producer prepared early even on a cold cache.
    scene_input: bool,
    /// One-shot compute producer for the head blend-shape map.
    head_map: bool,
    protect_head_map: bool,
    /// Why this pipeline is intentionally skipped (e.g. RT resolve without BVH).
    left_out: Option<&'static str>,
    /// (Fox P) Which of the programs left out by name ([`FAMILIES`]) it is
    /// one of, made or not: for the per-frame counters.
    pub(crate) family: Option<usize>,
    /// (Fox P, diagnostics) When it was first queued, its draws and
    /// dispatches dropped since the last report, and whether the report
    /// already follows it ([`note_dropped`]).
    queued_at: OnceLock<Instant>,
    drops: AtomicU64,
    followed: AtomicBool,
    /// (fxceless a35c557) The formats its state declares for what a draw draws into
    /// (zeros without a graphics state), and the same shaders and state for other formats
    /// bound at a draw ([`for_formats`]): a chain, one link per set of formats met.
    pub(crate) formats: TargetFormats,
    variant: OnceLock<Arc<Pending>>,
    /// (Fox T, diagnostics) Its programs' names for the pass times
    /// (`CRIMSON_PASS_TIMES`), made on first use ([`Pending::label`]).
    #[cfg(feature = "diagnostics")]
    label: OnceLock<Arc<str>>,
}

fn named(shaders: &[Arc<Shader>], name: &[u8]) -> bool {
    shaders
        .iter()
        .any(|s| s.stage == "compute" && s.container.windows(name.len()).any(|w| w == name))
}

pub(crate) const FAMILIES: [&str; 3] = [
    "CS_RaytracingResolve",
    "CS_ScreenProbes_ActivateRays",
    "Water transmission volumetrics",
];
pub(super) const RESOLVE_FAMILY: usize = 0;
const WATER_FAMILY: usize = 2;
// VIctory-NVIDIA 35c1560 and Flamingo d56f7b0 independently isolated these
// two programs as the source of dark water tiles around bridges and islands.
const WATER_LIGHT_SHADERS: [&str; 2] = ["5dc3b25986622949", "6f225b641c5b0708"];

/// (Fox P, diagnostics) Per family: dispatches run, dropped; indirect ones
/// run, dropped; since the last report.
#[cfg(feature = "diagnostics")]
pub(crate) static FAMILY_RUNS: [[AtomicU64; 4]; FAMILIES.len()] =
    [const { [const { AtomicU64::new(0) }; 4] }; FAMILIES.len()];

fn family(shaders: &[Arc<Shader>]) -> Option<usize> {
    if shaders.iter().any(|s| s.stage == "compute" && WATER_LIGHT_SHADERS.contains(&s.hash.as_str())) {
        return Some(WATER_FAMILY);
    }
    FAMILIES[..WATER_FAMILY].iter().position(|name| named(shaders, name.as_bytes()))
}

fn left_out(family: Option<usize>) -> Option<&'static str> {
    if family == Some(WATER_FAMILY) {
        static OMIT_WATER_LIGHT: OnceLock<bool> = OnceLock::new();
        let skip = *OMIT_WATER_LIGHT.get_or_init(|| {
            let wave = crimson_shader::emit::host_settings()[0];
            let omit = std::env::var_os("CRIMSON_WATER_LIGHT").is_some_and(|v| v == "0") && wave == 32;
            tracing::info!(wave, omit, "tiled water volumetrics");
            omit
        });
        return skip.then_some("dark water tiles on 32-lane GPUs (CRIMSON_WATER_LIGHT=1 restores volumetrics)");
    }
    static SKIP_RT_RESOLVE: OnceLock<bool> = OnceLock::new();
    let skip_rt = *SKIP_RT_RESOLVE.get_or_init(|| {
        let builder = std::env::var_os("CRIMSON_BVH_BUILDER").is_some_and(|v| v == "1");
        // Without BVH, ~1,000 CS_RaytracingResolve shaders shade no hits while
        // clogging the cold compiler queue; skip unless CRIMSON_RT_RESOLVE=1.
        let skip = std::env::var_os("CRIMSON_RT_RESOLVE").map_or(!builder, |v| v == "0");
        tracing::info!(
            left_out = skip,
            builder,
            "programs left out by name: CS_RaytracingResolve (shades the hits of the title's rays, one per material) \
             follows the builder by default (CRIMSON_RT_RESOLVE=0 or 1 overrides); \
             its dispatches count as 'left out by name', not 'being made'"
        );
        skip
    });
    if skip_rt && family == Some(RESOLVE_FAMILY) {
        return Some("ray-traced material resolve is disabled (CRIMSON_RT_RESOLVE=1: made)");
    }
    static SKIP_ACTIVATE_RAYS: OnceLock<bool> = OnceLock::new();
    let skip_activate = *SKIP_ACTIVATE_RAYS.get_or_init(|| {
        let builder = std::env::var_os("CRIMSON_BVH_BUILDER").is_some_and(|v| v == "1");
        if builder {
            return std::env::var_os("CRIMSON_ACTIVATE_RAYS").is_some_and(|v| v == "0");
        }
        // (Fox T) `CRIMSON_PROBE_RAYS=1`: made, against empty structures.
        if crimson_shader::emit::probe_rays() {
            return false;
        }
        std::env::var_os("CRIMSON_ACTIVATE_RAYS").is_none_or(|v| v == "0")
    });
    if skip_activate && family == Some(1) {
        return Some("ray activation shader without BVH, left out (CRIMSON_ACTIVATE_RAYS=1: made)");
    }
    None
}

/// Prepare confirmed first-scene producers at creation so they can be ready
/// when cutscene lighting, tiling, and bakes first use them on a cold launch.
fn scene_input(shaders: &[Arc<Shader>]) -> bool {
    shaders.iter().any(|s| {
        matches!(
            s.hash.as_str(),
            "970c4fbb3b017c0e"
                | "068c90badc86f1fd"
                | "e4a7e088c7780ce8"
                | "ebe4e53f031f5249"
                | "2cc4c197ee29e291"
                | "369cbe906ea72764"
                | "f0c91b4d2578f5bf" // material masks and depth classes
                | "bad01f53f53248e5" // material tiles
                | "28153514665eb0ad" // writes the tiled material draw argument buffer
                | "fea2b7d3f17b504f" // indirect arguments for tiled material draws
                | "0c028454b58543f0" // clears the full-resolution raster shadow mask
                | "10efcf59eb60cca7" | "3a56bc8c4389a473"
                | "4e5d5eee2aaffd68" | "52a86f2c41d1882b" // depth views read by shadow classification
                | "9991e29feaa26e3e" // writes the shadow tile list before balancing
                | "7b2c3c1db2298f44" // balances the ray-traced shadow tile lists
                | "eae3498e6553afa8" // counts classified raster shadow tiles
                | "1b665832ef2a0ca6" // writes the indirect raster shadow dispatch records
                | "b8f3f7979d6bbc50" // writes the raster shadow bins
                | "5741294cf872ffb9" // reduces visibility to 160 by 90 before the final mask
                | "f11c3ddeaeb7d602" // tile visibility mask read by the tiled lighting vertex shaders
                | "3e7c51f5a390d0f0" // initializes both FinalGather dispatch records
                | "2dc364df5d3278b8" | "940c2635dc1312f4" // tiled indirect diffuse gather
                | "117143a278e9a631" // checkerboard bent cones sampled by tiled lighting
                | "3811b0734e389cd6" // dilates screen-space bent cone disocclusions
                | "34fb51b8a0312e82" // temporal resolve writes the half-resolution material input
                | "98888f39b68dbfde" // ambient radiance map sampled by tiled lighting
                | "11eeb27c2d15980d" // light-loop tile data sampled by tiled lighting
                | "1cd9bc634417a981" // tiled light
                | "01999631eaafe981" | "e3bcc5316b65b7b0" // skin light
                | "e070816c3b889df0" // subsurface resolve
                | "456f02b52910aabc" // HDR depth-of-field composite
                | "df11dcd012cd7382" // resolves scene HDR into the temporal output
                | "c381deaed1adb29e" // bakes the ACES and gamut-compression LUT
                | "f76d0645aef65f3a" | "0560ac646b358460" | "497f59fd986aaebb" // compose the color-grading LUTs
                | "6318f669e4f17d65" | "7c649c422f6208e4" // composite the temporal output for spatial upscale
        ) || crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str())
            || (s.stage == "compute"
                && (CASCADE_SHADOW_WRITERS.contains(&s.hash.as_str())
                    || OPENING_STRAND_WRITERS.contains(&s.hash.as_str())))
    })
}

// The opening scene dispatches these before its hair visibility draw.
// Prepare the observed variants together to avoid skipping the interpolation
// dispatches when the cold PSO queue is full.
const OPENING_STRAND_WRITERS: [&str; 15] = [
    "b2b782b5d732607d", // CS_PreSkinSimNodes
    "269b802f878c24e1", // CS_InterpolateStrandStyle
    "006d583a371f22ec", "010a50ce68d02c16", "098fc28e44347a00", // CS_InterpolateStrands
    "1547305c505a7559", "21d27f785da6d2b1", "25c5ee5063e1a41f",
    "2a3522dae6b66c17", "5b6eed17c131f881", "8080af82aaac33df",
    "9aa4a785e0800cda", "a68c4b8fc7bc4b5c", "b3e7781d53ff8326",
    "f7c4f227a2a4c4b2",
];

// The opening cascade shadow passes write the R8 mask that the
// shadow reveal passes downsample for tiled material lighting.
const CASCADE_SHADOW_WRITERS: [&str; 18] = [
    "191ecaed66eea3b1", "65de113e23fa4fdd", "be6ce5d849d51127",
    "804b342cb4b9d1e9", "ab5455fc6abb804f", "922e1d0ee1e19a85",
    "31d703207b51549a", "240cb516c1af0bc3", "1d44a723bdebbf27",
    "ce79e9eba7ae0348", "466ec41d3f9d24c0", "20b78ee12ecdb57d",
    "56f3bf2d9388e5a7", "d7db57731ada919b", "f133e35efed2a48a",
    "fa0bd10a35bfef3c", "b4b0427232707598", "abd7a22106898c66",
];

const HEAD_MAP_SHADER: &str = "61e54e90adccaf6a";
const HEAD_MAP_WAIT: Duration = Duration::from_secs(2);

fn head_map_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_HEAD_MAP_WAIT").is_none_or(|v| v != "0"))
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let mut key = blake3::Hasher::new();
        for s in &shaders {
            key.update(s.stage.as_bytes());
            key.update(s.hash.as_bytes());
        }
        key.update(graphics.as_ref().map(|g| g.describe()).unwrap_or_default().as_bytes());
        let head_map = graphics.is_none()
            && matches!(shaders.as_slice(), [s] if s.stage == "compute" && s.hash == HEAD_MAP_SHADER);
        let protect_head_map = head_map && head_map_wait();
        let scene_input = scene_input(&shaders);
        let screen = (graphics.as_ref().is_some_and(|g| g.screen_pass())
            && shaders.iter().all(|s| s.stage != "mesh"))
            || scene_input;
        let family = family(&shaders);
        let left_out = left_out(family);
        Pending {
            family,
            queued_at: OnceLock::new(),
            drops: AtomicU64::new(0),
            followed: AtomicBool::new(false),
            formats: graphics.as_ref().map_or([0; 9], |g| g.formats()),
            variant: OnceLock::new(),
            screen,
            scene_input,
            head_map,
            protect_head_map,
            left_out,
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            was_slow: AtomicBool::new(false),
            made: OnceLock::new(),
            driver_started: OnceLock::new(),
            done: (Mutex::new(()), Condvar::new()),
            key: key.finalize().to_hex()[..32].to_owned(),
            used: AtomicBool::new(false),
            missed_wait: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            label: OnceLock::new(),
        }
    }

    /// (Fox T, diagnostics) What the pass times call it: each stage's
    /// program name as its container carries it (`group:CS_Name_hash`), or
    /// the stage and hash where it carries none; `builder` puts
    /// `bvh-builder` in front (the console's structure builder's stages).
    #[cfg(feature = "diagnostics")]
    pub(crate) fn label(&self, builder: bool) -> Arc<str> {
        self.label
            .get_or_init(|| {
                let parts: Vec<String> = self
                    .shaders
                    .iter()
                    .map(|s| program_name(&s.container).unwrap_or_else(|| format!("{} {}", s.stage, s.hash)))
                    .collect();
                let text = parts.join(" + ");
                Arc::from(if builder { format!("bvh-builder {text}") } else { text })
            })
            .clone()
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn omitted(&self) -> bool {
        self.left_out.is_some()
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn state_at_request(&self) -> (&'static str, Option<u128>) {
        let state = match self.made.get() {
            Some(Some(_)) => "ready",
            Some(None) => "failed",
            None => match self.queue_state.load(Ordering::Relaxed) {
                NOT_QUEUED => "unqueued",
                EARLY | REQUESTED => "queued",
                _ => "compiling",
            },
        };
        (state, self.queued_at.get().map(|at| at.elapsed().as_millis()))
    }

    fn make(&self) {
        self.made.get_or_init(|| {
            let began = Instant::now();
            let made = HostPipeline::with_compile_notice(&self.shaders, self.graphics.as_deref(), &|| {
                if self.driver_started.set(Instant::now()).is_ok() {
                    self.notify_waiters();
                }
            });
            super::library::note_time(&self.key, began.elapsed().as_millis() as u64);
            // (Fox P) A creation that fails is final: `made` holds `None`
            // (the reason was logged by `HostPipeline::new`), never "being made".
            if made.is_none() {
                FAILED.fetch_add(1, Ordering::Relaxed);
            }
            MADE_RECENT.fetch_add(1, Ordering::Relaxed);
            made
        });
        self.notify_waiters();
    }

    /// Publish the result before waking this pipeline's waiters. The lock
    /// closes the gap between a reader checking `made` and going to sleep.
    fn notify_waiters(&self) {
        let (lock, done) = &self.done;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }

    fn wait_until_made(
        &self, started: Instant, allowance: Duration, driver_grace: Option<Duration>,
    ) -> Option<&Option<HostPipeline>> {
        if self.made.get().is_some() || started.elapsed() >= allowance {
            return self.made.get();
        }
        let (lock, done) = &self.done;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        while self.made.get().is_none() {
            let mut rest = allowance.saturating_sub(started.elapsed());
            if let (Some(grace), Some(compiling)) = (driver_grace, self.driver_started.get()) {
                rest = rest.min(grace.saturating_sub(compiling.elapsed()));
            }
            if rest.is_zero() {
                break;
            }
            held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
        }
        self.made.get()
    }
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    // (Fox P) A pipeline left out by name is never queued and never made: it
    // was counted as "being made" for whole runs (~600 dispatches a frame).
    if let Some(why) = p.left_out {
        return Some(format!("left out by name: {}", FAMILIES[p.family.unwrap_or(0)]) + ", " + why);
    }
    match p.made.get() {
        Some(Some(_)) => None,
        // (Fox P) Never queued: the draw went to a variant for its bound
        // formats (`for_formats`), which is what is not there.
        None if p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED => {
            Some("its variant for the bound render target formats is not there (CRIMSON_TARGET_VARIANTS)".into())
        }
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// The hashes of the shaders `p` is made of.
pub(crate) fn hashes(p: &Pending) -> String {
    let hashes: Vec<&str> = p.shaders.iter().map(|s| s.hash.as_str()).collect();
    hashes.join("+")
}

/// Default non-screen wait budget in milliseconds, or an explicit override.
fn parse_wait_budget_ms(value: Option<&str>) -> u64 {
    value.and_then(|value| value.trim().parse::<u64>().ok()).unwrap_or(80)
}

/// A delayed request must leave a newer frame's budget intact.
fn time_for_frame(spent: &mut (u64, Duration), frame: u64) -> Option<&mut Duration> {
    if spent.0 == u64::MAX || frame > spent.0 {
        *spent = (frame, Duration::ZERO);
    }
    (spent.0 == frame).then_some(&mut spent.1)
}

/// Reserves a draw's wait time while a recording thread is using it.
fn reserve_wait(
    spent: &mut (u64, Duration),
    frame: u64,
    budget: Duration,
    shared: bool,
) -> Duration {
    let Some(time) = time_for_frame(spent, frame) else { return Duration::ZERO };
    let left = budget.saturating_sub(*time);
    if shared {
        *time += left;
    }
    left
}

/// Waiting allowed per title frame, over all threads.
fn wait_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = parse_wait_budget_ms(std::env::var("CRIMSON_PIPELINE_WAIT_MS").ok().as_deref());
        tracing::info!(millis, "host pipeline wait budget per frame");
        Duration::from_millis(millis)
    })
}

/// As [`wait_budget`], for passes over the screen (`CRIMSON_SCREEN_WAIT_MS`,
/// 10 s; 0: like the others). Below the title's 30 s watchdog.
fn screen_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("CRIMSON_SCREEN_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(10_000);
        Duration::from_millis(millis)
    })
}

/// Whether passes over the screen go before the others.
fn screens_first() -> bool {
    !screen_budget().is_zero()
}

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// (fxceless a35c557) Pipelines made again for the formats bound at a draw, since the start.
pub(crate) static VARIANTS: AtomicU64 = AtomicU64::new(0);

/// Whether a draw into views of other formats than its pipeline declares gets a host
/// pipeline for those formats ([`for_formats`]); `CRIMSON_TARGET_VARIANTS=0` sends such a
/// draw with the title's pipeline, as before.
fn variants_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_TARGET_VARIANTS").is_none_or(|v| v != "0"))
}

/// (fxceless a35c557) The host pipeline for a draw with `p` into views of the formats
/// `bound`, which `p` does not declare (`host::formats_differ`): that of the same shaders
/// and state for those formats, a pipeline like the title's own (queued at its first draw,
/// the draw dropped while it is not there, [`ready`]).
#[cold]
pub(crate) fn for_formats<'a>(p: &'a Arc<Pending>, bound: &TargetFormats) -> Option<&'a HostPipeline> {
    match p.graphics.as_deref() {
        Some(g) if variants_on() => ready(variant(p, g, &super::host::formats_for(&p.formats, bound))),
        _ => ready(p),
    }
}

/// The pipeline of `p`'s shaders and its state `g` for the formats `bound`: found in the
/// chain that starts at `p`, or added to it (logged then, once per pipeline and formats).
fn variant<'a>(p: &'a Arc<Pending>, g: &GraphicsState, bound: &TargetFormats) -> &'a Arc<Pending> {
    let mut at = p;
    for _ in 0..64 {
        let next = at.variant.get_or_init(|| {
            let so_far = VARIANTS.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::info!(
                pipeline = ?p.shaders.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>(),
                declared = ?p.formats,
                bound = ?bound,
                so_far,
                "a pipeline is made again for the render target formats bound at its draw (eight render targets, then depth; CRIMSON_TARGET_VARIANTS=0: the draw goes out with the title's pipeline)"
            );
            Arc::new(Pending::new(p.shaders.clone(), Some(Box::new(g.with_formats(bound)))))
        });
        if next.formats == *bound {
            return next;
        }
        at = next;
    }
    p
}

/// Finds a host PSO already bound by the caller, including format variants.
#[cfg(feature = "diagnostics")]
pub(super) fn recorded(mut p: &Pending, address: usize) -> Option<&HostPipeline> {
    use windows::core::Interface;
    loop {
        if let Some(Some(host)) = p.made.get()
            && host.pso.as_raw() as usize == address
        {
            return Some(host);
        }
        p = p.variant.get()?;
    }
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    ready_for(p, false)
}

pub(super) fn ready_for_dispatch(p: &Arc<Pending>) -> Option<&HostPipeline> {
    ready_for(p, true)
}

fn ready_for(p: &Arc<Pending>, dispatch: bool) -> Option<&HostPipeline> {
    if p.left_out.is_some() {
        return None;
    }
    // A still-pending pipeline was requested by the title too. Prewarm it
    // on the next launch, even if this run never got to use it.
    if !p.used.load(Ordering::Relaxed) && !p.used.swap(true, Ordering::Relaxed) {
        super::library::note_used(&p.key);
    }
    let already_ready = p.made.get().is_some();
    static FIRST_HEAD_MAP: AtomicBool = AtomicBool::new(false);
    let first_head_map = dispatch && p.head_map && !FIRST_HEAD_MAP.load(Ordering::Relaxed)
        && !FIRST_HEAD_MAP.swap(true, Ordering::Relaxed);
    let began = first_head_map.then(Instant::now);
    if !already_ready {
        start(p, REQUESTED);
        if dispatch && p.protect_head_map {
            // All pending head-map dispatches share one deadline. A cold
            // driver cannot force another blocking wait every frame.
            static BEGAN: OnceLock<Instant> = OnceLock::new();
            let began = *BEGAN.get_or_init(Instant::now);
            let _ = p.wait_until_made(began, HEAD_MAP_WAIT, None);
        } else {
            wait(p, crate::frame::current());
        }
    }
    let host_pipeline = p.made.get().and_then(Option::as_ref);
    if let Some(began) = began {
        tracing::info!(
            key = p.key,
            frame = crate::frame::current(),
            already_ready,
            host_pipeline = host_pipeline.is_some(),
            wait_enabled = p.protect_head_map,
            wait_ms = began.elapsed().as_secs_f64() * 1e3,
            "head blend-shape map pipeline at dispatch"
        );
    }
    host_pipeline
}

/// Makes `p` on this thread if it is not made yet (waiting for a worker
/// that is making it); whether it has a host pipeline.
pub(crate) fn now(p: &Arc<Pending>) -> bool {
    if p.left_out.is_some() {
        return false;
    }
    p.make();
    p.made.get().is_some_and(|made| made.is_some())
}

/// At the title's creation of a pipeline: starts it at once if an earlier
/// run drew with it (during loading, so the world's first frames find it),
/// if it is a confirmed opening-scene or bake producer, or if it belongs
/// to the enabled ray-tracing builder, whose first dispatch waits for every stage.
pub(crate) fn early(p: &Arc<Pending>, builder: bool) {
    if p.left_out.is_some() {
        return;
    }
    let immediate = p.scene_input || p.protect_head_map || builder;
    if !p.shaders.is_empty() && (immediate || super::library::wanted_early(&p.key)) {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        start(p, if immediate { REQUESTED } else { EARLY });
    }
}

/// Whether the frame's budget is one for all threads together: a thread
/// that waits takes what is left of it and gives back what it did not
/// use. Counted only when a wait had ended, the budget was one per thread:
/// each of the title's five recording threads began its first wait of a
/// frame with nothing counted yet and waited the whole half second, 2.5 s
/// of waiting in every frame in which pipelines were being made (runs
/// 34-49: "2504 ms waiting for pipelines" in each such frame).
/// On by default; `CRIMSON_PIPELINE_WAIT_SHARED=0` counts as before.
fn shared_budget() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_PIPELINE_WAIT_SHARED").is_none_or(|v| v != "0"))
}

/// Waits for `p` while frame `frame` has budget left.
fn wait(p: &Pending, frame: u64) {
    let screen = p.screen && screens_first();
    let budget = if screen { screen_budget() } else { wait_budget() };
    wait_within(p, frame, screen, budget, shared_budget());
}

static SKIPPED_REPEAT: AtomicU64 = AtomicU64::new(0);

fn wait_within(p: &Pending, frame: u64, screen: bool, budget: Duration, shared: bool) {
    if budget.is_zero() {
        return;
    }
    // Keep the ordinary deadline for first-scene producers even if the
    // screen wait was explicitly disabled. Bake and head-map protections
    // remain on their existing paths.
    let repeat_can_skip = !screen && !p.scene_input && !p.protect_head_map;
    // JohnCitizen c7f3c36 ends a cold draw's wait once D3D12 starts building it.
    // A short grace leaves time for the driver's own disk cache. Screen passes,
    // scene producers and compute keep their original deadlines.
    let driver_grace = (repeat_can_skip && !p.screen && p.graphics.is_some()).then_some(Duration::from_millis(20));
    if let (Some(grace), Some(compiling)) = (driver_grace, p.driver_started.get())
        && compiling.elapsed() >= grace
    {
        return;
    }
    if repeat_can_skip && p.missed_wait.load(Ordering::Acquire) {
        let skipped = SKIPPED_REPEAT.fetch_add(1, Ordering::Relaxed) + 1;
        if skipped.is_power_of_two() {
            tracing::info!(skipped, "repeat waits skipped while host pipelines compile");
        }
        return;
    }
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now); of the passes over the screen too.
    static SPENT: [Mutex<(u64, Duration)>; 2] = [const { Mutex::new((u64::MAX, Duration::ZERO)) }; 2];
    let spent_of = &SPENT[usize::from(screen)];
    let left = {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        reserve_wait(&mut spent, frame, budget, shared)
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    let _ = p.wait_until_made(started, left, driver_grace);
    let waited = started.elapsed().min(left);
    if repeat_can_skip && p.made.get().is_none() && waited >= budget / 2 {
        p.missed_wait.store(true, Ordering::Release);
    }
    if waited >= Duration::from_millis(50) {
        static LONG_WAITS: AtomicU64 = AtomicU64::new(0);
        let n = LONG_WAITS.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() || n.is_multiple_of(64) {
            tracing::info!(
                n, ms = waited.as_millis() as u64, made = p.made.get().is_some(),
                skipped_repeat = SKIPPED_REPEAT.load(Ordering::Relaxed), shaders = ?p.shaders,
                "a host pipeline was waited for 50 ms or more"
            );
        }
    }
    if screen && waited > Duration::from_millis(500) {
        tracing::info!(
            ms = waited.as_millis() as u64,
            made = p.made.get().is_some(),
            shaders = ?p.shaders,
            "a pass over the screen was waited for (CRIMSON_SCREEN_WAIT_MS=0: dropped past half a second a frame)"
        );
    }
    {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == frame {
            if shared {
                spent.1 = spent.1.saturating_sub(left - waited);
            } else {
                spent.1 += waited;
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::PipelineWaitUs,
        started.elapsed().as_micros() as u64,
    );
    crate::framelog::add(crate::framelog::T::PipelineWaitUs, started.elapsed().as_micros() as u64);
}

const NOT_QUEUED: u8 = 0;
const EARLY: u8 = 1;
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

/// How many workers may make pipelines at once that are known to take long
/// and that no draw has asked for: a quarter of them. On a fresh cache (a
/// change of the translator or the driver) the early list begins with
/// programs that take tens of seconds each: all 16 workers were in them
/// through the whole of the title's loading, 97 pipelines made in 20 s, and
/// the first minute and a half of the world ran at 0.5 to 1.6 s a frame,
/// dropping up to 2,900 draws a frame (run shaders-1).
/// `CRIMSON_PIPELINE_SLOW=0`: in the order the title creates them, as before.
fn slow_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        if std::env::var_os("CRIMSON_PIPELINE_SLOW").is_some_and(|v| v == "0") {
            usize::MAX
        } else {
            (worker_count(None, std::thread::available_parallelism().map_or(2, |n| n.get())) / 4).max(1)
        }
    })
}

struct Queue {
    /// Requested passes over the screen: before all others, and the only ones
    /// [`SCREEN_WORKERS`] take.
    screen: VecDeque<Arc<Pending>>,
    early: VecDeque<Arc<Pending>>,
    /// Those of the early ones known to take long, and how many of them are
    /// being made ([`slow_limit`]).
    slow: VecDeque<Arc<Pending>>,
    slow_now: usize,
    requested: VecDeque<Arc<Pending>>,
    /// (Fox P, diagnostics) Every pipeline queued and not seen made yet by
    /// [`report`].
    #[cfg(feature = "diagnostics")]
    all: Vec<Arc<Pending>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            #[cfg(feature = "diagnostics")]
            all: Vec::new(),
            screen: VecDeque::new(),
            early: VecDeque::new(),
            slow: VecDeque::new(),
            slow_now: 0,
            requested: VecDeque::new(),
        }
    }

    /// Queues an unrequested pipeline or promotes one queued at creation.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        self.push_as(p, priority, slow_limit() != usize::MAX && super::library::slow(&p.key))
    }

    fn push_as(&mut self, p: &Arc<Pending>, priority: u8, slow: bool) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED && p.protect_head_map {
            self.screen.push_front(p.clone());
        } else if priority == REQUESTED && p.screen && screens_first() {
            self.screen.push_back(p.clone());
        } else if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else if slow {
            self.slow.push_back(p.clone());
        } else {
            self.early.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    fn pop(&mut self, screens_only: bool, slow_limit: usize) -> Option<Arc<Pending>> {
        // An early entry can have been promoted and claimed already.
        let unclaimed = |list: &mut VecDeque<Arc<Pending>>| {
            std::iter::from_fn(|| list.pop_front()).find(|p| p.queue_state.load(Ordering::Relaxed) == EARLY)
        };
        let mut p = self.screen.pop_front();
        if p.is_none() && !screens_only {
            p = self.requested.pop_front().or_else(|| unclaimed(&mut self.early));
            if p.is_none() && self.slow_now < slow_limit {
                p = unclaimed(&mut self.slow);
                if let Some(p) = &p {
                    p.was_slow.store(true, Ordering::Relaxed);
                    self.slow_now += 1;
                }
            }
        }
        let p = p?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();
static SCREENS_AVAILABLE: Condvar = Condvar::new();

/// Start or promote work for a draw without waiting behind the entire early
/// list. Queue changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    if p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            if p.protect_head_map {
                // Keep driver compilation off the title thread even if a
                // worker could not be started.
                if p.made.set(None).is_ok() {
                    FAILED.fetch_add(1, Ordering::Relaxed);
                    tracing::warn!(key = p.key, "could not start a worker for the head blend-shape map");
                    p.notify_waiters();
                }
            } else {
                p.make();
            }
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                let _ = p.queued_at.set(Instant::now());
                queue.all.push(p.clone());
            }
        }
        if priority == REQUESTED && (p.protect_head_map || (p.screen && screens_first())) {
            SCREENS_AVAILABLE.notify_one();
        }
        AVAILABLE.notify_one();
    }
}

/// Workers that make passes over the screen alone, besides the others.
const SCREEN_WORKERS: usize = 2;

fn next(screens_only: bool) -> Arc<Pending> {
    let available = if screens_only { &SCREENS_AVAILABLE } else { &AVAILABLE };
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(p) = queue.pop(screens_only, slow_limit()) {
            return p;
        }
        queue = available.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

/// How many workers make pipelines: `asked` (`CRIMSON_PIPELINE_WORKERS`, 1 to
/// 64), else two thirds of the logical processors, 2 to 16. They run below the
/// title's own threads, and a cold cache queues hundreds at once.
fn worker_count(asked: Option<usize>, processors: usize) -> usize {
    worker_count_for(asked, processors, false)
}

fn worker_count_for(asked: Option<usize>, processors: usize, limited_ram: bool) -> usize {
    match asked {
        Some(n) => n.clamp(1, 64),
        None if limited_ram => (processors * 3 / 4).clamp(2, 8),
        None => (processors * 2 / 3).clamp(2, 16),
    }
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count_for(
            std::env::var("CRIMSON_PIPELINE_WORKERS")
                .ok()
                .and_then(|v| v.trim().parse().ok()),
            std::thread::available_parallelism().map_or(2, |n| n.get()),
            crate::residency::limited_host_ram(),
        );
        tracing::info!(workers, "pipeline workers");
        let screens = if screens_first() { SCREEN_WORKERS } else { 0 };
        WORKERS.store((workers + screens) as u64, Ordering::Relaxed);
        for i in 0..workers + screens {
            let screens_only = i >= workers;
            let spawned = std::thread::Builder::new()
                .name(format!("crimson-pipelines-{i}"))
                .spawn(move || {
                    // Below the title's own threads (loading, recording),
                    // and the streaming one, which is below normal itself
                    // (`CRIMSON_PIPELINE_LOWEST=0`: level with it, as before).
                    let lowest = !screens_only && std::env::var_os("CRIMSON_PIPELINE_LOWEST").is_none_or(|v| v != "0");
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let priority = if lowest { THREAD_PRIORITY_LOWEST } else { THREAD_PRIORITY_BELOW_NORMAL };
                        let _ = SetThreadPriority(GetCurrentThread(), priority);
                    }
                    loop {
                        let p = next(screens_only);
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        // (Fox P) A creation that panics (translator or
                        // driver wrapper) would end this worker and leave the
                        // pipeline "being made" for good: it is made final
                        // without a host pipeline instead, and said once.
                        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.make()));
                        if made.is_err() {
                            FAILED.fetch_add(1, Ordering::Relaxed);
                            tracing::error!(shaders = ?p.shaders, "a host pipeline's creation panicked: it goes without one");
                            let _ = p.made.set(None);
                            p.notify_waiters();
                        }
                        BUSY.fetch_sub(1, Ordering::Relaxed);
                        if p.was_slow.load(Ordering::Relaxed) {
                            let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                            queue.slow_now -= 1;
                            AVAILABLE.notify_one();
                        }
                        if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
                            drained();
                        } else {
                            super::library::save_while_busy();
                        }
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "no pipeline worker");
            } else {
                running = true;
            }
        }
        running
    })
}

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// (Fox P) Creations that ended without a host pipeline since the start;
/// creations ended since the last [`report`]; workers making one now, of all.
static FAILED: AtomicU64 = AtomicU64::new(0);
static MADE_RECENT: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicU64 = AtomicU64::new(0);

/// (Fox P, diagnostics) Pipelines whose draws or dispatches were dropped,
/// followed by [`report`] until they are made and drop nothing.
#[cfg(feature = "diagnostics")]
static DROPPERS: Mutex<Vec<Arc<Pending>>> = Mutex::new(Vec::new());

/// (Fox P, diagnostics) Counts a draw or dispatch of `p` dropped for want of
/// its host pipeline.
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dropped(p: &Arc<Pending>) {
    p.drops.fetch_add(1, Ordering::Relaxed);
    if !p.followed.load(Ordering::Relaxed) && !p.followed.swap(true, Ordering::Relaxed) {
        DROPPERS.lock().unwrap_or_else(|e| e.into_inner()).push(p.clone());
    }
}

/// A program's name as its container carries it (`..._Wrapped`), if any.
#[cfg(feature = "diagnostics")]
fn program_name(container: &[u8]) -> Option<String> {
    const END: &[u8] = b"_Wrapped";
    let at = container.windows(END.len()).position(|w| w == END)?;
    let start = container[..at]
        .iter()
        .rposition(|&b| !(b.is_ascii_alphanumeric() || b == b'_' || b == b':'))
        .map_or(0, |i| i + 1);
    (at - start >= 4).then(|| String::from_utf8_lossy(&container[start..at]).into_owned())
}

/// What `p` is made of, for the report: stage, hash and name if known.
#[cfg(feature = "diagnostics")]
fn describe(p: &Pending) -> String {
    let parts: Vec<String> = p
        .shaders
        .iter()
        .map(|s| match program_name(&s.container) {
            Some(name) => format!("{} {} {name}", s.stage, s.hash),
            None => format!("{} {}", s.stage, s.hash),
        })
        .collect();
    parts.join(" + ")
}

/// Where `p` stands, for the report.
#[cfg(feature = "diagnostics")]
fn state(p: &Pending) -> String {
    if let Some(why) = p.left_out {
        return format!("left out by name ({why})");
    }
    match p.made.get() {
        Some(Some(_)) => "made".into(),
        Some(None) => format!("failed: {}", missing(p).unwrap_or_default()),
        None => match p.queue_state.load(Ordering::Relaxed) {
            NOT_QUEUED => "never queued".into(),
            EARLY => "queued early (no draw asked yet)".into(),
            REQUESTED => "queued, asked for by a draw".into(),
            _ => "compiling".into(),
        },
    }
}

/// (Fox P, diagnostics) The line on pipelines not there, for the frame
/// lines (every few seconds, over `frames` frames): pending ones, failed
/// ones, made of late, the queue and the workers; the ten pipelines whose
/// draws and dispatches were dropped most; and the programs left out by name.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    let frames = frames.max(1.0);
    let now = Instant::now();
    let age = |p: &Pending| p.queued_at.get().map_or(0.0, |t| now.duration_since(*t).as_secs_f64());
    let (pending, requested, oldest, lengths) = {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.all.retain(|p| p.made.get().is_none());
        let requested = queue.all.iter().filter(|p| p.queue_state.load(Ordering::Relaxed) >= REQUESTED).count();
        let oldest = queue.all.iter().map(|p| age(p)).fold(0.0, f64::max);
        let lengths = [queue.screen.len(), queue.requested.len(), queue.early.len(), queue.slow.len()];
        (queue.all.len(), requested, oldest, lengths)
    };
    let mut top: Vec<(u64, Arc<Pending>)> = {
        let mut droppers = DROPPERS.lock().unwrap_or_else(|e| e.into_inner());
        let mut top = Vec::new();
        droppers.retain(|p| {
            let n = p.drops.swap(0, Ordering::Relaxed);
            if n > 0 {
                top.push((n, p.clone()));
            }
            let keep = n > 0 || !matches!(p.made.get(), Some(Some(_)));
            if !keep {
                p.followed.store(false, Ordering::Relaxed);
            }
            keep
        });
        top
    };
    top.sort_by(|a, b| b.0.cmp(&a.0));
    let distinct = top.len();
    let total: u64 = top.iter().map(|t| t.0).sum();
    let shown: Vec<String> = top
        .iter()
        .take(10)
        .map(|(n, p)| {
            let pending_for = if p.made.get().is_none() && p.left_out.is_none() {
                format!(", pending for {:.0} s", age(p))
            } else {
                String::new()
            };
            format!("[{} x {:.1}/frame, {}{pending_for}]", describe(p), *n as f64 / frames, state(p))
        })
        .collect();
    tracing::info!(
        "pipelines pending: {pending} distinct ({requested} asked for by a draw; oldest {oldest:.0} s), failed since the start: {}, \
         made in the last {:.1} frames: {}, queue: screen {} asked {} early {} slow {}, workers busy {} of {}; \
         draws and dispatches dropped per frame for want of a host pipeline: {:.1} of {distinct} pipelines, the most: {}",
        FAILED.load(Ordering::Relaxed),
        frames,
        MADE_RECENT.swap(0, Ordering::Relaxed),
        lengths[0],
        lengths[1],
        lengths[2],
        lengths[3],
        BUSY.load(Ordering::Relaxed),
        WORKERS.load(Ordering::Relaxed),
        total as f64 / frames,
        if shown.is_empty() { "none".to_owned() } else { shown.join(" ") }
    );
    let families: Vec<String> = FAMILIES
        .iter()
        .zip(&FAMILY_RUNS)
        .map(|(name, runs)| {
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| runs[i].swap(0, Ordering::Relaxed) as f64 / frames);
            format!("{name}: dispatches run {a:.1} dropped {b:.1}, indirect run {c:.1} dropped {d:.1}")
        })
        .collect();
    tracing::info!(
        "programs left out by name, per frame: {} (CRIMSON_RT_RESOLVE=1 / CRIMSON_ACTIVATE_RAYS=1: made; both made with CRIMSON_BVH_BUILDER=1 \
         unless =0; CRIMSON_WATER_LIGHT=1 restores water volumetrics)",
        families.join("; ")
    );
}

/// The workers ran out of work: logged after a batch of 10 or more, and
/// the cache saved when its interval is due.
fn drained() {
    use super::library::{EARLY, LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::info!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            started_early = EARLY.load(Ordering::Relaxed),
            "host pipelines all made"
        );
    }
    super::library::save(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_draw_cannot_reopen_the_next_frames_pipeline_wait_budget() {
        for budget in [Duration::from_millis(80), Duration::from_secs(10)] {
            for shared in [true, false] {
                let mut spent = (u64::MAX, Duration::ZERO);
                assert_eq!(reserve_wait(&mut spent, 11, budget, shared), budget);
                if !shared {
                    spent.1 += budget;
                }
                assert_eq!(reserve_wait(&mut spent, 10, budget, shared), Duration::ZERO);
                assert_eq!(spent, (11, budget));
                assert_eq!(reserve_wait(&mut spent, 11, budget, shared), Duration::ZERO);
                assert_eq!(reserve_wait(&mut spent, 12, budget, shared), budget);
            }
        }
    }

    #[test]
    fn worker_count_follows_the_processors_and_the_switch() {
        assert_eq!(worker_count(None, 1), 2);
        assert_eq!(worker_count(None, 24), 16);
        assert_eq!(worker_count(None, 64), 16);
        assert_eq!(worker_count(Some(0), 24), 1);
        assert_eq!(worker_count(Some(20), 24), 20);
        assert_eq!(worker_count_for(None, 8, true), 6);
        assert_eq!(worker_count_for(None, 16, true), 8);
        assert_eq!(worker_count_for(None, 24, true), 8);
        assert_eq!(worker_count_for(Some(12), 8, true), 12);
    }

    /// A first use queues the pipeline and, within the budget, gets the
    /// worker's answer (here: no host pipeline for no shaders).
    #[test]
    fn first_use_is_made_by_a_worker() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert!(ready(&p).is_none());
        assert_ne!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)));
    }

    #[test]
    fn completing_a_pipeline_does_not_need_another_pipelines_wait_lock() {
        let pending = Pending::new(Vec::new(), None);
        let held = pending.done.0.lock().unwrap();
        let (send, finished) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let other = Pending::new(Vec::new(), None);
            other.make();
            send.send(other.made.get().is_some()).unwrap();
        });
        let result = finished.recv_timeout(Duration::from_secs(5));
        drop(held);
        worker.join().unwrap();
        assert_eq!(result, Ok(true));
        assert!(pending.made.get().is_none());
    }

    #[test]
    fn an_ordinary_wait_stops_at_the_driver_but_a_protected_wait_retains_its_deadline() {
        let p = Pending::new(Vec::new(), None);
        let (send, early) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let result = p.wait_until_made(Instant::now(), Duration::from_secs(4), Some(Duration::ZERO));
                send.send(result.is_none()).unwrap();
            });
            p.driver_started.set(Instant::now()).unwrap();
            p.notify_waiters();
            assert_eq!(early.recv_timeout(Duration::from_secs(2)), Ok(true));
            scope.spawn(|| p.make());
            assert!(matches!(p.wait_until_made(Instant::now(), Duration::from_secs(3), None), Some(None)));
        });
    }

    /// (Fox P) A pipeline left out by name is told as such, never as
    /// "being made"; one never queued names the variant.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn left_out_pipelines_are_not_being_made() {
        let mut p = Pending::new(Vec::new(), None);
        p.left_out = Some("test");
        p.family = Some(0);
        let p = Arc::new(p);
        assert!(ready(&p).is_none());
        let why = missing(&p).unwrap();
        assert!(why.starts_with("left out by name: CS_RaytracingResolve"), "{why}");
        let q = Pending::new(Vec::new(), None);
        assert!(missing(&q).unwrap().contains("variant"));
        q.queue_state.store(MAKING, Ordering::Relaxed);
        assert_eq!(missing(&q).unwrap(), "being made");
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn program_names_are_read_from_the_container() {
        assert_eq!(
            program_name(b"\0\x01billboard_nobump:CS_RaytracingResolve_a56bfb9c_Wrapped\0").as_deref(),
            Some("billboard_nobump:CS_RaytracingResolve_a56bfb9c")
        );
        assert_eq!(program_name(b"nothing here"), None);
    }

    #[test]
    fn pending_pipeline_is_recorded_for_the_next_launch() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "pending-pipeline-test".to_owned();
        // Simulate a worker that has taken the job but cannot finish it yet.
        p.queue_state.store(MAKING, Ordering::Relaxed);
        let p = Arc::new(p);

        assert!(!super::super::library::wanted_early(&p.key));
        assert!(ready(&p).is_none());
        assert!(p.made.get().is_none());
        assert!(super::super::library::wanted_early(&p.key));
    }

    #[test]
    fn draws_promote_early_pipelines_without_claiming_them_twice() {
        let earlier = Arc::new(Pending::new(Vec::new(), None));
        let promoted = Arc::new(Pending::new(Vec::new(), None));
        let requested = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();

        assert_eq!(queue.push(&earlier, EARLY), Some(true));
        assert_eq!(queue.push(&promoted, EARLY), Some(true));
        assert_eq!(queue.push(&requested, REQUESTED), Some(true));
        assert_eq!(queue.push(&promoted, REQUESTED), Some(false));
        assert_eq!(queue.push(&promoted, REQUESTED), None);

        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &requested));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &promoted));
        assert_eq!(queue.push(&promoted, REQUESTED), None);
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &earlier));
        assert!(queue.pop(false, 1).is_none());
    }

    #[test]
    fn pipelines_known_to_take_long_leave_workers_for_the_others() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (long, longer, asked, quick) = (new(), new(), new(), new());
        let mut queue = Queue::new();
        for p in [&long, &longer, &asked] {
            assert_eq!(queue.push_as(p, EARLY, true), Some(true));
        }
        assert_eq!(queue.push_as(&quick, EARLY, false), Some(true));
        // The quick one first, then one long one at a time; one a draw asks
        // for waits for nobody.
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &quick));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &long));
        assert!(queue.pop(false, 1).is_none());
        assert_eq!(queue.push_as(&asked, REQUESTED, true), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &asked));
        assert!(!asked.was_slow.load(Ordering::Relaxed));
        assert!(queue.pop(false, 1).is_none());
        queue.slow_now -= 1;
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &longer));
        assert!(queue.pop(false, 1).is_none());
    }

    #[test]
    fn head_map_uses_the_priority_queue_and_observes_completed_failures() {
        let shader = |stage: &'static str, hash: &str| Arc::new(Shader {
            stage,
            hash: hash.to_owned(),
            container: Vec::new(),
            ambient: None,
            water_tile_writer: false,
            translated: OnceLock::new(),
            oversized_mesh: OnceLock::new(),
            linked: Mutex::default(),
        });
        let mut head = Pending::new(vec![shader("compute", HEAD_MAP_SHADER)], None);
        assert!(head.head_map);
        assert!(!Pending::new(vec![shader("pixel", HEAD_MAP_SHADER)], None).head_map);
        assert!(!Pending::new(vec![shader("compute", "0000000000000000")], None).head_map);
        head.protect_head_map = true;
        let head = Arc::new(head);

        let other = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();
        assert_eq!(queue.push(&other, REQUESTED), Some(true));
        assert_eq!(queue.push(&head, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &head));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &other));

        let began = Instant::now();
        assert!(head.wait_until_made(began, Duration::from_millis(2), None).is_none());
        assert!(began.elapsed() >= Duration::from_millis(2));
        assert!(head.made.set(None).is_ok());
        head.notify_waiters();
        assert!(matches!(head.wait_until_made(began, Duration::from_millis(2), None), Some(None)));
    }

    /// Passes over the screen go before all others, and workers of their own
    /// take nothing else.
    #[test]
    fn passes_over_the_screen_go_first() {
        let of = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            Arc::new(p)
        };
        let (world, screen) = (of(false), of(true));
        let mut queue = Queue::new();
        assert_eq!(queue.push(&world, REQUESTED), Some(true));
        assert_eq!(queue.push(&screen, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &screen));
        assert!(queue.pop(true, 1).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &world));
    }

    #[test]
    fn parse_wait_budget_defaults_to_80_and_reads_overrides() {
        assert_eq!(parse_wait_budget_ms(None), 80);
        assert_eq!(parse_wait_budget_ms(Some(" 120 ")), 120);
        assert_eq!(parse_wait_budget_ms(Some("0")), 0);
        assert_eq!(parse_wait_budget_ms(Some("bad")), 80);
    }

    #[test]
    fn timed_out_background_pipelines_skip_repeat_waits_without_starving_scene_inputs() {
        let ordinary = Pending::new(Vec::new(), None);
        let mut scene = Pending::new(Vec::new(), None);
        scene.scene_input = true;
        let budget = Duration::from_millis(20);
        wait_within(&ordinary, 900_001, false, budget, true);
        assert!(ordinary.missed_wait.load(Ordering::Acquire));
        let before = SKIPPED_REPEAT.load(Ordering::Relaxed);
        wait_within(&ordinary, 900_002, false, budget, true);
        assert!(SKIPPED_REPEAT.load(Ordering::Relaxed) > before);

        wait_within(&scene, 900_003, false, budget, true);
        assert!(!scene.missed_wait.load(Ordering::Acquire));
        let screen = Pending::new(Vec::new(), None);
        wait_within(&screen, 900_004, true, budget, true);
        assert!(!screen.missed_wait.load(Ordering::Acquire));
    }
}
