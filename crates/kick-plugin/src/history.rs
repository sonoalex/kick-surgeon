//! Undo / redo of the whole kick: every parameter and the loaded samples.
//!
//! A [`Snapshot`] holds the parameters' normalized values and the sample bank's slots
//! (shared `Arc`s, so the audio is never copied). The editor records the state *before* each
//! change: when a parameter gesture begins (a knob grab, a button) and before actions that
//! bypass parameter gestures (loading a sample, Randomise, presets, A/B, bounce...). Changes
//! that follow each other within [`COALESCE`] make one step, so an action that sets twenty
//! parameters is undone at once.

use nih_plug::prelude::{GuiContext, ParamPtr, Params};
use std::time::{Duration, Instant};

use crate::samples::SampleBank;
use crate::KickSurgeonParams;
use kick_core::SampleRef;

/// Steps kept.
const DEPTH: usize = 100;
/// Records closer together than this merge into one step.
pub const COALESCE: Duration = Duration::from_millis(400);

/// The whole kick state.
#[derive(Clone, PartialEq)]
pub struct Snapshot {
    /// Normalized values, in `param_map` order.
    values: Vec<f32>,
    slots: Vec<Option<SampleRef>>,
}

impl Snapshot {
    pub fn capture(params: &KickSurgeonParams) -> Self {
        let values = params
            .param_map()
            .iter()
            // SAFETY: the pointers come from `params`, which outlives this call.
            .map(|(_, ptr, _)| unsafe { ptr.unmodulated_normalized_value() })
            .collect();
        let slots = params
            .samples
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .slots
            .to_vec();
        Self { values, slots }
    }

    /// Sets every parameter that differs (as host gestures) and the samples.
    pub fn restore(&self, params: &KickSurgeonParams, gui: &dyn GuiContext) {
        let map: Vec<ParamPtr> = params.param_map().into_iter().map(|(_, p, _)| p).collect();
        for (ptr, &value) in map.iter().zip(&self.values) {
            // SAFETY: as above; the GUI context outlives the editor.
            unsafe {
                if (ptr.unmodulated_normalized_value() - value).abs() > f32::EPSILON {
                    gui.raw_begin_set_parameter(*ptr);
                    gui.raw_set_parameter_normalized(*ptr, value);
                    gui.raw_end_set_parameter(*ptr);
                }
            }
        }
        let mut bank = params.samples.write().unwrap_or_else(|e| e.into_inner());
        let restored: SampleBank = SampleBank {
            slots: std::array::from_fn(|i| self.slots.get(i).cloned().flatten()),
        };
        *bank = restored;
    }
}

/// Undo and redo stacks of states (generic so the logic is testable without a host).
pub struct History<T: PartialEq> {
    undo: Vec<T>,
    redo: Vec<T>,
    last_record: Option<Instant>,
}

impl<T: PartialEq> Default for History<T> {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            last_record: None,
        }
    }
}

impl<T: PartialEq> History<T> {
    /// Records `before` (the state as it was before a change) at `now`. A record within
    /// [`COALESCE`] of the previous one joins its step.
    pub fn record(&mut self, before: impl FnOnce() -> T, now: Instant) {
        let recent = self
            .last_record
            .is_some_and(|t| now.saturating_duration_since(t) < COALESCE);
        self.last_record = Some(now);
        if recent {
            return;
        }
        let before = before();
        if self.undo.last() != Some(&before) {
            self.undo.push(before);
            if self.undo.len() > DEPTH {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// The state to go back to, given the current one (kept for redo).
    pub fn undo(&mut self, current: T) -> Option<T> {
        let mut previous = self.undo.pop()?;
        // Skip a step that is the current state (a change that set nothing).
        while previous == current {
            previous = self.undo.pop()?;
        }
        self.redo.push(current);
        self.last_record = None;
        Some(previous)
    }

    /// The state to go forward to, given the current one (kept for undo).
    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        self.last_record = None;
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, start: Instant) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn undo_and_redo_walk_the_steps() {
        let t0 = Instant::now();
        let mut h = History::default();
        let mut state = 0;
        for (i, ms) in [0, 1000, 2000].into_iter().enumerate() {
            h.record(|| state, at(ms, t0));
            state = i + 1;
        }
        assert_eq!(state, 3);
        state = h.undo(state).unwrap();
        assert_eq!(state, 2);
        state = h.undo(state).unwrap();
        assert_eq!(state, 1);
        state = h.redo(state).unwrap();
        assert_eq!(state, 2);
        state = h.redo(state).unwrap();
        assert_eq!(state, 3);
        assert!(h.redo(state).is_none());
        state = h.undo(state).unwrap();
        state = h.undo(state).unwrap();
        state = h.undo(state).unwrap();
        assert_eq!(state, 0);
        assert!(h.undo(state).is_none());
    }

    #[test]
    fn quick_changes_make_one_step_and_a_new_change_drops_redo() {
        let t0 = Instant::now();
        let mut h = History::default();
        // An action that sets several parameters in a burst.
        h.record(|| 0, at(0, t0));
        h.record(|| 1, at(10, t0));
        h.record(|| 2, at(20, t0));
        assert_eq!(h.undo(3), Some(0));
        assert!(h.can_redo());
        h.record(|| 0, at(5000, t0));
        assert!(!h.can_redo());
    }

    #[test]
    fn a_step_equal_to_the_current_state_is_skipped() {
        let t0 = Instant::now();
        let mut h = History::default();
        h.record(|| 1, at(0, t0));
        h.record(|| 2, at(1000, t0));
        // The last change set nothing: undo goes straight to 1.
        assert_eq!(h.undo(2), Some(1));
    }

    #[test]
    fn depth_is_bounded() {
        let t0 = Instant::now();
        let mut h = History::default();
        for i in 0..(DEPTH as u64 + 20) {
            h.record(|| i, at(i * 1000, t0));
        }
        let mut n = 0;
        let mut s = u64::MAX;
        while let Some(prev) = h.undo(s) {
            s = prev;
            n += 1;
        }
        assert_eq!(n, DEPTH);
        assert_eq!(s, 20);
    }
}
