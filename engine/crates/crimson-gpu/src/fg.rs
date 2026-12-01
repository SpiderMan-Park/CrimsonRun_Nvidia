//! DLSS Frame Generation through NVIDIA Streamline, adapted from VIctory-NVIDIA.
//!
//! `CRIMSON_FRAME_GEN=2|3|4` (frames shown per rendered one; unset or 1: off) with the SDK's
//! signed DLLs in `CRIMSON_STREAMLINE_DIR` (sl.interposer, sl.common, sl.dlss_g, sl.reflex,
//! sl.pcl, nvngx_dlssg). NVIDIA's licence: for own use only, never pushed.
//!
//! - [`start`] (from the presenter, before its swap chain): `slInit`, `slSetD3DDevice`, Reflex
//!   low latency, and the factory upgraded to Streamline's proxy, so that the swap chain made
//!   from it is the proxy that generates frames at `Present`.
//! - Observe FidelityFX inputs while letting the title's own upscaler run normally.
//! - [`present_start`] / [`present_end`] around the proxy's `Present`, with inputs taken
//!   from the submitting frame before it can move on to the next one.
//!
//! The title gives no camera matrices: they are made from the title's field of view, the
//! upscale's near/far and the render size, the camera standing still (its motion is in the
//! motion vectors). Frame indices are the presents so far: the upscale of a frame is recorded
//! before its present.

use std::ffi::CString;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::IDXGIFactory2;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::Interface;

use crate::streamline as sl;

/// Frames to generate per rendered frame (1 = 2x .. 5 = 6x), 0: off, as `CRIMSON_FRAME_GEN`
/// says now (the F1 menu changes it while running).
fn wanted_now() -> u32 {
    std::env::var("CRIMSON_FRAME_GEN")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(0, |n| n.clamp(1, 6) - 1)
}

/// [`wanted_now`] at the start: whether Streamline is started at all (its proxy swap chain is
/// made once; with it, the amount and off/on change while running).
pub(crate) fn wanted() -> u32 {
    static N: OnceLock<u32> = OnceLock::new();
    *N.get_or_init(|| {
        let n = wanted_now();
        // Not together with the ray-tracing structure builder: each runs at about 15 frames a
        // second alone and the two at 0.1 (11/26 r_rtE/F/G: from the moment Streamline has its
        // first constants in the world, recording takes seconds a frame; Reflex off and no
        // generated frames change nothing). `CRIMSON_FG_WITH_RT=1` starts it anyway.
        let rt = std::env::var_os("CRIMSON_BVH_BUILDER").is_some_and(|v| v == "1");
        let forced = std::env::var_os("CRIMSON_FG_WITH_RT").is_some_and(|v| v == "1");
        if n > 0 && rt && !forced {
            tracing::warn!("frame generation: not started with ray tracing on (together they run at 0.1 frames a second); CRIMSON_FG_WITH_RT=1 starts it anyway");
            return 0;
        }
        n
    })
}

/// `CRIMSON_FG_REFLEX=0`: Reflex left off and its sleep not taken (to tell its cost from the rest).
fn reflex_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CRIMSON_FG_REFLEX").is_none_or(|v| v != "0"))
}

struct State {
    sl: sl::Sl,
    /// Frames to generate as last given to DLSS-G (0: turned off); none before the first present.
    set: Option<u32>,
    /// The most frames this card generates per rendered one, as DLSS-G says; 0: not asked yet.
    most: u32,
    told: u32,
    rearm: Rearm,
}

/// Track a regression from working frame generation on this swap chain.
/// Based on VIctory-NVIDIA #592, using Crimson's existing sampled state.
#[derive(Default)]
struct Rearm {
    generated: bool,
    single_polls: u32,
}

impl Rearm {
    fn observe(&mut self, eligible: bool, shown: u32, limit: u32) -> bool {
        if eligible && shown > 1 {
            self.generated = true;
        }
        if !eligible || !self.generated || shown != 1 || limit == 0 {
            self.single_polls = 0;
            return false;
        }
        self.single_polls += 1;
        if self.single_polls < limit {
            return false;
        }
        self.single_polls = 0;
        true
    }
}

fn rearm_polls(interval: u32) -> u32 {
    static PRESENTS: OnceLock<u32> = OnceLock::new();
    PRESENTS.get_or_init(|| {
        std::env::var("CRIMSON_FRAMEGEN_REARM")
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(90)
    }).div_ceil(interval)
}

fn generation_options(frames: u32) -> sl::DLSSGOptions {
    sl::DLSSGOptions {
        mode: if frames == 0 { sl::DLSSGMode::eOff } else { sl::DLSSGMode::eOn },
        numFramesToGenerate: frames.max(1),
        flags: sl::DLSSGFlags::eRetainResourcesWhenOff,
        ..Default::default()
    }
}

static STATE: OnceLock<Option<Mutex<State>>> = OnceLock::new();
static PROXY_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Presents so far: the index of the frame being made.
static FRAME: AtomicU32 = AtomicU32::new(1);
const VIEWPORT: sl::ViewportHandle = sl::ViewportHandle::new(0);

/// Let 3D work settle before generating frames. The configured wait is a
/// ceiling, while a steady run with real depth and motion can start sooner.
const STEADY_FRAME_TIME: Duration = Duration::from_millis(50);
const STEADY_FRAMES: u8 = 24;
const MINIMUM_WARMUP: Duration = Duration::from_secs(2);
static WARMUP_COMPLETE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct UpscaleWarmup {
    first: Option<Instant>,
    previous: Option<Instant>,
    steady: u8,
}

impl UpscaleWarmup {
    fn observe(&mut self, now: Instant, has_upscale: bool, has_inputs: bool, delay: Duration) -> Option<&'static str> {
        if has_upscale {
            self.first.get_or_insert(now);
        }
        let elapsed = now.checked_duration_since(self.first?)?;
        self.steady = if has_inputs
            && self.previous.and_then(|previous| now.checked_duration_since(previous))
                .is_some_and(|span| span <= STEADY_FRAME_TIME)
        {
            self.steady.saturating_add(1)
        } else {
            0
        };
        self.previous = has_inputs.then_some(now);
        if elapsed >= MINIMUM_WARMUP && self.steady >= STEADY_FRAMES {
            Some("steady 3D inputs")
        } else if elapsed >= delay {
            Some("maximum warm-up elapsed")
        } else {
            None
        }
    }
}

fn warmup_delay() -> Duration {
    static DELAY: OnceLock<Duration> = OnceLock::new();
    *DELAY.get_or_init(|| {
        let seconds = std::env::var("CRIMSON_FG_WARMUP_SECONDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        Duration::from_secs(seconds)
    })
}

fn warmup_pending() -> bool {
    !warmup_delay().is_zero() && !WARMUP_COMPLETE.load(Ordering::Relaxed)
}

fn observe_warmup(has_upscale: bool, has_inputs: bool) -> bool {
    if !warmup_pending() {
        return false;
    }
    static WARMUP: OnceLock<Mutex<UpscaleWarmup>> = OnceLock::new();
    let delay = warmup_delay();
    let mut warmup = WARMUP.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
    if warmup.first.is_none() && has_upscale {
        tracing::info!(maximum_seconds = delay.as_secs(), "frame generation: waiting for steady 3D inputs");
    }
    if let Some(reason) = warmup.observe(Instant::now(), has_upscale, has_inputs, delay) {
        WARMUP_COMPLETE.store(true, Ordering::Relaxed);
        tracing::info!(reason, "frame generation: 3D warm-up completed");
    }
    !WARMUP_COMPLETE.load(Ordering::Relaxed)
}

fn state() -> Option<&'static Mutex<State>> {
    STATE.get().and_then(|s| s.as_ref())
}

fn init(device: &ID3D12Device) -> anyhow::Result<State> {
    let dir = std::env::var_os("CRIMSON_STREAMLINE_DIR")
        .ok_or_else(|| anyhow::anyhow!("CRIMSON_STREAMLINE_DIR is not set"))?;
    // SAFETY: NVIDIA's signed interposer from the SDK folder the launcher names.
    let mut s = unsafe { sl::Sl::load(std::path::Path::new(&dir)) }?;
    let features = sl::FG_FEATURES;
    static ENGINE: OnceLock<(CString, CString)> = OnceLock::new();
    let (version, project) = ENGINE.get_or_init(|| {
        (
            CString::new("1.0").unwrap_or_default(),
            CString::new("5e2f9a3c-1b7d-4c8e-9a6f-0d3b2c1e4f57").unwrap_or_default(),
        )
    });
    let logs: Vec<u16> = std::env::temp_dir()
        .join("crimson-sl")
        .as_os_str()
        .encode_wide_z();
    let _ = std::fs::create_dir_all(std::env::temp_dir().join("crimson-sl"));
    let pref = sl::Preferences {
        logLevel: sl::LogLevel::eDefault,
        pathToLogsAndData: logs.as_ptr(),
        logMessageCallback: Some(sl::log_to_tracing),
        flags: sl::PreferenceFlags::MANUAL_HOOKING_FRAME_TAGS,
        featuresToLoad: features.as_ptr(),
        numFeaturesToLoad: features.len() as u32,
        engine: sl::EngineType::eCustom,
        engineVersion: version.as_ptr(),
        projectId: project.as_ptr(),
        renderAPI: sl::RenderAPI::eD3D12,
        ..Default::default()
    };
    // SAFETY: every pointer in `pref` lives through the call (SL copies them); the log
    // callback is a static function.
    unsafe { s.init(&pref) }
        .ok()
        .map_err(|e| anyhow::anyhow!("slInit: {e}"))?;
    // SAFETY: the host's live native device.
    unsafe { s.set_d3d_device(device.as_raw()) }
        .ok()
        .map_err(|e| anyhow::anyhow!("slSetD3DDevice: {e}"))?;
    // SAFETY: a plain query of a live device.
    let luid = unsafe { device.GetAdapterLuid() };
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&luid.LowPart.to_le_bytes());
    bytes[4..].copy_from_slice(&luid.HighPart.to_le_bytes());
    let supported = s.is_feature_supported(sl::kFeatureDLSS_G, Some(&bytes));
    if !supported.is_ok() {
        anyhow::bail!("DLSS-G is not supported here: {supported}");
    }
    s.resolve_feature_functions()?;
    let reflex = sl::ReflexOptions {
        mode: if reflex_on() {
            sl::ReflexMode::eLowLatency
        } else {
            sl::ReflexMode::eOff
        },
        ..Default::default()
    };
    let r = s.reflex_set_options(&reflex);
    if !r.is_ok() {
        tracing::warn!(result = %r, "frame generation: Reflex not set");
    }
    Ok(State {
        sl: s,
        set: None,
        most: 0,
        told: 0,
        rearm: Rearm::default(),
    })
}

trait WideZ {
    fn encode_wide_z(&self) -> Vec<u16>;
}
impl WideZ for std::ffi::OsStr {
    fn encode_wide_z(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain([0]).collect()
    }
}

/// Before the presenter's swap chain is made: starts Streamline (once) and gives back the
/// factory to make it from, the proxy if frame generation is wanted and could start.
pub(crate) fn start(device: &ID3D12Device, factory: IDXGIFactory2) -> IDXGIFactory2 {
    if wanted() == 0 {
        return factory;
    }
    let state = STATE.get_or_init(|| match init(device) {
        Ok(s) => {
            tracing::info!(frames = wanted() + 1, "frame generation: Streamline started");
            Some(Mutex::new(s))
        }
        Err(e) => {
            tracing::warn!(error = %e, "frame generation: Streamline did not start; presenting without it");
            None
        }
    });
    let Some(state) = state else { return factory };
    let s = state.lock().unwrap_or_else(|e| e.into_inner());
    let mut raw = factory.as_raw();
    // SAFETY: a live factory; the call puts a new proxy (with its own reference) in `raw` and
    // leaves ours to the native one.
    let r = unsafe { s.sl.upgrade_interface(&mut raw) };
    if !r.is_ok() || raw.is_null() {
        tracing::warn!(result = %r, "frame generation: the factory was not upgraded");
        disable_proxy();
        return factory;
    }
    PROXY_ACTIVE.store(true, Ordering::Relaxed);
    // SAFETY: SL's proxy, an IDXGIFactory2 with one reference, now ours.
    unsafe { IDXGIFactory2::from_raw(raw) }
}

/// Inputs from the title's original FidelityFX dispatch.
#[derive(Clone, Copy)]
pub struct UpscaleFrame {
    pub depth: usize,
    pub motion: usize,
    pub render: [u32; 2],
    pub jitter: [f32; 2],
    pub motion_scale: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub fov: f32,
    pub reset: bool,
}

static LATEST: Mutex<Option<UpscaleFrame>> = Mutex::new(None);

/// Record the metadata and both resource handles together.
pub fn note_upscale(frame: UpscaleFrame) {
    if !active() || frame.depth == 0 || frame.motion == 0 || frame.render.contains(&0) {
        return;
    }
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        tracing::info!(render = ?frame.render, "frame generation: captured original FidelityFX inputs");
    });
    let mut latest = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    *latest = Some(frame);
}

fn constants(l: &UpscaleFrame) -> sl::Constants {
    let (w, h) = (l.render[0].max(1) as f32, l.render[1].max(1) as f32);
    let inverted = l.near > l.far;
    let (n, f) = (
        l.near.min(l.far).max(1e-3),
        l.near.max(l.far).min(1e6).max(l.near.min(l.far) + 1.0),
    );
    let fov = if (0.05..3.1).contains(&l.fov) {
        l.fov
    } else {
        60f32.to_radians()
    };
    let scale = |value: f32| {
        if value.is_finite() && value != 0.0 {
            value
        } else {
            1.0
        }
    };
    let ys = 1.0 / (fov / 2.0).tan();
    let xs = ys / (w / h);
    let (c, d) = if inverted {
        (n / (n - f), -n * f / (n - f))
    } else {
        (f / (f - n), -n * f / (f - n))
    };
    sl::Constants {
        cameraViewToClip: sl::float4x4::from_rows([
            [xs, 0.0, 0.0, 0.0],
            [0.0, ys, 0.0, 0.0],
            [0.0, 0.0, c, 1.0],
            [0.0, 0.0, d, 0.0],
        ]),
        clipToCameraView: sl::float4x4::from_rows([
            [1.0 / xs, 0.0, 0.0, 0.0],
            [0.0, 1.0 / ys, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0 / d],
            [0.0, 0.0, 1.0, -c / d],
        ]),
        clipToPrevClip: sl::float4x4::identity(),
        prevClipToClip: sl::float4x4::identity(),
        jitterOffset: sl::float2::new(l.jitter[0], l.jitter[1]),
        mvecScale: sl::float2::new(scale(l.motion_scale[0]) / w, scale(l.motion_scale[1]) / h),
        cameraPinholeOffset: sl::float2::new(0.0, 0.0),
        cameraPos: sl::float3::new(0.0, 0.0, 0.0),
        cameraUp: sl::float3::new(0.0, 1.0, 0.0),
        cameraRight: sl::float3::new(1.0, 0.0, 0.0),
        cameraFwd: sl::float3::new(0.0, 0.0, 1.0),
        cameraNear: n,
        cameraFar: f,
        cameraFOV: fov,
        cameraAspectRatio: w / h,
        depthInverted: inverted.into(),
        cameraMotionIncluded: sl::Boolean::eTrue,
        motionVectors3D: sl::Boolean::eFalse,
        reset: l.reset.into(),
        motionVectorsJittered: sl::Boolean::eTrue,
        ..Default::default()
    }
}

pub(crate) struct PresentTexture {
    pub(crate) resource: ID3D12Resource,
    pub(crate) state: u32,
    pub(crate) extent: sl::Extent,
}

pub(crate) struct PresentInputs {
    upscale: Option<UpscaleFrame>,
    waiting: bool,
    pub(crate) textures: [Option<PresentTexture>; 3],
}

/// Take one frame's inputs by ownership so that later upscale calls cannot
/// change which resources or constants the present thread sees.
pub(crate) fn take_present_inputs(
    hudless: Option<(&ID3D12Resource, u32, [u32; 2])>,
) -> PresentInputs {
    // Menus and other presents without an upscale have no valid depth or
    // motion vectors for this frame. Consume the metadata before looking up
    // its resources so those presents send null tags to Streamline.
    let latest = LATEST.lock().unwrap_or_else(|e| e.into_inner()).take();
    let has_upscale = latest.is_some();
    let mut textures = [None, None, None];
    let upscale = latest.and_then(|frame| {
        let extent = sl::Extent { top: 0, left: 0, width: frame.render[0], height: frame.render[1] };
        let look = |address| {
            let copy = crate::resource::peek_copy(address as crate::object::This)?;
            let state = crate::host::legal_state(&copy.texture, copy.state.load(Ordering::Relaxed));
            Some(PresentTexture { resource: copy.texture.clone(), state, extent })
        };
        textures[0] = Some(look(frame.depth)?);
        textures[1] = Some(look(frame.motion)?);
        textures[2] = hudless.map(|(resource, state, [width, height])| PresentTexture {
            resource: resource.clone(),
            state,
            extent: sl::Extent { top: 0, left: 0, width, height },
        });
        Some(frame)
    });
    let waiting = observe_warmup(has_upscale, upscale.is_some());
    if waiting || upscale.is_none() {
        return PresentInputs { upscale: None, waiting, textures: [None, None, None] };
    }
    PresentInputs { upscale, waiting, textures }
}

/// Runs on the thread that owns the next Streamline proxy present.
pub(crate) fn present_start(inputs: &PresentInputs) {
    let Some(state) = state() else { return };
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    let index = FRAME.load(Ordering::Relaxed);
    let waiting = inputs.waiting;
    // The amount, at the first present and whenever the menu changed it (looked at twice a second
    // or so): no restart, the proxy swap chain stays.
    if s.set.is_none() || index % 8 == 0 {
        let have_inputs = inputs.upscale.is_some();
        let already_enabled = s.set.is_some_and(|frames| frames > 0);
        let asked = if waiting || !(have_inputs || already_enabled) { 0 } else { wanted_now() };
        // No more than the card and driver generate (DLSS 4.5 gives up to 5 here: 6x).
        // Asked once here (each question restarts Streamline's count of presented frames).
        if s.most == 0 {
            s.most = match s.sl.dlssg_get_state(&VIEWPORT, None) {
                Ok(st) if st.numFramesToGenerateMax > 0 => st.numFramesToGenerateMax,
                _ => 1,
            };
        }
        let want = asked.min(s.most);
        if s.set != Some(want) {
            if want != asked {
                tracing::warn!(
                    asked = asked + 1,
                    given = want + 1,
                    "frame generation: more than this card generates; its most is used"
                );
            }
            let r = s.sl.dlssg_set_options(&VIEWPORT, &generation_options(want));
            tracing::info!(result = %r, frames = want + 1, "frame generation: amount set (1 = off)");
            s.set = Some(want);
            s.rearm = Rearm::default();
            if want == 0 {
                SHOWN.store(1, Ordering::Relaxed);
            }
        }
    }
    PRESENT_TAGGED.store(false, Ordering::Relaxed);
    let Ok(token) = s.sl.new_frame_token(Some(index)) else { return };
    for marker in [
        sl::PCLMarker::eSimulationStart,
        sl::PCLMarker::eSimulationEnd,
        sl::PCLMarker::eRenderSubmitStart,
        sl::PCLMarker::eRenderSubmitEnd,
    ] {
        let _ = s.sl.pcl_set_marker(marker, token);
    }
    let types = [sl::kBufferTypeDepth, sl::kBufferTypeMotionVectors, sl::kBufferTypeHUDLessColor];
    let mut resources = inputs.textures.each_ref().map(|input| {
        input.as_ref().map(|input| sl::Resource::d3d12_tex2d(input.resource.as_raw(), input.state))
    });
    let mut tags = types.map(sl::ResourceTag::null);
    for (i, resource) in resources.iter_mut().enumerate() {
        if let (Some(resource), Some(input)) = (resource, &inputs.textures[i]) {
            tags[i] = sl::ResourceTag::new(resource, types[i], sl::ResourceLifecycle::eValidUntilPresent, Some(input.extent));
        }
    }
    let constants_result = inputs.upscale.as_ref().map(|frame| s.sl.set_constants(&constants(frame), token, &VIEWPORT));
    // SAFETY: the frame owns the resources through Present. Their states
    // match the list sent ahead of this Present on the same direct queue.
    let tags_result = unsafe { s.sl.set_tag_for_frame(token, &VIEWPORT, &tags, std::ptr::null_mut()) };
    if let Some(constants_result) = constants_result {
        if (!constants_result.is_ok() || !tags_result.is_ok()) && s.told < 5 {
            s.told += 1;
            tracing::warn!(constants = %constants_result, tags = %tags_result, index, "frame generation: constants or tags refused");
        }
        PRESENT_TAGGED.store(constants_result.is_ok() && tags_result.is_ok(), Ordering::Relaxed);
    }
    let _ = s.sl.pcl_set_marker(sl::PCLMarker::ePresentStart, token);
}

/// The present now ending had constants and tags.
static PRESENT_TAGGED: AtomicBool = AtomicBool::new(false);

pub(crate) struct InputFence {
    fence: ID3D12Fence,
    value: u64,
}

impl InputFence {
    pub(crate) fn complete(&self) -> bool {
        // SAFETY: Streamline supplied this D3D12 fence after Present and we hold a reference.
        unsafe { self.fence.GetCompletedValue() >= self.value }
    }
}

/// Right after the proxy's `Present`: the next frame's index, Reflex's sleep, and now and then
/// what the generator says of itself.
pub(crate) fn present_end(hwnd: HWND, presented: bool, snapshot: bool) -> Option<InputFence> {
    if !active() {
        return None;
    }
    let state = state()?;
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    let index = FRAME.load(Ordering::Relaxed);
    if let Ok(token) = s.sl.new_frame_token(Some(index)) {
        let _ = s.sl.pcl_set_marker(sl::PCLMarker::ePresentEnd, token);
    }
    let tagged = PRESENT_TAGGED.swap(false, Ordering::Relaxed);
    // For the frame-rate texts: frames shown per rendered one, as Streamline says of the last
    // present (r_cgbj41: 1 over 30 presents with the window not focused, so not a running count;
    // DLSS-G generates nothing while the window is not focused).
    const POLL: u32 = 10;
    let poll = index % POLL == 0;
    let mut completion = None;
    if poll || snapshot {
        match s.sl.dlssg_get_state(&VIEWPORT, None) {
            Ok(st) => {
                if snapshot {
                    let raw = st.inputsProcessingCompletionFence;
                    let value = st.lastPresentInputsProcessingCompletionFenceValue;
                    // SAFETY: in D3D12 this is a borrowed ID3D12Fence from the
                    // active Streamline context. Clone it before releasing that context lock.
                    if value != 0 && let Some(fence) = unsafe { ID3D12Fence::from_raw_borrowed(&raw) } {
                        completion = Some(InputFence { fence: fence.clone(), value });
                    }
                }
                if poll {
                    let per = if st.status.0 == 0 {
                        st.numFramesActuallyPresented.clamp(1, 6)
                    } else {
                        1
                    };
                    let previous = SHOWN.swap(per, Ordering::Relaxed);
                    if (per > 1 && per != previous)
                        || index % 600 == 0
                        || (index / POLL).is_power_of_two()
                    {
                        tracing::info!(
                            index,
                            tagged,
                            status = st.status.0,
                            presented = st.numFramesActuallyPresented,
                            per,
                            max = st.numFramesToGenerateMax,
                            "frame generation: state (status 0 = working; 2 Reflex, 8 constants)"
                        );
                    }
                    let eligible = presented
                        && tagged
                        && st.status.0 == 0
                        && s.set.is_some_and(|n| n > 0)
                        // SAFETY: query only, on the existing swap chain's window.
                        && unsafe { GetForegroundWindow() } == hwnd;
                    if s.rearm.observe(eligible, st.numFramesActuallyPresented, rearm_polls(POLL)) {
                        let result = s.sl.dlssg_set_options(&VIEWPORT, &generation_options(0));
                        if result.is_ok() {
                            // present_start retries the requested amount on the next frame.
                            s.set = None;
                            s.rearm = Rearm::default();
                            SHOWN.store(1, Ordering::Relaxed);
                        }
                        tracing::warn!(index, result = %result, "frame generation: rearming after only one frame was shown");
                    }
                }
            }
            Err(e) if poll => {
                s.rearm.single_polls = 0;
                SHOWN.store(1, Ordering::Relaxed);
                if index % 600 == 0 {
                    tracing::warn!(error = %e, "frame generation: no state");
                }
            }
            Err(_) => {}
        }
    }
    let next = index + 1;
    FRAME.store(next, Ordering::Relaxed);
    // Reflex paces the next frame here.
    if reflex_on()
        && !warmup_pending()
        && let Ok(token) = s.sl.new_frame_token(Some(next))
    {
        let _ = s.sl.reflex_sleep(token);
    }
    completion
}

pub(crate) fn before_resize() {
    let Some(state) = state() else { return };
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    if s.set.is_some_and(|frames| frames != 0) {
        if s.sl.dlssg_set_options(&VIEWPORT, &generation_options(0)).is_ok() {
            s.set = None;
            SHOWN.store(1, Ordering::Relaxed);
        }
    }
}
/// Frames shown per frame rendered (1 without generation working), as Streamline last said.
static SHOWN: AtomicU32 = AtomicU32::new(1);

/// For the frame-rate texts: frames shown per frame rendered; 1 when generation is off or failing.
pub(crate) fn shown_per_frame() -> u32 {
    if active() {
        SHOWN.load(Ordering::Relaxed).max(1)
    } else {
        1
    }
}

/// Whether Streamline is presenting (the presenter's swap chain is its proxy).
pub fn active() -> bool {
    PROXY_ACTIVE.load(Ordering::Relaxed)
}

pub(crate) fn disable_proxy() {
    PROXY_ACTIVE.store(false, Ordering::Relaxed);
    SHOWN.store(1, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{LATEST, Rearm, UpscaleFrame, UpscaleWarmup, take_present_inputs};

    #[test]
    fn warmup_ends_early_only_with_a_steady_stream_of_actual_inputs() {
        let base = Instant::now();
        let delay = Duration::from_secs(70);
        let mut warmup = UpscaleWarmup::default();
        assert_eq!(warmup.observe(base, false, false, delay), None);
        let first = base + Duration::from_secs(80);
        assert_eq!(warmup.observe(first, true, false, delay), None);
        for n in 1..50 {
            assert_eq!(warmup.observe(first + Duration::from_millis(40 * n), true, true, delay), None);
        }
        assert_eq!(warmup.observe(first + Duration::from_secs(2), true, true, delay), Some("steady 3D inputs"));

        let mut slow = UpscaleWarmup::default();
        for n in 0..350 {
            assert_eq!(slow.observe(base + Duration::from_millis(200 * n), true, true, delay), None);
        }
        assert_eq!(slow.observe(base + delay, true, true, delay), Some("maximum warm-up elapsed"));
    }

    #[test]
    fn a_present_does_not_carry_an_old_upscale_into_the_next_frame() {
        let frame = UpscaleFrame {
            depth: 0,
            motion: 0,
            render: [1280, 720],
            jitter: [0.0; 2],
            motion_scale: [1.0; 2],
            near: 0.1,
            far: 1000.0,
            fov: 1.0,
            reset: false,
        };
        *LATEST.lock().unwrap() = Some(frame);
        let invalid = take_present_inputs(None);
        assert!(invalid.textures.iter().all(Option::is_none));
        assert!(LATEST.lock().unwrap().is_none(), "the present consumes the captured frame");
        let without_upscale = take_present_inputs(None);
        assert!(without_upscale.upscale.is_none());
        assert!(without_upscale.textures.iter().all(Option::is_none));
    }

    #[test]
    fn rearm_requires_previously_working_generation_and_a_sustained_stall() {
        let mut rearm = Rearm::default();
        for _ in 0..12 {
            assert!(!rearm.observe(true, 1, 9));
        }
        assert!(!rearm.observe(true, 4, 9));
        for _ in 0..8 {
            assert!(!rearm.observe(true, 1, 9));
        }
        assert!(rearm.observe(true, 1, 9));
        assert!(!rearm.observe(true, 1, 9));
    }

    #[test]
    fn rearm_ignores_an_interrupted_or_disabled_stall() {
        let mut rearm = Rearm::default();
        assert!(!rearm.observe(true, 2, 2));
        assert!(!rearm.observe(true, 1, 2));
        assert!(!rearm.observe(false, 1, 2));
        assert!(!rearm.observe(true, 1, 2));
        assert!(!rearm.observe(true, 0, 2));
        assert!(!rearm.observe(true, 1, 0));
        assert!(!rearm.observe(true, 1, 2));
        assert!(!rearm.observe(true, 2, 2));
        assert!(!rearm.observe(true, 1, 2));
        assert!(rearm.observe(true, 1, 2));
    }
}
