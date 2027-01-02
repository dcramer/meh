use crate::formatting;
use jiff::{Timestamp, tz::TimeZone};
use meh_automations::{
    schedule::default_min_interval_ms,
    validation::{
        validate_active_hours, validate_min_interval, validate_name, validate_prompt,
        validate_schedule, validate_timezone,
    },
};
use meh_link::{
    api::{
        Index, Listed, Scope,
        automations::{
            ActiveHours, AutomationApprovalEdit, AutomationDefinition, AutomationDetail,
            AutomationFinding, AutomationQuestion, AutomationSchedule, AutomationSummary,
            CreateAutomationInput, MAX_EVENT_RUNS_PER_DAY, PausedReason, ReportMode, RunStatus,
            UpdateAutomationPatch,
        },
    },
    pairing::DeviceKind,
    shared::{State, ToolOwner, Where},
};
use meh_proto::{
    id::{AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const HOUR_MS: u64 = 60 * 60 * 1000;
pub const MINUTE_MS: u64 = 60 * 1000;
pub const DAY_MS: u64 = 24 * HOUR_MS;

pub fn is_enabled(index: &Index) -> bool {
    index.state.advanced.automations
}

pub fn is_shown_for_owner(index: &Index, owner: ThreadTarget) -> bool {
    if !is_enabled(index) {
        return false;
    }
    match owner {
        ThreadTarget::Space(_) => crate::spaces::is_shown(index, owner),
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => index.state.has_target(owner),
    }
}

pub fn is_unpromoted_run(listed: &Listed) -> bool {
    listed.automation.is_some_and(|a| !a.promoted)
}

pub fn needs_attention(summary: &AutomationSummary) -> bool {
    !summary.enabled
        && matches!(
            summary.paused_reason,
            Some(
                PausedReason::AutoFailed
                    | PausedReason::Drift
                    | PausedReason::TargetRemoved
                    | PausedReason::TooManyRuns
            )
        )
}

pub fn for_owner(index: &Index, owner: ThreadTarget) -> Vec<&AutomationSummary> {
    if !is_shown_for_owner(index, owner) {
        return vec![];
    }
    let mut rows: Vec<_> = index
        .automations
        .values()
        .filter(|a| a.owner == owner)
        .collect();
    sort_summaries(&mut rows);
    rows
}

#[derive(Clone, Debug, Default)]
pub struct GroupedAutomations<'a> {
    pub needs_attention: Vec<&'a AutomationSummary>,
    pub active: Vec<&'a AutomationSummary>,
    pub paused: Vec<&'a AutomationSummary>,
}

impl GroupedAutomations<'_> {
    pub fn total(&self) -> usize {
        self.needs_attention.len() + self.active.len() + self.paused.len()
    }

    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

pub fn all_grouped(index: &Index) -> GroupedAutomations<'_> {
    let mut out = GroupedAutomations::default();
    if !is_enabled(index) {
        return out;
    }
    for summary in index.automations.values() {
        if !is_shown_for_owner(index, summary.owner) {
            continue;
        }
        if needs_attention(summary) {
            out.needs_attention.push(summary);
        } else if summary.enabled {
            out.active.push(summary);
        } else {
            out.paused.push(summary);
        }
    }
    sort_summaries(&mut out.needs_attention);
    sort_summaries(&mut out.active);
    sort_summaries(&mut out.paused);
    out
}

fn sort_summaries(rows: &mut [&AutomationSummary]) {
    rows.sort_by(|a, b| {
        needs_attention(b)
            .cmp(&needs_attention(a))
            .then_with(|| b.enabled.cmp(&a.enabled))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub fn finding_timestamp_ms(finding: &AutomationFinding) -> u64 {
    finding
        .finished_at_ms
        .or(finding.started_at_ms)
        .unwrap_or(finding.scheduled_for_ms)
}

pub fn all_findings(index: &Index) -> Vec<&AutomationFinding> {
    if !is_enabled(index) {
        return vec![];
    }
    let mut rows: Vec<_> = index
        .automation_findings
        .values()
        .filter(|f| is_shown_for_owner(index, f.owner))
        .collect();
    rows.sort_by(|a, b| {
        finding_timestamp_ms(b)
            .cmp(&finding_timestamp_ms(a))
            .then_with(|| b.id.cmp(&a.id))
    });
    rows
}

pub fn inbox_badge(index: &Index) -> (usize, bool) {
    if !is_enabled(index) {
        return (0, false);
    }
    let count = index
        .automation_findings
        .values()
        .filter(|f| is_shown_for_owner(index, f.owner))
        .count();
    let attention = index
        .automations
        .values()
        .any(|a| is_shown_for_owner(index, a.owner) && needs_attention(a));
    (count, attention)
}

pub fn owner_name(index: &Index, owner: ThreadTarget) -> String {
    match owner {
        ThreadTarget::Space(id) => index
            .spaces
            .get(&id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Space".to_owned()),
        ThreadTarget::Project(id) => index.state.project_name(id),
        ThreadTarget::Chat(_) => index
            .state
            .target_name(owner)
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_else(|| "Chat".to_owned()),
    }
}

pub fn available_owners(index: &Index) -> Vec<(ThreadTarget, String)> {
    let mut out = Vec::new();
    let mut spaces: Vec<_> = index
        .spaces
        .iter()
        .filter(|(_, s)| !s.deleting)
        .map(|(id, s)| (ThreadTarget::Space(*id), s.name.clone()))
        .collect();
    spaces.sort_by_key(|(_, name)| name.to_lowercase());
    out.extend(spaces);
    let mut projects: Vec<_> = index
        .state
        .projects
        .iter()
        .filter(|(_, p)| !p.is_folder)
        .map(|(id, p)| (ThreadTarget::Project(*id), p.name.clone()))
        .collect();
    projects.sort_by_key(|(_, name)| name.to_lowercase());
    out.extend(projects);
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AutomationFindingRow {
    pub id: AutomationRunId,
    pub automation_id: AutomationId,
    pub automation_name: String,
    pub thread_id: Option<ThreadId>,
    pub is_error: bool,
    pub status_label: String,
    pub summary: String,
    pub at_ms: u64,
    pub is_paused: bool,
    pub can_dismiss: bool,
    pub can_manage: bool,
}

pub fn findings_for_thread(
    index: &Index,
    app: Option<DeviceId>,
    thread: ThreadId,
) -> Vec<AutomationFindingRow> {
    if !is_enabled(index) {
        return vec![];
    }
    let Some(listed) = index.threads.get(&thread) else {
        return vec![];
    };
    if listed.summary.parent.is_some() || listed.automation.is_some() {
        return vec![];
    }
    let owner = listed.target;
    if owner.space().is_none() || !is_shown_for_owner(index, owner) {
        return vec![];
    }
    let Some(device) = app.and_then(|id| index.state.devices.get(&id)) else {
        return vec![];
    };
    if !matches!(device.kind, DeviceKind::App | DeviceKind::Phone) {
        return vec![];
    }
    let can_dismiss = device.may(Scope::Operate);
    let can_manage = device.may(Scope::Admin);

    all_findings(index)
        .into_iter()
        .filter(|f| f.owner == owner)
        .map(|f| {
            let is_error = f.status.is_failure() || f.status == RunStatus::SkippedDrift;
            let summary = finding_body(f);
            let is_paused = index
                .automations
                .get(&f.automation_id)
                .is_some_and(|a| !a.enabled);
            AutomationFindingRow {
                id: f.id,
                automation_id: f.automation_id,
                automation_name: f.automation_name.clone(),
                thread_id: f.thread_id,
                is_error,
                status_label: describe_run_status(f.status).to_owned(),
                summary,
                at_ms: finding_timestamp_ms(f),
                is_paused,
                can_dismiss,
                can_manage,
            }
        })
        .collect()
}

pub fn finding_body(finding: &AutomationFinding) -> String {
    if let Some(summary) = finding.summary.as_deref().map(str::trim)
        && !summary.is_empty()
    {
        return summary.to_owned();
    }
    if let Some(error) = finding.error.as_deref().map(str::trim)
        && !error.is_empty()
    {
        return error.to_owned();
    }
    describe_run_status(finding.status).to_owned()
}

pub fn discuss_quote(finding: &AutomationFinding) -> String {
    let body = finding_body(finding);
    let mut lines = vec![format!("From automation \"{}\":", finding.automation_name)];
    for line in body.lines().take(6) {
        lines.push(format!("> {line}"));
    }
    if let Some(thread_id) = finding.thread_id {
        lines.push(format!("Run: {}", crate::link_to(thread_id)));
    }
    lines.push(String::new());
    lines.join("\n")
}

pub fn local_timezone() -> String {
    TimeZone::system().iana_name().unwrap_or("UTC").to_owned()
}

pub fn short_timezone(tz: &str) -> String {
    match tz {
        "UTC" | "Etc/UTC" => "UTC".to_owned(),
        "America/Los_Angeles" | "US/Pacific" => "PT".to_owned(),
        "America/Denver" | "US/Mountain" => "MT".to_owned(),
        "America/Chicago" | "US/Central" => "CT".to_owned(),
        "America/New_York" | "US/Eastern" => "ET".to_owned(),
        "Europe/London" => "UK".to_owned(),
        "Europe/Berlin" | "Europe/Paris" => "CET".to_owned(),
        "Asia/Tokyo" => "JST".to_owned(),
        other => other.rsplit('/').next().unwrap_or(other).replace('_', " "),
    }
}

pub fn format_duration_short(ms: u64) -> String {
    if ms >= DAY_MS && ms.is_multiple_of(DAY_MS) {
        format!("{}d", ms / DAY_MS)
    } else if ms >= HOUR_MS && ms.is_multiple_of(HOUR_MS) {
        format!("{}h", ms / HOUR_MS)
    } else {
        format!("{}m", (ms / MINUTE_MS).max(1))
    }
}

pub fn format_duration_words(ms: u64) -> String {
    if ms >= DAY_MS && ms.is_multiple_of(DAY_MS) {
        formatting::count(ms / DAY_MS, "day")
    } else if ms >= HOUR_MS && ms.is_multiple_of(HOUR_MS) {
        let h = ms / HOUR_MS;
        if h == 1 {
            "1 hour".to_owned()
        } else {
            format!("{h} hours")
        }
    } else {
        let m = (ms / MINUTE_MS).max(1);
        format!("{m} min")
    }
}

pub fn format_minute_12h(minute: u16) -> String {
    let clamped = minute.min(1440);
    let h24 = (clamped / 60) % 24;
    let m = clamped % 60;
    let (h12, ampm) = match h24 {
        0 => (12, "am"),
        1..=11 => (h24, "am"),
        12 => (12, "pm"),
        _ => (h24 - 12, "pm"),
    };
    if m == 0 {
        format!("{h12}{ampm}")
    } else {
        format!("{h12}:{m:02}{ampm}")
    }
}

pub fn format_days(days: &BTreeSet<u8>) -> String {
    if days.is_empty() || days.len() == 7 {
        return "daily".to_owned();
    }
    let weekdays: BTreeSet<u8> = (1..=5).collect();
    if *days == weekdays {
        return "weekdays".to_owned();
    }
    let weekend: BTreeSet<u8> = [6, 7].into_iter().collect();
    if *days == weekend {
        return "weekends".to_owned();
    }
    let label = |d: u8| match d {
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        7 => "Sun",
        _ => "",
    };
    days.iter()
        .copied()
        .map(label)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn describe_active_hours(hours: &ActiveHours, tz: &str) -> String {
    let days = format_days(&hours.days);
    let start = format_minute_12h(hours.start_minute);
    let end = format_minute_12h(hours.end_minute);
    let tz_short = short_timezone(tz);
    format!("{days} {start}–{end} {tz_short}")
}

pub fn describe_cadence(state: &State, schedule: &AutomationSchedule, tz: &str) -> String {
    match schedule {
        AutomationSchedule::Interval { every_ms } => {
            if *every_ms == HOUR_MS {
                "Every hour".to_owned()
            } else if *every_ms == DAY_MS {
                "Every day".to_owned()
            } else {
                format!("Every {}", format_duration_words(*every_ms))
            }
        }
        AutomationSchedule::Cron { expr } => describe_cron_human(expr, tz),
        AutomationSchedule::Once { at_ms } => {
            let when = format_timestamp_in_tz(*at_ms, tz).unwrap_or_else(|| "scheduled".to_owned());
            format!("Once · {when}")
        }
        AutomationSchedule::Event { whose, name, .. } => {
            format!("When {name} happens in {}", state.tool_owner_name(*whose))
        }
        AutomationSchedule::Unknown => "Custom schedule".to_owned(),
    }
}

fn describe_cron_human(expr: &str, tz: &str) -> String {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() == 5
        && let (Ok(min), Ok(hour)) = (fields[0].parse::<u16>(), fields[1].parse::<u16>())
        && min < 60
        && hour < 24
        && fields[2] == "*"
        && fields[3] == "*"
    {
        let time = format_minute_12h(hour * 60 + min);
        let tz_short = short_timezone(tz);
        match fields[4] {
            "*" => return format!("Daily {time} {tz_short}"),
            "1-5" => return format!("Weekdays {time} {tz_short}"),
            "1" => return format!("Mondays {time} {tz_short}"),
            "5" => return format!("Fridays {time} {tz_short}"),
            _ => {}
        }
    }
    format!("Cron ({expr}) · {}", short_timezone(tz))
}

pub fn describe_report_mode(mode: ReportMode) -> &'static str {
    match mode {
        ReportMode::QuietUnlessFindings => "quiet unless notable",
        ReportMode::AlwaysReport => "always post",
        ReportMode::Unknown => "custom reporting",
    }
}

pub fn describe_schedule_line(
    state: &State,
    schedule: &AutomationSchedule,
    active_hours: Option<&ActiveHours>,
    tz: &str,
    report_mode: ReportMode,
) -> String {
    let mut parts = vec![describe_cadence(state, schedule, tz)];
    if let Some(hours) = active_hours {
        parts.push(describe_active_hours(hours, tz));
    }
    parts.push(describe_report_mode(report_mode).to_owned());
    parts.join(" · ")
}

pub fn describe_event_limit(min_interval_ms: u64) -> String {
    let every = format_duration_words(min_interval_ms);
    format!("Every {every} at most, {MAX_EVENT_RUNS_PER_DAY} times a day")
}

pub fn event_arguments(schedule: &AutomationSchedule) -> Option<String> {
    let AutomationSchedule::Event { arguments, .. } = schedule else {
        return None;
    };
    let is_any = arguments.is_null() || arguments.as_object().is_some_and(Map::is_empty);
    (!is_any).then(|| match arguments {
        Value::String(not_json) => not_json.clone(),
        arguments => arguments.to_string(),
    })
}

pub fn describe_min_interval(ms: u64, schedule: &AutomationSchedule) -> String {
    if let AutomationSchedule::Interval { every_ms } = schedule
        && ms >= *every_ms
    {
        return "Fixed (no speed-up)".to_owned();
    }
    format_duration_words(ms)
}

pub fn describe_paused_reason(reason: PausedReason, error: Option<&str>) -> String {
    let detail = error.map(str::trim).filter(|s| !s.is_empty());
    match (reason, detail) {
        (PausedReason::User, _) => "Paused".to_owned(),
        (PausedReason::Agent, Some(e)) => format!("Paused by agent · {e}"),
        (PausedReason::Agent, None) => "Paused by agent".to_owned(),
        (PausedReason::Completed, _) => "Completed".to_owned(),
        (PausedReason::AutoFailed, Some(e)) => format!("Paused after failures · {e}"),
        (PausedReason::AutoFailed, None) => "Paused after repeated failures".to_owned(),
        (PausedReason::TargetRemoved, _) => "Paused · project removed".to_owned(),
        (PausedReason::Drift, Some(e)) => format!("Paused · {e}"),
        (PausedReason::Drift, None) => "Paused · needs attention".to_owned(),
        (PausedReason::TooManyRuns, _) => {
            format!("Paused · ran {MAX_EVENT_RUNS_PER_DAY} times in a day")
        }
        (PausedReason::Unknown, Some(e)) => format!("Paused · {e}"),
        (PausedReason::Unknown, None) => "Paused".to_owned(),
    }
}

pub fn describe_run_status(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Starting => "Starting",
        RunStatus::Running => "Running",
        RunStatus::Quiet => "Quiet",
        RunStatus::Reported => "Reported",
        RunStatus::NoReport => "No report",
        RunStatus::Failed => "Failed",
        RunStatus::TimedOut => "Timed out",
        RunStatus::SkippedBusy => "Skipped (busy)",
        RunStatus::SkippedOffline => "Skipped (offline)",
        RunStatus::SkippedQuota => "Skipped (quota)",
        RunStatus::SkippedDrift => "Skipped (needs attention)",
        RunStatus::Unknown => "Unknown",
    }
}

fn format_timestamp_in_tz(ms: u64, tz_name: &str) -> Option<String> {
    let millis = i64::try_from(ms).ok()?;
    let ts = Timestamp::from_millisecond(millis).ok()?;
    let tz = TimeZone::get(tz_name).unwrap_or(TimeZone::UTC);
    let zoned = ts.to_zoned_datetime(tz);
    let min = u16::try_from(zoned.hour()).ok()? * 60 + u16::try_from(zoned.minute()).ok()?;
    let time = format_minute_12h(min);
    let tz_short = short_timezone(tz_name);
    let month = match zoned.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    };
    Some(format!("{month} {} {time} {tz_short}", zoned.day()))
}

pub fn format_next_run(next_run_ms: Option<u64>, now_ms: u64, tz_name: &str) -> Option<String> {
    let next = next_run_ms?;
    let millis = i64::try_from(next).ok()?;
    let now_millis = i64::try_from(now_ms).ok()?;
    let ts = Timestamp::from_millisecond(millis).ok()?;
    let now_ts = Timestamp::from_millisecond(now_millis).ok()?;
    let tz = TimeZone::get(tz_name).unwrap_or(TimeZone::UTC);
    let zoned = ts.to_zoned_datetime(tz.clone());
    let now_zoned = now_ts.to_zoned_datetime(tz);
    let min = u16::try_from(zoned.hour()).ok()? * 60 + u16::try_from(zoned.minute()).ok()?;
    let time = format_minute_12h(min);
    let tz_short = short_timezone(tz_name);
    if zoned.date() == now_zoned.date() {
        Some(format!("Today {time} {tz_short}"))
    } else if zoned.date().yesterday().ok() == Some(now_zoned.date()) {
        Some(format!("Tomorrow {time} {tz_short}"))
    } else {
        format_timestamp_in_tz(next, tz_name)
    }
}

pub fn format_profile_label(
    index: &Index,
    profile: Option<ProfileId>,
    model: Option<&str>,
    effort: Option<&str>,
) -> String {
    let Some(id) = profile else {
        return "Auto (follow Space)".to_owned();
    };
    let base = index
        .state
        .profiles
        .get(&id)
        .map(|p| {
            let agent = p.harness.short_name();
            if p.name.is_empty() || p.name.eq_ignore_ascii_case(agent) {
                agent.to_owned()
            } else {
                format!("{agent} ({})", p.name)
            }
        })
        .unwrap_or_else(|| "Missing profile".to_owned());
    let mut parts = vec![base];
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        let pretty = index
            .models
            .get(&id)
            .and_then(|models| models.all.iter().find(|it| it.model.id == m))
            .map(|it| it.model.name.clone())
            .unwrap_or_else(|| m.to_owned());
        parts.push(pretty);
    }
    if let Some(e) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(e.to_owned());
    }
    parts.join(" · ")
}

pub fn format_device_label(index: &Index, on: &Where) -> String {
    match on {
        Where::Anywhere => "Any online device".to_owned(),
        Where::Tag { tag } => format!("Tag: {tag}"),
        Where::Computer { id } => index.state.device_name(*id),
    }
}

pub fn format_target_label(
    index: &Index,
    owner: ThreadTarget,
    target_project: Option<ProjectId>,
) -> String {
    match target_project {
        Some(project) => format!("{} (worktree)", index.state.project_name(project)),
        None => match owner {
            ThreadTarget::Space(_) => "Space chat (no repo)".to_owned(),
            ThreadTarget::Project(project) => {
                format!("{} (worktree)", index.state.project_name(project))
            }
            ThreadTarget::Chat(_) => "Chat".to_owned(),
        },
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectorAvailability {
    pub available: Vec<String>,
    pub missing_in_chat: Vec<String>,
}

pub fn connector_availability(
    index: &Index,
    owner: ThreadTarget,
    target_project: Option<ProjectId>,
) -> ConnectorAvailability {
    let state = &index.state;
    let group = match owner {
        ThreadTarget::Space(space_id) => index.spaces.get(&space_id).and_then(|s| s.group.as_ref()),
        _ => state.group_of(owner).and_then(|g| g.as_ref()),
    };

    let mut available: BTreeSet<String> = BTreeSet::new();
    let mut missing_in_chat: BTreeSet<String> = BTreeSet::new();

    if owner.space().is_some() {
        available.insert("meh_spaces".to_owned());
    }

    let linked_projects: Vec<ProjectId> = match owner {
        ThreadTarget::Space(space_id) => index
            .spaces
            .get(&space_id)
            .map(|s| s.linked_projects.iter().copied().collect())
            .unwrap_or_default(),
        ThreadTarget::Project(pid) => vec![pid],
        ThreadTarget::Chat(_) => vec![],
    };

    let all_tools: Vec<(ToolOwner, String)> = state
        .connectors
        .iter()
        .map(|(id, c)| (ToolOwner::Connector(*id), c.name.clone()))
        .chain(
            state
                .about_each()
                .filter(|(id, about)| state.has_on(id) && about.is_used_in_projects())
                .filter_map(|(id, _)| {
                    let ext_id = id.parse().ok()?;
                    Some((ToolOwner::Extension(ext_id), state.extension_name(id)))
                }),
        )
        .collect();

    let effective_project = match (owner, target_project) {
        (_, Some(pid)) => Some(pid),
        (ThreadTarget::Project(pid), None) => Some(pid),
        _ => None,
    };

    for (whose, name) in all_tools {
        let Some(scope) = state.used_in(whose) else {
            continue;
        };
        if let Some(pid) = effective_project {
            if let Some(project) = state.projects.get(&pid)
                && scope.includes(pid, project)
            {
                available.insert(name);
            }
        } else if scope.has_chats_in(group) {
            available.insert(name);
        } else {
            let in_linked_project = linked_projects.iter().any(|pid| {
                state
                    .projects
                    .get(pid)
                    .is_some_and(|project| scope.includes(*pid, project))
            });
            if in_linked_project {
                missing_in_chat.insert(name);
            }
        }
    }

    ConnectorAvailability {
        available: available.into_iter().collect(),
        missing_in_chat: missing_in_chat.into_iter().collect(),
    }
}

pub fn connector_note(
    index: &Index,
    owner: ThreadTarget,
    target_project: Option<ProjectId>,
) -> (String, bool) {
    let avail = connector_availability(index, owner, target_project);
    if target_project.is_none() && owner.space().is_some() && !avail.missing_in_chat.is_empty() {
        let missing = avail.missing_in_chat.join(", ");
        return (
            format!("Space chat doesn't include project-only connectors ({missing})."),
            true,
        );
    }
    if avail.available.is_empty() {
        return ("No extra connectors attached.".to_owned(), false);
    }
    let list = formatting::all(&avail.available);
    (format!("Uses {list}."), false)
}

pub fn linked_projects_for_owner(index: &Index, owner: ThreadTarget) -> Vec<(ProjectId, String)> {
    match owner {
        ThreadTarget::Space(space_id) => {
            let Some(space) = index.spaces.get(&space_id) else {
                return vec![];
            };
            let mut items: Vec<_> = space
                .linked_projects
                .iter()
                .filter_map(|id| {
                    let project = index.state.projects.get(id)?;
                    (!project.is_folder).then(|| (*id, project.name.clone()))
                })
                .collect();
            items.sort_by_key(|(_, name)| name.to_lowercase());
            items
        }
        _ => vec![],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationDraft {
    pub name: String,
    pub prompt: String,
    pub schedule: AutomationSchedule,
    pub active_hours: Option<ActiveHours>,
    pub timezone: String,
    pub min_interval_ms: u64,
    pub profile: Option<ProfileId>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub on: Where,
    pub target_project: Option<ProjectId>,
    pub allow_pay_per_use: bool,
    pub report_mode: ReportMode,
    pub enabled: bool,
    pub clear_state: bool,
    given_interval_ms: Option<u64>,
}

impl AutomationDraft {
    pub fn new_for_owner(index: &Index, owner: ThreadTarget) -> Self {
        let target_project = match owner {
            ThreadTarget::Space(_) => linked_projects_for_owner(index, owner)
                .first()
                .map(|(id, _)| *id),
            ThreadTarget::Project(pid) => Some(pid),
            ThreadTarget::Chat(_) => None,
        };
        Self {
            name: String::new(),
            prompt: String::new(),
            schedule: AutomationSchedule::Interval { every_ms: HOUR_MS },
            active_hours: None,
            timezone: local_timezone(),
            min_interval_ms: HOUR_MS,
            profile: None,
            model: None,
            effort: None,
            on: Where::Anywhere,
            target_project,
            allow_pay_per_use: false,
            report_mode: ReportMode::QuietUnlessFindings,
            enabled: true,
            clear_state: false,
            given_interval_ms: None,
        }
    }

    pub fn from_question(q: &AutomationQuestion) -> Self {
        Self {
            name: q.name.clone(),
            prompt: q.prompt.clone(),
            schedule: q.schedule.clone(),
            active_hours: q.active_hours.clone(),
            timezone: q.envelope.timezone.clone(),
            min_interval_ms: q.envelope.min_interval_ms,
            profile: q.envelope.profile,
            model: q.envelope.model.clone(),
            effort: q.envelope.effort.clone(),
            on: q.envelope.on.clone(),
            target_project: q.envelope.target_project,
            allow_pay_per_use: q.envelope.allow_pay_per_use,
            report_mode: q.envelope.report_mode,
            enabled: q.enabled,
            clear_state: false,
            given_interval_ms: None,
        }
    }

    pub fn from_detail(detail: &AutomationDetail) -> Self {
        let d = &detail.definition;
        Self {
            name: d.name.clone(),
            prompt: d.prompt.clone(),
            schedule: d.schedule.clone(),
            active_hours: d.active_hours.clone(),
            timezone: d.envelope.timezone.clone(),
            min_interval_ms: d.envelope.min_interval_ms,
            profile: d.envelope.profile,
            model: d.envelope.model.clone(),
            effort: d.envelope.effort.clone(),
            on: d.envelope.on.clone(),
            target_project: d.envelope.target_project,
            allow_pay_per_use: d.envelope.allow_pay_per_use,
            report_mode: d.envelope.report_mode,
            enabled: d.enabled,
            clear_state: false,
            given_interval_ms: None,
        }
    }

    pub fn set_schedule(&mut self, schedule: AutomationSchedule) {
        let was_event = self.schedule.is_event();
        match &schedule {
            AutomationSchedule::Interval { every_ms }
                if was_event || self.min_interval_ms > *every_ms =>
            {
                self.min_interval_ms = *every_ms;
            }
            AutomationSchedule::Event { .. } if !was_event => {
                self.min_interval_ms = 5 * MINUTE_MS;
            }
            AutomationSchedule::Cron { .. } | AutomationSchedule::Once { .. }
                if was_event || self.given_interval_ms == Some(self.min_interval_ms) =>
            {
                let its = default_min_interval_ms(&schedule, &self.timezone, crate::now_ms());
                self.min_interval_ms = its.unwrap_or(self.min_interval_ms);
                self.given_interval_ms = Some(self.min_interval_ms);
            }
            _ => (),
        }
        self.schedule = schedule;
    }

    pub fn set_event_arguments(&mut self, typed: &str) {
        if let AutomationSchedule::Event { arguments, .. } = &mut self.schedule {
            *arguments = match typed.trim() {
                "" => Value::Null,
                typed => serde_json::from_str(typed).unwrap_or_else(|_| typed.into()),
            };
        }
    }

    pub fn schedule_summary(&self, state: &State) -> String {
        describe_schedule_line(
            state,
            &self.schedule,
            self.active_hours.as_ref(),
            &self.timezone,
            self.report_mode,
        )
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_name(&self.name)?;
        validate_prompt(&self.prompt)?;
        validate_schedule(&self.schedule)?;
        if let Some(hours) = &self.active_hours {
            validate_active_hours(hours)?;
        }
        validate_timezone(&self.timezone)?;
        validate_min_interval(self.min_interval_ms)?;
        Ok(())
    }

    pub fn to_create_input(&self, owner: ThreadTarget) -> Result<CreateAutomationInput, String> {
        self.validate()?;
        let target_project = match owner {
            ThreadTarget::Space(_) => self.target_project,
            _ => None,
        };
        Ok(CreateAutomationInput {
            owner,
            name: self.name.trim().to_owned(),
            prompt: self.prompt.clone(),
            schedule: self.schedule.clone(),
            active_hours: self.active_hours.clone(),
            min_interval_ms: Some(self.min_interval_ms),
            timezone: Some(self.timezone.trim().to_owned()),
            profile: self.profile,
            model: self.model.clone(),
            effort: self.effort.clone(),
            on: self.on.clone(),
            target_project,
            allow_pay_per_use: self.allow_pay_per_use,
            report_mode: self.report_mode,
            enabled: self.enabled,
        })
    }

    pub fn to_approval_edit(
        &self,
        original: &AutomationQuestion,
    ) -> Result<Option<AutomationApprovalEdit>, String> {
        self.validate()?;
        let mut edit = AutomationApprovalEdit::default();
        let trimmed_name = self.name.trim();
        if trimmed_name != original.name {
            edit.name = Some(trimmed_name.to_owned());
        }
        if self.prompt != original.prompt {
            edit.prompt = Some(self.prompt.clone());
        }
        if self.schedule != original.schedule {
            edit.schedule = Some(self.schedule.clone());
        }
        if self.active_hours != original.active_hours {
            edit.active_hours = Some(self.active_hours.clone());
        }
        if edit
            .schedule
            .as_ref()
            .is_some_and(AutomationSchedule::is_event)
            || self.min_interval_ms != original.envelope.min_interval_ms
        {
            edit.min_interval_ms = Some(self.min_interval_ms);
        }
        let trimmed_tz = self.timezone.trim();
        if trimmed_tz != original.envelope.timezone {
            edit.timezone = Some(trimmed_tz.to_owned());
        }
        if self.profile != original.envelope.profile {
            edit.profile = Some(self.profile);
        }
        if self.model != original.envelope.model {
            edit.model = Some(self.model.clone());
        }
        if self.effort != original.envelope.effort {
            edit.effort = Some(self.effort.clone());
        }
        if self.on != original.envelope.on {
            edit.on = Some(self.on.clone());
        }
        if self.target_project != original.envelope.target_project {
            edit.target_project = Some(self.target_project);
        }
        if self.allow_pay_per_use != original.envelope.allow_pay_per_use {
            edit.allow_pay_per_use = Some(self.allow_pay_per_use);
        }
        if self.report_mode != original.envelope.report_mode {
            edit.report_mode = Some(self.report_mode);
        }
        if self.enabled != original.enabled {
            edit.enabled = Some(self.enabled);
        }
        Ok((!edit.is_empty()).then_some(edit))
    }

    pub fn to_update_patch(
        &self,
        original: &AutomationDefinition,
    ) -> Result<Option<UpdateAutomationPatch>, String> {
        self.validate()?;
        let mut patch = UpdateAutomationPatch::default();
        let trimmed_name = self.name.trim();
        if trimmed_name != original.name {
            patch.name = Some(trimmed_name.to_owned());
        }
        if self.prompt != original.prompt {
            patch.prompt = Some(self.prompt.clone());
        }
        if self.schedule != original.schedule {
            patch.schedule = Some(self.schedule.clone());
        }
        if self.active_hours != original.active_hours {
            patch.active_hours = Some(self.active_hours.clone());
        }
        if patch
            .schedule
            .as_ref()
            .is_some_and(AutomationSchedule::is_event)
            || self.min_interval_ms != original.envelope.min_interval_ms
        {
            patch.min_interval_ms = Some(self.min_interval_ms);
        }
        let trimmed_tz = self.timezone.trim();
        if trimmed_tz != original.envelope.timezone {
            patch.timezone = Some(trimmed_tz.to_owned());
        }
        if self.profile != original.envelope.profile {
            patch.profile = Some(self.profile);
        }
        if self.model != original.envelope.model {
            patch.model = Some(self.model.clone());
        }
        if self.effort != original.envelope.effort {
            patch.effort = Some(self.effort.clone());
        }
        if self.on != original.envelope.on {
            patch.on = Some(self.on.clone());
        }
        if self.target_project != original.envelope.target_project {
            patch.target_project = Some(self.target_project);
        }
        if self.allow_pay_per_use != original.envelope.allow_pay_per_use {
            patch.allow_pay_per_use = Some(self.allow_pay_per_use);
        }
        if self.report_mode != original.envelope.report_mode {
            patch.report_mode = Some(self.report_mode);
        }
        if self.enabled != original.enabled {
            patch.enabled = Some(self.enabled);
        }
        if self.clear_state {
            patch.clear_state = true;
        }
        Ok((patch != UpdateAutomationPatch::default()).then_some(patch))
    }

    pub fn is_dirty(&self, original: &AutomationDefinition) -> bool {
        self.name.trim() != original.name
            || self.prompt != original.prompt
            || self.schedule != original.schedule
            || self.active_hours != original.active_hours
            || self.min_interval_ms != original.envelope.min_interval_ms
            || self.timezone.trim() != original.envelope.timezone
            || self.profile != original.envelope.profile
            || self.model != original.envelope.model
            || self.effort != original.envelope.effort
            || self.on != original.envelope.on
            || self.target_project != original.envelope.target_project
            || self.allow_pay_per_use != original.envelope.allow_pay_per_use
            || self.report_mode != original.envelope.report_mode
            || self.enabled != original.enabled
            || self.clear_state
    }
}

pub fn device_choices(index: &Index) -> Vec<(Where, String)> {
    let mut choices = vec![(Where::Anywhere, "Any online device".to_owned())];
    let mut tags: BTreeSet<String> = BTreeSet::new();
    for device in index.state.devices.values() {
        for tag in &device.tags {
            tags.insert(tag.clone());
        }
    }
    for tag in tags {
        let label = format!("Tag: {tag}");
        choices.push((Where::Tag { tag }, label));
    }
    let mut computers: Vec<(DeviceId, String)> = index
        .state
        .devices
        .iter()
        .filter(|(_, d)| d.kind == DeviceKind::Computer)
        .map(|(id, d)| (*id, d.name.clone()))
        .collect();
    computers.sort_by_key(|(_, name)| name.to_lowercase());
    for (id, name) in computers {
        choices.push((Where::Computer { id }, name));
    }
    choices
}

pub fn profile_choices(index: &Index) -> Vec<(Option<ProfileId>, String)> {
    let mut choices = vec![(None, "Auto (follow Space)".to_owned())];
    let mut profiles: Vec<(ProfileId, String)> = index
        .state
        .profiles
        .keys()
        .filter(|id| index.state.is_on(**id))
        .map(|id| (*id, format_profile_label(index, Some(*id), None, None)))
        .collect();
    profiles.sort_by_key(|(_, label)| label.to_lowercase());
    for (id, label) in profiles {
        choices.push((Some(id), label));
    }
    choices
}

pub fn models_for_profile(index: &Index, profile: ProfileId) -> Vec<(Option<String>, String)> {
    let mut out = vec![(None, "Default model".to_owned())];
    if let Some(models) = index.models.get(&profile) {
        let mut seen = BTreeMap::new();
        for m in &models.all {
            seen.entry(m.model.id.clone())
                .or_insert_with(|| m.model.name.clone());
        }
        for (id, name) in seen {
            out.push((Some(id), name));
        }
    }
    out
}

pub const EFFORT_CHOICES: [(Option<&str>, &str); 5] = [
    (None, "Default"),
    (Some("low"), "Low"),
    (Some("medium"), "Medium"),
    (Some("high"), "High"),
    (Some("xhigh"), "Max"),
];

pub const INTERVAL_PRESETS: [(u64, &str); 6] = [
    (15 * MINUTE_MS, "Every 15 min"),
    (30 * MINUTE_MS, "Every 30 min"),
    (HOUR_MS, "Every 1 hour"),
    (3 * HOUR_MS, "Every 3 hours"),
    (6 * HOUR_MS, "Every 6 hours"),
    (DAY_MS, "Every day"),
];

pub const MIN_INTERVAL_PRESETS: [(u64, &str); 5] = [
    (5 * MINUTE_MS, "5 min"),
    (15 * MINUTE_MS, "15 min"),
    (30 * MINUTE_MS, "30 min"),
    (HOUR_MS, "1 hour"),
    (3 * HOUR_MS, "3 hours"),
];

pub const COMMON_TIMEZONES: [&str; 9] = [
    "America/Los_Angeles",
    "America/Denver",
    "America/Chicago",
    "America/New_York",
    "UTC",
    "Europe/London",
    "Europe/Berlin",
    "Asia/Tokyo",
    "Australia/Sydney",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        api::automations::{ApprovedEnvelope, AutomationQuestionKind, ListedAutomation},
        shared::{Connector, McpServer, ProjectScope},
    };
    use meh_proto::id::ConnectorId;

    fn sample_summary(id: u64, owner: ThreadTarget, enabled: bool) -> AutomationSummary {
        AutomationSummary {
            id: AutomationId::made_at(id),
            owner,
            name: format!("Check {id}"),
            enabled,
            paused_reason: (!enabled).then_some(PausedReason::User),
            paused_error: None,
            schedule: AutomationSchedule::Interval { every_ms: HOUR_MS },
            timezone: "America/Los_Angeles".to_owned(),
            active_hours: Some(ActiveHours {
                start_minute: 8 * 60,
                end_minute: 20 * 60,
                days: (1..=5).collect(),
            }),
            min_interval_ms: 30 * MINUTE_MS,
            target_project: None,
            on: Where::Anywhere,
            profile: None,
            model: None,
            effort: None,
            allow_pay_per_use: false,
            report_mode: ReportMode::QuietUnlessFindings,
            next_run_ms: Some(1_700_000_000_000),
            definition_rev: 1,
            consecutive_failures: 0,
            last_started_at_ms: None,
            last_status: None,
            active_run: None,
        }
    }

    #[test]
    fn gating_predicates_enforce_automations_flag_and_space_visibility() {
        let mut bench = Bench::new();
        let (space, _) = bench.space("Ops");
        let space_owner = ThreadTarget::Space(space);
        let project_owner = ThreadTarget::Project(bench.project);

        assert!(!is_enabled(&bench.index));
        assert!(!is_shown_for_owner(&bench.index, space_owner));
        assert!(!is_shown_for_owner(&bench.index, project_owner));

        bench.index.state.advanced.automations = true;
        assert!(is_enabled(&bench.index));
        assert!(is_shown_for_owner(&bench.index, project_owner));
        assert!(is_shown_for_owner(&bench.index, space_owner));

        bench.index.spaces.get_mut(&space).unwrap().deleting = true;
        assert!(!is_shown_for_owner(&bench.index, space_owner));
    }

    #[test]
    fn plain_english_schedule_formatting_covers_interval_cron_active_hours() {
        let hours = ActiveHours {
            start_minute: 8 * 60,
            end_minute: 20 * 60,
            days: (1..=5).collect(),
        };
        let line = describe_schedule_line(
            &State::default(),
            &AutomationSchedule::Interval { every_ms: HOUR_MS },
            Some(&hours),
            "America/Los_Angeles",
            ReportMode::QuietUnlessFindings,
        );
        assert_eq!(
            line,
            "Every hour · weekdays 8am–8pm PT · quiet unless notable"
        );

        let cron_line = describe_schedule_line(
            &State::default(),
            &AutomationSchedule::Cron {
                expr: "0 9 * * 1-5".to_owned(),
            },
            None,
            "America/New_York",
            ReportMode::AlwaysReport,
        );
        assert_eq!(cron_line, "Weekdays 9am ET · always post");
    }

    #[test]
    fn choosing_an_event_sets_a_pace_that_fits_it() {
        let bench = Bench::new();
        let owner = ThreadTarget::Project(bench.project);
        let mut draft = AutomationDraft::new_for_owner(&bench.index, owner);
        draft.set_schedule(AutomationSchedule::Event {
            whose: ConnectorId::made_at(1).into(),
            name: "ticket.created".to_owned(),
            arguments: Value::Null,
        });
        assert_eq!(draft.min_interval_ms, 5 * MINUTE_MS);
        assert_eq!(event_arguments(&draft.schedule), None);
        draft.set_event_arguments(r#"{"project": "web"}"#);
        let said = event_arguments(&draft.schedule);
        assert_eq!(said.as_deref(), Some(r#"{"project":"web"}"#));
        draft.name = "Triage".to_owned();
        draft.prompt = "Triage it".to_owned();
        draft.validate().unwrap();
        draft.set_event_arguments("{project");
        draft.validate().unwrap_err();
        let cron = |expr: &str| AutomationSchedule::Cron {
            expr: expr.to_owned(),
        };
        for (typed, pace) in [
            ("0 * * * *", HOUR_MS),
            ("*/15 * *", HOUR_MS),
            ("*/15 * * * *", 15 * MINUTE_MS),
        ] {
            draft.set_schedule(cron(typed));
            assert_eq!(draft.min_interval_ms, pace, "{typed}");
        }
        draft.min_interval_ms = 2 * HOUR_MS;
        draft.set_schedule(cron("*/30 * * * *"));
        assert_eq!(draft.min_interval_ms, 2 * HOUR_MS, "a person chose it");
        draft.set_schedule(AutomationSchedule::Interval { every_ms: HOUR_MS });
        assert_eq!(draft.min_interval_ms, HOUR_MS);
    }

    #[test]
    fn a_schedule_this_app_does_not_know_reads_as_a_custom_one() {
        let of_a_newer_gateway = serde_json::json!({
            "kind": "moon_phase",
            "phase": "full",
        });
        let schedule: AutomationSchedule = serde_json::from_value(of_a_newer_gateway).unwrap();
        assert_eq!(schedule, AutomationSchedule::Unknown);
        assert_eq!(
            describe_cadence(&State::default(), &schedule, "UTC"),
            "Custom schedule"
        );
    }

    #[test]
    fn connector_availability_warns_when_space_chat_misses_project_only_connectors() {
        let mut bench = Bench::new();
        bench.index.state.advanced.automations = true;
        let (space, _) = bench.space("Meh Spaces");
        let project = bench.project;
        bench
            .index
            .spaces
            .get_mut(&space)
            .unwrap()
            .linked_projects
            .insert(project);

        let sentry_id = ConnectorId::made_at(1);
        let mut sentry_scope = ProjectScope::default();
        sentry_scope.chats = false;
        sentry_scope.projects = true;
        bench.index.state.connectors.insert(
            sentry_id,
            Connector {
                name: "sentry".to_owned(),
                server: McpServer::Http {
                    url: "https://sentry.io/mcp".to_owned(),
                    secrets: BTreeMap::new(),
                    sign_in: false,
                },
                used_in: sentry_scope,
            },
        );

        let owner = ThreadTarget::Space(space);
        let (proj_note, proj_warn) = connector_note(&bench.index, owner, Some(project));
        assert!(!proj_warn);
        assert!(proj_note.contains("sentry"), "{proj_note}");
        assert!(proj_note.contains("meh_spaces"), "{proj_note}");

        let (chat_note, chat_warn) = connector_note(&bench.index, owner, None);
        assert!(chat_warn);
        assert!(chat_note.contains("sentry"), "{chat_note}");
    }

    #[test]
    fn approval_edit_diff_only_includes_changed_fields() {
        let owner = ThreadTarget::Project(ProjectId::made_at(1));
        let q = AutomationQuestion {
            kind: AutomationQuestionKind::Create,
            owner,
            name: "Sentry check".to_owned(),
            prompt: "Check Sentry".to_owned(),
            schedule: AutomationSchedule::Interval { every_ms: HOUR_MS },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: HOUR_MS,
                active_hours: None,
                timezone: "UTC".to_owned(),
                profile: None,
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: None,
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            enabled: true,
        };
        let mut draft = AutomationDraft::from_question(&q);
        assert_eq!(draft.to_approval_edit(&q).unwrap(), None);

        draft.prompt = "Check Sentry and PRs".to_owned();
        draft.min_interval_ms = 30 * MINUTE_MS;
        let edit = draft.to_approval_edit(&q).unwrap().unwrap();
        assert_eq!(edit.prompt.as_deref(), Some("Check Sentry and PRs"));
        assert_eq!(edit.min_interval_ms, Some(30 * MINUTE_MS));
        assert_eq!(edit.name, None);
        assert_eq!(edit.schedule, None);

        draft.min_interval_ms = HOUR_MS;
        draft.schedule = AutomationSchedule::Event {
            whose: ConnectorId::made_at(1).into(),
            name: "ticket.created".to_owned(),
            arguments: Value::Null,
        };
        let edit = draft.to_approval_edit(&q).unwrap().unwrap();
        assert_eq!(edit.min_interval_ms, Some(HOUR_MS), "what the form showed");

        draft.schedule = AutomationSchedule::Cron {
            expr: "*/15 * * * *".to_owned(),
        };
        let edit = draft.to_approval_edit(&q).unwrap().unwrap();
        assert_eq!(
            edit.min_interval_ms, None,
            "the gateway takes the schedule's own"
        );
    }

    #[test]
    fn inbox_badge_and_grouping_detect_attention_and_unpromoted_runs() {
        let mut bench = Bench::new();
        bench.index.state.advanced.automations = true;
        let (space, _) = bench.space("Ops");
        let owner = ThreadTarget::Space(space);

        let active = sample_summary(1, owner, true);
        let mut drifted = sample_summary(2, owner, false);
        drifted.paused_reason = Some(PausedReason::Drift);
        bench.index.automations.insert(active.id, active.clone());
        bench.index.automations.insert(drifted.id, drifted.clone());

        let finding = AutomationFinding {
            id: AutomationRunId::made_at(10),
            automation_id: active.id,
            automation_name: active.name.clone(),
            owner,
            thread_id: Some(ThreadId::made_at(55)),
            status: RunStatus::Reported,
            summary: Some("Found 2 failing jobs".to_owned()),
            error: None,
            scheduled_for_ms: 1000,
            started_at_ms: Some(1001),
            finished_at_ms: Some(1002),
            promoted_at_ms: None,
        };
        bench.index.automation_findings.insert(finding.id, finding);

        assert_eq!(inbox_badge(&bench.index), (1, true));
        let grouped = all_grouped(&bench.index);
        assert_eq!(grouped.needs_attention.len(), 1);
        assert_eq!(grouped.active.len(), 1);
        assert_eq!(grouped.paused.len(), 0);

        let run_thread = bench.thread("Run 1", |_| {});
        let listed = bench.index.threads.get_mut(&run_thread).unwrap();
        listed.automation = Some(ListedAutomation {
            id: active.id,
            run: AutomationRunId::made_at(10),
            owner,
            promoted: false,
        });
        assert!(is_unpromoted_run(&bench.index.threads[&run_thread]));
    }

    #[test]
    fn unpromoted_runs_stay_hidden_from_sidebar_and_subthreads_until_promoted() {
        let mut bench = Bench::new();
        bench.index.state.advanced.automations = true;
        let (space, space_thread) = bench.space("Ops");
        let owner = ThreadTarget::Space(space);
        let auto_id = AutomationId::made_at(1);
        let run_id = AutomationRunId::made_at(10);

        let run_thread = bench.thread("Scheduled check", |s| {
            s.parent = Some(space_thread);
            s.unread = Some(1);
        });
        bench.index.threads.get_mut(&run_thread).unwrap().automation = Some(ListedAutomation {
            id: auto_id,
            run: run_id,
            owner,
            promoted: false,
        });

        let showing = crate::sidebar::Showing::default();
        assert_eq!(
            crate::sidebar::top_of(&bench.index, &showing, run_thread),
            None
        );
        assert!(!crate::sidebar::unread(&bench.index).contains(&run_thread));
        assert!(crate::subthreads::of(&bench.index, space_thread).is_empty());
        assert!(
            crate::subthreads::section(&bench.index, space_thread, &BTreeSet::new(), 0).is_none()
        );

        assert!(
            crate::Named::new(&bench.index, &BTreeMap::new())
                .shown(run_thread)
                .is_none()
        );
        let search_before = crate::search::groups(
            &bench.index,
            "",
            &crate::search::Looking::default(),
            &crate::extensions::Pages::default(),
            0,
        );
        assert!(
            search_before
                .iter()
                .flat_map(|g| &g.found)
                .all(|f| f.place != crate::sidebar::Place::Thread(run_thread))
        );
        assert!(
            search_before
                .iter()
                .flat_map(|g| &g.found)
                .any(|f| f.place == crate::sidebar::Place::Automations)
        );
        let search_named = crate::search::groups(
            &bench.index,
            "Run thread",
            &crate::search::Looking::default(),
            &crate::extensions::Pages::default(),
            0,
        );
        assert!(
            search_named
                .iter()
                .flat_map(|g| &g.found)
                .all(|f| f.place != crate::sidebar::Place::Thread(run_thread))
        );
        assert_eq!(crate::tabs::root_of(&bench.index, run_thread), run_thread);

        bench
            .index
            .threads
            .get_mut(&run_thread)
            .unwrap()
            .automation
            .as_mut()
            .unwrap()
            .promoted = true;
        assert!(
            crate::Named::new(&bench.index, &BTreeMap::new())
                .shown(run_thread)
                .is_some()
        );
        assert_eq!(
            crate::sidebar::top_of(&bench.index, &showing, run_thread),
            Some(space_thread)
        );
        assert!(crate::subthreads::of(&bench.index, space_thread).contains_key(&run_thread));
        assert!(
            crate::subthreads::section(&bench.index, space_thread, &BTreeSet::new(), 0).is_some()
        );

        let top_run = bench.thread("Top-level run", |_| {});
        let top_listed = bench.index.threads.get_mut(&top_run).unwrap();
        top_listed.status.is_unread = true;
        top_listed.automation = Some(meh_link::api::ListedAutomation {
            id: AutomationId::made_at(2),
            run: AutomationRunId::made_at(2),
            owner: top_listed.target,
            promoted: false,
        });
        assert!(!crate::sidebar::unread(&bench.index).contains(&top_run));
        bench
            .index
            .threads
            .get_mut(&top_run)
            .unwrap()
            .automation
            .as_mut()
            .unwrap()
            .promoted = true;
        assert!(crate::sidebar::unread(&bench.index).contains(&top_run));
    }

    #[test]
    fn describe_cron_human_handles_out_of_range_fields_without_overflow() {
        let out_of_range = describe_cadence(
            &State::default(),
            &AutomationSchedule::Cron {
                expr: "0 1100 * * *".to_owned(),
            },
            "UTC",
        );
        assert!(out_of_range.contains("0 1100 * * *"));
        let bad_min = describe_cadence(
            &State::default(),
            &AutomationSchedule::Cron {
                expr: "99 99 * * *".to_owned(),
            },
            "UTC",
        );
        assert!(bad_min.contains("99 99 * * *"));
    }

    #[test]
    fn findings_for_thread_projects_space_findings_with_device_appropriate_capabilities() {
        let mut bench = Bench::new();
        bench.index.state.advanced.automations = true;
        let desktop_id = DeviceId::made_at(10);
        let phone_id = DeviceId::made_at(11);
        let worker_id = DeviceId::made_at(12);
        let desktop_key = meh_link::keys::DeviceKey::generate().public();
        let phone_key = meh_link::keys::DeviceKey::generate().public();
        let worker_key = meh_link::keys::DeviceKey::generate().public();
        let mut desktop =
            meh_link::shared::Device::new("Desktop".to_owned(), DeviceKind::App, desktop_key);
        desktop.may = Some(BTreeSet::from(["operate".to_owned(), "admin".to_owned()]));
        let phone = meh_link::shared::Device::new("Phone".to_owned(), DeviceKind::Phone, phone_key);
        let worker =
            meh_link::shared::Device::new("Worker".to_owned(), DeviceKind::Computer, worker_key);
        bench.index.state.devices.insert(desktop_id, desktop);
        bench.index.state.devices.insert(phone_id, phone);
        bench.index.state.devices.insert(worker_id, worker);
        let (space, space_thread) = bench.space("Launch");
        let (other_space, other_thread) = bench.space("Home");
        let owner = ThreadTarget::Space(space);

        let f1 = AutomationFinding {
            id: AutomationRunId::made_at(1),
            automation_id: AutomationId::made_at(1),
            automation_name: "Sentry check".to_owned(),
            owner,
            thread_id: Some(ThreadId::made_at(99)),
            status: RunStatus::Reported,
            summary: Some("New panic".to_owned()),
            error: None,
            scheduled_for_ms: 1000,
            started_at_ms: Some(1001),
            finished_at_ms: Some(1002),
            promoted_at_ms: None,
        };
        bench.index.automation_findings.insert(f1.id, f1);

        assert!(findings_for_thread(&bench.index, None, space_thread).is_empty());
        assert!(findings_for_thread(&bench.index, Some(worker_id), space_thread).is_empty());

        let phone_rows = findings_for_thread(&bench.index, Some(phone_id), space_thread);
        assert_eq!(phone_rows.len(), 1);
        assert!(phone_rows[0].can_dismiss);
        assert!(!phone_rows[0].can_manage);

        let launch_rows = findings_for_thread(&bench.index, Some(desktop_id), space_thread);
        assert_eq!(launch_rows.len(), 1);
        assert_eq!(launch_rows[0].automation_name, "Sentry check");
        assert_eq!(launch_rows[0].summary, "New panic");
        assert!(launch_rows[0].can_dismiss);
        assert!(launch_rows[0].can_manage);
        assert!(findings_for_thread(&bench.index, Some(desktop_id), other_thread).is_empty());

        let child = bench.thread("Subtask", |s| s.parent = Some(space_thread));
        bench.index.threads.get_mut(&child).unwrap().target = ThreadTarget::Space(space);
        assert!(findings_for_thread(&bench.index, Some(desktop_id), child).is_empty());
        let _ = other_space;
    }

    #[test]
    fn available_owners_and_linked_projects_exclude_folders() {
        let mut bench = Bench::new();
        bench.index.state.advanced.automations = true;
        let (space, _) = bench.space("Launch");
        let repo_id = ProjectId::made_at(20);
        let folder_id = ProjectId::made_at(21);
        bench.index.state.projects.insert(
            repo_id,
            meh_link::shared::Project {
                name: "acme-api".to_owned(),
                is_folder: false,
                ..Default::default()
            },
        );
        bench.index.state.projects.insert(
            folder_id,
            meh_link::shared::Project {
                name: "scratch-folder".to_owned(),
                is_folder: true,
                ..Default::default()
            },
        );
        if let Some(s) = bench.index.spaces.get_mut(&space) {
            s.linked_projects = BTreeSet::from([folder_id, repo_id]);
        }
        let owners = available_owners(&bench.index);
        assert!(
            owners
                .iter()
                .any(|(t, _)| *t == ThreadTarget::Project(repo_id))
        );
        assert!(
            owners
                .iter()
                .all(|(t, _)| *t != ThreadTarget::Project(folder_id))
        );
        let linked = linked_projects_for_owner(&bench.index, ThreadTarget::Space(space));
        assert_eq!(linked, vec![(repo_id, "acme-api".to_owned())]);
    }
}
