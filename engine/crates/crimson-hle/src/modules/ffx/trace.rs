//! Counts the observed dispatch path from process start. Frame selection
//! determines the window label, never whether a call is inspected.

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::System::{
    Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess,
};

use super::{Header, LOADER, UPSCALE, Upscale};

const INITIAL_CALLS: u64 = 8;
const OTHER_SAMPLES: u32 = 16;
const VALID_SAMPLES: u32 = 32;
const KIND_LIMIT: usize = 16;

#[derive(Clone, Copy, Default)]
struct Counts {
    entered: u64,
    original_missing: u64,
    returned: u64,
    null_desc: u64,
    unreadable_header: u64,
    kind_seen: u64,
    upscale: u64,
    title_failed: u64,
    success_without_size: u64,
    upscale_success_without_size: u64,
    valid_size: u64,
}

impl Counts {
    fn finish(&mut self, row: &ResultRow) {
        let Some(result) = row.result else {
            self.original_missing += 1;
            return;
        };
        self.returned += 1;
        self.null_desc += u64::from(row.null_desc);
        self.unreadable_header += u64::from(!row.null_desc && row.kind.is_none());
        self.kind_seen += u64::from(row.kind.is_some());
        let upscale = row.kind == Some(UPSCALE);
        self.upscale += u64::from(upscale);
        if result != 0 {
            self.title_failed += 1;
        } else if row.valid() {
            self.valid_size += 1;
        } else {
            self.success_without_size += 1;
            self.upscale_success_without_size += u64::from(upscale);
        }
    }
}

#[derive(Clone, Copy)]
struct Valid {
    frame: u64,
    call: u64,
    render_size: [u32; 2],
    upscale_size: [u32; 2],
}

#[derive(Clone, Copy, Default)]
struct Scope {
    counts: Counts,
    first_valid: Option<Valid>,
    last_valid: Option<Valid>,
    valid_rows: u32,
    other_rows: u32,
}

impl Scope {
    fn finish(&mut self, row: &ResultRow) {
        self.counts.finish(row);
        if let Some(valid) = row.valid_sample() {
            if self.first_valid.is_none_or(|first| valid.call < first.call) {
                self.first_valid = Some(valid);
            }
            if self.last_valid.is_none_or(|last| valid.call > last.call) {
                self.last_valid = Some(valid);
            }
        }
    }

    fn sample(&mut self, valid: bool) -> bool {
        let (used, limit) = if valid {
            (&mut self.valid_rows, VALID_SAMPLES)
        } else {
            (&mut self.other_rows, OTHER_SAMPLES)
        };
        if *used >= limit {
            return false;
        }
        *used += 1;
        true
    }

    fn report(self, frame: u64, reason: &str, through_call: u64, scope: &str) {
        let c = self.counts;
        tracing::info!(
            pid = std::process::id(),
            frame,
            reason,
            through_call,
            scope,
            entered = c.entered,
            returned = c.returned,
            original_missing = c.original_missing,
            in_flight = c.entered - c.returned - c.original_missing,
            null_desc = c.null_desc,
            unreadable_header = c.unreadable_header,
            kind_seen = c.kind_seen,
            upscale = c.upscale,
            other_kind = c.kind_seen - c.upscale,
            title_failed = c.title_failed,
            success_without_size = c.success_without_size,
            upscale_success_without_size = c.upscale_success_without_size,
            valid_size = c.valid_size,
            "FidelityFX dispatch totals"
        );
        if let (Some(first), Some(last)) = (self.first_valid, self.last_valid) {
            tracing::info!(
                pid = std::process::id(), frame, reason, through_call, scope,
                first_frame = first.frame, first_call = first.call,
                first_render_size = ?first.render_size, first_upscale_size = ?first.upscale_size,
                last_frame = last.frame, last_call = last.call,
                last_render_size = ?last.render_size, last_upscale_size = ?last.upscale_size,
                "FidelityFX valid size range"
            );
        }
    }
}

#[derive(Clone, Copy, Default)]
struct KindCount {
    kind: u64,
    returned: u64,
    title_failed: u64,
}

#[derive(Default)]
struct Stats {
    process: Scope,
    windows: [Scope; 2],
    kinds: [KindCount; KIND_LIMIT],
    kinds_used: usize,
    unlisted_kind_calls: u64,
}

static STATS: Mutex<Option<Stats>> = Mutex::new(None);

pub fn enable_ffx_size_trace() {
    crimson_gpu::enable_ffx_size_trace(|frame| report(frame, "title_present"));
}

pub fn report_size_trace(reason: &'static str) {
    if crimson_gpu::ffx_size_trace_enabled() {
        let (frame, _) = crimson_gpu::ffx_size_trace_point();
        report(frame, reason);
    }
}

fn report(frame: u64, reason: &str) {
    let (process, windows, kinds, kinds_used, unlisted) = {
        let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
        let s = stats.get_or_insert_with(Stats::default);
        (
            s.process,
            s.windows,
            s.kinds,
            s.kinds_used,
            s.unlisted_kind_calls,
        )
    };
    let through_call = process.counts.entered;
    process.report(frame, reason, through_call, "process");
    windows[1].report(frame, reason, through_call, "in_window");
    windows[0].report(frame, reason, through_call, "outside_window");
    let kinds: Vec<_> = kinds[..kinds_used]
        .iter()
        .map(|k| (k.kind, k.returned, k.title_failed))
        .collect();
    tracing::info!(
        pid = std::process::id(),
        frame,
        reason,
        through_call,
        ?kinds,
        unlisted_kind_calls = unlisted,
        "FidelityFX kind totals (kind, returned, title_failed)"
    );
}

/// Sampling may call Win32 and tracing. Keep the original call's thread error
/// state on entry and on return.
struct LastError(u32);

impl LastError {
    fn save() -> Self {
        // SAFETY: reads this thread's last error.
        Self(unsafe { GetLastError() })
    }
}

impl Drop for LastError {
    fn drop(&mut self) {
        // SAFETY: restores this thread's last error.
        unsafe { SetLastError(self.0) };
    }
}

#[derive(Clone, Copy)]
pub(super) struct Call {
    frame: u64,
    call: u64,
    in_window: bool,
}

pub(super) fn enter() -> Option<Call> {
    if !crimson_gpu::ffx_size_trace_enabled() {
        return None;
    }
    let _error = LastError::save();
    let sample = {
        let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
        let s = stats.get_or_insert_with(Stats::default);
        s.process.counts.entered += 1;
        let call = s.process.counts.entered;
        let (frame, in_window) = crimson_gpu::ffx_size_trace_point();
        s.windows[usize::from(in_window)].counts.entered += 1;
        Call {
            frame,
            call,
            in_window,
        }
    };
    if sample.call <= INITIAL_CALLS {
        tracing::info!(
            pid = std::process::id(),
            frame = sample.frame,
            call = sample.call,
            in_window = sample.in_window,
            "FidelityFX wrapper entry"
        );
    }
    Some(sample)
}

impl Call {
    pub(super) fn finish(self, result: Option<u32>, desc: *const Header) {
        let _error = LastError::save();
        let row = ResultRow::observe(self, result, desc);
        let emit = {
            let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
            let s = stats.get_or_insert_with(Stats::default);
            s.process.finish(&row);
            s.count_kind(&row);
            let window = &mut s.windows[usize::from(self.in_window)];
            window.finish(&row);
            window.sample(row.valid())
        };
        if emit {
            row.emit();
        }
    }
}

impl Stats {
    fn count_kind(&mut self, row: &ResultRow) {
        let (Some(kind), Some(result)) = (row.kind, row.result) else {
            return;
        };
        let at = self.kinds[..self.kinds_used]
            .iter()
            .position(|t| t.kind == kind);
        let index = match at {
            Some(index) => index,
            None if self.kinds_used < KIND_LIMIT => {
                let index = self.kinds_used;
                self.kinds[index].kind = kind;
                self.kinds_used += 1;
                index
            }
            None => {
                self.unlisted_kind_calls += 1;
                return;
            }
        };
        self.kinds[index].returned += 1;
        self.kinds[index].title_failed += u64::from(result != 0);
    }
}

struct ResultRow {
    sample: Call,
    kind: Option<u64>,
    null_desc: bool,
    result: Option<u32>,
    status: &'static str,
    sizes: Option<Sizes>,
}

impl ResultRow {
    fn observe(sample: Call, result: Option<u32>, desc: *const Header) -> Self {
        let null_desc = desc.is_null();
        // The first word is the kind for every dispatch header. A failed
        // dispatch can have an unreadable description, so use a checked copy.
        // SAFETY: a u64 admits every bit pattern.
        let kind = if result.is_some() {
            unsafe { copy_known(desc.cast::<u64>()) }
        } else {
            None
        };
        let sizes = if result == Some(0) && kind == Some(UPSCALE) {
            // SAFETY: this known kind selects Upscale. Its fields use only
            // integers, floats and raw pointers. Nothing follows a pointer.
            unsafe { copy_known(desc.cast::<Upscale>()) }.map(Sizes::from)
        } else {
            None
        };
        let status = match (result, kind, &sizes) {
            (None, _, _) => "original_missing",
            (Some(n), _, _) if n != 0 => "title_failed",
            (_, None, _) if null_desc => "null_desc",
            (_, None, _) => "unreadable_header",
            (_, Some(UPSCALE), None) => "unreadable_upscale_layout",
            (_, Some(UPSCALE), Some(sizes)) => sizes.status(),
            _ => "other_kind",
        };
        Self {
            sample,
            kind,
            null_desc,
            result,
            status,
            sizes,
        }
    }

    fn valid(&self) -> bool {
        self.status == "valid"
    }

    fn valid_sample(&self) -> Option<Valid> {
        let sizes = self.sizes.as_ref().filter(|_| self.valid())?;
        Some(Valid {
            frame: self.sample.frame,
            call: self.sample.call,
            render_size: sizes.render_size,
            upscale_size: sizes.upscale_size,
        })
    }

    fn emit(&self) {
        let Call {
            frame,
            call,
            in_window,
        } = self.sample;
        let fg_active = crimson_gpu::fg::active();
        let pid = std::process::id();
        let kind = self.kind;
        let status = self.status;
        if let (Some(sizes), Some(result)) = (&self.sizes, self.result) {
            let Sizes {
                render_size,
                upscale_size,
                colour_resource,
                depth_resource,
                motion_resource,
                output_resource,
                colour_id,
                output_id,
                command_list_id,
            } = *sizes;
            let message = if self.valid() {
                "FidelityFX upscale dimensions"
            } else {
                "FidelityFX upscale without valid dimensions"
            };
            tracing::info!(
                pid, frame, call, in_window, ?kind, result, fg_active, status, ?render_size, ?upscale_size,
                render_source = "ffx_renderSize", upscale_source = "ffx_upscaleSize",
                resource_size_source = "ffx_resource_description", view_size_source = "unavailable",
                colour_id, output_id, command_list_id,
                ?colour_resource, ?depth_resource, ?motion_resource, ?output_resource,
                colour_region = ?super::active_region(render_size, colour_resource),
                depth_region = ?super::active_region(render_size, depth_resource),
                motion_region_if_render = ?super::active_region(render_size, motion_resource),
                motion_region_if_display = ?super::active_region(upscale_size, motion_resource),
                output_region = ?super::active_region(upscale_size, output_resource),
                "{message}"
            );
        } else {
            tracing::info!(pid, frame, call, in_window, ?kind, result = ?self.result, fg_active, status,
                null_desc = self.null_desc, "FidelityFX dispatch sample");
        }
    }
}

struct Sizes {
    render_size: [u32; 2],
    upscale_size: [u32; 2],
    colour_resource: [u32; 2],
    depth_resource: [u32; 2],
    motion_resource: [u32; 2],
    output_resource: [u32; 2],
    colour_id: usize,
    output_id: usize,
    command_list_id: usize,
}

impl From<Upscale> for Sizes {
    fn from(u: Upscale) -> Self {
        let size = |r: &super::Resource| [r.description[2], r.description[3]];
        Self {
            render_size: u.render,
            upscale_size: u.upscale,
            colour_resource: size(&u.colour),
            depth_resource: size(&u.depth),
            motion_resource: size(&u.motion),
            output_resource: size(&u.output),
            colour_id: u.colour.resource as usize,
            output_id: u.output.resource as usize,
            command_list_id: u.list as usize,
        }
    }
}

impl Sizes {
    fn status(&self) -> &'static str {
        let fits = |[w, h]: [u32; 2], [rw, rh]: [u32; 2]| w <= rw && h <= rh;
        if self.render_size.contains(&0) {
            "missing_render_size"
        } else if self.upscale_size.contains(&0) {
            "missing_upscale_size"
        } else if self.colour_id == 0 || !fits(self.render_size, self.colour_resource) {
            "render_outside_colour"
        } else if self.output_id == 0 || !fits(self.upscale_size, self.output_resource) {
            "upscale_outside_output"
        } else {
            "valid"
        }
    }
}

/// A kernel copy lets the diagnostic report unreadable memory without
/// introducing an access fault. T must admit every bit pattern.
unsafe fn copy_known<T>(at: *const T) -> Option<T> {
    if at.is_null() {
        return None;
    }
    let mut value = MaybeUninit::<T>::uninit();
    let mut read = 0;
    // SAFETY: both buffers have exactly the requested size. Win32 checks
    // the source pages and writes only to the stack buffer.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at.cast(),
            value.as_mut_ptr().cast(),
            size_of::<T>(),
            &mut read,
        )
    };
    // SAFETY: the whole buffer was written and all its bit patterns are valid.
    (ok != 0 && read == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// Observes the result of the existing HLE GetProcAddress path without
/// substituting the wrapper at that entry point.
pub fn note_dynamic_lookup(module: usize, name: *const u8, target: *mut c_void) {
    if !crimson_gpu::ffx_size_trace_enabled() {
        return;
    }
    let _error = LastError::save();
    let original = super::original_dispatch_address();
    let wrapper = super::dispatch_address();
    let address = target as usize;
    let (is_original, is_wrapper) = (original == Some(address), wrapper == Some(address));
    let named = || {
        const SYMBOL_NUL: &[u8; 12] = b"ffxDispatch\0";
        // SAFETY: a byte array admits every bit pattern. The copy checks
        // the source and is only made on the known loader's name lookups.
        (name as usize) >= 0x1_0000
            && unsafe { copy_known(name.cast::<[u8; 12]>()) }.as_ref() == Some(SYMBOL_NUL)
    };
    if !(is_original
        || is_wrapper
        || (crate::runtime::image_named(LOADER) == Some(module) && named()))
    {
        return;
    }
    static ROWS: AtomicU32 = AtomicU32::new(0);
    let row = ROWS.fetch_add(1, Relaxed);
    if row < 16 {
        let (frame, in_window) = crimson_gpu::ffx_size_trace_point();
        tracing::info!(
            pid = std::process::id(),
            frame,
            in_window,
            module,
            dll = LOADER,
            symbol = super::SYMBOL,
            resolved = !target.is_null(),
            target = address,
            is_original,
            is_wrapper,
            "FidelityFX dynamic lookup (HLE GetProcAddress)"
        );
    } else if row == 16 {
        tracing::warn!("FidelityFX dynamic lookup sample limit reached");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_rollup_retains_outside_window_valid_and_counts_non_size_returns() {
        let sample = |frame, call, in_window| Call {
            frame,
            call,
            in_window,
        };
        let sizes = || Sizes {
            render_size: [2560, 1440],
            upscale_size: [3840, 2160],
            colour_resource: [2560, 1472],
            output_resource: [3840, 2176],
            depth_resource: [2560, 1472],
            motion_resource: [2560, 1472],
            colour_id: 1,
            output_id: 2,
            command_list_id: 3,
        };
        let mut invalid = sizes();
        invalid.render_size = [0, 0];
        assert_eq!(invalid.status(), "missing_render_size");
        let mut outside = Scope::default();
        outside.counts.entered = 3;
        for (frame, call, result, sizes) in [
            (80, 3, 0, Some(sizes())),
            (70, 1, 0, Some(sizes())),
            (75, 2, 1, None),
        ] {
            let status = sizes.as_ref().map_or("title_failed", Sizes::status);
            outside.finish(&ResultRow {
                sample: sample(frame, call, false),
                kind: Some(UPSCALE),
                null_desc: false,
                result: Some(result),
                status,
                sizes,
            });
        }
        assert_eq!(outside.first_valid.unwrap().call, 1);
        assert_eq!(outside.last_valid.unwrap().frame, 80);
        assert_eq!(outside.counts.returned, 3);
        assert_eq!(
            (
                outside.counts.upscale,
                outside.counts.title_failed,
                outside.counts.valid_size
            ),
            (3, 1, 2)
        );
    }
}
