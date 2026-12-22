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
    pub is_about_to_start: bool,
    pub asks_nothing: bool,
    pub background: Vec<BackgroundTask>,
    pub waits: Vec<Wait>,
    pub wake_ups: Vec<WakeUp>,
}

impl OnPage {
    pub fn new(summary: &Summary, away_since_ms: Option<u64>, is_about_to_start: bool) -> Self {
        Self {
            seq: summary.seq,
            title: summary.title.clone(),
            profile: summary.profile,
            pr: summary.pr.clone(),
            away_since_ms,
            is_about_to_start,
            asks_nothing: !summary.asks_something() && summary.archived.is_none(),
            background: summary.background.clone(),
            waits: summary.waits.clone(),
            wake_ups: summary.wake_ups.clone(),
        }
    }
}
