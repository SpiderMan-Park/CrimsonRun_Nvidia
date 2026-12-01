//! Which processors our own threads run on, where a processor has two kinds
//! of cores. `cpu_sets` and `keep_on_fast_cores` are fxceless/victory-fork's
//! (`framelog.rs`, commit 0b0074e0, GPL-3.0-or-later, as this).

use std::sync::{Mutex, OnceLock, atomic::{AtomicU64, Ordering::Relaxed}};

/// The system's processor sets of group 0: id, efficiency class (higher is
/// faster), and logical processor index.
fn cpu_sets() -> Vec<(u32, u8, u8)> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above; the buffer holds `bytes` bytes, aligned for the records.
    let ok = unsafe { GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), bytes, &mut bytes, GetCurrentProcess(), 0) };
    let mut sets = Vec::new();
    let mut at = 0usize;
    while ok != 0 && at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
        // SAFETY: a record inside the buffer; each says its own size.
        let info = unsafe { &*(buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        if info.Size == 0 {
            break;
        }
        // SAFETY: the record's type is CpuSet (the only one there is).
        let set = unsafe { &info.Anonymous.CpuSet };
        if set.Group == 0 {
            sets.push((set.Id, set.EfficiencyClass, set.LogicalProcessorIndex));
        }
        at += info.Size as usize;
    }
    sets
}

/// The sets of the fastest class, if there are slower ones too.
fn fast_of(sets: &[(u32, u8, u8)]) -> Vec<u32> {
    let best = sets.iter().map(|c| c.1).max().unwrap_or(0);
    let fast: Vec<u32> = sets.iter().filter(|c| c.1 == best).map(|c| c.0).collect();
    if fast.len() == sets.len() { Vec::new() } else { fast }
}

type Topology = (Vec<(u32, u8, u8)>, Vec<u32>);

fn topology() -> &'static Topology {
    static SETS: OnceLock<Topology> = OnceLock::new();
    SETS.get_or_init(|| {
        let sets = cpu_sets();
        let fast = fast_of(&sets);
        (sets, fast)
    })
}

/// VIctoryUnified 74f4035 / VIctory-reloaded c214714: keep the
/// submission thread on a fast core the title has left idle and use the
/// unclaimed slow cores for list translation when enough are available.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Submit,
    List,
}

static TITLE_PINS: AtomicU64 = AtomicU64::new(0);
static WORKERS: Mutex<Vec<(usize, Role)>> = Mutex::new(Vec::new());

fn reserved_ids(sets: &[(u32, u8, u8)], fast: &[u32], pins: u64, role: Role) -> Vec<u32> {
    if pins == 0 || fast.is_empty() {
        return Vec::new();
    }
    let available: Vec<_> = sets
        .iter()
        .filter_map(|&(id, _, number)| {
            let is_fast = fast.contains(&id);
            (number < 64 && (pins >> number) & 1 == 0 && is_fast == (role == Role::Submit))
                .then_some(id)
        })
        .collect();
    if role == Role::List && available.len() < 4 {
        Vec::new()
    } else {
        available
    }
}

/// Call only for a title affinity change that Windows actually accepted.
pub fn note_title_affinity(mask: usize, group: u16) {
    if group != 0 || stage() == 0 {
        return;
    }
    let (sets, fast) = topology();
    if fast.is_empty() {
        return;
    }
    let group_mask = sets.iter().filter(|c| c.2 < 64).fold(0u64, |all, c| all | 1 << c.2);
    let mask = mask as u64 & group_mask;
    if mask == 0 || mask == group_mask {
        return;
    }
    let previous = TITLE_PINS.fetch_or(mask, Relaxed);
    if previous | mask != previous {
        let workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        for &(handle, role) in workers.iter() {
            place(handle, role);
        }
    }
}

struct Registered(usize);

impl Drop for Registered {
    fn drop(&mut self) {
        let mut workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        workers.retain(|&(handle, _)| handle != self.0);
        // SAFETY: registration owns this OpenThread handle.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
    }
}

thread_local! {
    static REGISTRATION: std::cell::Cell<Option<Registered>> = const {
        std::cell::Cell::new(None)
    };
}

fn register(role: Role) {
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_SET_LIMITED_INFORMATION};
    // SAFETY: the id is the current thread's, and registration owns the result.
    let handle = unsafe { OpenThread(THREAD_SET_LIMITED_INFORMATION, 0, GetCurrentThreadId()) };
    if handle.is_null() {
        return;
    }
    let registration = Registered(handle as usize);
    {
        let mut workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        workers.push((registration.0, role));
        place(registration.0, role);
    }
    REGISTRATION.with(|slot| slot.set(Some(registration)));
}

fn place(handle: usize, role: Role) {
    use windows_sys::Win32::System::Threading::SetThreadSelectedCpuSets;
    let (sets, fast) = topology();
    let available = reserved_ids(sets, fast, TITLE_PINS.load(Relaxed), role);
    let (name, selected): (&str, &[u32]) = match role {
        Role::Submit => ("submission", if available.is_empty() { fast } else { &available }),
        Role::List => ("list translation", if available.is_empty() && stage() >= 3 { fast } else { &available }),
    };
    let ids = if selected.is_empty() { std::ptr::null() } else { selected.as_ptr() };
    // SAFETY: a retained thread handle and ids from the current topology.
    let ok = unsafe { SetThreadSelectedCpuSets(handle as _, ids, selected.len() as u32) };
    if ok != 0 && !available.is_empty() {
        tracing::info!(worker = name, processors = ?available, "placed Crimson workers beside the title's pinned threads");
    }
}

/// `CRIMSON_FAST_CORES`: 0: no thread asks; 1: the threads a frame waits for
/// one by one; 2 (the default): the threads they share their work with too;
/// 3: those that work beside the rest as well (lists translated, descriptors
/// made): more threads by then than the fast cores run at a time, while the
/// slow ones stood idle.
fn stage() -> u32 {
    static STAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *STAGE.get_or_init(|| std::env::var("CRIMSON_FAST_CORES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}

/// Asks the system to run the calling thread, which a frame waits for, on
/// the fast cores only, where the processor has two kinds. That fork's submit
/// thread was found on a slow one in 1,529 looks of 24,021. (A selection of
/// processors is a preference the scheduler keeps unless nothing of it is
/// free.) The title's threads are not asked for.
pub(crate) fn keep_on_fast_cores(what: &str) {
    ask(what, 1);
}

/// [`keep_on_fast_cores`] for one of the threads a submission's preparing or
/// a landing shares its work with.
pub(crate) fn keep_helper_on_fast_cores(what: &str) {
    ask(what, 2);
}

/// [`keep_on_fast_cores`] for one of many threads whose work is ahead of what
/// a frame waits for.
pub(crate) fn keep_many_on_fast_cores(what: &str) {
    ask(what, 3);
}

fn ask(what: &str, from: u32) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadSelectedCpuSets};
    let (sets, fast) = topology();
    if fast.is_empty() || stage() == 0 {
        return;
    }
    if let Some(role) = match what {
        "crimson-submit" => Some(Role::Submit),
        "crimson-list" => Some(Role::List),
        _ => None,
    } {
        register(role);
        return;
    }
    if stage() < from {
        return;
    }
    // SAFETY: our own thread and a list of the system's own set ids.
    let ok = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), fast.as_ptr(), fast.len() as u32) };
    if ok == 0 {
        tracing::warn!(what, error = %std::io::Error::last_os_error(), "the thread could not be kept on the fast cores");
    } else {
        tracing::info!(what, fast = fast.len(), of = sets.len(), "the thread is kept on the fast cores (CRIMSON_FAST_CORES=0: not)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_cores_are_those_of_the_best_class_if_there_is_a_worse_one() {
        assert_eq!(fast_of(&[(256, 1, 0), (257, 1, 1), (258, 0, 2)]), [256, 257]);
        assert!(fast_of(&[(256, 0, 0), (257, 0, 1)]).is_empty());
        assert!(fast_of(&[]).is_empty());
        assert!(!cpu_sets().is_empty());
        std::thread::spawn(|| keep_on_fast_cores("test")).join().unwrap();
    }

    #[test]
    fn placing_workers_preserves_available_cores_and_leaves_small_lists_to_windows() {
        let sets = [(256, 1, 0), (257, 1, 1), (258, 0, 2), (259, 0, 3),
                    (260, 0, 4), (261, 0, 5), (262, 0, 6)];
        let fast = fast_of(&sets);
        assert_eq!(reserved_ids(&sets, &fast, 0b00101, Role::Submit), [257]);
        assert_eq!(reserved_ids(&sets, &fast, 0b00101, Role::List), [259, 260, 261, 262]);
        assert!(reserved_ids(&sets, &fast, 0b01101, Role::List).is_empty());
        assert!(reserved_ids(&sets, &fast, 0, Role::Submit).is_empty());
        assert!(reserved_ids(&sets, &[], 1, Role::List).is_empty());
    }
}
