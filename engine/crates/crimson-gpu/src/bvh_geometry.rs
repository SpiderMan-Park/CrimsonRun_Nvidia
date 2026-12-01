//! Make the geometry buffers of packed BLAS structures available to the
//! rehydration shaders, which read the source addresses from the descriptor.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows::core::Interface;

use crate::host::HostList;
use crate::memory::TITLE_ADDRESS_END;
use crate::object::This;

const REHYDRATE: &str = "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@PEB_K@Z";

const BUILD_DESC_BYTES: usize = 48;
const GEOMETRY_DESC_BYTES: usize = 56;
const MAX_DESCS: u32 = 4096;
const PAGE: u64 = 64 << 10;
const MAX_GEOMETRY_BYTES: u64 = 16 << 20;

static REAL_REHYDRATE: AtomicUsize = AtomicUsize::new(0);

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        crate::pipeline::builder_allowed()
            && std::env::var_os("CRIMSON_BVH_GEOMETRY_READY").is_none_or(|value| value != "0")
    })
}

/// Wrap the named rehydration export of the title's loaded XboxBvhBuilder.
pub fn hook(symbol: &str, address: usize) -> Option<usize> {
    if symbol != REHYDRATE || address == 0 || !enabled() {
        return None;
    }
    REAL_REHYDRATE.store(address, Relaxed);
    Some(rehydrate as *const () as usize)
}

type Rehydrate = extern "system" fn(*mut c_void, This, u32, *const u8, *const u64) -> i32;

struct Batch {
    title_list: This,
    pages: Vec<(u64, u64)>,
    native_list: Cell<usize>,
}

thread_local! {
    static BATCH: RefCell<Option<Batch>> = const { RefCell::new(None) };
}

extern "system" fn rehydrate(
    this: *mut c_void,
    list: This,
    n: u32,
    descs: *const u8,
    sizes: *const u64,
) -> i32 {
    let address = REAL_REHYDRATE.load(Relaxed);
    // SAFETY: hook() publishes the original builder export before binding this wrapper.
    let original: Rehydrate = unsafe { std::mem::transmute(address) };
    if !crate::list::is_recording_list(list) {
        return original(this, list, n, descs, sizes);
    }
    let pages = geometry_pages(n, descs as u64);
    if pages.is_empty() {
        return original(this, list, n, descs, sizes);
    }
    let batch = Batch {
        title_list: list,
        pages,
        native_list: Cell::new(0),
    };
    let previous = BATCH.with(|active| active.replace(Some(batch)));
    let result = original(this, list, n, descs, sizes);
    BATCH.with(|active| active.replace(previous));
    result
}

/// Prepare each batch on the native list that records it.
pub(crate) fn with_pages(list: &HostList, f: impl FnOnce(&[(u64, u64)])) {
    BATCH.with(|active| {
        let active = active.borrow();
        let Some(batch) = active.as_ref() else { return };
        if !crate::list::host_list(batch.title_list).is_some_and(|title| std::ptr::eq(title, list))
        {
            return;
        }
        let native = list.list.as_raw() as usize;
        if batch.native_list.replace(native) != native {
            f(&batch.pages);
        }
    });
}

fn read<const N: usize>(at: u64) -> Option<[u8; N]> {
    if at == 0 || at.checked_add(N as u64).is_none() {
        return None;
    }
    let mut bytes = [0; N];
    crate::host::read_into(at as *const u8, &mut bytes).then_some(bytes)
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn page_range(address: u64, bytes: u64) -> Option<(u64, u64)> {
    let end = TITLE_ADDRESS_END as u64;
    if !(1 << 32..end).contains(&address) || bytes == 0 {
        return None;
    }
    Some((
        address / PAGE,
        address.saturating_add(bytes).min(end).div_ceil(PAGE),
    ))
}

/// Geometry sizes include the margin for the title's packed index and vertex
/// streams from VIctory-NVIDIA 6e2e3a5. Return coalesced 64 KiB page ranges.
fn geometry_pages(n: u32, descs: u64) -> Vec<(u64, u64)> {
    let mut pages = Vec::new();
    let mut include = |at, bytes| pages.extend(page_range(at, bytes));
    for index in 0..u64::from(n.min(MAX_DESCS)) {
        let Some(at) = descs.checked_add(index * BUILD_DESC_BYTES as u64) else {
            break;
        };
        let Some(desc) = read::<BUILD_DESC_BYTES>(at) else {
            continue;
        };
        let count = u32_at(&desc, 16);
        let layout = u32_at(&desc, 20);
        let start = u64_at(&desc, 24);
        // D3D12 bottom-level structure, using a geometry array or pointer array.
        if u32_at(&desc, 8) != 1 || count > MAX_DESCS || start == 0 || layout > 1 {
            continue;
        }
        for k in 0..u64::from(count) {
            let step = if layout == 1 {
                8
            } else {
                GEOMETRY_DESC_BYTES as u64
            };
            let Some(mut address) = start.checked_add(k * step) else {
                break;
            };
            if layout == 1 {
                let Some(pointer) = read::<8>(address) else {
                    continue;
                };
                address = u64::from_le_bytes(pointer);
            }
            let Some(geometry) = read::<GEOMETRY_DESC_BYTES>(address) else {
                continue;
            };
            if u32_at(&geometry, 0) != 0 {
                continue; // Geometry type TRIANGLES.
            }
            let indices = u64::from(u32_at(&geometry, 24));
            let vertices = u64::from(u32_at(&geometry, 28));
            include(u64_at(&geometry, 8), 48);
            if indices != 0 {
                include(
                    u64_at(&geometry, 32),
                    (indices * 4 + PAGE).min(MAX_GEOMETRY_BYTES),
                );
            }
            if vertices != 0 {
                let stride = u64_at(&geometry, 48).max(8);
                let bytes = vertices
                    .max(indices)
                    .saturating_mul(stride)
                    .saturating_add(PAGE);
                include(u64_at(&geometry, 40), bytes.min(MAX_GEOMETRY_BYTES));
            }
        }
    }
    pages.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (first, end) in pages {
        if let Some(last) = merged.last_mut().filter(|last| last.1 >= first) {
            last.1 = last.1.max(end);
        } else {
            merged.push((first, end));
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(layout: u32) {
        let base = 0x7_1000_0000u64;
        let mut geometry = [0; GEOMETRY_DESC_BYTES];
        geometry[8..16].copy_from_slice(&(base + 32).to_le_bytes());
        geometry[24..28].copy_from_slice(&12u32.to_le_bytes());
        geometry[28..32].copy_from_slice(&5u32.to_le_bytes());
        geometry[32..40].copy_from_slice(&(base + PAGE).to_le_bytes());
        geometry[40..48].copy_from_slice(&(base + 2 * PAGE).to_le_bytes());
        geometry[48..56].copy_from_slice(&8u64.to_le_bytes());
        let pointers = [geometry.as_ptr() as u64];
        let source = if layout == 1 {
            pointers.as_ptr() as u64
        } else {
            geometry.as_ptr() as u64
        };
        let mut desc = [0; BUILD_DESC_BYTES * 2];
        for element in desc.chunks_exact_mut(BUILD_DESC_BYTES) {
            element[8..12].copy_from_slice(&1u32.to_le_bytes());
            element[16..20].copy_from_slice(&1u32.to_le_bytes());
            element[20..24].copy_from_slice(&layout.to_le_bytes());
            element[24..32].copy_from_slice(&source.to_le_bytes());
        }
        assert_eq!(
            geometry_pages(2, desc.as_ptr() as u64),
            vec![(base / PAGE, base / PAGE + 4)],
        );
    }

    #[test]
    fn collects_and_merges_triangle_pages_in_both_layouts() {
        check(0);
        check(1);
        assert_eq!(page_range(0, 1), None);
        assert_eq!(page_range(TITLE_ADDRESS_END as u64, 1), None);
    }
}
