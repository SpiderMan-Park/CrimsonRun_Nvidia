use std::time::{Duration, Instant};

/// Samples the intervals between original game presents with fresh 3D inputs.
/// Generated frames and monitor refreshes never enter this counter.
#[derive(Default)]
pub(super) struct NativeCadence {
    last: Option<Instant>,
    elapsed: Duration,
    samples: u32,
    late: u32,
    pub(super) active: bool,
}

impl NativeCadence {
    pub(super) const fn new() -> Self {
        Self { last: None, elapsed: Duration::ZERO, samples: 0, late: 0, active: false }
    }

    pub(super) fn observe(&mut self, now: Instant, eligible: bool) -> bool {
        if !eligible {
            *self = Self::new();
            return false;
        }
        let Some(last) = self.last.replace(now) else { return false };
        let interval = now.saturating_duration_since(last);
        if interval >= Duration::from_millis(50) {
            *self = Self { last: Some(now), ..Self::new() };
            return false;
        }
        self.elapsed += interval;
        self.samples += 1;
        let (window_ms, min_fps, late_ms) = if self.active { (500, 50., 25) } else { (2000, 58., 20) };
        self.late += u32::from(interval > Duration::from_millis(late_ms));
        if self.elapsed >= Duration::from_millis(window_ms) {
            let fps = f64::from(self.samples) / self.elapsed.as_secs_f64();
            self.active = fps >= min_fps && self.late * 20 <= self.samples;
            self.elapsed = Duration::ZERO;
            self.samples = 0;
            self.late = 0;
        }
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_or_uneven_native_frames_keep_generation_off() {
        for intervals in [[45, 45], [32, 2]] {
            let mut gate = NativeCadence::new();
            let mut now = Instant::now();
            for ms in intervals.into_iter().cycle().take(400) {
                now += Duration::from_millis(ms);
                assert!(!gate.observe(now, true));
            }
        }
    }

    #[test]
    fn stable_native_frames_enable_and_must_requalify_after_a_stall_or_menu() {
        let mut gate = NativeCadence::new();
        let mut now = Instant::now();
        gate.observe(now, true);
        for _ in 0..119 {
            now += Duration::from_micros(16683); // 59.94 Hz
            assert!(!gate.observe(now, true));
        }
        now += Duration::from_micros(16683);
        assert!(gate.observe(now, true));
        for _ in 0..24 {
            now += Duration::from_millis(24);
            gate.observe(now, true);
        }
        assert!(!gate.active);
        for _ in 0..300 {
            now += Duration::from_millis(16);
            gate.observe(now, true);
        }
        assert!(gate.active);
        now += Duration::from_millis(90);
        assert!(!gate.observe(now, true));
        for _ in 0..130 {
            now += Duration::from_millis(16);
            gate.observe(now, true);
        }
        assert!(gate.active);
        assert!(!gate.observe(now, false));
    }
}
