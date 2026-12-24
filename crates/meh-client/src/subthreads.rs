use crate::pull_request::Together;
use meh_link::api::{Index, Listed};
use meh_proto::{
    id::ThreadId,
    thread::{Needs, State},
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadNow"))]
pub struct Now {
    pub title: String,
    pub began_ms: u64,
    pub state: State,
    pub is_working: bool,
    pub is_away: bool,
    pub asks: Option<String>,
    pub device: Option<String>,
    pub pr: Option<Together>,
}

pub fn of(index: &Index, parent: ThreadId) -> BTreeMap<ThreadId, Now> {
    let Some(its) = index.threads.get(&parent) else {
        return BTreeMap::new();
    };
    let elsewhere = |listed: &Listed| {
        let device = index.state.devices.get(&listed.worker);
        let device = device.filter(|_| listed.worker != its.worker);
        device.map(|device| device.name.clone())
    };
    index
        .threads
        .iter()
        .filter(|(_, listed)| listed.summary.parent == Some(parent))
        .map(|(id, listed)| {
            let summary = &listed.summary;
            let now = Now {
                title: summary.title.clone(),
                began_ms: id.created_ms(),
                state: listed.status.is,
                is_working: listed.status.moves(),
                is_away: listed.status.is_away,
                asks: asks(listed),
                device: elsewhere(listed),
                pr: Together::of(summary),
            };
            (*id, now)
        })
        .collect()
}

pub(crate) fn asks(listed: &Listed) -> Option<String> {
    let summary = &listed.summary;
    match listed.status.needs? {
        Needs::Answer => summary.said.clone(),
        Needs::SignIn => summary.sign_in.clone(),
        Needs::Message => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::id::{DeviceId, QuestionId};
    use meh_testing::Pretend as _;
    use serde_json::json;

    #[test]
    fn a_subthread_says_what_it_asks_and_where_it_is_only_when_thats_elsewhere() {
        let mut bench = Bench::new();
        let mac = DeviceId::made_at(2);
        for (id, name) in [(bench.worker, "desk"), (mac, "mac-mini")] {
            let device = Device {
                name: name.into(),
                kind: DeviceKind::Computer,
                key: DeviceKey::generate().public(),
                gateway: None,
                tags: Default::default(),
                group: None,
                no_threads: false,
                most_turns: None,
                habitat: None,
                concerns: Default::default(),
                suspended: None,
                may: None,
            };
            bench.index.state.devices.insert(id, device);
        }
        let parent = bench.thread("Release", |_| {});
        let here = bench.thread("Linux", |summary| {
            summary.parent = Some(parent);
            summary.pretend("running", true);
            summary.said = Some("Looking.".into());
        });
        let there = bench.thread("macOS", |summary| {
            summary.parent = Some(parent);
            summary.question = Some(QuestionId::made_at(1));
            summary.said = Some("Which certificate?".into());
        });
        let signed_out = bench.thread("Windows", |summary| {
            summary.parent = Some(parent);
            summary.sign_in = Some("Sign in to Claude again".into());
        });
        let both = bench.thread("iOS", |summary| {
            summary.parent = Some(parent);
            summary.question = Some(QuestionId::made_at(2));
            summary.said = Some("Which phone?".into());
            summary.sign_in = Some("Sign in to Codex again".into());
        });
        let other = bench.thread("Another", |_| {});
        bench.index.threads.get_mut(&there).unwrap().worker = mac;

        let now = of(&bench.index, parent);
        assert_eq!(now.len(), 4);
        let told = |id| serde_json::to_value(&now[&id]).unwrap();
        assert_eq!(
            told(here),
            json!({"title": "Linux", "began_ms": here.created_ms(), "state": "working", "is_working": true, "is_away": false, "asks": null, "device": null, "pr": null})
        );
        assert_eq!(
            told(there),
            json!({"title": "macOS", "began_ms": there.created_ms(), "state": "needs_you", "is_working": false, "is_away": false, "asks": "Which certificate?", "device": "mac-mini", "pr": null})
        );
        assert_eq!(told(signed_out)["asks"], "Sign in to Claude again");
        assert_eq!(told(both)["asks"], "Sign in to Codex again");
        assert!(of(&bench.index, other).is_empty());
    }
}
