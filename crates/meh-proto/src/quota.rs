//! What a profile has left, as its agent reported it.
//!
//! Windows are stored by whatever name and length the agent gives (Q3). Nothing
//! here is ever guessed: no reading means "not reported".

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// The agent's ID for the limit. Some apply to one model only (MS6).
    pub limit: String,
    pub window: String,
    pub used_percent: f64,
    pub resets_at_ms: Option<u64>,
    /// When the agent said so, for "as of 2 hours ago" (Q4).
    pub as_of_ms: u64,
}

impl Reading {
    /// `None` once the window has reset, because the old number no longer holds.
    pub fn left_percent(&self, now_ms: u64) -> Option<f64> {
        if self.resets_at_ms.is_some_and(|at| at <= now_ms) {
            return None;
        }
        Some((100.0 - self.used_percent).clamp(0.0, 100.0))
    }
}

/// Name a window by its length, for "71% of 5-hour left" (V11).
pub fn window_name(minutes: u64) -> String {
    const HOUR: u64 = 60;
    const DAY: u64 = 24 * HOUR;
    match minutes {
        m if m == 7 * DAY => "week".to_owned(),
        m if m > 0 && m % DAY == 0 => format!("{}-day", m / DAY),
        m if m > 0 && m % HOUR == 0 => format!("{}-hour", m / HOUR),
        m => format!("{m}-minute"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_windows_by_length() {
        let names = [300, 10_080, 1_440, 43_200, 90].map(window_name);
        assert_eq!(names, ["5-hour", "week", "1-day", "30-day", "90-minute"]);
    }

    #[test]
    fn a_window_past_its_reset_has_no_number() {
        let reading = Reading {
            limit: "codex".into(),
            window: "5-hour".into(),
            used_percent: 29.0,
            resets_at_ms: Some(1_000),
            as_of_ms: 0,
        };
        assert_eq!(reading.left_percent(999), Some(71.0));
        assert_eq!(reading.left_percent(1_000), None);
    }
}
