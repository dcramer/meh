use crate::{
    Result, Step, StoreError,
    base::db::{Stored, json, parse},
};
use meh_automations::events::{add_events, has_happened};
use meh_link::api::automations::AutomationRun;
use meh_proto::{
    event::EventOutcome,
    id::{AutomationId, AutomationRunId},
};
use rusqlite::{Connection, OptionalExtension as _, params};

pub const TABLES: &str = "\
CREATE TABLE automation_events (
    automation TEXT NOT NULL,
    run TEXT NOT NULL,
    outcome TEXT NOT NULL,
    arrived_ms INTEGER NOT NULL,
    PRIMARY KEY (automation, run)
) STRICT, WITHOUT ROWID;";

const UNCLAIMED: &str = "";

#[derive(Clone, Debug, PartialEq)]
pub struct WaitingEvents {
    pub outcome: EventOutcome,
    pub arrived_ms: u64,
}

impl WaitingEvents {
    fn are_dropped(&self) -> bool {
        self.outcome == EventOutcome::default()
    }
}

fn read(db: &Connection, automation: AutomationId, run: &str) -> Stored<Option<WaitingEvents>> {
    let select = "SELECT outcome, arrived_ms FROM automation_events
                  WHERE automation = ?1 AND run = ?2";
    let found = db.query_row(select, [automation.to_string().as_str(), run], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    });
    let Some((outcome, arrived_ms)) = found.optional()? else {
        return Ok(None);
    };
    Ok(Some(WaitingEvents {
        outcome: parse(&outcome)?,
        arrived_ms: u64::try_from(arrived_ms).unwrap_or_default(),
    }))
}

fn add(
    step: &mut Step,
    automation: AutomationId,
    outcome: EventOutcome,
    arrived_ms: u64,
) -> Result<()> {
    let before = read(step.tx(), automation, UNCLAIMED)?;
    let mut all = before.unwrap_or(WaitingEvents {
        outcome: EventOutcome::default(),
        arrived_ms,
    });
    if !has_happened(&all.outcome) {
        all.arrived_ms = arrived_ms;
    }
    all.arrived_ms = all.arrived_ms.min(arrived_ms);
    add_events(&mut all.outcome, outcome);
    let save = "INSERT OR REPLACE INTO automation_events
                (automation, run, outcome, arrived_ms) VALUES (?1, ?2, ?3, ?4)";
    let (id, outcome) = (automation.to_string(), json(&all.outcome));
    step.tx()
        .execute(save, params![id, UNCLAIMED, outcome, all.arrived_ms as i64])
        .map_err(StoreError::from)?;
    Ok(())
}

fn forget(step: &mut Step, automation: AutomationId, run: &str) -> Result<()> {
    let delete = "DELETE FROM automation_events WHERE automation = ?1 AND run = ?2";
    step.tx()
        .execute(delete, [automation.to_string().as_str(), run])
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn waiting_events(db: &Connection, automation: AutomationId) -> Stored<Option<WaitingEvents>> {
    read(db, automation, UNCLAIMED)
}

pub fn events_of_run(db: &Connection, run: &AutomationRun) -> Stored<Option<WaitingEvents>> {
    read(db, run.automation_id, &run.id.to_string())
}

pub fn receive_events(
    step: &mut Step,
    automation: AutomationId,
    outcome: EventOutcome,
) -> Result<()> {
    let now_ms = step.now_ms();
    add(step, automation, outcome, now_ms)
}

pub fn claim_events(
    step: &mut Step,
    automation: AutomationId,
    run: AutomationRunId,
) -> Result<bool> {
    let claim = "UPDATE automation_events SET run = ?2 WHERE automation = ?1 AND run = ?3";
    let row = [
        automation.to_string(),
        run.to_string(),
        UNCLAIMED.to_owned(),
    ];
    let claimed = step.tx().execute(claim, row).map_err(StoreError::from)?;
    Ok(claimed > 0)
}

pub fn return_events(step: &mut Step, run: &AutomationRun) -> Result<()> {
    let claimed = events_of_run(step.tx(), run)?;
    let Some(claimed) = claimed.filter(|its| !its.are_dropped()) else {
        return Ok(());
    };
    forget_events_of_run(step, run)?;
    let since = waiting_events(step.tx(), run.automation_id)?;
    forget_waiting_events(step, run.automation_id)?;
    for its in [Some(claimed), since].into_iter().flatten() {
        add(step, run.automation_id, its.outcome, its.arrived_ms)?;
    }
    Ok(())
}

pub(super) fn may_have_lost_events(step: &mut Step, run: &AutomationRun) -> Result<()> {
    let claimed = events_of_run(step.tx(), run)?;
    let Some(claimed) = claimed.filter(|its| !its.are_dropped()) else {
        return Ok(());
    };
    let outcome = EventOutcome {
        missed_since_ms: Some(claimed.arrived_ms),
        ..EventOutcome::default()
    };
    add(step, run.automation_id, outcome, claimed.arrived_ms)
}

pub(super) fn forget_events_of_run(step: &mut Step, run: &AutomationRun) -> Result<()> {
    forget(step, run.automation_id, &run.id.to_string())
}

fn forget_waiting_events(step: &mut Step, automation: AutomationId) -> Result<()> {
    forget(step, automation, UNCLAIMED)
}

pub(super) fn forget_all_events(step: &mut Step, automation: AutomationId) -> Result<()> {
    let delete = "DELETE FROM automation_events WHERE automation = ?1";
    step.tx()
        .execute(delete, [automation.to_string()])
        .map_err(StoreError::from)?;
    Ok(())
}

pub(super) fn drop_events(step: &mut Step, automation: AutomationId) -> Result<()> {
    forget_waiting_events(step, automation)?;
    let drop = "UPDATE automation_events SET outcome = ?2 WHERE automation = ?1";
    let none = json(&EventOutcome::default());
    step.tx()
        .execute(drop, [automation.to_string(), none])
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn drop_events_of_all(step: &mut Step) -> Result<()> {
    let none = json(&EventOutcome::default());
    step.tx()
        .execute("DELETE FROM automation_events WHERE run = ?1", [UNCLAIMED])
        .map_err(StoreError::from)?;
    step.tx()
        .execute("UPDATE automation_events SET outcome = ?1", [none])
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn has_lost_its_events(db: &Connection, run: &AutomationRun) -> Stored<bool> {
    Ok(events_of_run(db, run)?.is_some_and(|its| its.are_dropped()))
}
