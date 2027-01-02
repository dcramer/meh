use jiff::{
    Timestamp,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use meh_link::{
    api::automations::{
        ActiveHours, ApprovedEnvelope, AutomationSchedule, MAX_NEXT_RUN_IN_MS, MIN_INTERVAL_MS,
    },
    shared::ToolOwner,
};
use serde_json::Value;

pub const LATE_THRESHOLD_MS: u64 = 2 * 60 * 1000;
pub const SHORT_INTERVAL_CUTOFF_MS: u64 = 6 * 60 * 60 * 1000;
pub const DAILY_CATCHUP_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
pub const WEEKLY_CATCHUP_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;

const MAX_CRON_SEARCH_DAYS: i32 = 4 * 366;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedule {
    minutes: [bool; 60],
    hours: [bool; 24],
    dom: [bool; 32],
    dom_any: bool,
    months: [bool; 13],
    dow: [bool; 8],
    dow_any: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissDecision {
    RunNow,
    Skip,
}

pub fn parse_timezone(name: &str) -> Result<TimeZone, String> {
    TimeZone::get(name).map_err(|err| format!("unknown timezone `{name}`: {err}"))
}

pub fn parse_cron(expr: &str) -> Result<CronSchedule, String> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(
            "cron expression must have exactly 5 fields: minute hour day-of-month month day-of-week"
                .to_owned(),
        );
    }
    let mut minutes = [false; 60];
    let mut hours = [false; 24];
    let mut dom = [false; 32];
    let mut months = [false; 13];
    let mut dow_raw = [false; 8];

    let _ = parse_field(fields[0], 0, 59, &mut minutes, "minute")?;
    let _ = parse_field(fields[1], 0, 23, &mut hours, "hour")?;
    let dom_any = parse_field(fields[2], 1, 31, &mut dom, "day-of-month")?;
    let _ = parse_field(fields[3], 1, 12, &mut months, "month")?;
    let dow_any = parse_field(fields[4], 0, 7, &mut dow_raw, "day-of-week")?;

    let mut dow = [false; 8];
    dow[1..=6].copy_from_slice(&dow_raw[1..=6]);
    dow[7] = dow_raw[0] || dow_raw[7];

    Ok(CronSchedule {
        minutes,
        hours,
        dom,
        dom_any,
        months,
        dow,
        dow_any,
    })
}

fn parse_field(
    raw: &str,
    min: usize,
    max: usize,
    out: &mut [bool],
    label: &str,
) -> Result<bool, String> {
    if raw.is_empty() {
        return Err(format!("empty cron {label} field"));
    }
    let is_wildcard = raw == "*";
    for part in raw.split(',') {
        if part.is_empty() {
            return Err(format!("empty item in cron {label} field"));
        }
        let (range_part, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step: usize = s
                    .parse()
                    .map_err(|_| format!("invalid step `{s}` in cron {label} field"))?;
                if step == 0 {
                    return Err(format!("step cannot be 0 in cron {label} field"));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            let a: usize = a
                .parse()
                .map_err(|_| format!("invalid number `{a}` in cron {label} field"))?;
            let b: usize = b
                .parse()
                .map_err(|_| format!("invalid number `{b}` in cron {label} field"))?;
            if a < min || b > max || a > b {
                return Err(format!(
                    "range `{a}-{b}` out of bounds ({min}..={max}) in cron {label} field"
                ));
            }
            (a, b)
        } else {
            let v: usize = range_part
                .parse()
                .map_err(|_| format!("invalid number `{range_part}` in cron {label} field"))?;
            if v < min || v > max {
                return Err(format!(
                    "value `{v}` out of bounds ({min}..={max}) in cron {label} field"
                ));
            }
            if part.contains('/') { (v, max) } else { (v, v) }
        };
        let mut cur = start;
        while cur <= end {
            out[cur] = true;
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    }
    if !out[min..=max].iter().any(|&v| v) {
        return Err(format!("cron {label} field matches no values"));
    }
    Ok(is_wildcard)
}

impl CronSchedule {
    fn matches_date(&self, date: Date) -> bool {
        let month = usize::try_from(date.month()).unwrap_or(0);
        if !self.months.get(month).copied().unwrap_or(false) {
            return false;
        }
        let dom = usize::try_from(date.day()).unwrap_or(0);
        let dow = usize::try_from(date.weekday().to_monday_one_offset()).unwrap_or(0);
        let dom_match = self.dom.get(dom).copied().unwrap_or(false);
        let dow_match = self.dow.get(dow).copied().unwrap_or(false);
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (true, false) => dow_match,
            (false, true) => dom_match,
            (false, false) => dom_match || dow_match,
        }
    }

    pub fn next_after_ms(&self, tz: &TimeZone, after_ms: u64) -> Result<Option<u64>, String> {
        let after_ts = ms_to_timestamp(after_ms)?;
        let start_zoned = after_ts.to_zoned_datetime(tz.clone());
        let start_date = start_zoned.date();
        let start_hour = usize::try_from(start_zoned.hour()).unwrap_or(0);
        let start_minute = usize::try_from(start_zoned.minute()).unwrap_or(0);

        for day_offset in 0..=MAX_CRON_SEARCH_DAYS {
            let date = start_date
                .checked_add(jiff::Span::new().days(day_offset))
                .map_err(|err| format!("date overflow: {err}"))?;
            if !self.matches_date(date) {
                continue;
            }
            let first_hour = if day_offset == 0 { start_hour } else { 0 };
            for (hour, &hour_match) in self.hours.iter().enumerate().skip(first_hour) {
                if !hour_match {
                    continue;
                }
                let first_min = if day_offset == 0 && hour == start_hour {
                    start_minute
                } else {
                    0
                };
                for (minute, &min_match) in self.minutes.iter().enumerate().skip(first_min) {
                    if !min_match {
                        continue;
                    }
                    let civil = DateTime::new(
                        date.year(),
                        date.month(),
                        date.day(),
                        i8::try_from(hour).unwrap_or(0),
                        i8::try_from(minute).unwrap_or(0),
                        0,
                        0,
                    )
                    .map_err(|err| format!("invalid civil datetime: {err}"))?;
                    let ts = match tz.to_ambiguous_timestamp(civil).compatible() {
                        Ok(ts) => ts,
                        Err(_) => continue,
                    };
                    let ts_ms = timestamp_to_ms(ts);
                    if ts_ms > after_ms {
                        return Ok(Some(ts_ms));
                    }
                }
            }
        }
        Ok(None)
    }

    pub fn typical_interval_ms(&self, tz: &TimeZone, from_ms: u64) -> Result<u64, String> {
        let Some(first) = self.next_after_ms(tz, from_ms)? else {
            return Ok(WEEKLY_CATCHUP_WINDOW_MS);
        };
        let Some(second) = self.next_after_ms(tz, first)? else {
            return Ok(WEEKLY_CATCHUP_WINDOW_MS);
        };
        Ok(second.saturating_sub(first))
    }
}

fn ms_to_timestamp(ms: u64) -> Result<Timestamp, String> {
    let millis = i64::try_from(ms).map_err(|_| "timestamp overflow".to_owned())?;
    Timestamp::from_millisecond(millis).map_err(|err| format!("invalid timestamp {ms}: {err}"))
}

fn timestamp_to_ms(ts: Timestamp) -> u64 {
    u64::try_from(ts.as_millisecond()).unwrap_or(0)
}

fn day_allowed(hours: &ActiveHours, weekday_mon1: u8) -> bool {
    hours.days.is_empty() || hours.days.contains(&weekday_mon1)
}

fn prev_weekday(weekday_mon1: u8) -> u8 {
    if weekday_mon1 == 1 {
        7
    } else {
        weekday_mon1 - 1
    }
}

pub fn is_local_in_active_hours(hours: &ActiveHours, weekday_mon1: u8, minute_of_day: u16) -> bool {
    if hours.start_minute < hours.end_minute {
        day_allowed(hours, weekday_mon1)
            && minute_of_day >= hours.start_minute
            && minute_of_day < hours.end_minute
    } else {
        (day_allowed(hours, weekday_mon1) && minute_of_day >= hours.start_minute)
            || (day_allowed(hours, prev_weekday(weekday_mon1)) && minute_of_day < hours.end_minute)
    }
}

pub fn is_within_active_hours(
    hours: &ActiveHours,
    tz: &TimeZone,
    ts_ms: u64,
) -> Result<bool, String> {
    let zoned = ms_to_timestamp(ts_ms)?.to_zoned_datetime(tz.clone());
    let weekday = u8::try_from(zoned.weekday().to_monday_one_offset()).unwrap_or(1);
    let minute =
        u16::try_from(zoned.hour()).unwrap_or(0) * 60 + u16::try_from(zoned.minute()).unwrap_or(0);
    Ok(is_local_in_active_hours(hours, weekday, minute))
}

fn timestamp_at_minute(date: Date, minute_of_day: u16, tz: &TimeZone) -> Result<Timestamp, String> {
    let hour = i8::try_from(minute_of_day / 60).unwrap_or(0);
    let minute = i8::try_from(minute_of_day % 60).unwrap_or(0);
    let civil = DateTime::new(date.year(), date.month(), date.day(), hour, minute, 0, 0)
        .map_err(|err| format!("invalid active hours datetime: {err}"))?;
    tz.to_ambiguous_timestamp(civil)
        .compatible()
        .map_err(|err| format!("failed to resolve timezone instant: {err}"))
}

pub fn snap_to_active_hours(hours: &ActiveHours, tz: &TimeZone, ts_ms: u64) -> Result<u64, String> {
    if is_within_active_hours(hours, tz, ts_ms)? {
        return Ok(ts_ms);
    }
    let zoned = ms_to_timestamp(ts_ms)?.to_zoned_datetime(tz.clone());
    let base_date = zoned.date();
    for day_offset in 0..=8 {
        let date = base_date
            .checked_add(jiff::Span::new().days(day_offset))
            .map_err(|err| format!("date overflow: {err}"))?;
        let weekday = u8::try_from(date.weekday().to_monday_one_offset()).unwrap_or(1);
        if !day_allowed(hours, weekday) {
            continue;
        }
        let candidate = timestamp_at_minute(date, hours.start_minute, tz)?;
        let candidate_ms = timestamp_to_ms(candidate);
        if candidate_ms >= ts_ms && is_within_active_hours(hours, tz, candidate_ms)? {
            return Ok(candidate_ms);
        }
    }
    Err("active_hours matches no days".to_owned())
}

pub fn snap_to_all_active_hours(
    effective: Option<&ActiveHours>,
    envelope: Option<&ActiveHours>,
    tz: &TimeZone,
    mut ts_ms: u64,
) -> Result<u64, String> {
    for _ in 0..16 {
        let before = ts_ms;
        if let Some(env) = envelope {
            ts_ms = snap_to_active_hours(env, tz, ts_ms)?;
        }
        if let Some(eff) = effective {
            ts_ms = snap_to_active_hours(eff, tz, ts_ms)?;
        }
        if ts_ms == before {
            return Ok(ts_ms);
        }
    }
    Err("effective and envelope active_hours have no overlapping window".to_owned())
}

fn within_all_active_hours(
    effective: Option<&ActiveHours>,
    envelope: Option<&ActiveHours>,
    tz: &TimeZone,
    ts_ms: u64,
) -> Result<bool, String> {
    if let Some(env) = envelope
        && !is_within_active_hours(env, tz, ts_ms)?
    {
        return Ok(false);
    }
    if let Some(eff) = effective
        && !is_within_active_hours(eff, tz, ts_ms)?
    {
        return Ok(false);
    }
    Ok(true)
}

pub fn compute_next_run_ms(
    schedule: &AutomationSchedule,
    effective_active_hours: Option<&ActiveHours>,
    envelope: &ApprovedEnvelope,
    last_started_at_ms: Option<u64>,
    now_ms: u64,
) -> Result<Option<u64>, String> {
    let tz = parse_timezone(&envelope.timezone)?;
    let min_allowed = last_started_at_ms.map_or(0, |last| {
        last.saturating_add(envelope.min_interval_ms.max(MIN_INTERVAL_MS))
    });

    match schedule {
        AutomationSchedule::Interval { every_ms } => {
            let effective_every = (*every_ms)
                .max(envelope.min_interval_ms)
                .max(MIN_INTERVAL_MS);
            let raw = match last_started_at_ms {
                Some(last) => last.saturating_add(effective_every).max(now_ms),
                None => now_ms.saturating_add(effective_every),
            };
            let clamped = raw.max(min_allowed);
            let snapped = snap_to_all_active_hours(
                effective_active_hours,
                envelope.active_hours.as_ref(),
                &tz,
                clamped,
            )?;
            Ok(Some(snapped))
        }
        AutomationSchedule::Cron { expr } => {
            let cron = parse_cron(expr)?;
            let cron_min_allowed = last_started_at_ms.map_or(0, |last| {
                let minute_aligned = last - (last % 60_000);
                minute_aligned.saturating_add(envelope.min_interval_ms.max(MIN_INTERVAL_MS))
            });
            let mut cursor = now_ms.max(cron_min_allowed.saturating_sub(1));
            for _ in 0..4096 {
                let Some(candidate) = cron.next_after_ms(&tz, cursor)? else {
                    return Ok(None);
                };
                if candidate < cron_min_allowed {
                    cursor = candidate;
                    continue;
                }
                if within_all_active_hours(
                    effective_active_hours,
                    envelope.active_hours.as_ref(),
                    &tz,
                    candidate,
                )? {
                    return Ok(Some(candidate));
                }
                let snapped = snap_to_all_active_hours(
                    effective_active_hours,
                    envelope.active_hours.as_ref(),
                    &tz,
                    candidate,
                )?;
                cursor = snapped.saturating_sub(1).max(candidate);
            }
            Ok(None)
        }
        AutomationSchedule::Once { at_ms } => {
            if last_started_at_ms.is_some_and(|last| last >= *at_ms)
                || at_ms.saturating_add(DAILY_CATCHUP_WINDOW_MS) < now_ms
            {
                return Ok(None);
            }
            let raw = (*at_ms).max(min_allowed).max(now_ms);
            let snapped = snap_to_all_active_hours(
                effective_active_hours,
                envelope.active_hours.as_ref(),
                &tz,
                raw,
            )?;
            Ok(Some(snapped))
        }
        AutomationSchedule::Event { .. } => Ok(None),
        AutomationSchedule::Unknown => Err("unsupported schedule".to_owned()),
    }
}

pub fn event_run_due_ms(
    arrived_ms: u64,
    effective_active_hours: Option<&ActiveHours>,
    envelope: &ApprovedEnvelope,
    last_started_at_ms: Option<u64>,
    now_ms: u64,
) -> Result<u64, String> {
    let tz = parse_timezone(&envelope.timezone)?;
    let floor = envelope.min_interval_ms.max(MIN_INTERVAL_MS);
    let rested = last_started_at_ms.map_or(0, |last| last.saturating_add(floor));
    snap_to_all_active_hours(
        effective_active_hours,
        envelope.active_hours.as_ref(),
        &tz,
        arrived_ms.max(rested).max(now_ms),
    )
}

pub fn compute_override_next_run_ms(
    next_run_in_ms: u64,
    effective_active_hours: Option<&ActiveHours>,
    envelope: &ApprovedEnvelope,
    last_started_at_ms: Option<u64>,
    now_ms: u64,
) -> Result<u64, String> {
    let tz = parse_timezone(&envelope.timezone)?;
    let floor = envelope.min_interval_ms.max(MIN_INTERVAL_MS);
    let clamped_delta = next_run_in_ms.clamp(floor, MAX_NEXT_RUN_IN_MS);
    let min_from_start = last_started_at_ms.map_or(0, |last| last.saturating_add(floor));
    let target = now_ms.saturating_add(clamped_delta).max(min_from_start);
    snap_to_all_active_hours(
        effective_active_hours,
        envelope.active_hours.as_ref(),
        &tz,
        target,
    )
}

pub fn evaluate_miss_policy(
    schedule: &AutomationSchedule,
    effective_active_hours: Option<&ActiveHours>,
    envelope: &ApprovedEnvelope,
    scheduled_for_ms: u64,
    now_ms: u64,
) -> Result<MissDecision, String> {
    let tz = parse_timezone(&envelope.timezone)?;
    if !within_all_active_hours(
        effective_active_hours,
        envelope.active_hours.as_ref(),
        &tz,
        now_ms,
    )? {
        return Ok(MissDecision::Skip);
    }
    let lag = now_ms.saturating_sub(scheduled_for_ms);
    if lag <= LATE_THRESHOLD_MS {
        return Ok(MissDecision::RunNow);
    }
    let catchup_window = match schedule {
        AutomationSchedule::Interval { every_ms } => {
            if *every_ms <= SHORT_INTERVAL_CUTOFF_MS {
                return Ok(MissDecision::Skip);
            } else if *every_ms >= WEEKLY_CATCHUP_WINDOW_MS {
                WEEKLY_CATCHUP_WINDOW_MS
            } else {
                DAILY_CATCHUP_WINDOW_MS
            }
        }
        AutomationSchedule::Once { .. } => DAILY_CATCHUP_WINDOW_MS,
        AutomationSchedule::Cron { expr } => {
            let cron = parse_cron(expr)?;
            let typical = cron.typical_interval_ms(&tz, scheduled_for_ms)?;
            if typical <= SHORT_INTERVAL_CUTOFF_MS {
                return Ok(MissDecision::Skip);
            } else if typical >= 6 * DAILY_CATCHUP_WINDOW_MS {
                WEEKLY_CATCHUP_WINDOW_MS
            } else {
                DAILY_CATCHUP_WINDOW_MS
            }
        }
        AutomationSchedule::Event { .. } | AutomationSchedule::Unknown => {
            return Ok(MissDecision::Skip);
        }
    };
    if lag <= catchup_window {
        Ok(MissDecision::RunNow)
    } else {
        Ok(MissDecision::Skip)
    }
}

pub fn default_min_interval_ms(
    schedule: &AutomationSchedule,
    _timezone: &str,
    now_ms: u64,
) -> Result<u64, String> {
    let raw = match schedule {
        AutomationSchedule::Interval { every_ms } => *every_ms,
        AutomationSchedule::Cron { expr } => {
            let cron = parse_cron(expr)?;
            let gap = cron.typical_interval_ms(&TimeZone::UTC, now_ms)?;
            if gap >= DAILY_CATCHUP_WINDOW_MS {
                gap.saturating_sub(60 * 60 * 1000)
            } else {
                gap
            }
        }
        AutomationSchedule::Once { .. } | AutomationSchedule::Event { .. } => MIN_INTERVAL_MS,
        AutomationSchedule::Unknown => return Err("unsupported schedule".to_owned()),
    };
    Ok(raw.max(MIN_INTERVAL_MS))
}

pub fn schedule_cadence_floor_ms(
    schedule: &AutomationSchedule,
    timezone: &str,
    now_ms: u64,
) -> Result<Option<u64>, String> {
    match schedule {
        AutomationSchedule::Interval { every_ms } => Ok(Some(*every_ms)),
        AutomationSchedule::Cron { expr } => {
            let tz = parse_timezone(timezone)?;
            let cron = parse_cron(expr)?;
            let mut cursor = now_ms;
            let mut shortest: Option<u64> = None;
            let mut prev: Option<u64> = None;
            for _ in 0..24 {
                let Some(next) = cron.next_after_ms(&tz, cursor)? else {
                    break;
                };
                if let Some(p) = prev {
                    let gap = next.saturating_sub(p);
                    shortest = Some(shortest.map_or(gap, |s| s.min(gap)));
                }
                prev = Some(next);
                cursor = next;
            }
            Ok(shortest)
        }
        AutomationSchedule::Once { .. } | AutomationSchedule::Event { .. } => Ok(None),
        AutomationSchedule::Unknown => Err("unsupported schedule".to_owned()),
    }
}

fn has_arguments(arguments: &Value) -> bool {
    arguments.as_object().is_some_and(|all| !all.is_empty())
}

pub fn describe_schedule(
    schedule: &AutomationSchedule,
    owner_name: impl Fn(ToolOwner) -> String,
) -> String {
    match schedule {
        AutomationSchedule::Interval { every_ms } => {
            if every_ms.is_multiple_of(86_400_000) {
                format!("every {}d", every_ms / 86_400_000)
            } else if every_ms.is_multiple_of(3_600_000) {
                format!("every {}h", every_ms / 3_600_000)
            } else if every_ms.is_multiple_of(60_000) {
                format!("every {}m", every_ms / 60_000)
            } else {
                format!("every {every_ms}ms")
            }
        }
        AutomationSchedule::Cron { expr } => format!("cron `{expr}`"),
        AutomationSchedule::Once { at_ms } => format!("once at {at_ms}"),
        AutomationSchedule::Event {
            whose,
            name,
            arguments,
        } => {
            let owner = owner_name(*whose);
            match has_arguments(arguments) {
                true => format!("when `{name}` happens in {owner}, with {arguments}"),
                false => format!("when `{name}` happens in {owner}"),
            }
        }
        AutomationSchedule::Unknown => "unknown".to_owned(),
    }
}

pub fn describe_active_hours(hours: Option<&ActiveHours>) -> String {
    match hours {
        None => "always".to_owned(),
        Some(h) => {
            let start = format!("{:02}:{:02}", h.start_minute / 60, h.start_minute % 60);
            let end = format!("{:02}:{:02}", h.end_minute / 60, h.end_minute % 60);
            if h.days.is_empty() {
                format!("{start}-{end} daily")
            } else {
                let days: Vec<_> = h
                    .days
                    .iter()
                    .map(|d| match d {
                        1 => "Mon",
                        2 => "Tue",
                        3 => "Wed",
                        4 => "Thu",
                        5 => "Fri",
                        6 => "Sat",
                        7 => "Sun",
                        _ => "?",
                    })
                    .collect();
                format!("{start}-{end} ({})", days.join(","))
            }
        }
    }
}
