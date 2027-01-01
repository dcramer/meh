use super::waiting_events::{
    forget_all_events, forget_events_of_run, forget_waiting_events, may_have_lost_events,
};
use crate::{
    Result, Step, StoreError,
    base::db::{Stored, json},
};
use meh_automations::schedule::compute_next_run_ms;
use meh_link::{
    api::{
        News,
        automations::{
            AutomationDefinition, AutomationDetail, AutomationFinding, AutomationProgress,
            AutomationRun, AutomationRunsPage, AutomationSummary, MAX_FINDINGS_IN_INDEX,
            PausedReason, RunLifecycle, RunStatus,
        },
    },
    shared::Where,
};
use meh_proto::{
    id::{AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use rusqlite::{Connection, ErrorCode, OptionalExtension as _, Row, params, types::ValueRef};
use std::collections::BTreeSet;

pub const TABLES: &str = "\
CREATE TABLE automations (
    id TEXT PRIMARY KEY,
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    next_run_ms INTEGER,
    definition_rev INTEGER NOT NULL,
    definition_json TEXT NOT NULL,
    progress_json TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX automations_by_owner ON automations (owner_kind, owner_id);
CREATE INDEX automations_due ON automations (next_run_ms) WHERE next_run_ms IS NOT NULL;
CREATE TABLE automation_runs (
    id TEXT PRIMARY KEY,
    automation_id TEXT NOT NULL,
    thread_id TEXT,
    worker_device_id TEXT,
    scheduled_for_ms INTEGER NOT NULL,
    started_at_ms INTEGER,
    finished_at_ms INTEGER,
    lifecycle TEXT NOT NULL,
    status TEXT NOT NULL,
    summary TEXT,
    error TEXT,
    reviewed_at_ms INTEGER,
    promoted_at_ms INTEGER
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX automation_runs_one_active ON automation_runs (automation_id) WHERE lifecycle != 'finished';
CREATE INDEX automation_runs_by_automation ON automation_runs (automation_id, id DESC);
CREATE INDEX automation_runs_by_thread ON automation_runs (thread_id) WHERE thread_id IS NOT NULL;
CREATE INDEX automation_runs_inbox ON automation_runs (id DESC) WHERE reviewed_at_ms IS NULL AND status IN ('reported', 'no_report', 'failed', 'timed_out', 'skipped_drift');";

pub fn owner_parts(owner: ThreadTarget) -> (&'static str, String) {
    match owner {
        ThreadTarget::Space(id) => ("space", id.to_string()),
        ThreadTarget::Project(id) => ("project", id.to_string()),
        ThreadTarget::Chat(id) => ("chat", id.to_string()),
    }
}

pub fn parse_owner(kind: &str, id: &str) -> Option<ThreadTarget> {
    match kind {
        "space" => id.parse().ok().map(ThreadTarget::Space),
        "project" => id.parse().ok().map(ThreadTarget::Project),
        "chat" => id.parse().ok().map(ThreadTarget::Chat),
        _ => None,
    }
}

pub fn summary_of(detail: &AutomationDetail) -> AutomationSummary {
    AutomationSummary {
        id: detail.id,
        owner: detail.owner,
        name: detail.definition.name.clone(),
        enabled: detail.definition.enabled,
        paused_reason: detail.definition.paused_reason,
        paused_error: detail.definition.paused_error.clone(),
        schedule: detail.definition.schedule.without_arguments(),
        timezone: detail.definition.envelope.timezone.clone(),
        active_hours: detail.definition.active_hours.clone(),
        min_interval_ms: detail.definition.envelope.min_interval_ms,
        target_project: detail.definition.envelope.target_project,
        on: detail.definition.envelope.on.clone(),
        profile: detail.definition.envelope.profile,
        model: detail.definition.envelope.model.clone(),
        effort: detail.definition.envelope.effort.clone(),
        allow_pay_per_use: detail.definition.envelope.allow_pay_per_use,
        report_mode: detail.definition.envelope.report_mode,
        next_run_ms: detail.next_run_ms,
        definition_rev: detail.definition_rev,
        consecutive_failures: detail.progress.consecutive_failures,
        last_started_at_ms: detail.progress.last_started_at_ms,
        last_status: detail.progress.last_status,
        active_run: detail.active_run,
    }
}

fn text_col(row: &Row<'_>, idx: usize) -> Option<String> {
    match row.get_ref(idx).ok()? {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(ToOwned::to_owned),
        _ => None,
    }
}

fn opt_text_col(row: &Row<'_>, idx: usize) -> Option<Option<String>> {
    match row.get_ref(idx).ok()? {
        ValueRef::Null => Some(None),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(|s| Some(s.to_owned())),
        _ => None,
    }
}

fn opt_u64_col(row: &Row<'_>, idx: usize) -> Option<Option<u64>> {
    match row.get_ref(idx).ok()? {
        ValueRef::Null => Some(None),
        ValueRef::Integer(n) => u64::try_from(n).ok().map(Some),
        _ => None,
    }
}

fn u64_col(row: &Row<'_>, idx: usize) -> Option<u64> {
    match row.get_ref(idx).ok()? {
        ValueRef::Integer(n) => u64::try_from(n).ok(),
        _ => None,
    }
}

fn parse_automation_row(row: &Row<'_>) -> Option<AutomationDetail> {
    let id: AutomationId = text_col(row, 0)?.parse().ok()?;
    let owner_kind = text_col(row, 1)?;
    let owner_id = text_col(row, 2)?;
    let owner = parse_owner(&owner_kind, &owner_id)?;
    let next_run_ms = opt_u64_col(row, 3)?;
    let definition_rev = u64_col(row, 4)?;
    let def_raw = text_col(row, 5)?;
    let prog_raw = text_col(row, 6)?;
    let definition: AutomationDefinition = serde_json::from_str(&def_raw).ok()?;
    let progress: AutomationProgress = serde_json::from_str(&prog_raw).ok()?;
    let active_run = opt_text_col(row, 7)?.and_then(|s| s.parse::<AutomationRunId>().ok());
    Some(AutomationDetail {
        id,
        owner,
        definition_rev,
        next_run_ms,
        active_run,
        definition,
        progress,
    })
}

fn parse_run_row(row: &Row<'_>) -> Option<AutomationRun> {
    let id: AutomationRunId = text_col(row, 0)?.parse().ok()?;
    let automation_id: AutomationId = text_col(row, 1)?.parse().ok()?;
    let thread_id = match opt_text_col(row, 2)? {
        Some(raw) => Some(raw.parse::<ThreadId>().ok()?),
        None => None,
    };
    let worker_device_id = match opt_text_col(row, 3)? {
        Some(raw) => Some(raw.parse::<DeviceId>().ok()?),
        None => None,
    };
    let scheduled_for_ms = u64_col(row, 4)?;
    let started_at_ms = opt_u64_col(row, 5)?;
    let finished_at_ms = opt_u64_col(row, 6)?;
    let lifecycle_raw = text_col(row, 7)?;
    let status_raw = text_col(row, 8)?;
    let summary = opt_text_col(row, 9)?;
    let error = opt_text_col(row, 10)?;
    let reviewed_at_ms = opt_u64_col(row, 11)?;
    let promoted_at_ms = opt_u64_col(row, 12)?;
    Some(AutomationRun {
        id,
        automation_id,
        thread_id,
        worker_device_id,
        scheduled_for_ms,
        started_at_ms,
        finished_at_ms,
        lifecycle: RunLifecycle::from_db(&lifecycle_raw),
        status: RunStatus::from_db(&status_raw),
        summary,
        error,
        reviewed_at_ms,
        promoted_at_ms,
    })
}

const SELECT_AUTOMATIONS: &str = "\
SELECT a.id, a.owner_kind, a.owner_id, a.next_run_ms, a.definition_rev, a.definition_json, a.progress_json,
       (SELECT r.id FROM automation_runs r WHERE r.automation_id = a.id AND r.lifecycle != 'finished' LIMIT 1)
FROM automations a";

const SELECT_RUNS: &str = "\
SELECT id, automation_id, thread_id, worker_device_id, scheduled_for_ms, started_at_ms, finished_at_ms,
       lifecycle, status, summary, error, reviewed_at_ms, promoted_at_ms
FROM automation_runs";

pub fn load_all(db: &Connection) -> Stored<Vec<AutomationDetail>> {
    let mut stmt = db.prepare(&format!("{SELECT_AUTOMATIONS} ORDER BY a.id ASC"))?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        match parse_automation_row(row) {
            Some(detail) => out.push(detail),
            None => tracing::warn!("skipping unreadable row in automations table"),
        }
    }
    Ok(out)
}

pub fn load_one(db: &Connection, id: AutomationId) -> Stored<Option<AutomationDetail>> {
    let mut stmt = db.prepare(&format!("{SELECT_AUTOMATIONS} WHERE a.id = ?1"))?;
    let mut rows = stmt.query([id.to_string()])?;
    if let Some(row) = rows.next()? {
        Ok(parse_automation_row(row))
    } else {
        Ok(None)
    }
}

pub fn load_by_owner(db: &Connection, owner: ThreadTarget) -> Stored<Vec<AutomationDetail>> {
    let (kind, id) = owner_parts(owner);
    let mut stmt = db.prepare(&format!(
        "{SELECT_AUTOMATIONS} WHERE a.owner_kind = ?1 AND a.owner_id = ?2 ORDER BY a.id ASC"
    ))?;
    let mut rows = stmt.query(params![kind, id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(detail) = parse_automation_row(row) {
            out.push(detail);
        }
    }
    Ok(out)
}

pub fn load_unreviewed_findings(db: &Connection, limit: usize) -> Stored<Vec<AutomationFinding>> {
    let mut stmt = db.prepare(
        "SELECT r.id, r.automation_id, a.owner_kind, a.owner_id, a.definition_json,
                r.thread_id, r.status, r.summary, r.error, r.scheduled_for_ms,
                r.started_at_ms, r.finished_at_ms, r.promoted_at_ms
         FROM automation_runs r
         JOIN automations a ON a.id = r.automation_id
         WHERE r.reviewed_at_ms IS NULL
           AND r.status IN ('reported', 'no_report', 'failed', 'timed_out', 'skipped_drift')
         ORDER BY r.id DESC
         LIMIT ?1",
    )?;
    let mut rows = stmt.query([i64::try_from(limit).unwrap_or(100)])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(finding) = parse_finding_row(row) else {
            tracing::warn!("skipping unreadable row in automation_runs inbox query");
            continue;
        };
        out.push(finding);
    }
    Ok(out)
}

fn parse_finding_row(row: &Row<'_>) -> Option<AutomationFinding> {
    let id: AutomationRunId = text_col(row, 0)?.parse().ok()?;
    let automation_id: AutomationId = text_col(row, 1)?.parse().ok()?;
    let owner_kind = text_col(row, 2)?;
    let owner_id = text_col(row, 3)?;
    let owner = parse_owner(&owner_kind, &owner_id)?;
    let def_raw = text_col(row, 4)?;
    let definition: AutomationDefinition = serde_json::from_str(&def_raw).ok()?;
    let thread_id = match opt_text_col(row, 5)? {
        Some(raw) => Some(raw.parse::<ThreadId>().ok()?),
        None => None,
    };
    let status_raw = text_col(row, 6)?;
    let summary = opt_text_col(row, 7)?;
    let error = opt_text_col(row, 8)?;
    let scheduled_for_ms = u64_col(row, 9)?;
    let started_at_ms = opt_u64_col(row, 10)?;
    let finished_at_ms = opt_u64_col(row, 11)?;
    let promoted_at_ms = opt_u64_col(row, 12)?;
    Some(AutomationFinding {
        id,
        automation_id,
        automation_name: definition.name,
        owner,
        thread_id,
        status: RunStatus::from_db(&status_raw),
        summary,
        error,
        scheduled_for_ms,
        started_at_ms,
        finished_at_ms,
        promoted_at_ms,
    })
}

pub fn load_runs(
    db: &Connection,
    automation: AutomationId,
    include_quiet: bool,
    before: Option<AutomationRunId>,
    limit: usize,
) -> Stored<AutomationRunsPage> {
    let take = limit.clamp(1, 200);
    let fetch = i64::try_from(take + 1).unwrap_or(201);
    let mut sql = format!("{SELECT_RUNS} WHERE automation_id = ?1");
    if !include_quiet {
        sql.push_str(" AND status != 'quiet'");
    }
    if before.is_some() {
        sql.push_str(" AND id < ?2");
    }
    sql.push_str(" ORDER BY id DESC LIMIT ");
    sql.push_str(&fetch.to_string());
    let mut stmt = db.prepare(&sql)?;
    let mut out = Vec::new();
    let mut rows = match before {
        Some(cursor) => stmt.query(params![automation.to_string(), cursor.to_string()])?,
        None => stmt.query([automation.to_string()])?,
    };
    while let Some(row) = rows.next()? {
        if let Some(run) = parse_run_row(row) {
            out.push(run);
        }
    }
    let has_more = out.len() > take;
    out.truncate(take);
    Ok(AutomationRunsPage {
        runs: out,
        has_more,
    })
}

pub fn active_run(db: &Connection, automation: AutomationId) -> Stored<Option<AutomationRun>> {
    let mut stmt = db.prepare(&format!(
        "{SELECT_RUNS} WHERE automation_id = ?1 AND lifecycle != 'finished' LIMIT 1"
    ))?;
    let mut rows = stmt.query([automation.to_string()])?;
    if let Some(row) = rows.next()? {
        Ok(parse_run_row(row))
    } else {
        Ok(None)
    }
}

pub fn run_by_id(db: &Connection, run: AutomationRunId) -> Stored<Option<AutomationRun>> {
    let mut stmt = db.prepare(&format!("{SELECT_RUNS} WHERE id = ?1"))?;
    let mut rows = stmt.query([run.to_string()])?;
    if let Some(row) = rows.next()? {
        Ok(parse_run_row(row))
    } else {
        Ok(None)
    }
}

pub fn run_by_thread(db: &Connection, thread: ThreadId) -> Stored<Option<AutomationRun>> {
    let mut stmt = db.prepare(&format!(
        "{SELECT_RUNS} WHERE thread_id = ?1 ORDER BY id DESC LIMIT 1"
    ))?;
    let mut rows = stmt.query([thread.to_string()])?;
    if let Some(row) = rows.next()? {
        Ok(parse_run_row(row))
    } else {
        Ok(None)
    }
}

pub fn unpromoted_threads_for_automation(
    db: &Connection,
    automation: AutomationId,
) -> Stored<Vec<(ThreadId, Option<DeviceId>)>> {
    let mut stmt = db.prepare(
        "SELECT thread_id, worker_device_id FROM automation_runs
         WHERE automation_id = ?1 AND thread_id IS NOT NULL AND promoted_at_ms IS NULL",
    )?;
    let mut rows = stmt.query([automation.to_string()])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(tid) = text_col(row, 0).and_then(|s| s.parse::<ThreadId>().ok()) {
            let worker = opt_text_col(row, 1)
                .flatten()
                .and_then(|s| s.parse::<DeviceId>().ok());
            out.push((tid, worker));
        }
    }
    Ok(out)
}

pub fn unpromoted_threads_for_owner(
    db: &Connection,
    owner: ThreadTarget,
) -> Stored<Vec<(ThreadId, Option<DeviceId>)>> {
    let (kind, id) = owner_parts(owner);
    let mut stmt = db.prepare(
        "SELECT r.thread_id, r.worker_device_id
         FROM automation_runs r
         JOIN automations a ON a.id = r.automation_id
         WHERE a.owner_kind = ?1 AND a.owner_id = ?2
           AND r.thread_id IS NOT NULL AND r.promoted_at_ms IS NULL",
    )?;
    let mut rows = stmt.query(params![kind, id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(tid) = text_col(row, 0).and_then(|s| s.parse::<ThreadId>().ok()) {
            let worker = opt_text_col(row, 1)
                .flatten()
                .and_then(|s| s.parse::<DeviceId>().ok());
            out.push((tid, worker));
        }
    }
    Ok(out)
}

pub fn has_skip_run(
    db: &Connection,
    automation: AutomationId,
    scheduled_for_ms: u64,
    status: RunStatus,
) -> Stored<bool> {
    let count: i64 = db.query_row(
        "SELECT COUNT(*) FROM automation_runs
         WHERE automation_id = ?1 AND scheduled_for_ms = ?2 AND status = ?3",
        params![
            automation.to_string(),
            scheduled_for_ms as i64,
            status.as_str()
        ],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

pub fn insert_automation(step: &mut Step, detail: &AutomationDetail) -> Result<()> {
    let (owner_kind, owner_id) = owner_parts(detail.owner);
    let def_json = json(&detail.definition);
    let prog_json = json(&detail.progress);
    step.tx()
        .execute(
            "INSERT INTO automations (id, owner_kind, owner_id, next_run_ms, definition_rev, definition_json, progress_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                detail.id.to_string(),
                owner_kind,
                owner_id,
                detail.next_run_ms.map(|v| v as i64),
                detail.definition_rev as i64,
                def_json,
                prog_json,
            ],
        )
        .map_err(StoreError::from)?;
    step.show(News::Automation {
        automation: detail.id,
        summary: Some(Box::new(summary_of(detail))),
    });
    Ok(())
}

pub fn plan_next_run(detail: &mut AutomationDetail, now_ms: u64) -> bool {
    let definition = &mut detail.definition;
    let is_planned = detail.next_run_ms.is_some_and(|next_ms| next_ms > now_ms);
    if !definition.enabled || is_planned {
        return false;
    }
    let next_run_ms = compute_next_run_ms(
        &definition.schedule,
        definition.active_hours.as_ref(),
        &definition.envelope,
        detail.progress.last_started_at_ms,
        now_ms,
    );
    detail.next_run_ms = next_run_ms.ok().flatten();
    let is_completed = detail.next_run_ms.is_none() && !definition.schedule.is_event();
    if is_completed {
        definition.enabled = false;
        definition.paused_reason = Some(PausedReason::Completed);
    }
    is_completed
}

pub fn pause_with_drift(
    step: &mut Step,
    mut detail: AutomationDetail,
    scheduled_for_ms: u64,
    why: String,
) -> Result<()> {
    let now_ms = step.now_ms();
    detail.definition.enabled = false;
    detail.definition.paused_reason = Some(PausedReason::Drift);
    detail.definition.paused_error = Some(why.clone());
    detail.next_run_ms = None;
    detail.definition_rev = detail.definition_rev.saturating_add(1);
    detail.progress.last_status = Some(RunStatus::SkippedDrift);
    detail.progress.updated_at_ms = now_ms;
    let run = AutomationRun {
        id: AutomationRunId::made_at(now_ms),
        automation_id: detail.id,
        thread_id: None,
        worker_device_id: None,
        scheduled_for_ms,
        started_at_ms: None,
        finished_at_ms: Some(now_ms),
        lifecycle: RunLifecycle::Finished,
        status: RunStatus::SkippedDrift,
        summary: None,
        error: Some(why),
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };
    insert_finished_skip_run(step, &run, &detail)
}

pub fn runs_since(
    db: &Connection,
    automation: AutomationId,
    since_ms: u64,
    at_most: usize,
) -> Stored<Vec<(AutomationRunId, Option<ThreadId>)>> {
    let mut stmt = db.prepare(
        "SELECT id, thread_id FROM automation_runs
         WHERE automation_id = ?1 AND status NOT LIKE 'skipped%'
         ORDER BY id DESC LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![automation.to_string(), at_most as i64])?;
    let mut all = vec![];
    while let Some(row) = rows.next()? {
        let Some(run) = text_col(row, 0).and_then(|id| id.parse::<AutomationRunId>().ok()) else {
            continue;
        };
        if run.created_ms() >= since_ms {
            all.push((run, text_col(row, 1).and_then(|id| id.parse().ok())));
        }
    }
    Ok(all)
}

fn drops_its_events(before: &AutomationDetail, now: &AutomationDetail) -> bool {
    before.definition.schedule.is_event()
        && (!now.definition.enabled || before.definition.schedule != now.definition.schedule)
}

fn has_resumed(before: &AutomationDetail, now: &AutomationDetail) -> bool {
    !before.definition.enabled
        && now.definition.enabled
        && before.definition.paused_reason != Some(PausedReason::Agent)
}

pub fn update_automation(step: &mut Step, detail: &AutomationDetail) -> Result<()> {
    let before = load_one(step.tx(), detail.id)?;
    let mut progress = detail.progress.clone();
    if before.as_ref().is_some_and(|its| has_resumed(its, detail)) {
        progress.resumed_at_ms = Some(step.now_ms());
    }
    if before.is_some_and(|its| drops_its_events(&its, detail)) {
        forget_waiting_events(step, detail.id)?;
    }
    let def_json = json(&detail.definition);
    let prog_json = json(&progress);
    let changed = step
        .tx()
        .execute(
            "UPDATE automations
             SET next_run_ms = ?2, definition_rev = ?3, definition_json = ?4, progress_json = ?5
             WHERE id = ?1",
            params![
                detail.id.to_string(),
                detail.next_run_ms.map(|v| v as i64),
                detail.definition_rev as i64,
                def_json,
                prog_json,
            ],
        )
        .map_err(StoreError::from)?;
    if changed == 0 {
        return Ok(());
    }
    step.show(News::Automation {
        automation: detail.id,
        summary: Some(Box::new(summary_of(detail))),
    });
    let matching: Vec<_> = step
        .index()
        .automation_findings
        .values()
        .filter(|f| f.automation_id == detail.id && f.automation_name != detail.definition.name)
        .cloned()
        .collect();
    for mut finding in matching {
        finding.automation_name = detail.definition.name.clone();
        step.show(News::AutomationFinding {
            run: finding.id,
            finding: Some(Box::new(finding)),
        });
    }
    Ok(())
}

pub fn delete_automation(
    step: &mut Step,
    id: AutomationId,
) -> Result<Vec<(ThreadId, Option<DeviceId>)>> {
    let unpromoted = unpromoted_threads_for_automation(step.tx(), id)?;
    let findings_to_remove: Vec<_> = step
        .index()
        .automation_findings
        .iter()
        .filter(|(_, f)| f.automation_id == id)
        .map(|(rid, _)| *rid)
        .collect();
    step.tx()
        .execute(
            "DELETE FROM automation_runs WHERE automation_id = ?1",
            [id.to_string()],
        )
        .map_err(StoreError::from)?;
    forget_all_events(step, id)?;
    step.tx()
        .execute("DELETE FROM automations WHERE id = ?1", [id.to_string()])
        .map_err(StoreError::from)?;
    for rid in findings_to_remove {
        step.show(News::AutomationFinding {
            run: rid,
            finding: None,
        });
    }
    step.show(News::Automation {
        automation: id,
        summary: None,
    });
    sync_findings_cap(step)?;
    Ok(unpromoted)
}

pub fn delete_for_owner(
    step: &mut Step,
    owner: ThreadTarget,
) -> Result<Vec<(ThreadId, Option<DeviceId>)>> {
    let owned = load_by_owner(step.tx(), owner)?;
    let mut threads = Vec::new();
    for detail in owned {
        threads.extend(delete_automation(step, detail.id)?);
    }
    Ok(threads)
}

fn insert_run_row(db: &Connection, run: &AutomationRun) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO automation_runs
         (id, automation_id, thread_id, worker_device_id, scheduled_for_ms, started_at_ms, finished_at_ms,
          lifecycle, status, summary, error, reviewed_at_ms, promoted_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            run.id.to_string(),
            run.automation_id.to_string(),
            run.thread_id.map(|id| id.to_string()),
            run.worker_device_id.map(|id| id.to_string()),
            run.scheduled_for_ms as i64,
            run.started_at_ms.map(|v| v as i64),
            run.finished_at_ms.map(|v| v as i64),
            run.lifecycle.as_str(),
            run.status.as_str(),
            run.summary,
            run.error,
            run.reviewed_at_ms.map(|v| v as i64),
            run.promoted_at_ms.map(|v| v as i64),
        ],
    )
}

pub fn reserve_run(
    step: &mut Step,
    run: &AutomationRun,
    detail: &AutomationDetail,
) -> Result<bool> {
    match insert_run_row(step.tx(), run) {
        Ok(_) => {
            update_automation(step, detail)?;
            Ok(true)
        }
        Err(rusqlite::Error::SqliteFailure(err, _))
            if err.code == ErrorCode::ConstraintViolation =>
        {
            Ok(false)
        }
        Err(err) => Err(StoreError::from(err).into()),
    }
}

pub fn insert_finished_skip_run(
    step: &mut Step,
    run: &AutomationRun,
    detail: &AutomationDetail,
) -> Result<()> {
    insert_run_row(step.tx(), run).map_err(StoreError::from)?;
    update_automation(step, detail)?;
    if run.status.is_finding() && run.reviewed_at_ms.is_none() {
        publish_finding(step, run, detail)?;
    }
    Ok(())
}

pub fn mark_run_running(
    step: &mut Step,
    run_id: AutomationRunId,
    worker: DeviceId,
    started_at_ms: u64,
) -> Result<Option<AutomationRun>> {
    let Some(mut run) = run_by_id(step.tx(), run_id)? else {
        return Ok(None);
    };
    if run.lifecycle == RunLifecycle::Finished {
        return Ok(Some(run));
    }
    run.worker_device_id = Some(worker);
    if run.started_at_ms.is_none() {
        run.started_at_ms = Some(started_at_ms);
    }
    if run.lifecycle == RunLifecycle::Reserved {
        run.lifecycle = RunLifecycle::Running;
    }
    if run.status == RunStatus::Starting {
        run.status = RunStatus::Running;
    }
    step.tx()
        .execute(
            "UPDATE automation_runs
             SET worker_device_id = ?2, started_at_ms = ?3, lifecycle = ?4, status = ?5
             WHERE id = ?1",
            params![
                run.id.to_string(),
                worker.to_string(),
                run.started_at_ms.map(|v| v as i64),
                run.lifecycle.as_str(),
                run.status.as_str(),
            ],
        )
        .map_err(StoreError::from)?;
    Ok(Some(run))
}

pub fn mark_run_stop_requested(
    step: &mut Step,
    run_id: AutomationRunId,
) -> Result<Option<AutomationRun>> {
    let Some(mut run) = run_by_id(step.tx(), run_id)? else {
        return Ok(None);
    };
    if run.lifecycle == RunLifecycle::Finished {
        return Ok(Some(run));
    }
    run.lifecycle = RunLifecycle::StopRequested;
    step.tx()
        .execute(
            "UPDATE automation_runs SET lifecycle = 'stop_requested' WHERE id = ?1",
            [run.id.to_string()],
        )
        .map_err(StoreError::from)?;
    Ok(Some(run))
}

pub fn record_run_report(
    step: &mut Step,
    run_id: AutomationRunId,
    status: RunStatus,
    summary: Option<String>,
) -> Result<Option<AutomationRun>> {
    let Some(mut run) = run_by_id(step.tx(), run_id)? else {
        return Ok(None);
    };
    run.status = status;
    run.summary = summary;
    step.tx()
        .execute(
            "UPDATE automation_runs SET status = ?2, summary = ?3 WHERE id = ?1",
            params![run.id.to_string(), run.status.as_str(), run.summary],
        )
        .map_err(StoreError::from)?;
    Ok(Some(run))
}

pub fn finish_run(
    step: &mut Step,
    run_id: AutomationRunId,
    status: RunStatus,
    summary: Option<String>,
    error: Option<String>,
    finished_at_ms: u64,
    detail: &AutomationDetail,
) -> Result<Option<AutomationRun>> {
    let Some(mut run) = run_by_id(step.tx(), run_id)? else {
        return Ok(None);
    };
    if run.lifecycle == RunLifecycle::Reserved {
        may_have_lost_events(step, &run)?;
    }
    forget_events_of_run(step, &run)?;
    run.lifecycle = RunLifecycle::Finished;
    run.status = status;
    run.summary = summary;
    run.error = error;
    run.finished_at_ms = Some(finished_at_ms);
    step.tx()
        .execute(
            "UPDATE automation_runs
             SET lifecycle = 'finished', status = ?2, summary = ?3, error = ?4, finished_at_ms = ?5
             WHERE id = ?1",
            params![
                run.id.to_string(),
                run.status.as_str(),
                run.summary,
                run.error,
                finished_at_ms as i64,
            ],
        )
        .map_err(StoreError::from)?;
    update_automation(step, detail)?;
    if run.status.is_finding() && run.reviewed_at_ms.is_none() {
        publish_finding(step, &run, detail)?;
    }
    Ok(Some(run))
}

pub fn mark_run_promoted(
    step: &mut Step,
    thread: ThreadId,
    promoted_at_ms: u64,
) -> Result<Option<AutomationRun>> {
    let Some(mut run) = run_by_thread(step.tx(), thread)? else {
        return Ok(None);
    };
    if run.promoted_at_ms.is_none() {
        run.promoted_at_ms = Some(promoted_at_ms);
        step.tx()
            .execute(
                "UPDATE automation_runs SET promoted_at_ms = ?2 WHERE id = ?1",
                params![run.id.to_string(), promoted_at_ms as i64],
            )
            .map_err(StoreError::from)?;
        if let Some(mut finding) = step.index().automation_findings.get(&run.id).cloned() {
            finding.promoted_at_ms = Some(promoted_at_ms);
            step.show(News::AutomationFinding {
                run: finding.id,
                finding: Some(Box::new(finding)),
            });
        }
    }
    Ok(Some(run))
}

pub fn dismiss_findings(
    step: &mut Step,
    runs: &[AutomationRunId],
    automation: Option<AutomationId>,
    reviewed_at_ms: u64,
) -> Result<Vec<AutomationRunId>> {
    let mut dismissed = Vec::new();
    for rid in runs {
        let changed = step
            .tx()
            .execute(
                "UPDATE automation_runs SET reviewed_at_ms = ?2
                 WHERE id = ?1 AND reviewed_at_ms IS NULL
                   AND lifecycle = 'finished'
                   AND status IN ('reported', 'failed', 'timed_out', 'no_report', 'skipped_drift')",
                params![rid.to_string(), reviewed_at_ms as i64],
            )
            .map_err(StoreError::from)?;
        if changed > 0 {
            dismissed.push(*rid);
        }
    }
    if let Some(aid) = automation {
        let mut stmt = step
            .tx()
            .prepare(
                "SELECT id FROM automation_runs
                 WHERE automation_id = ?1 AND reviewed_at_ms IS NULL
                   AND lifecycle = 'finished'
                   AND status IN ('reported', 'failed', 'timed_out', 'no_report', 'skipped_drift')",
            )
            .map_err(StoreError::from)?;
        let mut rows = stmt.query([aid.to_string()]).map_err(StoreError::from)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::from)? {
            if let Some(rid) = text_col(row, 0).and_then(|s| s.parse::<AutomationRunId>().ok()) {
                ids.push(rid);
            }
        }
        drop(rows);
        drop(stmt);
        step.tx()
            .execute(
                "UPDATE automation_runs SET reviewed_at_ms = ?2
                 WHERE automation_id = ?1 AND reviewed_at_ms IS NULL
                   AND lifecycle = 'finished'
                   AND status IN ('reported', 'failed', 'timed_out', 'no_report', 'skipped_drift')",
                params![aid.to_string(), reviewed_at_ms as i64],
            )
            .map_err(StoreError::from)?;
        dismissed.extend(ids);
    }
    for rid in &dismissed {
        if step.index().automation_findings.contains_key(rid) {
            step.show(News::AutomationFinding {
                run: *rid,
                finding: None,
            });
        }
    }
    sync_findings_cap(step)?;
    Ok(dismissed)
}

fn publish_finding(step: &mut Step, run: &AutomationRun, detail: &AutomationDetail) -> Result<()> {
    let finding = AutomationFinding {
        id: run.id,
        automation_id: detail.id,
        automation_name: detail.definition.name.clone(),
        owner: detail.owner,
        thread_id: run.thread_id,
        status: run.status,
        summary: run.summary.clone(),
        error: run.error.clone(),
        scheduled_for_ms: run.scheduled_for_ms,
        started_at_ms: run.started_at_ms,
        finished_at_ms: run.finished_at_ms,
        promoted_at_ms: run.promoted_at_ms,
    };
    step.show(News::AutomationFinding {
        run: finding.id,
        finding: Some(Box::new(finding)),
    });
    sync_findings_cap(step)
}

fn sync_findings_cap(step: &mut Step) -> Result<()> {
    let desired = load_unreviewed_findings(step.tx(), MAX_FINDINGS_IN_INDEX)?;
    let desired_ids: BTreeSet<_> = desired.iter().map(|f| f.id).collect();
    let stale: Vec<_> = step
        .index()
        .automation_findings
        .keys()
        .copied()
        .filter(|id| !desired_ids.contains(id))
        .collect();
    for id in stale {
        step.show(News::AutomationFinding {
            run: id,
            finding: None,
        });
    }
    for finding in desired {
        if step.index().automation_findings.get(&finding.id) != Some(&finding) {
            step.show(News::AutomationFinding {
                run: finding.id,
                finding: Some(Box::new(finding)),
            });
        }
    }
    Ok(())
}

pub fn forget_devices(step: &mut Step, devices: &[DeviceId]) -> Result<()> {
    if devices.is_empty() {
        return Ok(());
    }
    let gone: BTreeSet<_> = devices.iter().copied().collect();
    let all = load_all(step.tx())?;
    for mut detail in all {
        if let Where::Computer { id } = detail.definition.envelope.on
            && gone.contains(&id)
        {
            detail.definition.envelope.on = Where::Anywhere;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::Drift);
            detail.definition.paused_error =
                Some("Pinned device was removed. Choose a new device to resume.".to_owned());
            detail.next_run_ms = None;
            detail.definition_rev = detail.definition_rev.saturating_add(1);
            detail.progress.updated_at_ms = step.now_ms();
            update_automation(step, &detail)?;
        }
    }
    for device in devices {
        step.tx()
            .execute(
                "UPDATE automation_runs SET worker_device_id = NULL WHERE worker_device_id = ?1",
                [device.to_string()],
            )
            .map_err(StoreError::from)?;
    }
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, _new: DeviceId) -> Result<()> {
    forget_devices(step, &[old])
}

pub fn forget_profiles(step: &mut Step, profiles: &[ProfileId]) -> Result<()> {
    if profiles.is_empty() {
        return Ok(());
    }
    let gone: BTreeSet<_> = profiles.iter().copied().collect();
    let all = load_all(step.tx())?;
    for mut detail in all {
        if detail
            .definition
            .envelope
            .profile
            .is_some_and(|p| gone.contains(&p))
        {
            detail.definition.envelope.profile = None;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::Drift);
            detail.definition.paused_error =
                Some("Pinned profile was removed. Choose a new profile to resume.".to_owned());
            detail.next_run_ms = None;
            detail.definition_rev = detail.definition_rev.saturating_add(1);
            detail.progress.updated_at_ms = step.now_ms();
            update_automation(step, &detail)?;
        }
    }
    Ok(())
}

pub fn fit_space_links(
    step: &mut Step,
    space: SpaceId,
    linked_projects: &BTreeSet<ProjectId>,
) -> Result<()> {
    let owned = load_by_owner(step.tx(), ThreadTarget::Space(space))?;
    for mut detail in owned {
        if let Some(target_project) = detail.definition.envelope.target_project
            && !linked_projects.contains(&target_project)
        {
            detail.definition.envelope.target_project = None;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::TargetRemoved);
            detail.definition.paused_error =
                Some("Target project was unlinked from this Space.".to_owned());
            detail.next_run_ms = None;
            detail.definition_rev = detail.definition_rev.saturating_add(1);
            detail.progress.updated_at_ms = step.now_ms();
            update_automation(step, &detail)?;
        }
    }
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<Vec<(ThreadId, Option<DeviceId>)>> {
    let before = step.index().state.clone();
    let settings = step.settings().clone();
    let spaces = step.index().spaces.clone();
    let removed_projects: BTreeSet<_> = before
        .projects
        .keys()
        .filter(|p| !settings.projects.contains_key(p))
        .copied()
        .collect();
    let removed_chats: BTreeSet<_> = before
        .chats
        .keys()
        .filter(|c| !settings.chats.contains_key(c))
        .copied()
        .collect();
    let removed_profiles: BTreeSet<_> = before
        .profiles
        .keys()
        .filter(|p| !settings.profiles.contains_key(p))
        .copied()
        .collect();
    let removed_devices: BTreeSet<_> = before
        .devices
        .keys()
        .filter(|d| !settings.devices.contains_key(d))
        .copied()
        .collect();
    if removed_projects.is_empty()
        && removed_chats.is_empty()
        && removed_profiles.is_empty()
        && removed_devices.is_empty()
        && spaces.is_empty()
    {
        return Ok(Vec::new());
    }
    let all = load_all(step.tx())?;
    let mut orphaned_threads = Vec::new();
    for mut detail in all {
        let owner_removed = match detail.owner {
            ThreadTarget::Project(p) => removed_projects.contains(&p),
            ThreadTarget::Chat(c) => removed_chats.contains(&c),
            ThreadTarget::Space(_) => false,
        };
        if owner_removed {
            orphaned_threads.extend(delete_automation(step, detail.id)?);
            continue;
        }
        let mut changed = false;
        if let Some(target_project) = detail.definition.envelope.target_project {
            let project_removed = removed_projects.contains(&target_project)
                || match detail.owner {
                    ThreadTarget::Space(s) => spaces
                        .get(&s)
                        .is_some_and(|sp| !sp.linked_projects.contains(&target_project)),
                    ThreadTarget::Project(p) => p != target_project,
                    ThreadTarget::Chat(_) => false,
                };
            if project_removed {
                detail.definition.envelope.target_project = None;
                detail.definition.enabled = false;
                detail.definition.paused_reason = Some(PausedReason::TargetRemoved);
                detail.definition.paused_error =
                    Some("Target project was removed or unlinked from this Space.".to_owned());
                detail.next_run_ms = None;
                changed = true;
            }
        }
        if let Some(profile) = detail.definition.envelope.profile
            && removed_profiles.contains(&profile)
        {
            detail.definition.envelope.profile = None;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::Drift);
            detail.definition.paused_error =
                Some("Pinned profile was removed. Choose a new profile to resume.".to_owned());
            detail.next_run_ms = None;
            changed = true;
        }
        if let Where::Computer { id } = detail.definition.envelope.on
            && removed_devices.contains(&id)
        {
            detail.definition.envelope.on = Where::Anywhere;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::Drift);
            detail.definition.paused_error =
                Some("Pinned device was removed. Choose a new device to resume.".to_owned());
            detail.next_run_ms = None;
            changed = true;
        }
        if changed {
            detail.definition_rev = detail.definition_rev.saturating_add(1);
            detail.progress.updated_at_ms = step.now_ms();
            update_automation(step, &detail)?;
        }
    }
    Ok(orphaned_threads)
}

pub fn thread_is_gone(step: &mut Step, thread: ThreadId) -> Result<()> {
    let run = run_by_thread(step.tx(), thread)?;
    step.tx()
        .execute(
            "UPDATE automation_runs SET thread_id = NULL WHERE thread_id = ?1",
            [thread.to_string()],
        )
        .map_err(StoreError::from)?;
    if let Some(run) = run {
        if let Some(mut finding) = step.index().automation_findings.get(&run.id).cloned() {
            finding.thread_id = None;
            step.show(News::AutomationFinding {
                run: finding.id,
                finding: Some(Box::new(finding)),
            });
        }
        if run.lifecycle != RunLifecycle::Finished
            && let Some(mut detail) = load_one(step.tx(), run.automation_id)?
        {
            let finished_at_ms = step.now_ms();
            let final_status = match run.status {
                RunStatus::Quiet | RunStatus::Reported => run.status,
                _ => RunStatus::Failed,
            };
            detail.active_run = None;
            detail.progress.last_finished_at_ms = Some(finished_at_ms);
            detail.progress.last_status = Some(final_status);
            detail.progress.updated_at_ms = finished_at_ms;
            if final_status.is_failure() {
                detail.progress.consecutive_failures =
                    detail.progress.consecutive_failures.saturating_add(1);
                if detail.progress.consecutive_failures
                    >= meh_link::api::automations::MAX_CONSECUTIVE_FAILURES
                    && detail.definition.enabled
                {
                    detail.definition.enabled = false;
                    detail.definition.paused_reason = Some(PausedReason::AutoFailed);
                    detail.definition.paused_error = Some(format!(
                        "Paused automatically after {} consecutive failures",
                        meh_link::api::automations::MAX_CONSECUTIVE_FAILURES
                    ));
                    detail.next_run_ms = None;
                }
            }
            plan_next_run(&mut detail, finished_at_ms);
            finish_run(
                step,
                run.id,
                final_status,
                run.summary,
                run.error.or_else(|| {
                    (final_status == RunStatus::Failed).then(|| "Run thread was deleted".to_owned())
                }),
                finished_at_ms,
                &detail,
            )?;
        }
    }
    Ok(())
}

pub fn prunable_quiet_runs(
    db: &Connection,
    keep_per_automation: usize,
) -> Stored<Vec<(AutomationRunId, Option<ThreadId>)>> {
    let automations = load_all(db)?;
    let mut out = Vec::new();
    for detail in automations {
        let mut stmt = db.prepare(
            "SELECT id, thread_id, status, lifecycle, reviewed_at_ms, promoted_at_ms
             FROM automation_runs
             WHERE automation_id = ?1
             ORDER BY id DESC",
        )?;
        let mut rows = stmt.query([detail.id.to_string()])?;
        let mut idx = 0usize;
        while let Some(row) = rows.next()? {
            idx += 1;
            if idx <= keep_per_automation {
                continue;
            }
            let Some(rid) = text_col(row, 0).and_then(|s| s.parse::<AutomationRunId>().ok()) else {
                continue;
            };
            let thread_id = opt_text_col(row, 1)
                .flatten()
                .and_then(|s| s.parse::<ThreadId>().ok());
            let status = text_col(row, 2).map(|s| RunStatus::from_db(&s));
            let lifecycle = text_col(row, 3).map(|s| RunLifecycle::from_db(&s));
            let reviewed = opt_u64_col(row, 4).flatten();
            let promoted = opt_u64_col(row, 5).flatten();
            let is_finished = lifecycle == Some(RunLifecycle::Finished);
            let is_unpromoted = promoted.is_none();
            let is_prunable_status = status == Some(RunStatus::Quiet)
                || status.is_some_and(|s| !s.is_finding())
                || reviewed.is_some();
            if is_finished && is_unpromoted && is_prunable_status {
                out.push((rid, thread_id));
            }
        }
    }
    Ok(out)
}

pub fn delete_pruned_run(step: &mut Step, run: AutomationRunId) -> Result<()> {
    let still_has_thread: Option<String> = step
        .tx()
        .query_row(
            "SELECT thread_id FROM automation_runs WHERE id = ?1",
            [run.to_string()],
            |row| row.get(0),
        )
        .optional()
        .map_err(StoreError::from)?
        .flatten();
    if let Some(tid) = still_has_thread.and_then(|s| s.parse::<ThreadId>().ok())
        && step.index().threads.contains_key(&tid)
    {
        return Ok(());
    }
    step.tx()
        .execute(
            "DELETE FROM automation_runs WHERE id = ?1",
            [run.to_string()],
        )
        .map_err(StoreError::from)?;
    Ok(())
}
