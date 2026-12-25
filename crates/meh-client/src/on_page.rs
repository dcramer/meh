use meh_proto::{
    event::{BackgroundTask, PullRequest, Wait, WakeUp},
    goal::Goal,
    id::{MessageId, ProfileId},
    thread::Summary,
};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OutOfReach {
    pub says: String,
    pub since_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Goal"))]
pub struct GoalOnPage {
    pub id: MessageId,
    pub text: String,
    pub since_ms: u64,
    pub turns: u32,
    pub stuck: Option<String>,
}

impl From<&Goal> for GoalOnPage {
    fn from(goal: &Goal) -> Self {
        Self {
            id: goal.id,
            text: goal.text.clone(),
            since_ms: goal.since_ms,
            turns: goal.turns,
            stuck: goal.stuck.as_ref().map(|stuck| stuck.words().to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Summary"))]
pub struct OnPage {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub pr: Option<PullRequest>,
    pub away_since_ms: Option<u64>,
    pub cut_off: Option<OutOfReach>,
    pub is_about_to_start: bool,
    pub asks_nothing: bool,
    pub has_expired: bool,
    pub goal: Option<GoalOnPage>,
    pub background: Vec<BackgroundTask>,
    pub waits: Vec<Wait>,
    pub wake_ups: Vec<WakeUp>,
}

impl OnPage {
    pub fn new(
        summary: &Summary,
        away_since_ms: Option<u64>,
        cut_off: Option<&OutOfReach>,
        is_about_to_start: bool,
    ) -> Self {
        Self {
            seq: summary.seq,
            title: summary.title.clone(),
            profile: summary.profile,
            pr: summary.pr.clone(),
            away_since_ms,
            cut_off: cut_off.cloned(),
            is_about_to_start,
            asks_nothing: !summary.asks_something() && summary.archived.is_none(),
            has_expired: summary.has_expired(),
            goal: summary.goal.as_ref().map(GoalOnPage::from),
            background: summary.background.clone(),
            waits: summary.waits.clone(),
            wake_ups: summary.wake_ups.clone(),
        }
    }
}
