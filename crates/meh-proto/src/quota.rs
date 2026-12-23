use crate::profile::Harness;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub limit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub window: String,
    pub used_percent: f64,
    pub resets_at_ms: Option<u64>,
    pub as_of_ms: u64,
}

impl Reading {
    pub fn limit_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.limit)
    }

    pub fn is_general(&self) -> bool {
        let limit = self.limit.as_str();
        matches!(limit, "" | "all") || Harness::IN_MEH.iter().any(|of| of.main_limit() == limit)
    }

    pub fn left_percent(&self, now_ms: u64) -> Option<f64> {
        if self.resets_at_ms.is_some_and(|at| at <= now_ms) {
            return None;
        }
        Some((100.0 - self.used_percent).clamp(0.0, 100.0))
    }
}

pub fn keep_newest(held: &mut Vec<Reading>, readings: impl IntoIterator<Item = Reading>) {
    for new in readings {
        let is_it = |it: &&mut Reading| it.limit == new.limit && it.window == new.window;
        match held.iter_mut().find(is_it) {
            Some(old) if old.as_of_ms > new.as_of_ms => {}
            Some(old) => *old = new,
            None => held.push(new),
        }
    }
}

const HOUR: u64 = 60;
const DAY: u64 = 24 * HOUR;

pub fn window_minutes(name: &str) -> Option<u64> {
    let each = |unit| match unit {
        "minute" => Some(1),
        "hour" => Some(HOUR),
        "day" => Some(DAY),
        "week" => Some(7 * DAY),
        "month" => Some(30 * DAY),
        _ => None,
    };
    match name.split_once('-') {
        Some((many, unit)) => many.parse::<u64>().ok()?.checked_mul(each(unit)?),
        None => each(name),
    }
}

pub fn window_name(minutes: u64) -> String {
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
        let minutes = names.map(|name| window_minutes(&name).unwrap());
        assert_eq!(minutes, [300, 10_080, 1_440, 43_200, 90]);
        assert!(window_minutes("month") > window_minutes("week"));
        assert_eq!(
            ["", "5-", "some-day", "sprint"].map(window_minutes),
            [None; 4]
        );
    }

    #[test]
    fn a_window_past_its_reset_has_no_number() {
        let reading = Reading {
            name: None,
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
