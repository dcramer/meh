mod store;

pub use store::{
    TABLES, active_run, delete_automation, delete_for_owner, delete_pruned_run, dismiss_findings,
    finish_run, fit, fit_space_links, forget_devices, forget_profiles, has_skip_run,
    insert_automation, insert_finished_skip_run, load_by_owner, load_one, load_runs,
    mark_run_promoted, mark_run_running, mark_run_stop_requested, prunable_quiet_runs,
    record_run_report, replace_device, reserve_run, run_by_id, thread_is_gone,
    unpromoted_threads_for_automation, unpromoted_threads_for_owner, update_automation,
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
