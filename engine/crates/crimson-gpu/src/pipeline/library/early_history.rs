//! First-use hints for PSO precompilation, saved independently of the driver library.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::{AcqRel, Acquire, Release}};
use std::time::Duration;

static HISTORY: History = History::new();
static RUNNING: Mutex<bool> = Mutex::new(false);
const LOCK_FILE: &str = "early-pipelines.lock";

struct History {
    dirty: AtomicBool,
    writer: Mutex<()>,
}

impl History {
    const fn new() -> Self {
        Self { dirty: AtomicBool::new(false), writer: Mutex::new(()) }
    }

    fn flush(&self, dir: &Path, snapshot: impl FnOnce() -> Vec<String>) -> io::Result<Option<usize>> {
        let _writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if !self.dirty.swap(false, AcqRel) {
            return Ok(None);
        }
        let result = merge(dir, snapshot);
        if result.is_err() {
            self.dirty.store(true, Release);
        }
        result
    }
}

fn merge(dir: &Path, snapshot: impl FnOnce() -> Vec<String>) -> io::Result<Option<usize>> {
    fs::create_dir_all(dir)?;
    // A cache can be shared by several processes. Merge under a stable
    // Windows file lease so no writer drops keys that another has saved.
    let _lease = OpenOptions::new().create(true).truncate(false).write(true)
        .share_mode(0).open(dir.join(LOCK_FILE))?;
    let path = dir.join(super::EARLY_FILE);
    let old = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let mut keys: BTreeSet<_> = old.lines().filter(|key| !key.is_empty()).map(str::to_owned).collect();
    let previous = keys.len();
    for key in snapshot() {
        if keys.len() >= super::EARLY_MAX {
            break;
        }
        keys.insert(key);
    }
    if keys.len() == previous {
        return Ok(None);
    }
    let count = keys.len();
    super::write_atomically(&path, keys.into_iter().collect::<Vec<_>>().join("\n").as_bytes())?;
    Ok(Some(count))
}

pub(super) fn checkpoint() {
    let Some(dir) = super::DIR.get() else { return };
    match HISTORY.flush(dir, || super::used().iter().flatten().cloned().collect()) {
        Ok(Some(pipelines)) => tracing::info!(pipelines, "early pipeline history saved"),
        Ok(None) => {}
        Err(error) => tracing::debug!(%error, "early pipeline history not yet saved"),
    }
}

/// Coalesce first uses off the recording threads (VIctory-NVIDIA #1989).
pub(super) fn changed() {
    HISTORY.dirty.store(true, Release);
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if *running || super::DIR.get().is_none() {
        return;
    }
    match std::thread::Builder::new().name("crimson-early-save".into()).spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            checkpoint();
            let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            if !HISTORY.dirty.load(Acquire) {
                *running = false;
                break;
            }
        }
    }) {
        Ok(_) => *running = true,
        Err(error) => tracing::warn!(%error, "early pipeline history worker not started"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_history_file_is_retried_and_keys_from_both_writers_survive() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join(super::super::EARLY_FILE);
        fs::write(&path, "earlier").unwrap();
        let first = History::new();
        let second = History::new();
        assert_eq!(first.flush(dir, || panic!("no observed key")).unwrap(), None);

        let lease = OpenOptions::new().create(true).truncate(false).write(true)
            .share_mode(0).open(dir.join(LOCK_FILE)).unwrap();
        first.dirty.store(true, Release);
        assert!(first.flush(dir, || vec!["first".into()]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "earlier");
        drop(lease);

        second.dirty.store(true, Release);
        assert_eq!(second.flush(dir, || vec!["second".into()]).unwrap(), Some(2));
        assert_eq!(first.flush(dir, || {
            first.dirty.store(true, Release);
            vec!["first".into()]
        }).unwrap(), Some(3));
        assert_eq!(first.flush(dir, || vec!["later".into()]).unwrap(), Some(4));
        assert_eq!(fs::read_to_string(path).unwrap(), "earlier\nfirst\nlater\nsecond");
        assert!(!dir.join(super::super::LIBRARY_FILE).exists());
    }
}
