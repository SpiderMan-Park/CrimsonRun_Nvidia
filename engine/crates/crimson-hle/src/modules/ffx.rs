//! Observe FidelityFX dispatches while the title's upscaler runs normally.

use std::ffi::c_void;
use std::sync::OnceLock;

#[cfg(feature = "diagnostics")]
mod trace;
#[cfg(feature = "diagnostics")]
pub use trace::{enable_ffx_size_trace, note_dynamic_lookup, report_size_trace};
#[cfg(feature = "diagnostics")]
pub use crimson_gpu::ffx_size_trace_enabled;

pub const LOADER: &str = "amd_fidelityfx_loader_xbox.dll";
pub const SYMBOL: &str = "ffxDispatch";
const UPSCALE: u64 = 0x0001_0001;

#[repr(C)]
struct Header {
    kind: u64,
    next: *const Header,
}

#[repr(C)]
struct Resource {
    resource: *const c_void,
    description: [u32; 8],
    state: u32,
}

#[repr(C)]
struct Upscale {
    header: Header,
    list: *const c_void,
    colour: Resource,
    depth: Resource,
    motion: Resource,
    exposure: Resource,
    reactive: Resource,
    composition: Resource,
    output: Resource,
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    render: [u32; 2],
    upscale: [u32; 2],
    enable_sharpening: u8,
    sharpness: f32,
    frame_time_delta: f32,
    pre_exposure: f32,
    reset: u8,
    camera_near: f32,
    camera_far: f32,
    camera_fov: f32,
    view_to_meters: f32,
    flags: u32,
}

const _: () = assert!(size_of::<Resource>() == 48);
const _: () = assert!(std::mem::offset_of!(Upscale, output) == 0x138);
const _: () = assert!(std::mem::offset_of!(Upscale, render) == 0x178);
const _: () = assert!(std::mem::offset_of!(Upscale, upscale) == 0x180);

type Dispatch = unsafe extern "system" fn(*mut *mut c_void, *const Header) -> u32;
static REAL: OnceLock<Dispatch> = OnceLock::new();

/// Register a mapped export before binding the title's imports.
///
/// # Safety
/// The address is the title loader's ffxDispatch function and remains mapped.
pub unsafe fn register(address: usize) {
    // SAFETY: the caller resolved the original ffxDispatch export.
    let original = unsafe { std::mem::transmute::<usize, Dispatch>(address) };
    let _ = REAL.set(original);
}

#[cfg(feature = "diagnostics")]
pub fn original_dispatch_address() -> Option<usize> {
    REAL.get().map(|&original| original as *const () as usize)
}

pub fn dispatch_address() -> Option<usize> {
    REAL.get().map(|_| dispatch as *const () as usize)
}

extern "system" fn dispatch(context: *mut *mut c_void, desc: *const Header) -> u32 {
    #[cfg(feature = "diagnostics")]
    let sample = trace::enter();
    let Some(original) = REAL.get() else {
        #[cfg(feature = "diagnostics")]
        if let Some(call) = sample {
            call.finish(None, desc);
        }
        return 1;
    };
    // SAFETY: the pointers and dispatch type are supplied by the title's FidelityFX call.
    let result = unsafe { original(context, desc) };
    #[cfg(feature = "diagnostics")]
    if let Some(call) = sample {
        call.finish(Some(result), desc);
    }
    if !crimson_gpu::fg::active() {
        return result;
    }
    // SAFETY: the title keeps the description alive through this dispatch.
    let Some(header) = (unsafe { desc.as_ref() }) else {
        return result;
    };
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        tracing::info!(
            kind = header.kind,
            result,
            "frame generation: title FidelityFX dispatch observed"
        )
    });
    if result != 0 || header.kind != UPSCALE {
        return result;
    }
    // SAFETY: an upscale description has the layout selected by its header.
    let upscale = unsafe { &*desc.cast::<Upscale>() };
    let extent = |axis: usize| {
        let colour = upscale.colour.description[axis + 2];
        match (upscale.render[axis], colour) {
            (0, colour) => colour,
            (size, 0) => size,
            (size, colour) => size.min(colour),
        }
    };
    crimson_gpu::fg::note_upscale(crimson_gpu::fg::UpscaleFrame {
        depth: upscale.depth.resource as usize,
        motion: upscale.motion.resource as usize,
        render: [extent(0), extent(1)],
        jitter: upscale.jitter,
        motion_scale: upscale.motion_scale,
        near: upscale.camera_near,
        far: upscale.camera_far,
        fov: upscale.camera_fov,
        reset: upscale.reset != 0,
    });
    result
}

#[cfg(feature = "diagnostics")]
fn active_region(active: [u32; 2], resource: [u32; 2]) -> Option<[u32; 2]> {
    // A missing size (e.g. the context's default upscale size) does not
    // establish an active region from this dispatch.
    if active.contains(&0) || resource.contains(&0) {
        return None;
    }
    Some([active[0].min(resource[0]), active[1].min(resource[1])])
}

#[cfg(all(test, feature = "diagnostics"))]
mod tests {
    use super::active_region;

    #[test]
    fn ffx_regions_keep_unpadded_dimensions_and_unknown_defaults() {
        assert_eq!(active_region([1280, 720], [1280, 736]), Some([1280, 720]));
        assert_eq!(
            active_region([1920, 1080], [1920, 1072]),
            Some([1920, 1072])
        );
        assert_eq!(active_region([0, 0], [1920, 1088]), None);
        assert_eq!(active_region([1280, 720], [0, 0]), None);
    }
}
