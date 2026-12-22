use super::{HOUR_MS, store};
use crate::gateway::{Result, Step, shared::finished::Finished};
use meh_link::api::{
    News,
    notifications::{FinishedUpdate, Updated},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const JOINS_WITHIN_MS: u64 = HOUR_MS;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Logged {
    pub(super) is: FinishedUpdate,
    version: String,
}

fn about(what: &Updated) -> Option<String> {
    Some(match what {
        Updated::Meh => "update meh".to_owned(),
        Updated::Agent { agent } => format!("update agent {}", agent.slug()),
        Updated::Extension { extension } => format!("update extension {extension}"),
        Updated::Skills { repository } => format!("update skills {repository}"),
        Updated::Unknown => return None,
    })
}

fn log(step: &mut Step, its: &Finished) -> Result<()> {
    let Some(about) = about(&its.what) else {
        return Ok(());
    };
    let (now_ms, cleared_ms) = (step.now_ms(), step.index().notifications.cleared_ms);
    let last = store::last_logged(step.tx(), &about)?;
    let joins = last.filter(|last| {
        last.version == its.version
            && last.is.at_ms > cleared_ms
            && last.is.at_ms + JOINS_WITHIN_MS > now_ms
    });
    let mut logged = joins.unwrap_or_else(|| Logged {
        is: FinishedUpdate {
            id: format!("{about} {} {now_ms}", its.version),
            at_ms: now_ms,
            what: its.what.clone(),
            on: BTreeSet::new(),
        },
        version: its.version.clone(),
    });
    logged.is.at_ms = now_ms;
    logged.is.on.extend(its.on);
    store::log(step.tx(), &about, &logged)?;
    Ok(())
}

pub fn have_updated(step: &mut Step, finished: &[Finished]) -> Result<()> {
    finished.iter().try_for_each(|its| log(step, its))?;
    let at_ms = step.now_ms();
    step.show(News::UpdatesFinished { at_ms });
    Ok(())
}
