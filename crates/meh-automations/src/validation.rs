use meh_link::{
    api::automations::{
        ActiveHours, AutomationSchedule, MAX_EVENT_ARGUMENTS_BYTES, MAX_EVENT_NAME_BYTES,
        MAX_NAME_LEN, MAX_PROMPT_BYTES, MAX_STATE_BYTES, MAX_SUMMARY_BYTES, MIN_INTERVAL_MS,
    },
    text_sanitize,
};

use crate::schedule::{parse_cron, parse_timezone};
use serde_json::Value;

pub fn validate_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("automation name cannot be empty".to_owned());
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "automation name is too long (max {MAX_NAME_LEN} characters)"
        ));
    }
    if text_sanitize::has_unseen(trimmed) {
        return Err(
            "automation name contains unsupported control or invisible characters".to_owned(),
        );
    }
    Ok(trimmed.to_owned())
}

pub fn validate_prompt(prompt: &str) -> Result<String, String> {
    let normalized = prompt.replace("\r\n", "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Err("automation prompt cannot be empty".to_owned());
    }
    if normalized.len() > MAX_PROMPT_BYTES {
        return Err(format!(
            "automation prompt is too long (max {MAX_PROMPT_BYTES} bytes)"
        ));
    }
    if text_sanitize::has_unseen_multiline(&normalized) {
        return Err(
            "automation prompt contains unsupported control or invisible characters".to_owned(),
        );
    }
    Ok(normalized)
}

pub fn validate_timezone(timezone: &str) -> Result<String, String> {
    let trimmed = timezone.trim();
    if trimmed.is_empty() {
        return Err("timezone cannot be empty".to_owned());
    }
    parse_timezone(trimmed)?;
    Ok(trimmed.to_owned())
}

pub fn validate_min_interval(min_interval_ms: u64) -> Result<u64, String> {
    if min_interval_ms < MIN_INTERVAL_MS {
        return Err(format!(
            "min_interval_ms must be at least {MIN_INTERVAL_MS} ms (5 minutes)"
        ));
    }
    Ok(min_interval_ms)
}

pub fn validate_schedule(schedule: &AutomationSchedule) -> Result<(), String> {
    match schedule {
        AutomationSchedule::Interval { every_ms } => {
            if *every_ms < MIN_INTERVAL_MS {
                return Err(format!(
                    "interval every_ms must be at least {MIN_INTERVAL_MS} ms (5 minutes)"
                ));
            }
            Ok(())
        }
        AutomationSchedule::Cron { expr } => {
            parse_cron(expr)?;
            if let Some(gap) = crate::schedule::schedule_cadence_floor_ms(schedule, "UTC", 0)?
                && gap < MIN_INTERVAL_MS
            {
                return Err(format!(
                    "cron schedule runs more often than the {MIN_INTERVAL_MS} ms (5-minute) minimum interval"
                ));
            }
            Ok(())
        }
        AutomationSchedule::Once { at_ms } => {
            if *at_ms == 0 {
                return Err("one-shot schedule timestamp must be greater than 0".to_owned());
            }
            Ok(())
        }
        AutomationSchedule::Event {
            name, arguments, ..
        } => validate_event(name, arguments),
        AutomationSchedule::Unknown => Err("unsupported automation schedule kind".to_owned()),
    }
}

fn validate_event(name: &str, arguments: &Value) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("event name cannot be empty".to_owned());
    }
    if name.len() > MAX_EVENT_NAME_BYTES {
        return Err(format!(
            "event name is too long (max {MAX_EVENT_NAME_BYTES} bytes)"
        ));
    }
    if !arguments.is_null() && !arguments.is_object() {
        return Err("event arguments must be an object".to_owned());
    }
    let arguments = arguments.to_string();
    if arguments.len() > MAX_EVENT_ARGUMENTS_BYTES {
        return Err(format!(
            "event arguments are too long (max {MAX_EVENT_ARGUMENTS_BYTES} bytes)"
        ));
    }
    if text_sanitize::has_unseen(name) || text_sanitize::has_unseen(&arguments) {
        return Err(
            "event name or arguments contain unsupported control or invisible characters"
                .to_owned(),
        );
    }
    Ok(())
}

pub fn validate_active_hours(hours: &ActiveHours) -> Result<(), String> {
    if hours.start_minute >= 1440 {
        return Err("active_hours start_minute must be in 0..1440".to_owned());
    }
    if hours.end_minute == 0 || hours.end_minute > 1440 {
        return Err("active_hours end_minute must be in 1..=1440".to_owned());
    }
    if hours.start_minute == hours.end_minute {
        return Err("active_hours start_minute and end_minute cannot be equal".to_owned());
    }
    if hours.days.iter().any(|day| !(1..=7).contains(day)) {
        return Err("active_hours days must be in 1..=7 (Monday=1 .. Sunday=7)".to_owned());
    }
    Ok(())
}

pub fn validate_summary(summary: &str) -> Result<String, String> {
    let normalized = summary.replace("\r\n", "\n");
    if normalized.len() > MAX_SUMMARY_BYTES {
        return Err(format!(
            "summary exceeds maximum size of {MAX_SUMMARY_BYTES} bytes"
        ));
    }
    if text_sanitize::has_unseen_multiline(&normalized) {
        return Err("summary contains unsupported control or invisible characters".to_owned());
    }
    Ok(normalized)
}

pub fn validate_state_json(state: &serde_json::Value) -> Result<(), String> {
    let serialized =
        serde_json::to_vec(state).map_err(|err| format!("invalid state_json: {err}"))?;
    if serialized.len() > MAX_STATE_BYTES {
        return Err(format!(
            "state_json exceeds maximum size of {MAX_STATE_BYTES} bytes"
        ));
    }
    Ok(())
}
