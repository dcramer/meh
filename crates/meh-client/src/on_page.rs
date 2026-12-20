use meh_proto::{
    event::{BackgroundTask, PullRequest, Wait, WakeUp},
    id::ProfileId,
    thread::Summary,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Summary"))]
pub struct OnPage {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub pr: Option<PullRequest>,
    pub away_since_ms: Option<u64>,
    pub background: Vec<BackgroundTask>,
    pub waits: Vec<Wait>,
    pub wake_ups: Vec<WakeUp>,
}

impl OnPage {
    pub fn new(summary: &Summary, away_since_ms: Option<u64>) -> Self {
        Self {
            seq: summary.seq,
            title: summary.title.clone(),
            profile: summary.profile,
            pr: summary.pr.clone(),
            away_since_ms,
            background: summary.background.clone(),
            waits: summary.waits.clone(),
            wake_ups: summary.wake_ups.clone(),
        }
    }
}
