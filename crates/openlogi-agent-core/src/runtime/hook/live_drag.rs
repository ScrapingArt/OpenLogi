//! Continuous 1:1 live drag tracking for desktop Spaces navigation.
//!
//! When a gesture button is held and dragged horizontally on macOS, this tracker
//! streams real-time normalized progress to the WindowServer DockSwipe API so
//! desktop Spaces track pointer movement 1:1.

use std::time::Instant;

use openlogi_core::binding::GESTURE_HOLD_FOR_SWIPE;
pub use openlogi_inject::LiveDragPhase;

/// Drag travel distance (in pixels) required to break deadband and activate live drag.
const DRAG_DEADBAND: f64 = 15.0;

/// Mouse travel distance (in pixels) that corresponds to 1.0 (100%) Space travel.
const FULL_TRAVEL_DISTANCE: f64 = 400.0;

/// Minimum progress required on release to complete the switch rather than spring back.
const SNAP_THRESHOLD: f64 = 0.35;

/// Continuous 1:1 live drag state machine.
#[derive(Debug, Default)]
pub struct LiveSpaceDrag {
    active: bool,
    held_since: Option<Instant>,
    accumulated_x: f64,
    accumulated_y: f64,
}

impl LiveSpaceDrag {
    /// Create a tracker for a hold that started at `started_at`.
    #[must_use]
    pub fn with_started_at(started_at: Instant) -> Self {
        Self {
            active: false,
            held_since: Some(started_at),
            accumulated_x: 0.0,
            accumulated_y: 0.0,
        }
    }

    /// Reset tracker state upon a new hold.
    #[cfg(test)]
    pub fn reset(&mut self) {
        *self = Self::with_started_at(Instant::now());
    }

    /// Whether live drag is actively streaming frames.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Feed delta movement into the tracker.
    ///
    /// Returns `Some((progress, phase))` when a live drag frame should be posted.
    pub fn update(&mut self, dx: f64, dy: f64) -> Option<(f64, LiveDragPhase)> {
        self.accumulated_x += dx;
        self.accumulated_y += dy;

        if !self.active {
            let held_long_enough = self
                .held_since
                .is_some_and(|t| t.elapsed() >= GESTURE_HOLD_FOR_SWIPE);
            let abs_x = self.accumulated_x.abs();
            let abs_y = self.accumulated_y.abs();
            if held_long_enough && abs_x >= DRAG_DEADBAND && abs_x > abs_y {
                self.active = true;
                return Some((self.current_progress(), LiveDragPhase::Began));
            }
            return None;
        }

        Some((self.current_progress(), LiveDragPhase::Changed))
    }

    /// Finish the drag on normal button release.
    ///
    /// Returns `Some((progress, LiveDragPhase::Ended))` if live drag was active.
    /// If progress meets [`SNAP_THRESHOLD`], the signed progress is passed so
    /// the Dock switches to the target desktop; otherwise `0.0` is passed so
    /// the Dock springs back to the origin space.
    pub fn finish(&mut self) -> Option<(f64, LiveDragPhase)> {
        if !self.active {
            self.clear();
            return None;
        }

        let raw_progress = self.current_progress();
        self.clear();

        let end_progress = if raw_progress.abs() >= SNAP_THRESHOLD {
            raw_progress
        } else {
            0.0
        };

        Some((end_progress, LiveDragPhase::Ended))
    }

    /// Cancel an abnormal hold (`interrupt`, `invalidated_sources`, stale-press replacement).
    ///
    /// Always forces `0.0` progress on `LiveDragPhase::Ended` when a live drag
    /// was active so the Dock springs back rather than switching spaces.
    pub fn cancel(&mut self) -> Option<(f64, LiveDragPhase)> {
        if !self.active {
            self.clear();
            return None;
        }

        self.clear();
        Some((0.0, LiveDragPhase::Ended))
    }

    fn clear(&mut self) {
        self.active = false;
        self.held_since = None;
        self.accumulated_x = 0.0;
        self.accumulated_y = 0.0;
    }

    fn current_progress(&self) -> f64 {
        (self.accumulated_x / FULL_TRAVEL_DISTANCE).clamp(-1.0, 1.0)
    }

    /// Test-only seam: backdate the hold duration past [`GESTURE_HOLD_FOR_SWIPE`].
    #[cfg(test)]
    pub fn backdate_hold_for_test(&mut self) {
        if self.held_since.is_some() {
            self.held_since = Instant::now().checked_sub(GESTURE_HOLD_FOR_SWIPE * 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapid_click_with_motion_does_not_activate_before_hold_threshold() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        assert_eq!(drag.update(25.0, 0.0), None);
        assert!(!drag.is_active());
        assert_eq!(drag.finish(), None);
    }

    #[test]
    fn small_movements_within_deadband_do_not_activate() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.update(5.0, 2.0), None);
        assert_eq!(drag.update(4.0, -1.0), None);
        assert!(!drag.is_active());
        assert_eq!(drag.finish(), None);
    }

    #[test]
    fn vertical_dominant_motion_does_not_activate_space_drag() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.update(5.0, 25.0), None);
        assert!(!drag.is_active());
        assert_eq!(drag.finish(), None);
    }

    #[test]
    fn horizontal_motion_beyond_deadband_begins_changes_and_clamps() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.update(20.0, 0.0), Some((0.05, LiveDragPhase::Began)));
        assert!(drag.is_active());

        assert_eq!(drag.update(80.0, 0.0), Some((0.25, LiveDragPhase::Changed)));
        assert_eq!(drag.update(100.0, 0.0), Some((0.5, LiveDragPhase::Changed)));
        assert_eq!(drag.update(400.0, 0.0), Some((1.0, LiveDragPhase::Changed)));

        assert_eq!(drag.finish(), Some((1.0, LiveDragPhase::Ended)));
        assert!(!drag.is_active());

        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.update(-500.0, 0.0), Some((-1.0, LiveDragPhase::Began)));
        assert_eq!(drag.finish(), Some((-1.0, LiveDragPhase::Ended)));
    }

    #[test]
    fn drag_retracted_below_snap_threshold_springs_back() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        drag.backdate_hold_for_test();
        let _ = drag.update(40.0, 0.0);
        assert!(drag.is_active());

        let _ = drag.update(-30.0, 0.0);
        assert!(drag.current_progress() < SNAP_THRESHOLD);

        assert_eq!(drag.finish(), Some((0.0, LiveDragPhase::Ended)));
    }

    #[test]
    fn cancel_forces_zero_ended_when_active_and_none_when_inactive() {
        let mut drag = LiveSpaceDrag::default();
        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.cancel(), None);

        drag.reset();
        drag.backdate_hold_for_test();
        assert_eq!(drag.update(200.0, 0.0), Some((0.5, LiveDragPhase::Began)));
        assert_eq!(drag.cancel(), Some((0.0, LiveDragPhase::Ended)));
        assert!(!drag.is_active());
        assert_eq!(drag.finish(), None);
    }
}
