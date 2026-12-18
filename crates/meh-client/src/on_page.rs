use meh_proto::{
    event::PullRequest,
    id::ProfileId,
    thread::{Now, Summary},
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Summary"))]
pub struct OnPage {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub now: Now,
    pub waiting_since_ms: Option<u64>,
    pub background: usize,
    pub pr: Option<PullRequest>,
}

impl From<&Summary> for OnPage {
    fn from(summary: &Summary) -> Self {
        Self {
            seq: summary.seq,
            title: summary.title.clone(),
            profile: summary.profile,
            now: summary.now(),
            waiting_since_ms: summary.waiting_since_ms,
            background: summary.background.len(),
            pr: summary.pr.clone(),
        }
    }
}
