//! Opt-in Resolve accounting using the same recording frame ordinal as capture.
//! Each call has one terminal outcome. Frame rows wait for all calls tagged
//! with that frame to leave the recording path, even if they cross Present.

use std::collections::{BTreeMap, btree_map::Entry};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::host::HostList;
use crate::object::This;

const MAX_KEYS: usize = 64;
const MAX_FRAMES: usize = 64;
const MAX_LIST_PAIRS: usize = 512;
const MAX_SUBMIT_ROWS: usize = 4096;

struct Recipe {
    key: String,
    requested: AtomicBool,
}

static RECIPES: OnceLock<Vec<Recipe>> = OnceLock::new();
static TRACE: Mutex<Trace> = Mutex::new(Trace::new());

pub fn enable(keys: Vec<String>) -> Result<(), &'static str> {
    if keys.is_empty() || keys.len() > MAX_KEYS {
        return Err("Resolve tracing requires 1 to 64 recipe keys");
    }
    let count = keys.len();
    RECIPES
        .set(
            keys.into_iter()
                .map(|key| Recipe {
                    key,
                    requested: AtomicBool::new(false),
                })
                .collect(),
        )
        .map_err(|_| "Resolve tracing is already enabled")?;
    tracing::info!(
        keys = count,
        max_frames = MAX_FRAMES,
        max_list_pairs_per_frame = MAX_LIST_PAIRS,
        max_submit_rows = MAX_SUBMIT_ROWS,
        thin_requested = crate::list::thin::wanted(),
        "Resolve trace enabled (recording frames follow --trace-frames or CRIMSON_CAPTURE_FRAMES)"
    );
    Ok(())
}

pub(crate) fn enabled() -> bool {
    RECIPES.get().is_some()
}

fn trace() -> MutexGuard<'static, Trace> {
    TRACE.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    ShaderSkipped,
    BuilderSkipped,
    BvhInputSkipped,
    PolicyOmitted,
    TitleSignature,
    TitleArguments,
    TitleCount,
    PsoMissing,
    PipelineKind,
    ArgumentBuffer,
    CountBuffer,
    HostSignature,
    MeshSkipped,
    Clamp,
    Bind,
    Rebind,
    Recorded,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    calls: u64,
    lookup: u64,
    pso_acquired: u64,
    rebind_attempted: u64,
    terminal: [u64; Outcome::Recorded as usize + 1],
    unfinished: u64,
}

impl Counts {
    fn add(&mut self, call: &Call) {
        self.calls += 1;
        self.lookup += u64::from(call.lookup);
        self.pso_acquired += u64::from(call.pso_acquired);
        self.rebind_attempted += u64::from(call.rebind_attempted);
        if let Some(outcome) = call.terminal {
            self.terminal[outcome as usize] += 1;
        } else {
            self.unfinished += 1;
        }
    }

    fn failed_after_pso(&self) -> u64 {
        self.terminal[Outcome::PipelineKind as usize..Outcome::Recorded as usize]
            .iter()
            .sum()
    }

    fn emit(&self, frame: u64, scope: &str, recipe_key: &str) {
        let n = |outcome: Outcome| self.terminal[outcome as usize];
        tracing::info!(
            frame,
            scope,
            recipe_key,
            calls = self.calls,
            pre_lookup = self.calls - self.lookup,
            lookup = self.lookup,
            pso_acquired = self.pso_acquired,
            pso_missing = n(Outcome::PsoMissing),
            failed_after_pso = self.failed_after_pso(),
            execute_indirect_recorded = n(Outcome::Recorded),
            unfinished = self.unfinished,
            shader_skipped = n(Outcome::ShaderSkipped),
            builder_skipped = n(Outcome::BuilderSkipped),
            bvh_input_skipped = n(Outcome::BvhInputSkipped),
            policy_omitted = n(Outcome::PolicyOmitted),
            title_signature = n(Outcome::TitleSignature),
            title_arguments = n(Outcome::TitleArguments),
            title_count = n(Outcome::TitleCount),
            pipeline_kind = n(Outcome::PipelineKind),
            argument_buffer = n(Outcome::ArgumentBuffer),
            count_buffer = n(Outcome::CountBuffer),
            host_signature = n(Outcome::HostSignature),
            mesh_skipped = n(Outcome::MeshSkipped),
            clamp_failed = n(Outcome::Clamp),
            bind_failed = n(Outcome::Bind),
            rebind_attempted = self.rebind_attempted,
            rebind_failed = n(Outcome::Rebind),
            "Resolve indirect frame"
        );
    }
}

struct Frame {
    active: usize,
    sealed: bool,
    all: Counts,
    /// Slot 0 contains the family members outside the explicit key list.
    by_recipe: Vec<Counts>,
    recordings: BTreeMap<(u64, usize), u64>,
    unlinked_recordings: u64,
}

impl Frame {
    fn new(keys: usize) -> Self {
        Self {
            active: 0,
            sealed: false,
            all: Counts::default(),
            by_recipe: vec![Counts::default(); keys + 1],
            recordings: BTreeMap::new(),
            unlinked_recordings: 0,
        }
    }

    fn record(&mut self, call: &Call) {
        if !call.resolve {
            return;
        }
        self.all.add(call);
        self.by_recipe[call.slot].add(call);
        if !matches!(call.terminal, Some(Outcome::Recorded)) {
            return;
        }
        let have_room = self.recordings.len() < MAX_LIST_PAIRS;
        match self.recordings.entry((call.recording_id, call.slot)) {
            Entry::Occupied(mut pair) => *pair.get_mut() += 1,
            Entry::Vacant(pair) if have_room && call.recording_id != 0 => {
                pair.insert(1);
            }
            Entry::Vacant(_) => self.unlinked_recordings += 1,
        }
    }

    fn emit(self, frame: u64, recipes: &[Recipe]) {
        self.all.emit(frame, "all", "");
        self.by_recipe[0].emit(frame, "other", "");
        for (recipe, counts) in recipes.iter().zip(&self.by_recipe[1..]) {
            counts.emit(frame, "recipe", &recipe.key);
        }
        let linked_pairs = self.recordings.len();
        for ((recording_id, slot), execute_indirect_recorded) in self.recordings {
            let (scope, recipe_key) = recipe_scope(recipes, slot);
            tracing::info!(
                frame,
                recording_id,
                scope,
                recipe_key,
                execute_indirect_recorded,
                "Resolve recording"
            );
        }
        tracing::info!(
            frame,
            linked_pairs,
            unlinked_recordings = self.unlinked_recordings,
            "Resolve capture closed"
        );
    }
}

#[derive(Clone, Copy)]
struct TracedFence {
    submission: u64,
    resolve: bool,
    scene: bool,
}

struct Trace {
    frames: BTreeMap<u64, Frame>,
    frame_count: usize,
    submit_rows: usize,
    pending_fences: BTreeMap<u64, TracedFence>,
    device_removed: bool,
}

impl Trace {
    const fn new() -> Self {
        Self {
            frames: BTreeMap::new(),
            frame_count: 0,
            submit_rows: 0,
            pending_fences: BTreeMap::new(),
            device_removed: false,
        }
    }

    fn frame(&mut self, frame: u64, keys: usize) -> Option<&mut Frame> {
        match self.frames.entry(frame) {
            Entry::Occupied(entry) => Some(entry.into_mut()),
            Entry::Vacant(entry) if self.frame_count < MAX_FRAMES => {
                self.frame_count += 1;
                Some(entry.insert(Frame::new(keys)))
            }
            Entry::Vacant(_) => {
                if self.frame_count == MAX_FRAMES {
                    tracing::warn!(
                        frame,
                        limit = MAX_FRAMES,
                        "Resolve capture frame limit reached"
                    );
                    self.frame_count += 1;
                }
                None
            }
        }
    }

    fn take_completed(&mut self, frame: u64) -> Option<Frame> {
        if self
            .frames
            .get(&frame)
            .is_some_and(|f| f.sealed && f.active == 0)
        {
            return self.frames.remove(&frame);
        }
        None
    }

    fn seal(&mut self, frame: u64, keys: usize) -> Option<Frame> {
        self.frame(frame, keys)?.sealed = true;
        self.take_completed(frame)
    }

    fn end(&mut self, call: &Call) -> Option<Frame> {
        let frame = self.frames.get_mut(&call.frame)?;
        frame.record(call);
        frame.active -= 1;
        self.take_completed(call.frame)
    }
}

fn recipe_scope(recipes: &[Recipe], slot: usize) -> (&'static str, &str) {
    if slot == 0 {
        ("other", "")
    } else {
        ("recipe", &recipes[slot - 1].key)
    }
}

#[derive(Default)]
pub(crate) struct Call {
    frame: u64,
    captured: bool,
    resolve: bool,
    slot: usize,
    omitted: bool,
    lookup: bool,
    pso_acquired: bool,
    rebind_attempted: bool,
    first: Option<(&'static str, Option<u128>)>,
    recording_id: u64,
    terminal: Option<Outcome>,
}

impl Call {
    pub(crate) fn begin() -> Self {
        let Some(recipes) = RECIPES.get() else {
            return Self::default();
        };
        let frame = crate::capture::recording_frame();
        if !crate::capture::render_trace_frame(frame) {
            return Self {
                frame,
                ..Self::default()
            };
        }
        let mut trace = trace();
        // Read the ordinal under the capture ledger lock. Present advances
        // it before sealing the old frame under this same lock.
        let frame = crate::capture::recording_frame();
        let captured = crate::capture::render_trace_frame(frame)
            && trace.frame(frame, recipes.len()).is_some_and(|f| {
                f.active += 1;
                true
            });
        Self {
            frame,
            captured,
            ..Self::default()
        }
    }

    pub(crate) fn captured(&self) -> bool {
        self.captured
    }

    pub(crate) fn pipeline(&mut self, pipeline: This) {
        let Some(recipes) = RECIPES.get() else { return };
        if let Some((key, omitted)) = crate::pipeline::resolve_recipe(pipeline) {
            self.slot = recipes
                .iter()
                .position(|recipe| recipe.key == key)
                .map_or(0, |i| i + 1);
            self.resolve = self.captured || self.slot != 0;
            self.omitted = omitted;
        }
    }

    pub(crate) fn lookup(&mut self, pipeline: This) {
        if !self.resolve || self.omitted {
            return;
        }
        self.lookup = true;
        if self.slot != 0 {
            let recipe = &RECIPES.get().unwrap()[self.slot - 1];
            if !recipe.requested.swap(true, Relaxed) {
                self.first = Some(crate::pipeline::resolve_pso_at_request(pipeline));
            }
        }
    }

    pub(crate) fn missing_pso(&mut self) {
        self.finish(if self.omitted {
            Outcome::PolicyOmitted
        } else {
            Outcome::PsoMissing
        });
    }

    pub(crate) fn acquired_pso(&mut self) {
        self.pso_acquired = true;
    }

    pub(crate) fn rebind(&mut self) {
        self.rebind_attempted = true;
    }

    pub(crate) fn finish_binding(&mut self) {
        self.finish(if self.rebind_attempted {
            Outcome::Rebind
        } else {
            Outcome::Bind
        });
    }

    pub(crate) fn finish(&mut self, outcome: Outcome) {
        if self.resolve {
            self.terminal = Some(outcome);
        }
    }

    pub(crate) fn prepare_recording(&mut self, list: &HostList) {
        if self.captured && self.resolve {
            self.recording_id = list.tag_resolve_recording();
        }
    }

    /// The existing frame ops and marker log get the same recording ID.
    pub(crate) fn annotate_op(&self, text: &mut String) {
        use std::fmt::Write;
        if self.recording_id != 0 {
            let (scope, key) = recipe_scope(RECIPES.get().unwrap(), self.slot);
            let _ = write!(
                text,
                " resolve_recording={} scope={scope} recipe_key={key}",
                self.recording_id
            );
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let Some(recipes) = RECIPES.get() else { return };
        if let Some((state_at_request, queued_age_ms)) = self.first {
            let recipe_key = &recipes[self.slot - 1].key;
            tracing::info!(
                frame = self.frame,
                recipe_key,
                state_at_request,
                ?queued_age_ms,
                pso_acquired = self.pso_acquired,
                "Resolve first PSO lookup"
            );
        }
        if self.captured {
            let completed = trace().end(self);
            if let Some(completed) = completed {
                completed.emit(self.frame, recipes);
            }
        }
    }
}

pub(crate) fn seal(frame: u64) {
    let Some(recipes) = RECIPES.get() else { return };
    if crate::capture::render_trace_frame(frame) {
        let completed = trace().seal(frame, recipes.len());
        if let Some(completed) = completed {
            completed.emit(frame, recipes);
        }
    }
}

pub(crate) fn recording_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

pub(crate) fn submitted(runs: &[&HostList], submission: u64, fence: u64, signal_queued: bool) {
    let scene = crate::scene_trace::submitted(runs, submission, fence, signal_queued);
    if !enabled() && !scene {
        return;
    }
    let mut trace = trace();
    let mut resolve = false;
    for recording_id in runs
        .iter()
        .map(|list| list.resolve_recording())
        .filter(|&id| id != 0)
    {
        if trace.submit_rows == MAX_SUBMIT_ROWS {
            tracing::warn!(
                limit = MAX_SUBMIT_ROWS,
                "Resolve submission row limit reached"
            );
            trace.submit_rows += 1;
        }
        if trace.submit_rows > MAX_SUBMIT_ROWS {
            break;
        }
        trace.submit_rows += 1;
        tracing::info!(
            recording_id,
            submission,
            fence,
            signal_queued,
            "Resolve host submit"
        );
        resolve = true;
    }
    if signal_queued && (resolve || scene) {
        trace.pending_fences.insert(
            fence,
            TracedFence {
                submission,
                resolve,
                scene,
            },
        );
    }
}

pub(crate) fn fence_pending() -> bool {
    (enabled() || crate::scene_trace::enabled()) && !trace().pending_fences.is_empty()
}

/// Observed progress of the actual host queue fence. Device removal returns
/// UINT64_MAX, which is not evidence of completion.
pub(crate) fn observe_fences(completed_through: u64) {
    let mut trace = trace();
    if completed_through == u64::MAX {
        if !trace.device_removed {
            tracing::warn!("Diagnostic host fence unavailable after device removal");
            trace.device_removed = true;
        }
        return;
    }
    while let Some((
        &fence,
        &TracedFence {
            submission,
            resolve,
            scene,
        },
    )) = trace.pending_fences.first_key_value()
    {
        if fence > completed_through {
            break;
        }
        trace.pending_fences.pop_first();
        if resolve {
            tracing::info!(
                submission,
                fence,
                completed_through,
                "Resolve host fence reached"
            );
        }
        if scene {
            tracing::info!(
                submission,
                fence,
                completed_through,
                "Scene host fence reached"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_capture_waits_for_inflight_calls_and_keeps_exact_denominators() {
        let mut trace = Trace::new();
        let frame = 7;
        trace.frame(frame, 1).unwrap().active = 4;
        let call = |slot, lookup, pso_acquired, terminal| Call {
            frame,
            slot,
            resolve: true,
            lookup,
            pso_acquired,
            terminal: Some(terminal),
            ..Call::default()
        };
        assert!(
            trace
                .end(&call(1, false, false, Outcome::PolicyOmitted))
                .is_none()
        );
        assert!(
            trace
                .end(&call(1, true, false, Outcome::PsoMissing))
                .is_none()
        );
        assert!(trace.seal(frame, 1).is_none());
        assert!(
            trace
                .end(&call(0, true, true, Outcome::CountBuffer))
                .is_none()
        );
        let mut recorded = call(1, true, true, Outcome::Recorded);
        recorded.recording_id = 42;
        let snapshot = trace.end(&recorded).unwrap();
        let all = snapshot.all;
        assert_eq!((all.calls, all.lookup, all.pso_acquired), (4, 3, 2));
        assert_eq!(
            all.lookup,
            all.terminal[Outcome::PsoMissing as usize] + all.pso_acquired
        );
        assert_eq!(
            all.pso_acquired,
            all.failed_after_pso() + all.terminal[Outcome::Recorded as usize]
        );
        assert_eq!(snapshot.by_recipe[0].lookup, 1);
        assert_eq!(snapshot.by_recipe[1].lookup, 2);
        assert_eq!(snapshot.recordings.get(&(42, 1)), Some(&1));
        assert_eq!(snapshot.unlinked_recordings, 0);
        assert!(!trace.frames.contains_key(&frame));
    }
}
