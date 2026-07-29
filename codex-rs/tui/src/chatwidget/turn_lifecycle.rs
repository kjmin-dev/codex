//! Agent-turn lifecycle state for `ChatWidget`.

use std::collections::HashSet;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use codex_utils_sleep_inhibitor::SleepInhibitor;

#[derive(Debug)]
pub(super) struct TurnLifecycleState {
    pub(super) sleep_inhibitor: SleepInhibitor,
    /// Tracks whether codex-core currently considers an agent turn to be in progress.
    pub(super) agent_turn_running: bool,
    pub(super) last_turn_id: Option<String>,
    pub(super) budget_limited_turn_ids: HashSet<String>,
    /// Monotonic start time for the active turn, preserved across TUI state restoration.
    pub(super) active_turn_started_at: Option<Instant>,
}

impl TurnLifecycleState {
    pub(super) fn new(prevent_idle_sleep: bool) -> Self {
        Self {
            sleep_inhibitor: SleepInhibitor::new(prevent_idle_sleep),
            agent_turn_running: false,
            last_turn_id: None,
            budget_limited_turn_ids: HashSet::new(),
            active_turn_started_at: None,
        }
    }

    pub(super) fn start(&mut self, started_at: Instant) {
        self.agent_turn_running = true;
        self.active_turn_started_at = Some(started_at);
        self.sleep_inhibitor.set_turn_running(/*turn_running*/ true);
    }

    pub(super) fn finish(&mut self) {
        self.agent_turn_running = false;
        self.active_turn_started_at = None;
        self.sleep_inhibitor
            .set_turn_running(/*turn_running*/ false);
    }

    pub(super) fn elapsed_seconds_at(&self, now: Instant) -> Option<u64> {
        self.active_turn_started_at
            .map(|started_at| now.saturating_duration_since(started_at).as_secs())
    }

    pub(super) fn started_at_for_turn(&self, turn_id: &str, started_at: Option<i64>) -> Instant {
        if self.agent_turn_running
            && self.last_turn_id.as_deref() == Some(turn_id)
            && let Some(active_turn_started_at) = self.active_turn_started_at
        {
            return active_turn_started_at;
        }
        instant_from_unix_timestamp_secs(started_at)
    }

    pub(super) fn reset_thread(&mut self) {
        self.finish();
        self.last_turn_id = None;
        self.budget_limited_turn_ids.clear();
    }

    pub(super) fn set_prevent_idle_sleep(&mut self, enabled: bool) {
        self.sleep_inhibitor = SleepInhibitor::new(enabled);
        self.sleep_inhibitor
            .set_turn_running(self.agent_turn_running);
    }

    pub(super) fn mark_budget_limited(&mut self, turn_id: String) {
        self.budget_limited_turn_ids.insert(turn_id);
    }

    pub(super) fn take_budget_limited(&mut self, turn_id: &str) -> bool {
        self.budget_limited_turn_ids.remove(turn_id)
    }
}

pub(super) fn instant_from_unix_timestamp_secs(started_at: Option<i64>) -> Instant {
    let now_system = SystemTime::now();
    let now_instant = Instant::now();
    instant_from_unix_timestamp_secs_at(started_at, now_system, now_instant)
}

fn instant_from_unix_timestamp_secs_at(
    started_at: Option<i64>,
    now_system: SystemTime,
    now_instant: Instant,
) -> Instant {
    let Some(started_at) = started_at
        .and_then(|started_at| u64::try_from(started_at).ok())
        .filter(|started_at| *started_at > 0)
    else {
        return now_instant;
    };
    let Some(started_at) = UNIX_EPOCH.checked_add(Duration::from_secs(started_at)) else {
        return now_instant;
    };
    let Ok(age) = now_system.duration_since(started_at) else {
        return now_instant;
    };
    now_instant.checked_sub(age).unwrap_or(now_instant)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_finish_update_running_state() {
        let mut state = TurnLifecycleState::new(/*prevent_idle_sleep*/ false);

        state.start(Instant::now());
        assert!(state.agent_turn_running);
        assert!(state.active_turn_started_at.is_some());
        assert!(state.sleep_inhibitor.is_turn_running());

        state.finish();
        assert!(!state.agent_turn_running);
        assert!(state.active_turn_started_at.is_none());
        assert!(!state.sleep_inhibitor.is_turn_running());
    }

    #[test]
    fn unix_timestamp_is_converted_to_monotonic_turn_start() {
        let now_system = UNIX_EPOCH + Duration::from_secs(1_000);
        let now_instant = Instant::now();

        assert_eq!(
            instant_from_unix_timestamp_secs_at(Some(910), now_system, now_instant),
            now_instant - Duration::from_secs(90)
        );
    }

    #[test]
    fn invalid_or_future_unix_timestamp_falls_back_to_now() {
        let now_system = UNIX_EPOCH + Duration::from_secs(1_000);
        let now_instant = Instant::now();

        for started_at in [None, Some(-1), Some(0), Some(1_001)] {
            assert_eq!(
                instant_from_unix_timestamp_secs_at(started_at, now_system, now_instant),
                now_instant
            );
        }
    }

    #[test]
    fn duplicate_turn_start_preserves_existing_monotonic_start() {
        let mut state = TurnLifecycleState::new(/*prevent_idle_sleep*/ false);
        let started_at = Instant::now() - Duration::from_secs(90);
        state.last_turn_id = Some("turn-1".to_string());
        state.start(started_at);

        assert_eq!(state.started_at_for_turn("turn-1", None), started_at);
    }

    #[test]
    fn budget_limited_turn_ids_are_consumed() {
        let mut state = TurnLifecycleState::new(/*prevent_idle_sleep*/ false);

        state.mark_budget_limited("turn-1".to_string());

        assert!(state.take_budget_limited("turn-1"));
        assert!(!state.take_budget_limited("turn-1"));
    }
}
