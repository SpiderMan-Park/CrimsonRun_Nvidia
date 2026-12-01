//! `crimson warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crimson_hle::known_pipelines as known;

/// Pipelines a process makes before another takes its place: the compiler's
/// and the translations' memory goes with it.
const AT_ONCE: usize = 40;
/// The local library keeps the working set. The larger driver pass still
/// visits the rest of the book in its own isolated processes.
const LOCAL_AT_ONCE: usize = 256;
const LOCAL_USED_LIMIT: usize = 4096;
/// A pipeline that takes longer is taken for one the compiler hangs on.
const LONGEST: Duration = Duration::from_secs(180);

/// As the runs count one that takes long.
const SLOW_MS: f64 = 1000.0;

fn folder() -> Result<PathBuf> {
    let cfg = crimson_core::Config::load()?;
    cfg.cache_subdir("shaders")?;
    cfg.cache_subdir("pipelines")
}

fn open_journal(path: &Path) -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))
}

fn bad_keys<'a>(text: &'a str, fingerprint: &str) -> HashSet<&'a str> {
    let hex = |word: &str, len| word.len() == len && word.bytes().all(|b| b.is_ascii_hexdigit());
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let first = words.next()?;
            let second = words.next();
            let (key, recorded) = match second {
                Some(key) if hex(first, 16) && hex(key, 32) => (key, Some(first)),
                _ => (first, second.and_then(|word| word.strip_prefix("fp="))),
            };
            (hex(key, 32) && recorded.is_none_or(|fp| fp.eq_ignore_ascii_case(fingerprint))).then_some(key)
        })
        .collect()
}

fn completed_keys<'a>(text: &'a str, fingerprint: &str) -> (HashSet<&'a str>, HashSet<&'a str>) {
    let mut done = HashSet::new();
    let mut recovered = HashSet::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(fingerprint) {
            continue;
        }
        let (Some(key), Some(status)) = (fields.next(), fields.next()) else { continue };
        match status {
            "ok" => {
                done.insert(key);
            }
            "solo-ok" => {
                done.insert(key);
                recovered.insert(key);
            }
            // Untagged entries from older versions may describe a pipeline
            // that was skipped or refused. Leave them eligible for a retry.
            _ => {}
        }
    }
    (done, recovered)
}

pub(crate) fn read_recipe_keys(path: &Path) -> Result<Vec<String>> {
    let contents = std::fs::read_to_string(path)
        .with_context(|| format!("reading PSO recipe keys from {}", path.display()))?;
    parse_recipe_keys(&contents).with_context(|| format!("in {}", path.display()))
}

fn parse_recipe_keys(contents: &str) -> Result<Vec<String>> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for (n, line) in contents.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        anyhow::ensure!(
            line.len() == 32 && line.bytes().all(|b| b.is_ascii_hexdigit()),
            "line {}: expected a full 32-digit hexadecimal PSO recipe key, got {line:?}",
            n + 1
        );
        let key = line.to_ascii_lowercase();
        if seen.insert(key.clone()) {
            keys.push(key);
        }
    }
    anyhow::ensure!(!keys.is_empty(), "no PSO recipe keys");
    Ok(keys)
}

fn recipe_indices(book: &[String], keys: &[String]) -> Result<Vec<usize>> {
    let mut indices = HashMap::new();
    for (n, key) in book.iter().enumerate() {
        indices.entry(key.as_str()).and_modify(|index| *index = None).or_insert(Some(n));
    }
    keys.iter()
        .map(|key| match indices.get(key.as_str()) {
            Some(Some(n)) => Ok(*n),
            Some(None) => anyhow::bail!("recipe {key} has more than one entry in this pipeline book"),
            None => anyhow::bail!("recipe {key} is absent from this pipeline book"),
        })
        .collect()
}

/// Prepare all recorded recipes once for this book, translator, and driver.
pub fn prepare_if_needed(jobs: Option<usize>) -> Result<()> {
    let dir = folder()?;
    let book = dir.join("known-pipelines.bin");
    match std::fs::metadata(&book) {
        Ok(metadata) if metadata.len() > 0 => {}
        Ok(_) => {
            println!("No recorded graphics pipelines available for this game.");
            return Ok(());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("No recorded graphics pipelines available for this game.");
            return Ok(());
        }
        Err(error) => return Err(error).with_context(|| format!("reading {}", book.display())),
    }

    let fingerprint = known::fingerprint();
    let shader_book = dir.join("known-shaders.bin");
    let book_stamp = || -> Result<String> {
        Ok(format!("{}\n{}", crate::portable::file_stamp(&book)?, crate::portable::file_stamp(&shader_book)?))
    };
    let stamp = book_stamp()?;
    let marker = dir.join(format!(".crimson-portable-warm-{fingerprint}"));
    let previous = dir.join(format!("{}-{fingerprint}", crimson_core::compat::PORTABLE_WARM_MARKER));
    let retained = prepare_local_used(&dir, &fingerprint)
        .context("retaining the previously used graphics pipelines");
    if let Err(error) = &retained {
        eprintln!("Local graphics pipeline cache is incomplete: {error:#}");
    }
    if [&marker, &previous].into_iter().any(|path| std::fs::read_to_string(path).is_ok_and(|saved| saved == stamp)) {
        println!("The recorded recipes have already passed through the driver precompiler.");
        return retained;
    }

    println!("Preparing recorded graphics pipelines.");
    run(jobs, None, false, false, None, None)?;
    if book_stamp()? == stamp {
        std::fs::write(&marker, stamp).with_context(|| format!("writing {}", marker.display()))?;
    }
    retained
}

fn local_inputs(dir: &Path) -> Result<String> {
    let mut sources = [
        dir.join("known-pipelines.bin"),
        dir.join("known-shaders.bin"),
        known::used_file(dir),
    ].iter().map(|path| crate::portable::file_stamp(path)).collect::<Result<Vec<_>>>()?;
    let bad = match crate::portable::file_stamp(&dir.join("warm-bad.txt")) {
        // The full precompiler creates this journal even when it has no failures.
        Ok(stamp) if stamp.starts_with("0:") => "-".to_owned(),
        Ok(stamp) => stamp,
        Err(error) if error.downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) => "-".to_owned(),
        Err(error) => return Err(error),
    };
    sources.push(bad);
    Ok(sources.join("\n"))
}

fn read_local_receipt(text: &str) -> Option<(&str, &str, &str)> {
    let (keys, rest) = text.strip_prefix("2\n")?.split_once('\n')?;
    if keys.len() != 64 || !keys.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (library, inputs) = rest.split_once('\n')?;
    Some((keys, library, inputs))
}

fn prepare_local_used(dir: &Path, fingerprint: &str) -> Result<()> {
    let local_id = known::local_library_fingerprint();
    let marker = dir.join(format!(".crimson-portable-local-{local_id}"));
    let previous = dir.join(format!("{}-{local_id}", crimson_core::compat::PORTABLE_LOCAL_MARKER));
    let library_stamp = || crate::portable::file_stamp(&known::local_library_file(dir));
    let inputs = local_inputs(dir).ok();
    let saved = std::fs::read_to_string(&marker).unwrap_or_default();
    let current = read_local_receipt(&saved);
    if let (Some((_, library, saved_inputs)), Some(inputs), Ok(actual)) =
        (current, inputs.as_deref(), library_stamp())
        && library == actual && saved_inputs == inputs
    {
        println!("Reusing the local graphics pipeline library (unchanged inputs).");
        return Ok(());
    }
    let used = known::used_keys(dir)?;
    if used.is_empty() {
        println!("No previously used pipelines to retain locally.");
        return Ok(());
    }
    let keys = known::keys(dir)?;
    let bad_file = std::fs::read_to_string(dir.join("warm-bad.txt")).unwrap_or_default();
    let bad = bad_keys(&bad_file, fingerprint);
    let indices: Vec<_> = keys.iter().enumerate()
        .filter(|(_, key)| used.contains(key.as_str()) && !bad.contains(key.as_str()))
        .take(LOCAL_USED_LIMIT)
        .map(|(index, _)| index)
        .collect();
    if indices.is_empty() {
        println!("No matching recorded pipelines to retain locally.");
        return Ok(());
    }
    let mut hash = blake3::Hasher::new();
    for &index in &indices {
        hash.update(keys[index].as_bytes());
    }
    let working_set = hash.finalize().to_hex();
    let publish = || -> Result<()> {
        // A download or an interrupted write can change a journal during preparation.
        if let Some(inputs) = inputs.as_deref()
            && local_inputs(dir).is_ok_and(|after| after == inputs)
            && let Ok(library) = library_stamp()
        {
            let receipt = format!("2\n{working_set}\n{library}\n{inputs}");
            std::fs::write(&marker, receipt).with_context(|| format!("writing {}", marker.display()))?;
        }
        Ok(())
    };
    if let Ok(library) = library_stamp() {
        let legacy = format!("1\n{working_set}\n{library}");
        if saved == legacy
            || current.is_some_and(|(keys, stamp, _)| keys == working_set.as_str() && stamp == library)
            || std::fs::read_to_string(&previous).is_ok_and(|saved| saved == legacy)
        {
            println!("Reusing the local graphics pipeline library.");
            return publish();
        }
    }

    println!("Retaining up to {} previously used graphics pipelines in the local library.", indices.len());
    let mut refused = 0;
    for (batch, chunk) in indices.chunks(LOCAL_AT_ONCE).enumerate() {
        let (_, ended) = child(chunk, true, |_, report| {
            refused += usize::from(!report.is_some_and(|(_, there)| there));
        })?;
        if let Some(reason) = ended {
            anyhow::bail!("local pipeline batch {} stopped: {reason}", batch + 1);
        }
        println!("Checked {} of {} local pipeline recipes.", ((batch + 1) * LOCAL_AT_ONCE).min(indices.len()), indices.len());
    }
    println!("Checked {} previously used recipes for the local library ({refused} unavailable).", indices.len());
    publish()
}

pub fn make_local(these: &str) -> Result<()> {
    make(&folder()?, these, true)
}

pub fn run(
    jobs: Option<usize>,
    limit: Option<usize>,
    again: bool,
    used: bool,
    these: Option<String>,
    keys_file: Option<&Path>,
) -> Result<()> {
    let dir = folder()?;
    if let Some(these) = these {
        return make(&dir, &these, false);
    }
    let began = Instant::now();
    let keys = known::keys(&dir).with_context(|| format!("reading the pipeline book in {}", dir.display()))?;
    if keys.is_empty() && keys_file.is_none() {
        println!("No recorded pipeline recipes. A normal game session records them for manual prewarming.");
        return Ok(());
    }
    let selected = keys_file.map(|path| recipe_indices(&keys, &read_recipe_keys(path)?)).transpose()?;
    if let Some(indices) = &selected {
        for &n in indices {
            println!("warm selected {} (recipe {n})", keys[n]);
        }
    }
    let candidates = || {
        let count = selected.as_ref().map_or(keys.len(), Vec::len);
        (0..count).map(|n| selected.as_ref().map_or(n, |indices| indices[n]))
    };
    crimson_hle::known_pipelines::use_translations(dir.with_file_name("shaders"));
    let fingerprint = known::fingerprint();
    let done_file = dir.join("warm-done.txt");
    let bad_file = dir.join("warm-bad.txt");
    let listed = std::fs::read_to_string(&done_file).unwrap_or_default();
    let (mut done, recovered) = completed_keys(&listed, &fingerprint);
    let failures = if again || std::env::var_os("CRIMSON_WARM_BAD").is_some_and(|v| v == "0") {
        String::new()
    } else {
        std::fs::read_to_string(&bad_file).unwrap_or_default()
    };
    let mut bad = bad_keys(&failures, &fingerprint);
    bad.retain(|key| !recovered.contains(key));
    let early = known::used_keys(&dir).context("reading the used pipeline list")?;
    if used && selected.is_none() && !keys.iter().any(|key| early.contains(key)) {
        println!("No usable recorded pipeline matches the used list. Scene priorities remain active in the game. Run --prewarm for all recorded recipes.");
        return Ok(());
    }
    let mut remaining = limit.unwrap_or(usize::MAX);
    // ScarlettPort #146 isolates a failed pipeline from its old batch on the
    // next warm. Keep a driver-scoped success record so concurrent warms can
    // still append failures without a rewrite losing any of them.
    if !again && std::env::var_os("CRIMSON_WARM_RETRY").is_none_or(|v| v != "0") {
        let retry: Vec<_> = candidates().map(|n| (n, &keys[n]))
            .filter(|(_, key)| bad.contains(key.as_str()) && (!used || early.contains(key.as_str())))
            .take(remaining)
            .collect();
        if !retry.is_empty() {
            remaining -= retry.len();
            let mut done_out = open_journal(&done_file)?;
            let mut restored = 0;
            for (n, key) in &retry {
                let mut present = false;
                let (_, ended) = child(&[*n], false, |reported, result| {
                    if let Some((ms, there)) = result {
                        present |= reported == *n && there;
                        if selected.is_some() {
                            println!("warm result {key} host_pso={there} ms={ms:.2}");
                        }
                    } else if selected.is_some() {
                        println!("warm result {key} host_pso=false (missing or invalid recipe data)");
                    }
                })?;
                if ended.is_none() && present {
                    done_out.write_all(format!("{fingerprint} {key} solo-ok\n").as_bytes())?;
                    bad.remove(key.as_str());
                    done.insert(key.as_str());
                    restored += 1;
                }
            }
            println!("Retried {} failed pipelines one at a time, {restored} recovered.", retry.len());
        }
    }
    let mut all: Vec<usize> = candidates()
        .filter(|&n| {
            let key = keys[n].as_str();
            (again || !done.contains(key)) && !bad.contains(key) && (!used || early.contains(key))
        })
        .collect();
    if selected.is_none() {
        // Those earlier runs drew with first, then the others by key.
        all.sort_by_key(|&n| (!early.contains(keys[n].as_str()), &keys[n]));
    }
    all.truncate(remaining);
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // Unified 74f4035 caps the concurrent driver compilers at six.
    let jobs = jobs.unwrap_or(cores.clamp(1, 6)).max(1);
    println!(
        "{} pipelines known, {} made before ({fingerprint}), {} bad; {} to make, {jobs} processes",
        keys.len(),
        done.len(),
        bad.len(),
        all.len()
    );
    let chunks: Vec<&[usize]> = all.chunks(AT_ONCE).collect();
    let next = AtomicUsize::new(0);
    #[derive(Default)]
    struct Attempts {
        times: Vec<f64>,
        refused: usize,
        crashed: usize,
        unavailable: usize,
    }

    let state = Mutex::new(Attempts::default());
    let failure = Mutex::new(None);
    let done_out = Mutex::new(open_journal(&done_file)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(open_journal(&dir.join("slow-pipelines.txt"))?);
    let bad_out = Mutex::new(open_journal(&bad_file)?);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(chunks.len()) {
            s.spawn(|| {
                while let Some(&chunk) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut rest = chunk;
                    while !rest.is_empty() && lock(&failure).is_none() {
                        let result = child(rest, false, |n, report| {
                            let count = {
                                let mut state = lock(&state);
                                match report {
                                    Some((ms, there)) => {
                                        state.times.push(ms);
                                        state.refused += usize::from(!there);
                                    }
                                    None => state.unavailable += 1,
                                }
                                state.times.len() + state.unavailable + state.crashed
                            };
                            if count % 1000 == 0 {
                                println!("{count} of {}, {:.0} s", all.len(), began.elapsed().as_secs_f64());
                            }
                            let Some((ms, there)) = report else {
                                if selected.is_some() {
                                    println!("warm result {} host_pso=false (missing or invalid recipe data)", keys[n]);
                                }
                                return;
                            };
                            if selected.is_some() {
                                println!("warm result {} host_pso={there} ms={ms:.2}", keys[n]);
                            }
                            if ms >= SLOW_MS {
                                let _ = writeln!(lock(&slow_out), "\n{} {ms:.0}", keys[n]);
                            }
                            // A deliberately skipped pipeline can work with
                            // other settings. Journal only a real host PSO.
                            if there {
                                let row = format!("{fingerprint} {} ok\n", keys[n]);
                                if let Err(error) = lock(&done_out).write_all(row.as_bytes()) {
                                    lock(&failure).get_or_insert_with(|| anyhow::Error::new(error)
                                        .context(format!("writing {}", done_file.display())));
                                }
                            }
                        });
                        let (made, ended) = match result {
                            Ok(result) => result,
                            Err(error) => {
                                lock(&failure).get_or_insert(error);
                                return;
                            }
                        };
                        rest = &rest[made..];
                        match (ended, rest.split_first()) {
                            (Some(why), Some((&n, after))) => {
                                // The one it was at.
                                println!("pipeline {n} {}: {why}", keys[n]);
                                let _ = writeln!(lock(&bad_out), "{} fp={fingerprint} {why}", keys[n]);
                                lock(&state).crashed += 1;
                                rest = after;
                            }
                            _ => break,
                        }
                    }
                }
            });
        }
    });
    if let Some(error) = failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(error);
    }
    let Attempts { mut times, refused, crashed, unavailable } =
        state.into_inner().unwrap_or_else(|e| e.into_inner());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times.get((times.len() as f64 * q) as usize).copied().unwrap_or(0.0);
    println!(
        "{} host pipelines made in {:.0} s ({refused} refused, {crashed} ended their process, {unavailable} incomplete recipes). Attempt time in ms: median {:.1}, p90 {:.1}, p99 {:.1}, max {:.0}, total {:.0} s",
        times.len() - refused,
        began.elapsed().as_secs_f64(),
        at(0.5),
        at(0.9),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        times.iter().sum::<f64>() / 1e3
    );
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Processes only mark a pipeline as failed after entering its host compiler.
fn child(
    these: &[usize],
    local_library: bool,
    mut each: impl FnMut(usize, Option<(f64, bool)>),
) -> Result<(usize, Option<String>)> {
    let list: Vec<String> = these.iter().map(usize::to_string).collect();
    let spawned = std::env::current_exe().and_then(|exe| {
        use std::os::windows::process::CommandExt;
        const IDLE_PRIORITY_CLASS: u32 = 0x40;
        let mut command = Command::new(exe);
        command.args(["warm", "--these", &list.join(",")]);
        if local_library {
            command.arg("--local-library");
        }
        command.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(IDLE_PRIORITY_CLASS)
            .spawn()
    });
    let mut process = spawned.context("starting the pipeline precompiler")?;
    let out = process.stdout.take().context("opening the pipeline precompiler output")?;
    let process = Mutex::new(process);
    let (heard, over) = (Mutex::new(Instant::now()), AtomicBool::new(false));
    let hung = AtomicBool::new(false);
    let mut made = 0;
    let mut compiling = None;
    let mut pending = None;
    std::thread::scope(|s| {
        let watchdog = s.spawn(|| {
            while !over.load(Ordering::Acquire) {
                let remaining = LONGEST.saturating_sub(lock(&heard).elapsed());
                if remaining.is_zero() {
                    if !over.load(Ordering::Acquire) {
                        hung.store(true, Ordering::Relaxed);
                        let _ = lock(&process).kill();
                    }
                    return;
                }
                std::thread::park_timeout(remaining);
            }
        });
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            *lock(&heard) = Instant::now();
            if let Some(why) = line.strip_prefix("pending ") {
                pending = Some(why.to_owned());
                continue;
            }
            let mut words = line.split_whitespace();
            let event = words.next();
            let Some(n) = words.next().and_then(|word| word.parse::<usize>().ok())
                .filter(|n| Some(n) == these.get(made))
            else {
                continue;
            };
            match event {
                Some("at") => compiling = Some(n),
                Some("unavailable") if compiling.is_none() => {
                    each(n, None);
                    made += 1;
                }
                Some("made") if compiling == Some(n) => {
                    if let (Some(ms), Some(there)) = (words.next().and_then(|w| w.parse().ok()), words.next()) {
                        each(n, Some((ms, there == "1")));
                        made += 1;
                        compiling = None;
                    }
                }
                _ => {}
            }
        }
        over.store(true, Ordering::Release);
        watchdog.thread().unpark();
    });
    let status = lock(&process).wait();
    let well = status.as_ref().is_ok_and(|s| s.success());
    if well && made == these.len() {
        return Ok((made, None));
    }
    let why = if hung.load(Ordering::Relaxed) {
        format!("hung for {} s", LONGEST.as_secs())
    } else {
        status.map_or_else(|e| e.to_string(), |s| format!("{s}"))
    };
    if let Some(detail) = pending {
        anyhow::bail!("{detail}");
    }
    if !well && compiling.is_some() && compiling == these.get(made).copied() {
        return Ok((made, Some(why)));
    }
    anyhow::bail!("pipeline precompiler stopped before compiling recipe {:?} ({why})", these.get(made));
}

/// What such a process does.
fn make(dir: &Path, these: &str, local_library: bool) -> Result<()> {
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let cfg = crimson_core::Config::load()?;
    crimson_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders")?);
    if local_library {
        known::use_local_library(dir.to_path_buf());
    }
    let mut out = std::io::stdout();
    let result = known::make(dir, &these, |n, came| {
        let told = match came {
            known::WarmAttempt::Starting => writeln!(out, "at {n}"),
            known::WarmAttempt::Unavailable => writeln!(out, "unavailable {n}"),
            known::WarmAttempt::Finished { ms, host_pipeline } => {
                writeln!(out, "made {n} {ms:.2} {}", u8::from(host_pipeline))
            }
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    });
    let result = result.and_then(|()| {
        if local_library {
            let (loaded, written_bytes) = known::save_local_library()?;
            writeln!(out, "local pipeline library: loaded {loaded}, saved {written_bytes} bytes")?;
            out.flush()?;
        }
        Ok(())
    });
    if let Err(error) = result {
        writeln!(out, "pending {error}")?;
        out.flush()?;
        return Err(error.into());
    }
    // Without what a run's end does (nothing to save, the host's threads).
    let _ = out.flush();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_recipes_use_file_order_and_current_book_indices() {
        let [a, b, c] = ['a', 'b', 'c'].map(|digit| digit.to_string().repeat(32));
        let keys = parse_recipe_keys(&format!("\u{feff}{}\r\n\n {a} \n{c}\n", c.to_uppercase())).unwrap();
        let book = [a.clone(), b, c.clone(), c.clone()];
        assert_eq!(keys, [c.clone(), a]);
        assert_eq!(recipe_indices(&book[..3], &keys).unwrap(), [2, 0]);
        let missing = recipe_indices(&book[..2], &keys).unwrap_err().to_string();
        assert!(missing.contains(&format!("recipe {c} is absent")));
        let duplicate = recipe_indices(&book, &keys).unwrap_err().to_string();
        assert!(duplicate.contains(&format!("recipe {c} has more than one entry")));
        assert!(parse_recipe_keys("3e7e04c03727b40c").is_err());
        assert!(parse_recipe_keys(" ").is_err());
    }

    #[test]
    fn retained_library_receipt_preserves_all_input_stamps() {
        let keys = "a".repeat(64);
        let inputs = "8:1\n24:2\n16:3\n-";
        let receipt = format!("2\n{keys}\n24:4\n{inputs}");
        assert_eq!(read_local_receipt(&receipt), Some((keys.as_str(), "24:4", inputs)));
        assert!(read_local_receipt(&format!("1\n{keys}\n24:4")).is_none());
        assert!(read_local_receipt("2\ninvalid\n24:4\n8:1").is_none());
    }

    #[test]
    fn only_confirmed_warm_results_skip_the_next_attempt() {
        let saved = "current older\ncurrent normal ok\ncurrent retried solo-ok\nprevious outdated ok\ncurrent skipped ignored\n";
        let (done, recovered) = completed_keys(saved, "current");
        assert_eq!(done, HashSet::from(["normal", "retried"]));
        assert_eq!(recovered, HashSet::from(["retried"]));
    }

    #[test]
    fn quarantine_expires_with_the_fingerprint_and_keeps_legacy_rows() {
        let [current, previous, legacy, imported] = ['1', '2', '3', '4'].map(|c| c.to_string().repeat(32));
        let this = "1234567890abcdef";
        let old = "ffffffffffffffff";
        let saved = format!("# ignored\n{current} fp={this} crashed\n{previous} fp={old} hung\n{legacy} legacy\n{this}\t{imported}\n");
        assert_eq!(bad_keys(&saved, this), HashSet::from([current.as_str(), legacy.as_str(), imported.as_str()]));
        assert_eq!(bad_keys(&saved, old), HashSet::from([previous.as_str(), legacy.as_str()]));
    }
}
