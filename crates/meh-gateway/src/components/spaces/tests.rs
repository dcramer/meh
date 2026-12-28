use super::*;
use crate::{Gateway, Keep, While, test_harness::Bench};
use meh_link::api::spaces::{MAX_SNAPSHOT_BYTES, SpaceMemorySnapshot};
use rusqlite::Connection;

pub fn owned_by(owner_device_id: DeviceId) -> SpaceSummary {
    SpaceSummary {
        thread_id: format!("{:026}", 700).parse().unwrap(),
        owner_device_id,
        name: "Launch".into(),
        group: None,
        icon: None,
        linked_projects: BTreeSet::new(),
        inputs_rev: 1,
        has_begun: false,
        unavailable: false,
        deleting: false,
    }
}

pub fn keep_space(gateway: &Gateway, space: SpaceId, its: &SpaceSummary) {
    let kept = gateway.with(|core| {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            put(step, space, its)?;
            store_brief(step, space, "Ship it")
        })
    });
    kept.unwrap();
}

fn snapshot(text: &str, observed_at_ms: u64) -> SpaceMemorySnapshot {
    SpaceMemorySnapshot {
        text: text.into(),
        content_hash: format!("hash of {text}"),
        oversized: false,
        observed_at_ms,
    }
}

struct Memories {
    bench: Bench,
    space: SpaceId,
    owner: DeviceId,
}

impl Memories {
    fn new() -> Self {
        let (bench, space) = (Bench::new(), SpaceId::made_at(1));
        let owner = bench.gateway.id();
        keep_space(&bench.gateway, space, &owned_by(owner));
        Self {
            bench,
            space,
            owner,
        }
    }

    fn takes(&self, from: DeviceId, its: SpaceMemorySnapshot) -> Result<()> {
        self.bench.gateway.with(|core| {
            core.save(While::ItMoves, Keep::ForSure, |step| {
                take_snapshot(step, from, self.space, its)
            })
        })
    }

    fn all(&self) -> Vec<(String, bool)> {
        let db = Connection::open(self.bench.database()).unwrap();
        let mut query = db
            .prepare("SELECT text, oversized FROM space_memory_snapshots ORDER BY seq")
            .unwrap();
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        rows.map(|row| row.unwrap()).collect()
    }

    fn texts(&self) -> Vec<String> {
        self.all().into_iter().map(|(text, _)| text).collect()
    }
}

#[test]
fn only_the_last_five_memories_stay_in_the_order_they_came() {
    let its = Memories::new();
    for number in 1..=7 {
        let clock_that_runs_back = 100 - number;
        let memory = snapshot(&number.to_string(), clock_that_runs_back);
        its.takes(its.owner, memory).unwrap();
    }
    assert_eq!(its.texts(), ["3", "4", "5", "6", "7"]);
    its.takes(its.owner, snapshot("7", 200)).unwrap();
    assert_eq!(its.texts().len(), 5, "it's the same as the last one");
    let latest = its
        .bench
        .gateway
        .with(|core| core.view().read(|db| latest_snapshot(db, its.space)));
    assert_eq!(latest.unwrap(), Some(snapshot("7", 93)));
}

#[test]
fn an_empty_memory_never_replaces_one_with_text() {
    let its = Memories::new();
    its.takes(its.owner, snapshot("", 1)).unwrap();
    assert_eq!(its.texts(), [""]);
    its.takes(its.owner, snapshot("Ship on Fridays", 2))
        .unwrap();
    for empty in ["", " \n"] {
        its.takes(its.owner, snapshot(empty, 3)).unwrap();
    }
    assert_eq!(its.texts(), ["", "Ship on Fridays"]);
}

#[test]
fn a_memory_that_is_too_large_is_cut_and_says_so() {
    let its = Memories::new();
    let large = "é".repeat(MAX_SNAPSHOT_BYTES);
    its.takes(its.owner, snapshot(&large, 1)).unwrap();
    let exact = "a".repeat(MAX_SNAPSHOT_BYTES);
    its.takes(its.owner, snapshot(&exact, 2)).unwrap();
    let all = its.all();
    assert!(all[0].1 && all[0].0.len() == MAX_SNAPSHOT_BYTES);
    assert!(large.starts_with(&all[0].0));
    assert_eq!(all[1], (exact, false));
}

#[test]
fn a_memory_comes_only_from_the_spaces_own_device() {
    let its = Memories::new();
    let other = DeviceId::made_at(9);
    let refused = its.takes(other, snapshot("Mine now", 1)).unwrap_err();
    assert_eq!(refused.to_string(), "that space is on another device");
    assert!(its.texts().is_empty());
}

#[test]
fn a_space_is_there_after_a_restart() {
    let its = Memories::new();
    let glyph = SpaceSummary {
        icon: Some(meh_link::api::spaces::SpaceIconOverride {
            glyph: Some("rocket".into()),
            ..Default::default()
        }),
        has_begun: true,
        unavailable: true,
        ..owned_by(its.owner)
    };
    keep_space(&its.bench.gateway, its.space, &glyph);
    let again = its.bench.opened_again();
    assert_eq!(again.index().spaces, BTreeMap::from([(its.space, glyph)]));
    assert_eq!(again.index().state.spaces[&its.space].name, "Launch");
}
