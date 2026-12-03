//! Uploads of textures picked by index put in the order lists are submitted,
//! not the order they were translated (`VICTORY_THIN_UPLOAD_ORDER`, on unless
//! `0`, with thin lists, `crate::list::thin`).
//!
//! With thin lists our threads translate lists out of the order they are
//! submitted. The texture pass (`crate::draw::State::heap_textures`) takes a
//! slot out of the queue of due slots and may write its descriptor at once,
//! while the upload into the host copy it points at waits for the pass's own
//! list's prelude at submission ([`super::prelude_uploads`]). A list translated
//! after the pass but submitted before the pass's list finds the slot not
//! due, reads it by index, and samples a host copy whose upload has not run
//! yet: a frame of black skin, or a poster with no alpha.
//!
//! So the uploads a texture pass records are also put in a queue here, and
//! each submission first claims what is queued, in front of its own uploads
//! ([`take`]). A pass holds an [`Open`] guard from before it takes slots out of
//! the queue until it ends. Closing a command list records the last opened pass.
//! A submission waits up to [`wait_limit`] for passes through that mark.
//! They include every pass that could have removed a slot before this list
//! checked it. Passes opened after the list closed cannot affect its checks.
//!
//! The wait has a limit, because a pass may block on what only the thread
//! that submits lets go (room for staging, the admission of a texture pass,
//! `ahead::listed`'s wait): what such a pass records later is claimed by the
//! next submission, or by its own list (counted as timeouts).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::PreludeUpload;

/// Whether `VICTORY_THIN_UPLOAD_ORDER` is on (unless `0`; thin lists or not).
fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_THIN_UPLOAD_ORDER").is_none_or(|v| v != "0"))
}

/// Whether uploads recorded by texture passes are claimed at the next
/// submission ([`take`]): asked, and lists are thin.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = wanted() && crate::list::thin::on();
        if on {
            tracing::info!(
                limit_us = wait_limit().as_micros() as u64,
                "thin lists: uploads recorded by texture passes are claimed by the next submission, ahead of its lists \
                 (VICTORY_THIN_UPLOAD_ORDER)"
            );
        }
        on
    })
}

/// How long a submission waits at most for the texture passes it may depend
/// on (`VICTORY_THIN_UPLOAD_WAIT_US`, 50000 when unset: runs 1421 (2000: 374 timeouts, flashes) vs 1422-1425 (50000: 0, clean)).
pub(crate) fn wait_limit() -> Duration {
    static US: OnceLock<u64> = OnceLock::new();
    Duration::from_micros(*US.get_or_init(|| {
        std::env::var("VICTORY_THIN_UPLOAD_WAIT_US").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(50_000)
    }))
}

thread_local! {
    /// Guards this thread holds: a [`Hoist::take`] on it does not wait for
    /// itself.
    static HELD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Open passes are numbered under the same lock as their publication.
pub(crate) struct Hoist<T> {
    state: Mutex<PassState<T>>,
    opened: AtomicU64,
    ended: Condvar,
}

struct PassState<T> {
    queued: Vec<T>,
    live: Vec<u64>,
    waiters: usize,
}

/// What [`Hoist::take`] found.
pub(crate) struct Taken<T> {
    pub(crate) items: Vec<T>,
    pub(crate) waited: Duration,
    /// Passes of the closed epoch were still open at the limit.
    pub(crate) timed_out: bool,
}

/// A pass of the current epoch, open until dropped.
pub(crate) struct Open<'a, T> {
    hoist: &'a Hoist<T>,
    /// Counted in this thread's [`HELD`] (not for [`Hoist::open_detached`]).
    held: bool,
    /// Its number among the passes opened ([`Hoist::opened`]).
    number: u64,
}

impl<T> Hoist<T> {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(PassState { queued: Vec::new(), live: Vec::new(), waiters: 0 }),
            opened: AtomicU64::new(0),
            ended: Condvar::new(),
        }
    }

    /// How many passes were opened so far: a list that closes now read
    /// slots only those may have taken out ([`Hoist::take_before`]).
    pub(crate) fn opened(&self) -> u64 {
        self.opened.load(SeqCst)
    }

    /// Opens a pass in the current epoch.
    pub(crate) fn open(&self) -> Open<'_, T> {
        self.open_on(true)
    }

    /// As [`Hoist::open`], for a guard that may end on another thread (a
    /// pass done aside, `crate::host::aside`): not counted as held by this
    /// thread, so a take here waits for it like for any other.
    pub(crate) fn open_detached(&self) -> Open<'_, T> {
        self.open_on(false)
    }

    fn open_on(&self, held: bool) -> Open<'_, T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let number = self.opened.load(Relaxed) + 1;
        state.live.push(number);
        self.opened.store(number, SeqCst);
        if held {
            HELD.set(HELD.get() + 1);
        }
        Open { hoist: self, held, number }
    }

    pub(crate) fn push(&self, item: T) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).queued.push(item);
    }

    pub(crate) fn take(&self, limit: Duration) -> Taken<T> {
        self.take_before(self.opened(), limit)
    }

    /// Wait only for passes already open when this command list closed.
    pub(crate) fn take_before(&self, before: u64, limit: Duration) -> Taken<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let before = before.min(self.opened.load(Relaxed));
        let pending = |s: &PassState<T>| s.live.iter().any(|&n| n <= before);
        let mut waited = Duration::ZERO;
        let mut timed_out = false;
        if HELD.get() == 0 && pending(&state) {
            let began = Instant::now();
            state.waiters += 1;
            let (mut next, timeout) = self.ended.wait_timeout_while(state, limit, |s| pending(s))
                .unwrap_or_else(|e| e.into_inner());
            next.waiters -= 1;
            timed_out = timeout.timed_out() && pending(&next);
            waited = began.elapsed();
            state = next;
        }
        Taken { items: std::mem::take(&mut state.queued), waited, timed_out }
    }

    pub(crate) fn take_queued(&self) -> Taken<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Taken { items: std::mem::take(&mut state.queued), waited: Duration::ZERO, timed_out: false }
    }
}

impl<T> Drop for Open<'_, T> {
    fn drop(&mut self) {
        if self.held {
            HELD.set(HELD.get().saturating_sub(1));
        }
        let mut state = self.hoist.state.lock().unwrap_or_else(|e| e.into_inner());
        let at = state.live.iter().position(|&n| n == self.number).expect("open texture or heap pass");
        state.live.swap_remove(at);
        if state.waiters > 0 {
            self.hoist.ended.notify_all();
        }
    }
}

static HOISTED: Hoist<PreludeUpload> = Hoist::new();

/// Counts since the last five-second line: pushed, claimed by a submission
/// through here, found with nothing to claim, claimed already when their own
/// list came to them, claimed again by their own list (changed since), takes
/// that waited, wait µs, longest wait µs, timeouts.
static STATS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

/// Taken by a texture pass before it takes slots out of the due queue, held
/// until it ends.
pub(crate) fn open() -> Open<'static, PreludeUpload> {
    HOISTED.open()
}

/// An upload a texture pass recorded on its list.
pub(crate) fn push(upload: PreludeUpload) {
    STATS[0].fetch_add(1, Relaxed);
    HOISTED.push(upload);
}

/// How many texture passes were opened so far (a list's mark at its close).
pub(crate) fn opened() -> u64 {
    HOISTED.opened()
}

/// At a submission, before its first list's uploads: the uploads recorded
/// by the passes that may have taken out a slot its lists read, those
/// opened before the last of them closed (`before`, [`opened`] then).
/// Waiting for every pass still open, also those opened after all of its
/// lists were translated, cost pmfwiw 29 ms a second (.03, RTX 4070 Ti).
pub(crate) fn take(before: u64) -> Vec<PreludeUpload> {
    let taken = HOISTED.take_before(before, wait_limit());
    let us = taken.waited.as_micros() as u64;
    if us > 0 {
        STATS[5].fetch_add(1, Relaxed);
        STATS[6].fetch_add(us, Relaxed);
        STATS[7].fetch_max(us, Relaxed);
    }
    STATS[8].fetch_add(u64::from(taken.timed_out), Relaxed);
    taken.items
}

/// Of the uploads [`take`] gave, `claimed` were claimed and `idle` had
/// nothing to upload.
pub(crate) fn claimed(claimed: usize, idle: usize) {
    STATS[1].fetch_add(claimed as u64, Relaxed);
    STATS[2].fetch_add(idle as u64, Relaxed);
}

/// An upload claimed through here, come to by its own list: `again` if
/// that claimed it once more.
pub(crate) fn own_list(again: bool) {
    STATS[if again { 4 } else { 3 }].fetch_add(1, Relaxed);
}

/// The five-second line (when on).
pub(crate) fn line() {
    if !on() {
        return;
    }
    let [pushed, moved, idle, skipped, again, waits, wait_us, longest, timeouts] = STATS.each_ref().map(|s| s.swap(0, Relaxed));
    tracing::info!(
        "thin upload order: {pushed} uploads from texture passes queued, {moved} claimed ahead by a submission ({idle} had \
         nothing to upload), {skipped} then skipped by their own list ({again} uploaded again); waited for passes {waits} \
         times, {wait_us} us in all, longest {longest} us, {timeouts} timeouts"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    /// With no pass open a take does not wait, and drains the queue.
    #[test]
    fn take_drains_without_waiting() {
        let hoist = Hoist::<u32>::new();
        hoist.push(1);
        hoist.push(2);
        let taken = hoist.take(Duration::from_secs(5));
        assert_eq!(taken.items, vec![1, 2]);
        assert!(!taken.timed_out);
        assert!(taken.waited < Duration::from_secs(1));
        assert!(hoist.take(Duration::ZERO).items.is_empty());
    }

    /// A take before a mark waits for the passes opened up to it, not for
    /// one opened after it.
    #[test]
    fn take_before_waits_only_for_passes_opened_before_the_mark() {
        let hoist = Arc::new(Hoist::<u32>::new());
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let early = {
            let hoist = hoist.clone();
            std::thread::spawn(move || {
                let open = hoist.open();
                opened_tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(50));
                hoist.push(1);
                drop(open);
                // A later pass, open until told.
                let late = hoist.open();
                opened_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                hoist.push(2);
                drop(late);
            })
        };
        opened_rx.recv().unwrap();
        let mark = hoist.opened();
        assert_eq!(mark, 1);
        let taken = hoist.take_before(mark, Duration::from_secs(10));
        assert!(!taken.timed_out);
        assert_eq!(taken.items, vec![1]);
        assert!(taken.waited >= Duration::from_millis(30));
        opened_rx.recv().unwrap();
        // The later pass is open; a take before the old mark does not wait.
        let quick = hoist.take_before(mark, Duration::from_secs(10));
        assert!(quick.items.is_empty());
        assert_eq!(quick.waited, Duration::ZERO);
        go_tx.send(()).unwrap();
        let rest = hoist.take_before(u64::MAX, Duration::from_secs(10));
        assert_eq!(rest.items, vec![2]);
        early.join().unwrap();
    }

    /// A take of what is queued does not wait for an open pass, and leaves
    /// it open for the next take, which waits for it.
    #[test]
    fn take_queued_leaves_open_passes_for_the_next_take() {
        let hoist = Arc::new(Hoist::<u32>::new());
        hoist.push(1);
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let pass = {
            let hoist = hoist.clone();
            std::thread::spawn(move || {
                let open = hoist.open();
                opened_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                std::thread::sleep(Duration::from_millis(50));
                hoist.push(7);
                drop(open);
            })
        };
        opened_rx.recv().unwrap();
        let quick = hoist.take_queued();
        assert_eq!(quick.items, vec![1]);
        assert_eq!(quick.waited, Duration::ZERO);
        go_tx.send(()).unwrap();
        let taken = hoist.take(Duration::from_secs(10));
        assert!(!taken.timed_out);
        assert_eq!(taken.items, vec![7]);
        pass.join().unwrap();
    }

    /// A take waits for a pass of the epoch it closes, and gets what that
    /// pass pushed before it ended.
    #[test]
    fn take_waits_for_open_pass() {
        let hoist = Arc::new(Hoist::<u32>::new());
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let pass = {
            let hoist = hoist.clone();
            std::thread::spawn(move || {
                let open = hoist.open();
                opened_tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(50));
                hoist.push(7);
                drop(open);
            })
        };
        opened_rx.recv().unwrap();
        let taken = hoist.take(Duration::from_secs(10));
        assert!(!taken.timed_out);
        assert_eq!(taken.items, vec![7]);
        assert!(taken.waited >= Duration::from_millis(30));
        pass.join().unwrap();
    }

    /// A pass that does not end within the limit: the take gives up, and
    /// what the pass pushes later goes to the next take.
    #[test]
    fn take_times_out() {
        let hoist = Arc::new(Hoist::<u32>::new());
        let release = Arc::new(AtomicBool::new(false));
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let pass = {
            let (hoist, release) = (hoist.clone(), release.clone());
            std::thread::spawn(move || {
                let open = hoist.open();
                opened_tx.send(()).unwrap();
                while !release.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                hoist.push(9);
                drop(open);
            })
        };
        opened_rx.recv().unwrap();
        let taken = hoist.take(Duration::from_millis(20));
        assert!(taken.timed_out);
        assert!(taken.items.is_empty());
        assert!(taken.waited >= Duration::from_millis(20));
        release.store(true, SeqCst);
        pass.join().unwrap();
        let taken = hoist.take(Duration::from_secs(5));
        assert_eq!(taken.items, vec![9]);
    }

    /// A take on a thread inside a pass does not wait for that pass (it
    /// would wait for itself until the limit).
    #[test]
    fn take_inside_a_pass_does_not_wait_for_itself() {
        let hoist = Hoist::<u32>::new();
        let _open = hoist.open();
        let taken = hoist.take(Duration::from_secs(5));
        assert!(!taken.timed_out);
        assert!(taken.waited < Duration::from_secs(1));
    }

    /// A detached guard is waited for even on the thread that opened it, and
    /// may end on another thread.
    #[test]
    fn a_detached_pass_is_waited_for_and_ends_elsewhere() {
        let hoist: &'static Hoist<u32> = Box::leak(Box::new(Hoist::new()));
        let open = hoist.open_detached();
        assert_eq!(HELD.get(), 0);
        assert!(hoist.take(Duration::from_millis(10)).timed_out);
        drop(open);
        let open = hoist.open_detached();
        let pass = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            hoist.push(3);
            drop(open);
        });
        let taken = hoist.take(Duration::from_secs(10));
        assert!(!taken.timed_out);
        assert_eq!(taken.items, vec![3]);
        pass.join().unwrap();
        assert_eq!(HELD.get(), 0);
    }

    /// A pass ending after a timeout does not hold up later submissions.
    #[test]
    fn a_timed_out_pass_can_finish_before_the_next_submission() {
        let hoist = Arc::new(Hoist::<u32>::new());
        // A pass on another thread, opened after a first take.
        let _ = hoist.take(Duration::ZERO);
        let (opened_tx, opened_rx) = std::sync::mpsc::channel();
        let (end_tx, end_rx) = std::sync::mpsc::channel::<()>();
        let pass = {
            let hoist = hoist.clone();
            std::thread::spawn(move || {
                let open = hoist.open();
                opened_tx.send(()).unwrap();
                end_rx.recv().unwrap();
                drop(open);
            })
        };
        opened_rx.recv().unwrap();
        // Its epoch is closed by this take, which waits and times out.
        assert!(hoist.take(Duration::from_millis(10)).timed_out);
        end_tx.send(()).unwrap();
        pass.join().unwrap();
        // Ended: neither side holds anything.
        assert!(!hoist.take(Duration::from_millis(10)).timed_out);
        assert!(!hoist.take(Duration::from_millis(10)).timed_out);
    }
}
