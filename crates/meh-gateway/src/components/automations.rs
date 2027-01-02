mod store;
mod waiting_events;

pub use store::{
    TABLES, active_run, count_runs_anew, delete_automation, delete_for_owner, delete_pruned_run,
    dismiss_findings, finish_run, fit, fit_space_links, forget_devices, forget_profiles,
    has_skip_run, insert_automation, insert_finished_skip_run, load_by_owner, load_one, load_runs,
    mark_run_promoted, mark_run_running, mark_run_stop_requested, pause_with_drift, plan_next_run,
    prunable_quiet_runs, record_run_report, replace_device, reserve_run, run_by_id, runs_since,
    thread_is_gone, unpromoted_threads_for_automation, unpromoted_threads_for_owner,
    update_automation,
};

pub use waiting_events::{
    TABLES as EVENT_TABLES, claim_events, drop_events_of_all, events_of_run, has_lost_its_events,
    receive_events, return_events, waiting_events,
};

use crate::{Result, View};
use meh_link::api::{News, automations::MAX_FINDINGS_IN_INDEX};

#[derive(Default)]
pub struct State {}

impl State {
    pub fn load() -> Self {
        Self {}
    }
}

pub fn show(view: &mut View) -> Result<()> {
    let all = view.read(store::load_all)?;
    for detail in all {
        let summary = store::summary_of(&detail);
        view.show(News::Automation {
            automation: detail.id,
            summary: Some(Box::new(summary)),
        });
    }
    let findings = view.read(|db| store::load_unreviewed_findings(db, MAX_FINDINGS_IN_INDEX))?;
    for finding in findings {
        view.show(News::AutomationFinding {
            run: finding.id,
            finding: Some(Box::new(finding)),
        });
    }
    Ok(())
}
