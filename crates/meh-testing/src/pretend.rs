use meh_proto::thread::Summary;
use serde::Serialize;

const FIELDS: [&str; 9] = [
    "running",
    "blocked",
    "paused_until_ms",
    "auto_resume",
    "tries_again",
    "cut_off",
    "failed",
    "due",
    "held",
];

pub trait Pretend {
    fn pretend(&mut self, field: &str, value: impl Serialize);
}

impl Pretend for Summary {
    #[track_caller]
    fn pretend(&mut self, field: &str, value: impl Serialize) {
        assert!(FIELDS.contains(&field), "{field} isn't one of {FIELDS:?}");
        let mut summary = serde_json::to_value(&*self).expect("a summary as JSON");
        summary[field] = serde_json::to_value(value).expect("a value as JSON");
        *self = serde_json::from_value(summary).expect("a summary");
    }
}
