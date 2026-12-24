use meh_link::{
    api::{Index, threads},
    place,
};
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Held {
    Away {
        device: String,
    },
    Limit {
        device: String,
        most: u32,
        ahead: usize,
    },
    AgentOff {
        words: String,
        undone_with: Option<&'static str>,
    },
}

pub fn of(index: &Index, thread: ThreadId) -> Option<Held> {
    let listed = index.threads.get(&thread)?;
    let profile = listed.summary.profile;
    let is_archived = listed.summary.archived.is_some();
    if let Some(words) =
        place::why_off(index, Some(listed.worker), profile).filter(|_| !is_archived)
    {
        let off = index.state.whats_off(profile);
        let undone_with = off.map(|off| off.undone_with());
        return Some(Held::AgentOff { words, undone_with });
    }
    let held = listed.there.held?;
    let device = index.state.devices.get(&listed.worker)?.name.clone();
    Some(match held {
        threads::Held::Away => Held::Away { device },
        threads::Held::Limit { most, ahead } => Held::Limit {
            device,
            most,
            ahead,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile},
    };
    use meh_proto::profile::{Account, Harness};
    use meh_testing::Pretend as _;

    fn device() -> Device {
        Device {
            name: "linux-02".into(),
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
        }
    }

    #[test]
    fn a_held_thread_names_its_device() {
        let mut bench = Bench::new();
        bench.index.state.devices.insert(bench.worker, device());
        let thread = bench.thread("First", |summary| summary.pretend("due", true));
        let index = &mut bench.index;
        assert_eq!(of(index, thread), None);
        let mut shown = |held| {
            index.threads.get_mut(&thread).unwrap().there.held = Some(held);
            of(index, thread)
        };
        let device = || "linux-02".to_owned();
        let away = Held::Away { device: device() };
        assert_eq!(shown(threads::Held::Away), Some(away));
        let limit = Held::Limit {
            device: device(),
            most: 1,
            ahead: 2,
        };
        assert_eq!(
            shown(threads::Held::Limit { most: 1, ahead: 2 }),
            Some(limit)
        );
        let profile = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            account: Account::unknown_key(),
            group: None,
        };
        let its = bench.index.threads[&thread].summary.profile;
        bench.index.state.profiles.insert(its, profile);
        bench.turn_off(Harness::Codex);
        let off = Held::AgentOff {
            words: "Codex was removed".to_owned(),
            undone_with: Some("Add back"),
        };
        assert_eq!(of(&bench.index, thread), Some(off), "that's what to change");
    }
}
