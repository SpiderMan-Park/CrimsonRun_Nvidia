//! Bounded session history based on Crimson's own portable diagnostics log.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crimsonrun_core::model::{Game, CrimsonLaunchOptions};
use crimsonrun_core::{now_secs, read_json, write_json_atomic};
use serde::{Deserialize, Serialize};

use crate::crimson::{self, Mode};

const RETAINED: usize = 8;
const LOG_TAIL: usize = 192 * 1024;
const SCENE_DRAWS: f64 = 1000.0;
const FRAMES_OVER_MS: usize = 50;
const MAX_FRAME_BIN: usize = 4000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    #[default]
    Checking,
    Starting,
    Preparing,
    Loading,
    Rendering,
}


/// The latest confirmed startup phase and a bounded excerpt of the original console.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupProgress {
    pub stage: Stage,
    pub setup: Option<SetupProgress>,
    pub notice: Option<String>,
    pub planned_mode: Option<Mode>,
    pub planned_options: Option<CrimsonLaunchOptions>,
    pub cached_shaders: Option<u64>,
    pub archive_pipelines: Option<(u64, u64)>,
    pub skipped_shaders: Option<u64>,
    #[serde(skip)]
    pub prewarm: Option<PrewarmProgress>,
    pub reused_shaders: bool,
    pub preparing_pipelines: bool,
    pub shader_fallback: bool,
    pub lines: VecDeque<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SetupProgress {
    Nvidia,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PrewarmStage {
    #[default]
    Starting,
    Shaders,
    Archive,
    Pipelines,
    Library,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrewarmProgress {
    stage: PrewarmStage,
    counts: Option<(u64, u64)>,
    available: Option<(u64, u64)>,
}

/// The suffix identifies what the engine counted (current file, worker reply or library request).
fn prewarm_fraction(line: &str) -> Option<(u64, u64, &str)> {
    let (done, rest) = line.split_once(" of ")?;
    let end = rest.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(rest.len());
    let (total, suffix) = rest.split_at(end);
    let (done, total) = (done.parse().ok()?, total.parse().ok()?);
    (done <= total).then_some((done, total, suffix))
}

impl PrewarmProgress {
    fn advance(&mut self, stage: PrewarmStage, counts: Option<(u64, u64)>) {
        if stage < self.stage { return; }
        if stage > self.stage {
            *self = Self { stage, ..Self::default() };
        }
        if let Some((done, total)) = counts
            && self.counts.is_none_or(|(previous, goal)| goal == total && previous <= done)
        {
            self.counts = Some((done, total));
        }
    }

    fn observe(&mut self, line: &str) {
        use PrewarmStage::{Archive, Library, Pipelines, Shaders};
        if line.starts_with("Preloading shaders:") || line.starts_with("Preparing shaders.") {
            self.advance(Shaders, None);
        } else if let Some((count, details)) = line.split_once(" shaders in the cache,")
            && count.parse::<u64>().is_ok()
        {
            // The file number names the current input, including while the first file is still being read.
            let file = details.trim_start().strip_prefix("file ").and_then(prewarm_fraction)
                .map(|(file, total, _)| (file, total));
            self.advance(Shaders, file);
        } else if line == "Reading pipeline descriptions from the game archive." || line.starts_with("Archive pipelines: ") {
            self.advance(Archive, None);
        } else if line == "Preparing recorded graphics pipelines." || line.starts_with("Pipeline warm-up:") {
            self.advance(Pipelines, None);
        } else if let Some((known, plan)) = line.split_once(" pipelines known, ")
            && known.parse::<u64>().is_ok()
        {
            let total = plan.split_once(" to make, ").and_then(|(before, _)| before.split_whitespace().next_back())
                .and_then(|n| n.parse().ok());
            self.advance(Pipelines, total.map(|n| (0, n)));
        } else if let Some(plan) = line.strip_prefix("into the pipeline library: ")
            .or_else(|| line.strip_prefix("host pipeline library: making "))
        {
            // Shared-cache builds can perform two consecutive library passes, each with its own total.
            let total = plan.split_once(" pipelines").and_then(|(n, _)| n.parse().ok());
            *self = Self { stage: Library, counts: total.map(|n| (0, n)), available: None };
        } else if let Some((done, total, suffix)) = prewarm_fraction(line) {
            if suffix.starts_with(" host pipeline requests processed, ") || suffix.starts_with(" in the library, ") {
                self.advance(Library, Some((done, total)));
            } else if suffix.starts_with(" host pipelines available") || suffix.starts_with(" in the pipeline library in ") {
                self.advance(Library, None);
                if self.counts.is_none_or(|(_, goal)| goal == total) {
                    self.available = Some((done, total));
                }
            } else if self.stage == Pipelines
                && suffix.strip_prefix(", ").and_then(|s| s.strip_suffix(" s")).is_some_and(|s| s.parse::<u64>().is_ok())
            {
                self.advance(Pipelines, Some((done, total)));
            }
        } else if self.stage == Pipelines
            && let Some((done, details)) = line.split_once(" made in ")
            && details.contains(" have no host pipeline, ")
            && let (Ok(done), Some((_, total))) = (done.parse(), self.counts)
            && done <= total
        {
            self.advance(Pipelines, Some((done, total)));
        }
    }
}

const FIRST_RENDERED_FRAME: &str = "Crimson: first rendered frame.";

fn first_rendered_frame(line: &str) -> bool {
    matches!(line, FIRST_RENDERED_FRAME | "Scarlett: first rendered frame.")
}

fn engine_log<'a>(line: &'a str, message: &str) -> Option<&'a str> {
    line.split_once("crimson_gpu::").or_else(|| line.split_once("victory_gpu::"))?
        .1.strip_prefix(message)
}

fn dlss_present_counts(line: &str) -> Option<(u64, u64)> {
    let (on, rest) = line.split_once(" presents with it on, ")?;
    let (off, rest) = rest.split_once(" off, ")?;
    let shown = rest.strip_suffix(" frames shown by it (status 0x0)")?.parse::<u64>().ok()?;
    let (on, off) = (on.parse::<u64>().ok()?, off.parse::<u64>().ok()?);
    if (on > 0 && shown == 0) || shown > on.saturating_mul(6) { return None; }
    Some((on.checked_add(off)?, shown.checked_add(off)?))
}
const STARTUP_LOG_LINES: usize = 256;

#[test]
fn preparation_counts_survive_truncated_logs() {
    let mut p = StartupProgress::default();
    p.observe("25693 shaders in the cache, 196 do not translate, 103 s");
    p.observe("Archive pipelines: 28164 candidates, 22001 reconstructed, 130 new journal entries.");
    for _ in 0..300 { p.observe("Pipeline progress"); }
    assert_eq!(p.cached_shaders, Some(25693));
    assert_eq!(p.archive_pipelines, Some((22001, 28164)));
    assert_eq!(p.skipped_shaders, Some(196));
}

#[test]
fn offline_prewarm_distinguishes_file_compile_and_library_progress() {
    use PrewarmStage::{Archive, Library, Pipelines, Shaders, Starting};
    let mut progress = PrewarmProgress::default();
    progress.observe("Preloading shaders: every shader of the title is translated, then the pipelines the game");
    assert_eq!(progress.stage, Shaders);
    progress.observe("1000 shaders in the cache, file 1 of 1 (100 %, 0 % of bytes), 4 s");
    assert_eq!(progress.counts, Some((1, 1)));
    progress.observe("Reading pipeline descriptions from the game archive.");
    assert_eq!((progress.stage, progress.counts), (Archive, None));
    progress.observe("Pipeline warm-up: the game's archive and all recorded pipelines");
    assert_eq!((progress.stage, progress.counts), (Pipelines, None));
    progress.observe("26903 pipelines known, 26903 to warm, named in 18.0 s (1 have no host pipeline here); 0 made before by what is in them (key, on GPU), 3387 the same as another, 0 bad; 23516 to make, 6 processes");
    progress.observe("2000 of 23516, 122 s");
    progress.observe("1000 of 23516, 53 s");
    assert_eq!(progress.counts, Some((2000, 23516)));
    progress.observe("23516 made in 1568 s (3 have no host pipeline, 0 ended their process); ms each: median 15.6");
    assert_eq!(progress.counts, Some((23516, 23516)));
    progress.observe("into the pipeline library: 2261 pipelines (previously used, common or slow), 6 threads");
    progress.observe("23000 of 23516, 1520 s");
    assert_eq!((progress.stage, progress.counts), (Library, Some((0, 2261))));
    progress.observe("500 of 2261 in the library, 189 s");
    progress.observe("1000 of 2261 host pipeline requests processed, 374 s");
    assert_eq!(progress.counts, Some((1000, 2261)));
    progress.observe("2260 of 2261 host pipelines available in 858 s, 0 D3D12 library load hits, 10 successful StorePipeline calls");
    assert_eq!(progress.available, Some((2260, 2261)));
    progress.observe("into the pipeline library: 20 pipelines (previously used, common or slow), 4 threads");
    assert_eq!((progress.counts, progress.available), (Some((0, 20)), None));
    progress.observe("19 of 20 in the pipeline library in 8 s");
    assert_eq!(progress.available, Some((19, 20)));
    let next_run = PrewarmProgress::default();
    assert_eq!((next_run.stage, next_run.counts, next_run.available), (Starting, None, None));
}

impl StartupProgress {
    fn observe(&mut self, raw: &str) {
        let line = plain_log(raw);
        let line = line.trim();
        if let Some(prewarm) = &mut self.prewarm {
            prewarm.observe(line);
        }
        if line.starts_with("Preparing shaders.") {
            self.stage = self.stage.max(Stage::Preparing);
        } else if line.starts_with("Reusing shaders prepared for this archive") {
            self.reused_shaders = true;
            self.stage = self.stage.max(Stage::Preparing);
        } else if let Some(count) = line
            .strip_prefix("Reusing ")
            .and_then(|rest| rest.strip_suffix(" shaders prepared for this archive and translator."))
            .and_then(|count| count.parse::<u64>().ok())
        {
            self.cached_shaders = Some(count);
            self.reused_shaders = true;
            self.stage = self.stage.max(Stage::Preparing);
        } else if let Some(counts) = line.strip_prefix("Archive pipelines: ")
            && let Some((candidates, rest)) = counts.split_once(" candidates, ")
            && let Some((recovered, _)) = rest.split_once(" reconstructed, ")
            && let (Ok(recovered), Ok(candidates)) = (recovered.parse(), candidates.parse())
        {
            self.archive_pipelines = Some((recovered, candidates));
        } else if line == "Preparing recorded graphics pipelines." || line.starts_with("Pipeline warm-up:") {
            self.preparing_pipelines = true;
            self.stage = self.stage.max(Stage::Preparing);
        } else if line.starts_with("Shader preparation did not finish:") {
            self.shader_fallback = true;
        } else if let Some((count, details)) = line.split_once(" shaders in the cache,")
            && let Ok(count) = count.parse::<u64>()
        {
            self.cached_shaders = Some(self.cached_shaders.map_or(count, |previous| previous.max(count)));
            if let Some((n, _)) = details.split_once(" do not translate") {
                self.skipped_shaders = n.trim().parse::<u64>().ok();
            }
            self.stage = self.stage.max(Stage::Preparing);
        }
        if first_rendered_frame(line)
            || engine_log(line, "host: ").is_some_and(|message| {
                frame_draws(message).is_some_and(|draws| draws > 0.0)
            })
        {
            self.stage = Stage::Rendering;
        }
        if line.starts_with("Diagnostics:") {
            self.stage = self.stage.max(Stage::Loading);
        }
        // These banners contain absolute paths. They are already visible in the launcher.
        if line.is_empty() || ["Game:", "Cache:", "Saves:", "Diagnostics:"].iter().any(|prefix| line.starts_with(prefix)) {
            return;
        }
        if self.lines.len() == STARTUP_LOG_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line.chars().take(480).collect());
    }
}

fn frame_draws(message: &str) -> Option<f64> {
    let (prefix, _) = message.split_once(" draws/frame")?;
    let (rate, _) = prefix.split_once(" fps, ")?;
    let fps: f64 = rate.split_whitespace().next_back()?.parse().ok()?;
    let draws: f64 = prefix.split_whitespace().next_back()?.parse().ok()?;
    (fps.is_finite() && fps > 0.0 && draws.is_finite() && draws >= 0.0).then_some(draws)
}

/// Older executors put frame counters in the game window even with INFO logging off.
pub(crate) fn caption_has_frame(caption: &str) -> bool {
    if !["Crimson | ", "Scarlett | "].into_iter().any(|prefix| caption.starts_with(prefix)) {
        return false;
    }
    let counter = |suffix: &str| {
        caption
            .split(" | ")
            .find_map(|field| field.strip_suffix(suffix)?.parse::<f64>().ok())
            .is_some_and(|value| value.is_finite() && value > 0.0)
    };
    counter(" FPS") && counter(" draws")
}

#[derive(Default)]
pub struct StartupConsole {
    progress: Mutex<StartupProgress>,
    ready: AtomicBool,
}

impl StartupConsole {
    pub fn new(progress: StartupProgress) -> Self {
        Self { progress: Mutex::new(progress), ready: AtomicBool::new(false) }
    }

    pub fn drain(self: &Arc<Self>, stream: impl Read + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
        let console = Arc::clone(self);
        std::thread::Builder::new().name("crimson-console".into()).spawn(move || {
            let mut input = BufReader::new(stream);
            let mut line = Vec::new();
            while !console.ready.load(Ordering::Relaxed) {
                line.clear();
                match (&mut input).take(4096).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                if !line.ends_with(b"\n") && input.skip_until(b'\n').is_err() {
                    return;
                }
                if !console.finished() {
                    console.progress.lock().unwrap_or_else(|e| e.into_inner())
                        .observe(&String::from_utf8_lossy(&line));
                }
            }
            // Keep the pipes draining after startup. Crimson's existing log tracks gameplay.
            let _ = io::copy(&mut input, &mut io::sink());
        })
    }

    pub fn advance(&self, stage: Stage) -> StartupProgress {
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.stage = progress.stage.max(stage);
        progress.clone()
    }

    pub fn finished(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    pub fn finish(&self) {
        self.ready.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Active,
    Completed,
    Failed,
    Stopped,
    Interrupted,
    Imported,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub frames: u64,
    pub seconds: f64,
    pub render_fps: Option<f64>,
    pub p95_ms: Option<usize>,
    pub max_ms: Option<usize>,
    pub long_frames: u64,
    pub vram_mib: Option<u64>,
    pub estimated_display_fps: Option<f64>,
    #[serde(default)]
    pub frame_generation_multiplier: Option<u8>,
    #[serde(default)]
    pub frame_generation_warming: bool,
    #[serde(default)]
    pub waiting_for_native_fps: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub game_id: String,
    pub at: u64,
    pub ended_at: Option<u64>,
    pub mode: Option<Mode>,
    #[serde(default)]
    pub options: Option<CrimsonLaunchOptions>,
    pub adapter: Option<String>,
    machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality_identity: Option<crate::crimson::QualityIdentity>,
    pub stage: Stage,
    pub outcome: Outcome,
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub metrics: Metrics,
    pub has_log: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastGood {
    mode: Mode,
    at: u64,
}

fn clean_exit(run: &Run) -> bool {
    run.outcome == Outcome::Completed || (run.outcome == Outcome::Stopped && run.exit_code == Some(0))
}

pub struct RunBook {
    dir: PathBuf,
    entries: Vec<Run>,
}

impl RunBook {
    pub fn load(dir: PathBuf) -> Self {
        let entries = match read_json(&dir.join("history.json")) {
            Ok(entries) => entries.unwrap_or_default(),
            Err(error) => {
                log::warn!("could not read Crimson session history: {error}");
                Vec::new()
            }
        };
        let mut book = Self { dir, entries };
        for entry in &mut book.entries {
            if entry.outcome == Outcome::Active {
                entry.outcome = Outcome::Interrupted;
            }
        }
        book
    }

    pub fn recent(&self, game_id: &str) -> Vec<Run> {
        self.entries
            .iter()
            .filter(|run| run.game_id == game_id)
            .cloned()
            .collect()
    }

    fn matching_preset(
        run: &Run, game_id: &str, machine: &str, identity: &crate::crimson::QualityIdentity,
    ) -> Option<crimson_profiles::Tier> {
        use crimson_profiles::Tier;
        if run.game_id != game_id || run.machine.as_deref() != Some(machine)
            || run.quality_identity.as_ref() != Some(identity) { return None; }
        let actual = run.options?;
        [Tier::Low, Tier::Medium, Tier::High].into_iter().find(|&tier|
            run.mode == Some(tier.into()) && actual == crate::crimson::configured(tier, Some(actual), actual.frame_generation))
    }

    pub(crate) fn last_preset(
        &self, game_id: &str, machine: &str, identity: &crate::crimson::QualityIdentity,
    ) -> Option<LastGood> {
        self.entries.iter().find_map(|run| {
            let tier = Self::matching_preset(run, game_id, machine, identity)?;
            (clean_exit(run) && run.stage == Stage::Rendering && run.metrics.frames > 0)
                .then_some(LastGood { mode: tier.into(), at: run.ended_at.unwrap_or(run.at) })
        })
    }

    pub(crate) fn preset_result(
        &self, game_id: &str, machine: &str, identity: &crate::crimson::QualityIdentity,
        options: CrimsonLaunchOptions,
    ) -> Option<crimson_profiles::Reason> {
        use crimson_profiles::Reason;
        for run in &self.entries {
            if run.options != Some(options)
                || Self::matching_preset(run, game_id, machine, identity).is_none() { continue; }
            if run.outcome == Outcome::Failed && run.stage >= Stage::Loading {
                return Some(Reason::RecentFailure);
            }
            let m = &run.metrics;
            if !(clean_exit(run) || run.outcome == Outcome::Stopped) || run.stage != Stage::Rendering
                || !m.seconds.is_finite() || m.seconds < 60.0 || m.frames < 120 { continue; }
            let (Some(fps), Some(ms)) = (m.render_fps, m.p95_ms) else { continue; };
            if !fps.is_finite() || fps <= 0.0 || ms == 0 { continue; }
            return if fps < 20.0 || ms > 80 {
                Some(Reason::RecentSlow)
            } else if fps >= 29.5 && ms <= 36 {
                Some(Reason::Measured)
            } else { None };
        }
        None
    }

    pub fn has_active(&self) -> bool {
        self.entries.iter().any(|run| run.outcome == Outcome::Active)
    }

    pub fn begin(&mut self, game_id: &str, mode: Option<Mode>) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.insert(Run {
            id: id.clone(),
            game_id: game_id.to_owned(),
            at: now_secs(),
            ended_at: None,
            mode,
            options: None,
            adapter: None,
            machine: None,
            quality_identity: None,
            stage: Stage::Checking,
            outcome: Outcome::Active,
            error: None,
            exit_code: None,
            metrics: Metrics::default(),
            has_log: false,
        });
        id
    }

    pub fn planned(
        &mut self, id: &str, mode: Mode, options: Option<CrimsonLaunchOptions>, adapter: Option<String>,
        machine: String, quality_identity: Option<crate::crimson::QualityIdentity>,
    ) {
        if let Some(run) = self.find(id) {
            run.mode = Some(mode);
            run.options = options;
            run.adapter = adapter;
            run.machine = Some(machine);
            run.quality_identity = quality_identity;
        }
        self.save();
    }

    pub fn progress(&mut self, id: &str, stage: Stage, sample: Option<&Collector>) {
        let Some(run) = self.find(id) else { return };
        let changed = run.stage != stage;
        run.stage = stage;
        if let Some(collector) = sample {
            run.metrics = collector.metrics();
            run.error.clone_from(&collector.error);
            run.has_log = !collector.tail.is_empty();
        }
        if changed {
            self.save();
        }
    }

    pub fn finish(
        &mut self,
        id: &str,
        outcome: Outcome,
        exit_code: Option<i32>,
        error: Option<String>,
        capture: Option<&Collector>,
    ) {
        let captured = capture.is_some_and(|data| self.archive(id, data));
        if let Some(run) = self.find(id) {
            run.outcome = outcome;
            run.ended_at = Some(now_secs());
            run.exit_code = exit_code;
            if let Some(data) = capture {
                run.metrics = data.metrics();
                run.has_log = captured;
                run.error = data.error.clone().or(error);
            } else {
                run.error = error;
            }
        }
        self.save();
    }

    pub fn archived_log(&self, game_id: &str, id: &str) -> Option<PathBuf> {
        let run = self
            .entries
            .iter()
            .find(|run| run.id == id && run.game_id == game_id && run.outcome != Outcome::Active && run.has_log)?;
        let file = self.log_file(&run.id);
        file.is_file().then_some(file)
    }

    /// Keeps the previous portable log as a sample when this installation has no launcher history.
    pub fn import_previous(&mut self, game: &Game) {
        if self.has_active() {
            return;
        }
        let existing = self.entries.iter().find(|run| run.game_id == game.id);
        let replace = match existing {
            Some(run)
                if run.outcome == Outcome::Imported && run.metrics.frames == 0 && run.metrics.vram_mib.is_none() =>
            {
                Some(run.id.clone())
            }
            Some(_) => return,
            None => None,
        };
        let Some(source) = log_path(game).filter(|file| file.is_file()) else {
            return;
        };
        let Some((_, modified)) = log_stamp(&source) else {
            return;
        };
        let mut collector = Collector::new(source, false);
        collector.poll();
        if collector.tail.is_empty() || (replace.is_some() && collector.frames == 0 && collector.vram.is_none()) {
            return;
        }
        let id = replace.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
        self.entries.retain(|run| run.id != id);
        let has_log = self.archive(&id, &collector);
        self.insert(Run {
            id,
            game_id: game.id.clone(),
            at: modified,
            ended_at: Some(modified),
            mode: None,
            options: None,
            adapter: None,
            machine: None,
            quality_identity: None,
            stage: collector.stage(false),
            outcome: Outcome::Imported,
            error: collector.error.clone(),
            exit_code: None,
            metrics: collector.metrics(),
            has_log,
        });
    }

    fn find(&mut self, id: &str) -> Option<&mut Run> {
        self.entries.iter_mut().find(|run| run.id == id)
    }

    fn log_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.log"))
    }

    fn insert(&mut self, run: Run) {
        self.entries.insert(0, run);
        while self.entries.len() > RETAINED {
            if let Some(removed) = self.entries.pop()
                && removed.has_log
                && uuid::Uuid::parse_str(&removed.id).is_ok()
            {
                let _ = fs::remove_file(self.log_file(&removed.id));
            }
        }
        self.save();
    }

    fn save(&self) {
        if let Err(error) = write_json_atomic(&self.dir.join("history.json"), &self.entries) {
            log::warn!("could not save Crimson session history: {error}");
        }
    }

    fn archive(&self, id: &str, collector: &Collector) -> bool {
        !collector.tail.is_empty()
            && fs::create_dir_all(&self.dir)
                .and_then(|_| fs::write(self.log_file(id), collector.tail.make_text()))
                .is_ok()
    }
}

pub fn log_path(game: &Game) -> Option<PathBuf> {
    if let Some(home) = crimson::portable_env(game, "CRIMSON_HOME").filter(|v| !v.is_empty()) {
        return Some(game.install_dir.join(home).join("last-run.log"));
    }
    let local = crimson::portable_env(game, "LOCALAPPDATA").filter(|v| !v.is_empty())?;
    let engine_dir = "crimson";
    Some(game.install_dir.join(local).join(engine_dir).join("last-run.log"))
}

fn log_stamp(path: &Path) -> Option<(u64, u64)> {
    let data = path.metadata().ok()?;
    let at = data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((data.len(), at))
}

fn log_head(path: &Path) -> Option<Vec<u8>> {
    let mut input = BufReader::new(File::open(path).ok()?);
    let mut first = Vec::new();
    input.read_until(b'\n', &mut first).ok()?;
    if first.starts_with(b"[Older lines rotated.") {
        input.read_until(b'\n', &mut first).ok()?;
    }
    first.ends_with(b"\n").then_some(first)
}

fn plain_log(line: &str) -> Cow<'_, str> {
    if !line.contains("\x1b[") {
        return Cow::Borrowed(line);
    }
    let mut plain = String::with_capacity(line.len());
    let mut rest = line;
    while let Some((prefix, escape)) = rest.split_once("\x1b[") {
        plain.push_str(prefix);
        let Some(end) = escape.bytes().position(|byte| (0x40..=0x7e).contains(&byte)) else {
            return Cow::Owned(plain);
        };
        rest = &escape[end + 1..];
    }
    plain.push_str(rest);
    Cow::Owned(plain)
}

#[derive(Default)]
struct Tail {
    count: usize,
    lines: VecDeque<String>,
}

impl Tail {
    fn push(&mut self, line: &str) {
        let line: String = line.chars().take(8192).collect();
        self.count += line.len();
        self.lines.push_back(line);
        while self.count > LOG_TAIL {
            self.count -= self.lines.pop_front().expect("one excess line").len();
        }
    }

    fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    fn make_text(&self) -> String {
        self.lines
            .iter()
            .fold(String::with_capacity(self.count), |mut text, line| {
                text.push_str(line);
                text
            })
    }
}

pub struct Collector {
    path: PathBuf,
    waiting_for_fresh_log: bool,
    before: Option<Vec<u8>>,
    modified_before: Option<SystemTime>,
    head: Option<Vec<u8>>,
    offset: u64,
    scene: bool,
    reached_scene: bool,
    presented: bool,
    frame_window: bool,
    ms_bins: Vec<u64>,
    frames: u64,
    seconds: f64,
    longest: usize,
    long: u64,
    vram: Option<u64>,
    counted_fg: u64,
    estimated_fg: u64,
    frame_generation_multiplier: Option<u8>,
    frame_generation_warming: bool,
    waiting_for_native_fps: bool,
    error: Option<String>,
    tail: Tail,
}

impl Collector {
    pub fn new(path: PathBuf, wait_for_game: bool) -> Self {
        Self {
            before: wait_for_game.then(|| log_head(&path)).flatten(),
            modified_before: wait_for_game
                .then(|| fs::metadata(&path).ok()?.modified().ok())
                .flatten(),
            path,
            waiting_for_fresh_log: wait_for_game,
            head: None,
            offset: 0,
            scene: false,
            reached_scene: false,
            presented: false,
            frame_window: false,
            ms_bins: vec![0; MAX_FRAME_BIN + 1],
            frames: 0,
            seconds: 0.0,
            longest: 0,
            long: 0,
            vram: None,
            counted_fg: 0,
            estimated_fg: 0,
            frame_generation_multiplier: None,
            frame_generation_warming: false,
            waiting_for_native_fps: false,
            error: None,
            tail: Tail::default(),
        }
    }

    pub fn poll(&mut self) {
        let Some(head) = log_head(&self.path) else { return };
        if self.waiting_for_fresh_log {
            let modified = fs::metadata(&self.path).ok().and_then(|info| info.modified().ok());
            if self.before.as_ref() == Some(&head) && modified == self.modified_before {
                return;
            }
            self.waiting_for_fresh_log = false;
        }
        let Ok(file) = File::open(&self.path) else { return };
        let mut input = BufReader::new(file);
        if self.head.as_ref() != Some(&head) || input.get_ref().metadata().is_ok_and(|stat| stat.len() < self.offset) {
            self.offset = 0;
            self.head = Some(head);
            self.scene = false;
            self.frame_window = false;
        }
        if input.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            let Ok(count) = input.read_until(b'\n', &mut line) else {
                break;
            };
            if count == 0 || !line.ends_with(b"\n") {
                break;
            }
            self.offset += count as u64;
            self.consume(&String::from_utf8_lossy(&line));
        }
    }

    pub fn stage(&self, preparing: bool) -> Stage {
        if self.reached_scene {
            Stage::Rendering
        } else if !self.tail.is_empty() {
            Stage::Loading
        } else if preparing {
            Stage::Preparing
        } else {
            Stage::Starting
        }
    }

    pub fn presented(&self) -> bool {
        self.presented
    }

    pub fn keep_startup_failure(&mut self, progress: &StartupProgress) {
        if self.tail.is_empty() {
            for line in &progress.lines {
                self.tail.push(&format!("{line}\n"));
            }
        }
    }

    fn consume(&mut self, raw: &str) {
        let line = plain_log(raw);
        self.tail.push(&line);
        self.presented |= first_rendered_frame(line.trim());
        if let Some(msg) = engine_log(&line, "host: ") {
            if let Some(draws) = frame_draws(msg) {
                self.presented |= draws > 0.0;
                self.scene = draws >= SCENE_DRAWS;
                self.reached_scene |= self.scene;
            }
            if let Some((_, rest)) = msg.split_once("the card's own: budget ")
                && let Some((_, used)) = rest.split_once(" MB, in use ")
                && let Some(value) = used.split_whitespace().next().and_then(|n| n.parse::<u64>().ok())
            {
                self.vram = Some(self.vram.map_or(value, |peak| peak.max(value)));
            }
        }
        if let Some(rest) = engine_log(&line, "framelog: frame times: ") {
            self.frame_window = self.scene && self.frames_in_window(rest);
        } else if self.frame_window
            && let Some(rest) = engine_log(&line, "framelog: frame generation x")
            && let Some((scale, rest)) = rest.split_once(": ")
            && let Ok(scale @ 1..=6) = scale.parse::<u64>()
            && let Some(count) = rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok())
        {
            self.counted_fg += count;
            self.estimated_fg += count * scale;
        }
        if let Some(message) = engine_log(&line, "streamline: ") {
            if message.starts_with("Crimson frame generation waiting for stable native frames")
                || message.starts_with("Crimson native frame rate gate changed active=false")
            {
                self.waiting_for_native_fps = true;
                self.frame_generation_multiplier = Some(1);
            } else if message.starts_with("Crimson native frame rate gate changed active=true") {
                self.waiting_for_native_fps = false;
                self.frame_generation_multiplier = None;
            }
        }
        if let Some(message) = engine_log(&line, "fg: frame generation: ") {
            if message.starts_with("warming up after the first 3D upscale")
                || message.starts_with("waiting for steady 3D inputs")
            {
                self.frame_generation_warming = true;
            } else if message.starts_with("3D warm-up completed") {
                self.frame_generation_warming = false;
            } else if message.starts_with("state (") {
                self.frame_generation_multiplier = message.split_whitespace()
                    .find_map(|word| word.strip_prefix("per=")?.parse().ok())
                    .filter(|value| (1..=6).contains(value));
                if self.frame_generation_multiplier.is_some_and(|value| value > 1) {
                    self.frame_generation_warming = false;
                }
            }
        }
        if let Some(state) = engine_log(&line, "streamline: DLSS Frame Generation: slDLSSGGetState after the present ") {
            let field = |name| state.split_whitespace().find_map(|s| s.strip_prefix(name));
            // Streamline also returns valid counters with its out-of-VRAM-budget warning (39).
            if matches!(field("code="), Some("0" | "39")) && field("status=") == Some("0x0") {
                self.frame_generation_multiplier = field("presented=").and_then(|n| n.parse().ok())
                    .filter(|n| (1..=6).contains(n));
                self.frame_generation_warming = false;
            } else {
                self.frame_generation_multiplier = None;
            }
        }
        if self.scene
            && let Some(message) = engine_log(&line, "streamline: DLSS Frame Generation: ")
            && let Some((rendered, presented)) = dlss_present_counts(message.trim_end())
        {
            self.counted_fg += rendered;
            self.estimated_fg += presented;
        }
        let trimmed = line.trim();
        if line.contains(" ERROR ")
            || trimmed.starts_with("Error:")
            || (trimmed.starts_with("thread '") && trimmed.contains("panicked"))
            || (trimmed.starts_with("PC bindings:") && trimmed.contains("Using the default"))
        {
            self.error = Some(trimmed.chars().take(320).collect());
        }
    }

    fn frames_in_window(&mut self, text: &str) -> bool {
        let Some((count, rest)) = text.split_once(" frames in ") else {
            return false;
        };
        let Ok(count @ 1..=12000) = count.parse::<usize>() else {
            return false;
        };
        let Some((seconds, _)) = rest.split_once(" s: ").or_else(|| rest.split_once(" s (")) else {
            return false;
        };
        let Ok(seconds) = seconds.parse::<f64>() else {
            return false;
        };
        let (values, divisor) = if let Some((_, values)) = rest.split_once("; each (0.1 ms): ") {
            (values, 10)
        } else if let Some((_, values)) = rest.split_once("; each: ") {
            (values, 1)
        } else { return false; };
        let values = values
            .split_whitespace()
            .map(str::parse::<usize>)
            .collect::<Result<Vec<_>, _>>();
        let Ok(values) = values else { return false };
        if !seconds.is_finite() || seconds <= 0.0 || values.len() != count {
            return false;
        }
        // VIctory records tenths of milliseconds and can drop samples. Use
        // exactly the elapsed time of the retained frames, even in a partial window.
        let seconds = if divisor == 10 {
            values.iter().map(|v| *v as f64).sum::<f64>() / 10000.0
        } else { seconds };
        if seconds <= 0.0 { return false; }
        self.frames += count as u64;
        self.seconds += seconds;
        for value in values {
            let value = value.div_ceil(divisor);
            self.ms_bins[value.min(MAX_FRAME_BIN)] += 1;
            self.long += u64::from(value > FRAMES_OVER_MS);
            self.longest = self.longest.max(value);
        }
        true
    }

    pub fn metrics(&self) -> Metrics {
        let render = (self.seconds > 0.0).then(|| self.frames as f64 / self.seconds);
        let p95 = if self.frames > 0 {
            let target = (self.frames * 95).div_ceil(100);
            let mut seen = 0;
            self.ms_bins.iter().position(|count| {
                seen += count;
                seen >= target
            })
        } else {
            None
        };
        let estimate = render
            .filter(|_| self.counted_fg > 0 && self.estimated_fg > self.counted_fg)
            .map(|fps| fps * self.estimated_fg as f64 / self.counted_fg as f64);
        Metrics {
            frames: self.frames,
            seconds: self.seconds,
            render_fps: render,
            p95_ms: p95,
            max_ms: (self.frames > 0).then_some(self.longest),
            long_frames: self.long,
            vram_mib: self.vram,
            estimated_display_fps: estimate,
            frame_generation_multiplier: self.frame_generation_multiplier,
            frame_generation_warming: self.frame_generation_warming,
            waiting_for_native_fps: self.waiting_for_native_fps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = " INFO crimson_gpu::host: 30.0 fps, 33.3 ms/frame, 3400 draws/frame, more\n";

    #[test]
    fn detects_a_rendered_frame_with_info_logging_off() {
        let mut progress = StartupProgress::default();
        progress.observe("Reusing 25689 shaders prepared for this archive and translator.");
        progress.observe("Preparing recorded graphics pipelines.");
        assert_eq!(progress.stage, Stage::Preparing);
        assert_eq!(progress.cached_shaders, Some(25689));
        assert!(progress.reused_shaders && progress.preparing_pipelines);
        progress.observe(" WARN crimson_gpu::draw: a texture was refreshed");
        assert_ne!(progress.stage, Stage::Rendering);
        progress.observe(FIRST_RENDERED_FRAME);
        assert_eq!(progress.stage, Stage::Rendering);
    }

    #[test]
    fn legacy_caption_requires_a_positive_frame_and_positive_draws() {
        assert!(caption_has_frame("Crimson | Grand Theft Auto VI | 8.1 FPS | 123.5 ms | 4290 draws | keyboard"));
        assert!(caption_has_frame("Crimson | Grand Theft Auto VI | 30.0 FPS | 33.3 ms | 1 draws"));
        assert!(!caption_has_frame("Crimson | Grand Theft Auto VI | 30.0 FPS | 33.3 ms | 0 draws"));
        assert!(!caption_has_frame("Crimson | Grand Theft Auto VI | 0.0 FPS | 4 draws"));
        assert!(!caption_has_frame("Other | 30.0 FPS | 8 draws"));
        assert!(!caption_has_frame("Crimson | Loading"));
    }
    const FRAMES: &str = " INFO crimson_gpu::framelog: frame times: 4 frames in 0.2 s: shortest 31 ms, median 35, longest 80; 1 long; P95 80.0 ms; each: 31 35 41 80\n";


    #[test]
    fn startup_counts_real_shader_output_and_waits_for_a_drawn_frame() {
        let mut status = StartupProgress::default();
        status.observe("Preparing shaders. This can take a few minutes on the first launch.");
        assert_eq!(status.stage, Stage::Preparing);
        status.observe("2000 shaders in the cache, 9 s");
        status.observe("1000 shaders in the cache, 4 s");
        assert_eq!(status.cached_shaders, Some(2000));
        status.observe("Shader preparation did not finish: fallback. Continuing with live compilation.");
        assert!(status.shader_fallback);

        status.observe("Diagnostics: C:\\private\\last-run.log");
        assert_eq!(status.stage, Stage::Loading);
        assert!(status.lines.iter().all(|line| !line.contains("C:\\private")));
        status.observe(" INFO crimson_gpu::host: 24.0 fps, 41 ms/frame, 0 draws/frame");
        status.observe(" INFO crimson_gpu::host: 0.0 fps, 41 ms/frame, 44 draws/frame");
        assert_eq!(status.stage, Stage::Loading);
        status.observe(" INFO crimson_gpu::host: 24.0 fps, 41 ms/frame, 44 draws/frame");
        assert_eq!(status.stage, Stage::Rendering);
    }

    #[test]
    fn existing_engines_still_report_their_first_frame() {
        let mut status = StartupProgress::default();
        status.observe(" INFO victory_gpu::host: 20.0 fps, 50 ms/frame, 44 draws/frame");
        assert_eq!(status.stage, Stage::Rendering);
        assert!(caption_has_frame("Scarlett | Game | 20.0 FPS | 50 ms | 44 draws"));
        assert!(first_rendered_frame("Scarlett: first rendered frame."));
    }

    #[test]
    fn startup_keeps_warm_cache_evidence_with_a_bounded_console_tail() {
        let mut status = StartupProgress::default();
        status.observe("Reusing shaders prepared for this archive and translator.");
        assert!(status.reused_shaders);
        assert_eq!(status.cached_shaders, None);
        for line in 0..STARTUP_LOG_LINES + 13 {
            status.observe(&format!("line {line} {}", "x".repeat(640)));
        }
        assert_eq!(status.lines.len(), STARTUP_LOG_LINES);
        assert!(status.lines.front().unwrap().starts_with("line 13 "));
        assert_eq!(status.lines.back().unwrap().len(), 480);
    }

    #[test]
    fn fresh_scene_log_supersedes_previous_run_and_accumulates_through_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("last-run.log");
        fs::write(&file, format!("previous process\n{SCENE}{FRAMES}")).unwrap();
        let mut data = Collector::new(file.clone(), true);
        data.poll();
        assert_eq!(data.metrics().frames, 0);
        assert_eq!(data.stage(true), Stage::Preparing);
        fs::write(
            &file,
            format!(
                "current process\n{SCENE}{FRAMES} INFO crimson_gpu::framelog: frame generation x2: 4 render frames\n"
            ),
        )
        .unwrap();
        data.poll();
        data.poll();
        let metrics = data.metrics();
        assert_eq!(metrics.render_fps, Some(20.0));
        assert_eq!(metrics.estimated_display_fps, Some(40.0));
        assert_eq!(metrics.long_frames, 1);
        assert_eq!(metrics.p95_ms, Some(80));
        assert_eq!(data.stage(false), Stage::Rendering);
        fs::write(&file, format!("[Older lines rotated.]\n{SCENE}{FRAMES} INFO crimson_gpu::host: video memory as the system counts it, sample: the card's own: budget 7000 MB, in use 6456 MB, count\n")).unwrap();
        data.poll();
        assert_eq!(data.metrics().frames, 8);
        assert_eq!(data.metrics().vram_mib, Some(6456));
    }

    #[test]
    fn records_coloured_tracing_output_like_the_windows_portable_log() {
        let mut sample = Collector::new(PathBuf::new(), false);
        for raw in [SCENE, FRAMES] {
            let coloured =
                raw.replacen(" INFO ", "\x1b[32m INFO\x1b[0m \x1b[2m", 1)
                    .replacen(": ", "\x1b[0m\x1b[2m:\x1b[0m ", 1);
            sample.consume(&coloured);
        }
        assert_eq!(sample.stage(false), Stage::Rendering);
        assert_eq!(sample.metrics().render_fps, Some(20.0));
        assert!(!sample.tail.make_text().contains('\x1b'));
    }

    #[test]
    fn new_run_with_the_same_first_line_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-run.log");
        fs::write(&path, "fixed banner\nprevious run\n").unwrap();
        let mut sample = Collector::new(path.clone(), true);
        sample.poll();
        assert!(sample.tail.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, format!("fixed banner\n{SCENE}{FRAMES}")).unwrap();
        sample.poll();
        assert_eq!(sample.metrics().frames, 4);
    }

    #[test]
    fn fusion_timing_excludes_menu_and_preserves_tenths() {
        let mut c = Collector::new(PathBuf::new(), false);
        let line = "INFO victory_gpu::framelog: frame times: 3 frames in 0.1 s (1 not kept): shortest 30.3 ms; each (0.1 ms): 303 333 364";
        c.consume("INFO victory_gpu::host: 30 fps, 33 ms/frame, 8 draws/frame");
        c.consume(line);
        assert_eq!(c.metrics().frames, 0);
        c.consume("INFO victory_gpu::host: 30 fps, 33 ms/frame, 1200 draws/frame");
        c.consume(line);
        assert_eq!(c.metrics().frames, 3);
        assert_eq!(c.metrics().render_fps, Some(30.0));
        assert_eq!(c.metrics().p95_ms, Some(37));
    }

    fn fixture_identity() -> crate::crimson::QualityIdentity {
        crate::crimson::QualityIdentity {
            engine: "fixture".into(), device_id: [1, 2, 3, 4], driver: 1, output: [2560, 1440],
        }
    }

    #[test]
    fn quality_recommendation_uses_the_latest_matching_measured_run() {
        use crimson_profiles::{Tier, Reason};
        let dir = tempfile::tempdir().unwrap();
        let mut history = RunBook::load(dir.path().to_path_buf());
        let options = crate::crimson::tier_options(Tier::High);
        let identity = fixture_identity();
        let id = history.begin("title", Some(Mode::High));
        history.planned(&id, Mode::High, Some(options), None, "machine".into(), Some(identity.clone()));
        let run = history.find(&id).unwrap();
        run.stage = Stage::Rendering;
        run.outcome = Outcome::Stopped;
        run.exit_code = Some(0);
        run.metrics.seconds = 90.0;
        run.metrics.frames = 2700;
        run.metrics.render_fps = Some(30.0);
        run.metrics.p95_ms = Some(33);
        let result = |h: &RunBook| h.preset_result("title", "machine", &identity, options);
        assert_eq!(result(&history), Some(Reason::Measured));
        let mut upgraded = identity.clone();
        upgraded.driver += 1;
        assert_eq!(history.preset_result("title", "machine", &upgraded, options), None);
        upgraded = identity.clone();
        upgraded.engine = "another engine".into();
        assert_eq!(history.preset_result("title", "machine", &upgraded, options), None);
        assert_eq!(history.preset_result("title", "other", &identity, options), None);
        assert_eq!(history.preset_result("title", "machine", &identity, CrimsonLaunchOptions { borderless: true, ..options }), None);
        history.find(&id).unwrap().metrics.p95_ms = Some(93);
        assert_eq!(result(&history), Some(Reason::RecentSlow));
        history.find(&id).unwrap().mode = Some(Mode::Custom);
        assert_eq!(result(&history), None);
        let id = history.begin("title", Some(Mode::High));
        history.planned(&id, Mode::High, Some(options), None, "machine".into(), Some(identity.clone()));
        history.finish(&id, Outcome::Failed, Some(1), None, None);
        assert_eq!(result(&history), None);
        history.find(&id).unwrap().stage = Stage::Loading;
        assert_eq!(result(&history), Some(Reason::RecentFailure));
    }

    #[test]
    fn reports_generated_frames_only_after_the_runtime_observes_them() {
        let mut sample = Collector::new(PathBuf::new(), false);
        sample.consume("INFO crimson_gpu::fg: frame generation: waiting for steady 3D inputs maximum_seconds=70\n");
        sample.consume("INFO crimson_gpu::fg: frame generation: state (status 0 = working) tagged=false per=1 max=5\n");
        assert!(sample.metrics().frame_generation_warming);
        assert_eq!(sample.metrics().frame_generation_multiplier, Some(1));
        sample.consume("INFO crimson_gpu::fg: frame generation: 3D warm-up completed reason=steady 3D inputs\n");
        assert!(!sample.metrics().frame_generation_warming);
        sample.consume("INFO crimson_gpu::fg: frame generation: state (status 0 = working) tagged=true per=2 max=5\n");
        assert_eq!(sample.metrics().frame_generation_multiplier, Some(2));
    }

    #[test]
    fn fused_streamline_counts_use_actual_presents_in_the_scene_including_originals() {
        let mut sample = Collector::new(PathBuf::new(), false);
        let counts = "INFO victory_gpu::streamline: DLSS Frame Generation: 3 presents with it on, 1 off, 6 frames shown by it (status 0x0)";
        sample.consume(counts);
        sample.consume(SCENE);
        sample.consume(FRAMES);
        sample.consume(counts);
        sample.consume("INFO victory_gpu::streamline: DLSS Frame Generation: slDLSSGGetState after the present n=120 code=39 status=0x0 presented=2 generate_max=5");
        assert_eq!((sample.counted_fg, sample.estimated_fg), (4, 7));
        let metrics = sample.metrics();
        assert_eq!(metrics.frame_generation_multiplier, Some(2));
        sample.consume("INFO victory_gpu::streamline: DLSS Frame Generation: slDLSSGGetState after the present n=240 code=15 status=0x0 presented=2");
        assert_eq!(sample.metrics().frame_generation_multiplier, None);
        assert_eq!(metrics.estimated_display_fps, metrics.render_fps.map(|n| n * 7.0 / 4.0));
        assert_eq!(dlss_present_counts("2 presents with it on, 0 off, 0 frames shown by it (status 0x0)"), None);
        assert_eq!(dlss_present_counts("2 presents with it on, 0 off, 4 frames shown by it (status 0x2)"), None);
        sample.consume("INFO victory_gpu::streamline: Crimson native frame rate gate changed active=false");
        assert!(sample.metrics().waiting_for_native_fps);
        assert_eq!(sample.metrics().frame_generation_multiplier, Some(1));
        sample.consume("INFO victory_gpu::streamline: Crimson native frame rate gate changed active=true");
        assert!(!sample.metrics().waiting_for_native_fps);
    }

    #[test]
    fn recovery_uses_a_clean_scene_run_on_the_same_pc_and_supported_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = RunBook::load(dir.path().to_path_buf());
        let good = history.begin("test", None);
        let identity = fixture_identity();
        let opts = crate::crimson::tier_options(crimson_profiles::Tier::Low);
        history.planned(&good, Mode::Low, Some(opts), Some("GPU".into()), "machine".into(), Some(identity.clone()));
        let source = dir.path().join("last-run.log");
        fs::write(&source, format!("{SCENE}{FRAMES}")).unwrap();
        let mut sample = Collector::new(source, false);
        sample.poll();
        history.progress(&good, Stage::Rendering, Some(&sample));
        history.finish(&good, Outcome::Completed, Some(0), None, Some(&sample));
        let bad = history.begin("test", Some(Mode::High));
        history.planned(&bad, Mode::High, None, None, "machine".into(), None);
        history.finish(&bad, Outcome::Failed, Some(1), Some("example failure".into()), None);
        assert!(history.last_preset("test", "other", &identity).is_none());
        assert!(history.last_preset("other", "machine", &identity).is_none());
        assert_eq!(history.last_preset("test", "machine", &identity).unwrap().mode, Mode::Low);
        assert_eq!(RunBook::load(dir.path().to_path_buf()).recent("test").len(), 2);
    }
}
