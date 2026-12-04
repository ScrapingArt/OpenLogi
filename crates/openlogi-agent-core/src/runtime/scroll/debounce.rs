//! Wheel bounce and middle-click disturbance guards.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Longest time after the last forward report that a reverse report can still
/// be the wheel's mechanical bounce.
const REBOUND_WINDOW: Duration = Duration::from_millis(150);

/// Reverse travel, in notches, still treated as bounce. Measured bounces at a
/// stop on an MX Master 3S came to 0.27 to 0.73 notch, all within 7 ms of each
/// other and about 70 ms after the last forward report.
const REBOUND_LIMIT_NOTCHES: f64 = 1.0;

/// Middle-click disturbance suppression window (150 ms in recorded Options+
/// event traces).
const MIDDLE_PRESS_WINDOW: Duration = Duration::from_millis(150);

/// Swallows the wheel's spring bounce at a stop.
///
/// Options+ passes this bounce through (about one burst in ten ends with a
/// reverse tail in its recordings), so this guard is an OpenLogi addition that
/// sits upstream of the Options+ model and leaves the model itself untouched.
/// A reverse report within [`REBOUND_WINDOW`] of the last forward report is
/// dropped until the reverse travel exceeds [`REBOUND_LIMIT_NOTCHES`]; past
/// that it is a deliberate reversal and passes.
#[derive(Clone, Debug, Default)]
pub(super) struct WheelReboundGuard {
    /// Direction of the last forward report, `true` for positive.
    forward_positive: bool,
    last_forward: Option<Instant>,
    reverse_travel: f64,
}

impl WheelReboundGuard {
    #[cfg(test)]
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Whether the vertical report `notches` arriving at `at` should reach the
    /// model.
    #[must_use]
    pub(super) fn admits(&mut self, notches: f64, at: Instant) -> bool {
        if notches == 0.0 || !notches.is_finite() {
            return true;
        }
        let positive = notches > 0.0;
        let Some(last) = self.last_forward else {
            self.forward(positive, at);
            return true;
        };
        if positive == self.forward_positive {
            self.forward(positive, at);
            return true;
        }
        if at.saturating_duration_since(last) >= REBOUND_WINDOW {
            self.forward(positive, at);
            return true;
        }
        self.reverse_travel += notches.abs();
        if self.reverse_travel > REBOUND_LIMIT_NOTCHES {
            self.forward(positive, at);
            return true;
        }
        false
    }

    fn forward(&mut self, positive: bool, at: Instant) {
        self.forward_positive = positive;
        self.last_forward = Some(at);
        self.reverse_travel = 0.0;
    }
}

/// Lock-free suppression window after a middle-button press.
///
/// Clicking the mouse wheel can jolt it by a notch or two. Uses an atomic
/// timestamp relative to a monotonic `OnceLock<Instant>` anchor storing
/// `elapsed_nanos.saturating_add(1)` so `0` cleanly represents "never pressed"
/// even at `t = 0`, avoiding any mutex on the OS hook or HID++ worker threads.
#[derive(Debug, Default)]
pub(super) struct MiddlePressWindow {
    origin: OnceLock<Instant>,
    /// `elapsed_nanos + 1` since `origin`, or `0` when open / never pressed.
    last_press_encoded: AtomicU64,
}

impl MiddlePressWindow {
    /// Record a middle-button press at the current instant without blocking.
    pub(super) fn record(&self) {
        self.record_at(Instant::now());
    }

    /// Record a middle-button press at `at` without blocking.
    pub(super) fn record_at(&self, at: Instant) {
        let origin = *self.origin.get_or_init(|| at);
        let elapsed_nanos =
            u64::try_from(at.saturating_duration_since(origin).as_nanos()).unwrap_or(u64::MAX);
        let encoded = elapsed_nanos.saturating_add(1);
        self.last_press_encoded.fetch_max(encoded, Ordering::AcqRel);
    }

    /// Whether vertical wheel reports at the current instant fall inside the
    /// middle-click disturbance window.
    #[must_use]
    pub(super) fn is_disturbed(&self) -> bool {
        self.is_disturbed_at(Instant::now())
    }

    /// Whether vertical wheel reports at `at` fall inside the middle-click
    /// disturbance window.
    #[must_use]
    pub(super) fn is_disturbed_at(&self, at: Instant) -> bool {
        let encoded = self.last_press_encoded.load(Ordering::Acquire);
        if encoded == 0 {
            return false;
        }
        let Some(&origin) = self.origin.get() else {
            return false;
        };
        let press_nanos = encoded - 1;
        let now_nanos =
            u64::try_from(at.saturating_duration_since(origin).as_nanos()).unwrap_or(u64::MAX);
        let Some(since_press) = now_nanos.checked_sub(press_nanos) else {
            return true;
        };
        Duration::from_nanos(since_press) <= MIDDLE_PRESS_WINDOW
    }

    /// Clear any active disturbance window without acquiring a lock.
    #[cfg(test)]
    pub(super) fn reset(&self) {
        self.last_press_encoded.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{MiddlePressWindow, WheelReboundGuard};

    #[test]
    fn rebound_guard_swallows_a_bounce_after_a_stop() {
        let mut guard = WheelReboundGuard::default();
        let base = Instant::now();
        assert!(guard.admits(-0.13, base));
        assert!(guard.admits(-0.13, base + Duration::from_millis(60)));
        // Three small reverse reports within 150 ms (total 0.73 <= 1.0 notch).
        let bounce = base + Duration::from_millis(130);
        assert!(!guard.admits(0.2, bounce));
        assert!(!guard.admits(0.33, bounce + Duration::from_millis(1)));
        assert!(!guard.admits(0.2, bounce + Duration::from_millis(7)));
    }

    #[test]
    fn rebound_guard_passes_a_deliberate_reversal() {
        let mut guard = WheelReboundGuard::default();
        let base = Instant::now();
        assert!(guard.admits(-0.5, base));
        assert!(!guard.admits(0.5, base + Duration::from_millis(20)));
        // Past one notch of reverse travel the turn is real and passes.
        assert!(guard.admits(0.6, base + Duration::from_millis(40)));
        // It is now the forward direction.
        assert!(guard.admits(0.2, base + Duration::from_millis(60)));
        assert!(!guard.admits(-0.2, base + Duration::from_millis(80)));
    }

    #[test]
    fn rebound_guard_admits_reversal_at_or_after_150ms() {
        let mut guard = WheelReboundGuard::default();
        let base = Instant::now();
        assert!(guard.admits(-0.2, base));
        assert!(!guard.admits(0.2, base + Duration::from_millis(149)));
        assert!(guard.admits(-0.2, base + Duration::from_millis(200)));
        assert!(guard.admits(0.2, base + Duration::from_millis(350)));
    }

    #[test]
    fn rebound_guard_starts_open_and_ignores_zero_and_nan() {
        let mut guard = WheelReboundGuard::default();
        let base = Instant::now();
        assert!(guard.admits(0.2, base));
        assert!(guard.admits(0.0, base));
        assert!(guard.admits(f64::NAN, base));
        guard.reset();
        assert!(guard.admits(-0.2, base));
    }

    #[test]
    fn middle_press_window_starts_open_with_zero_sentinel() {
        let window = MiddlePressWindow::default();
        let now = Instant::now();
        assert!(!window.is_disturbed_at(now));
        assert!(!window.is_disturbed());
    }

    #[test]
    fn middle_press_window_suppresses_at_t0_and_throughout_150ms_then_admits() {
        let window = MiddlePressWindow::default();
        let base = Instant::now();

        window.record_at(base);
        // Even at t = 0, the +1 sentinel prevents confusion with "never pressed".
        assert!(window.is_disturbed_at(base));
        assert!(window.is_disturbed_at(base + Duration::from_millis(50)));
        assert!(window.is_disturbed_at(base + Duration::from_millis(150)));
        assert!(
            !window.is_disturbed_at(base + Duration::from_millis(150) + Duration::from_nanos(1))
        );
        assert!(!window.is_disturbed_at(base + Duration::from_millis(151)));
        assert!(!window.is_disturbed_at(base + Duration::from_millis(200)));
    }

    #[test]
    fn middle_press_window_reset_clears_and_rearms() {
        let window = MiddlePressWindow::default();
        let base = Instant::now();

        window.record_at(base);
        assert!(window.is_disturbed_at(base + Duration::from_millis(10)));

        window.reset();
        assert!(!window.is_disturbed_at(base + Duration::from_millis(10)));

        let later = base + Duration::from_millis(200);
        window.record_at(later);
        assert!(window.is_disturbed_at(later));
        assert!(window.is_disturbed_at(later + Duration::from_millis(150)));
        assert!(!window.is_disturbed_at(later + Duration::from_millis(151)));
    }

    #[test]
    fn middle_press_window_is_lock_free_across_threads() {
        let window = Arc::new(MiddlePressWindow::default());
        let writer = Arc::clone(&window);
        let t = thread::spawn(move || {
            for _ in 0..1000 {
                writer.record();
            }
        });
        for _ in 0..1000 {
            let _ = window.is_disturbed();
        }
        t.join().expect("writer thread finished");
        assert!(window.is_disturbed());
    }
}
