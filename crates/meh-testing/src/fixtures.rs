use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    id::ProfileId,
    thread::Summary,
};
use serde::Serialize;

const FIELDS: [&str; 8] = [
    "running",
    "blocked",
    "paused_until_ms",
    "auto_resume",
    "tries_again",
    "cut_off",
    "failed",
    "due",
];

pub fn created_event(title: &str, profile: ProfileId) -> EventKind {
    EventKind::Created {
        title: title.into(),
        profile,
        choice: ModelChoice {
            model: "opus".into(),
            effort: None,
        },
        parent: None,
        is_sandboxed: false,
    }
}

pub fn thread_summary(title: &str, profile: ProfileId, at_ms: u64) -> Summary {
    let kind = created_event(title, profile);
    Summary::start(&Event {
        seq: 1,
        at_ms,
        kind,
    })
    .expect("a thread that has begun")
}

pub trait PatchSummary {
    fn patch(&mut self, field: &str, value: impl Serialize);
}

impl PatchSummary for Summary {
    #[track_caller]
    fn patch(&mut self, field: &str, value: impl Serialize) {
        assert!(FIELDS.contains(&field), "{field} isn't one of {FIELDS:?}");
        let mut summary = serde_json::to_value(&*self).expect("a summary as JSON");
        summary[field] = serde_json::to_value(value).expect("a value as JSON");
        *self = serde_json::from_value(summary).expect("a summary");
    }
}
