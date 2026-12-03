//! Skip duplicate D3D12 root and input-assembler bindings in a command list.
//! Graphics and compute root signatures have separate state. Resetting a
//! command list or emitting commands outside the tracked path invalidates it.
//! `VICTORY_ROOT_ARG_SKIP=0` disables filtering. `=1` also measures root
//! calls and tries filtering multiword constants. Normal play emits constants
//! directly and filters views and input-assembler bindings.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether the switch is on (read once).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_ROOT_ARG_SKIP").is_none_or(|v| v != "0"))
}

pub(crate) fn measure_bindings() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_ROOT_ARG_SKIP").is_some_and(|v| v == "1"))
}

use windows::Win32::Graphics::Direct3D12::{D3D12_INDEX_BUFFER_VIEW, D3D12_VERTEX_BUFFER_VIEW};

/// Bindings already emitted to the input assembler of this recording.
#[derive(Default)]
pub(crate) struct InputBindings {
    pub(crate) topology: Option<i32>,
    pub(crate) index: Option<D3D12_INDEX_BUFFER_VIEW>,
    vertices: [D3D12_VERTEX_BUFFER_VIEW; 32],
    valid_vertices: u32,
}

impl InputBindings {
    pub(crate) fn clear(&mut self) {
        self.topology = None;
        self.index = None;
        self.valid_vertices = 0;
    }

    /// Only the range from the first changed slot through the last needs rebinding.
    pub(crate) fn vertices(&mut self, views: &[D3D12_VERTEX_BUFFER_VIEW]) -> std::ops::Range<usize> {
        let mut first = views.len();
        let mut end = 0;
        for (i, view) in views.iter().enumerate() {
            let bit = 1u32 << i;
            if self.valid_vertices & bit == 0 || self.vertices[i] != *view {
                self.vertices[i] = *view;
                self.valid_vertices |= bit;
                first = first.min(i);
                end = i + 1;
            }
        }
        first.min(end)..end
    }

    pub(crate) fn forget_vertex(&mut self, slot: usize) {
        self.valid_vertices &= !(1u32 << slot);
    }
}

/// The kind of a root argument (a parameter's type is fixed by its root
/// signature; kept with the value all the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Cbv,
    Srv,
    Uav,
    Table,
}

/// What one host list holds of the root arguments set through
/// here since its root signature was last set.
#[derive(Default)]
pub(crate) struct RootArgs {
    constants: Vec<Vec<u32>>,
    views: Vec<Option<(Kind, u64)>>,
    // D3D12 root signatures have at most 64 parameters. Invalidate by bitmask
    // so indirect calls and signature changes keep the scratch allocations.
    valid_constants: u64,
    valid_views: u64,
}

impl RootArgs {
    pub(crate) fn clear(&mut self) {
        self.valid_constants = 0;
        self.valid_views = 0;
    }

    pub(crate) fn constants(&mut self, param: u32, values: &[u32]) -> bool {
        count(CONSTANTS_ASKED);
        let Some(bit) = 1u64.checked_shl(param) else { return true };
        if values.len() == 1 {
            // A single DWORD is cheaper to emit. It overwrites the first word
            // of any longer block previously tracked at the same parameter.
            self.valid_constants &= !bit;
            return true;
        }
        let i = param as usize;
        if self.valid_constants & bit != 0 && self.constants[i].as_slice() == values {
            count(CONSTANTS_LEFT_OUT);
            return false;
        }
        if self.constants.len() <= i {
            self.constants.resize_with(i + 1, Vec::new);
        }
        self.constants[i].clear();
        self.constants[i].extend_from_slice(values);
        self.valid_constants |= bit;
        true
    }

    /// A partial write updates a known parameter. An untracked word must be emitted.
    pub(crate) fn constant_word(&mut self, param: u32, offset: usize, value: u32) -> bool {
        let Some(bit) = 1u64.checked_shl(param) else { return true };
        if self.valid_constants & bit == 0 { return true; }
        let Some(word) = self.constants[param as usize].get_mut(offset) else { return true };
        std::mem::replace(word, value) != value
    }

    pub(crate) fn view(&mut self, param: u32, kind: Kind, value: u64) -> bool {
        count(VIEWS_ASKED);
        let Some(bit) = 1u64.checked_shl(param) else { return true };
        let i = param as usize;
        let view = Some((kind, value));
        if self.valid_views & bit != 0 && self.views[i] == view {
            count(VIEWS_LEFT_OUT);
            return false;
        }
        if self.views.len() <= i {
            self.views.resize(i + 1, None);
        }
        self.views[i] = view;
        self.valid_views |= bit;
        true
    }
}

const CONSTANTS_ASKED: usize = 0;
const CONSTANTS_LEFT_OUT: usize = 1;
const VIEWS_ASKED: usize = 2;
const VIEWS_LEFT_OUT: usize = 3;
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn count(which: usize) {
    if measure_bindings() {
        COUNTS[which].fetch_add(1, Relaxed);
    }
}

/// The 600-frame line: called at each graphics bind with the switch on.
pub(crate) fn report() {
    if !measure_bindings() {
        return;
    }
    static FROM: AtomicU64 = AtomicU64::new(u64::MAX);
    let frame = crate::frame::current();
    let from = FROM.load(Relaxed);
    if from == u64::MAX {
        let _ = FROM.compare_exchange(u64::MAX, frame, Relaxed, Relaxed);
        return;
    }
    if frame < from + 600 || FROM.compare_exchange(from, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    let frames = (frame - from) as f64;
    let [ca, cl, va, vl] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed) as f64 / frames);
    tracing::info!(
        "graphics and compute root arguments a frame over {frames:.0} frames (VICTORY_ROOT_ARG_SKIP): constants set {:.0} of {:.0} asked \
         ({:.0} left out as held), root views and one-view tables set {:.0} of {:.0} ({:.0} left out)",
        ca - cl,
        ca,
        cl,
        va - vl,
        va,
        vl
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_constants_and_changed_vertex_slots_match_the_emitted_state() {
        let mut roots = RootArgs::default();
        assert!(roots.constant_word(2, 0, 7));
        assert!(roots.constants(2, &[6, 7]));
        assert!(!roots.constant_word(2, 1, 7));
        assert!(roots.constant_word(2, 0, 7));
        assert!(!roots.constants(2, &[7, 7]));
        let mut inputs = InputBindings::default();
        let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 5];
        assert_eq!(inputs.vertices(&views), 0..5);
        assert!(inputs.vertices(&views).is_empty());
        views[1].BufferLocation = 256;
        views[3].StrideInBytes = 8;
        assert_eq!(inputs.vertices(&views), 1..4);
        inputs.forget_vertex(2);
        assert_eq!(inputs.vertices(&views), 2..3);
    }

    #[test]
    fn an_argument_is_set_again_only_when_it_changed() {
        let mut held = RootArgs::default();
        assert!(held.constants(0, &[1, 2, 3, 4]));
        assert!(!held.constants(0, &[1, 2, 3, 4]));
        assert!(held.constants(0, &[1, 2, 3, 5]));
        // A shorter set is another set (the dwords past it keep what they
        // held, but this one is not known to equal the one before).
        assert!(held.constants(0, &[1, 2, 3]));
        assert!(!held.constants(0, &[1, 2, 3]));
        // Another parameter has its own.
        assert!(held.constants(1, &[1, 2, 3]));
        assert!(held.view(2, Kind::Cbv, 0x1000));
        assert!(!held.view(2, Kind::Cbv, 0x1000));
        assert!(held.view(2, Kind::Cbv, 0x1100));
        assert!(held.view(3, Kind::Srv, 0x1100));
        // The same value of another kind at a parameter is set.
        assert!(held.view(3, Kind::Table, 0x1100));
        assert!(!held.view(3, Kind::Table, 0x1100));
    }

    #[test]
    fn a_single_word_write_invalidates_an_earlier_constant_block() {
        let mut held = RootArgs::default();
        assert!(held.constants(0, &[7, 8]));
        assert!(!held.constants(0, &[7, 8]));
        assert!(held.constants(0, &[9]));
        assert!(held.constants(0, &[9]));
        assert!(held.constants(0, &[7, 8]));
        assert!(!held.constants(0, &[7, 8]));
    }

    #[test]
    fn nothing_is_held_after_a_root_signature() {
        let mut held = RootArgs::default();
        assert!(held.constants(0, &[7]));
        assert!(held.view(1, Kind::Uav, 9));
        held.clear();
        assert!(held.constants(0, &[7]));
        assert!(held.view(1, Kind::Uav, 9));
    }

    /// A parameter a program uses for one of our views, and another program
    /// of the same root signature for the title's: the value set last is
    /// what is held, whichever set it.
    #[test]
    fn the_value_set_last_is_held_whoever_set_it() {
        let mut held = RootArgs::default();
        assert!(held.view(4, Kind::Srv, 0xA000)); // the title's view
        assert!(held.view(4, Kind::Srv, 0xB000)); // ours, same parameter
        assert!(held.view(4, Kind::Srv, 0xA000)); // the title's again: set
    }
}
