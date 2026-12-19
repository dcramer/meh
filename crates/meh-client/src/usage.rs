use crate::{
    cache::{Cache, Shelf, pack, unpack},
    link::{Asked, Link},
    project_name, words,
};
use meh_link::api::{Index, UsageReport, UsedTurn, for_worker};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const KEPT_DAYS: u64 = 31;
const KEPT_BYTES: u64 = 4 << 20;
const KEPT: &str = "usage";

pub struct Reports {
    shelf: Shelf,
    by_device: BTreeMap<DeviceId, UsageReport>,
    asked: BTreeSet<DeviceId>,
}

impl Reports {
    #[must_use]
    pub fn on_disk(cache: &Cache) -> Self {
        let shelf = cache.shelf(KEPT, KEPT_BYTES);
        let kept = shelf.get(KEPT).and_then(|kept| unpack(&kept));
        Self {
            shelf,
            by_device: kept.unwrap_or_default(),
            asked: BTreeSet::new(),
        }
    }

    pub fn ask(&mut self, index: &Index) -> Vec<DeviceId> {
        let online = index.workers.iter().filter(|(_, info)| info.online);
        let online = online.map(|(device, _)| *device);
        online.filter(|device| self.asked.insert(*device)).collect()
    }

    pub fn answered(&mut self, index: &Index, device: DeviceId, report: Option<UsageReport>) {
        let was_asked = self.asked.remove(&device);
        let Some(report) = report.filter(|_| was_asked) else {
            return;
        };
        self.by_device.insert(device, report);
        self.by_device
            .retain(|device, _| index.workers.contains_key(device));
        if let Some(packed) = pack(&self.by_device) {
            self.shelf.put(KEPT, packed);
        }
    }

    pub fn known<'a>(&'a self, index: &Index) -> Vec<&'a UsageReport> {
        let known = self.by_device.iter();
        let known = known.filter(|(device, _)| index.workers.contains_key(device));
        known.map(|(_, report)| report).collect()
    }

    pub fn has(&self, device: DeviceId) -> bool {
        self.by_device.contains_key(&device)
    }

    pub fn waits_for_a_first_answer(&self) -> bool {
        self.asked.iter().any(|device| !self.has(*device))
    }

    pub fn forget(&mut self) {
        self.by_device.clear();
        self.asked.clear();
    }
}

pub fn ask(link: &Link, device: DeviceId) -> Asked<UsageReport> {
    let since_ms = words::start_of_day(crate::now_ms()).saturating_sub(KEPT_DAYS * words::DAY_MS);
    let asked = link.ask_worker(device, for_worker::Usage { since_ms });
    link.ask(async move { Ok(by_day(asked.await?)) })
}

fn by_day(report: UsageReport) -> UsageReport {
    let mut days: BTreeMap<_, UsedTurn> = BTreeMap::new();
    for turn in report.turns {
        let day = words::start_of_day(turn.at_ms);
        days.entry((day, turn.thread, turn.profile))
            .and_modify(|day| day.usage.add(&turn.usage))
            .or_insert(turn);
    }
    UsageReport {
        turns: days.into_values().collect(),
        ..report
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Used {
    pub tokens: u64,
    pub billed: Option<String>,
    pub days: Vec<Day>,
    pub heaviest: Vec<Heavy>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub name: String,
    pub tokens: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heavy {
    pub thread: ThreadId,
    pub title: String,
    pub project: String,
    pub tokens: u64,
}

pub fn used<'a>(
    index: &Index,
    turns: impl IntoIterator<Item = &'a UsedTurn>,
    id: ProfileId,
    days: u64,
    now: u64,
) -> Used {
    const HEAVIEST: usize = 3;
    let mut by_thread: BTreeMap<ThreadId, (u64, String)> = BTreeMap::new();
    let mut by_day: BTreeMap<u64, u64> = BTreeMap::new();
    let noon = words::start_of_day(now) + words::DAY_MS / 2;
    for back in 0..days {
        by_day.insert(words::start_of_day(noon - back * words::DAY_MS), 0);
    }
    let (mut all, mut cost) = (0, None);
    for turn in turns.into_iter().filter(|turn| turn.profile == id) {
        let Some(day) = by_day.get_mut(&words::start_of_day(turn.at_ms)) else {
            continue;
        };
        let tokens = turn.usage.total();
        *day += tokens;
        all += tokens;
        if let Some(micros) = turn.usage.cost_micros {
            *cost.get_or_insert(0) += micros;
        }
        let project = || project_name(index, turn.project);
        let thread = by_thread.entry(turn.thread);
        thread.or_insert_with(|| (0, project())).0 += tokens;
    }
    let its = index.state.profiles.get(&id);
    let is_billed = its.is_some_and(|profile| profile.account.pays_per_use());
    let mut heaviest: Vec<_> = by_thread
        .into_iter()
        .filter_map(|(thread, (tokens, project))| {
            let title = index.threads.get(&thread)?.summary.title.clone();
            Some(Heavy {
                thread,
                title,
                project,
                tokens,
            })
        })
        .collect();
    heaviest.sort_by_key(|thread| Reverse(thread.tokens));
    heaviest.truncate(HEAVIEST);
    let named = |(day, tokens)| Day {
        name: words::local(day).strftime("%-d %b").to_string(),
        tokens,
    };
    Used {
        tokens: all,
        billed: cost.filter(|_| is_billed).map(words::dollars),
        days: by_day.into_iter().map(named).collect(),
        heaviest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::tests::Folder, sidebar::tests::Bench};
    use meh_link::shared::Profile;
    use meh_proto::{
        event::Usage,
        profile::{Account, Harness},
    };

    const NOW: u64 = 1_797_300_000_000;

    fn bench(account: Account) -> (Bench, ProfileId) {
        let mut bench = Bench::new();
        let id = ProfileId::made_at(1);
        let shared = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        bench.index.state.profiles.insert(id, shared);
        (bench, id)
    }

    fn turn(
        bench: &Bench,
        profile: ProfileId,
        thread: ThreadId,
        at_ms: u64,
        input: u64,
    ) -> UsedTurn {
        UsedTurn {
            at_ms,
            thread,
            project: bench.project,
            profile,
            usage: Usage {
                input,
                cost_micros: Some(1_000_000),
                ..Usage::default()
            },
        }
    }

    #[test]
    fn adds_up_only_its_own_turns() {
        let (mut bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let other = ProfileId::made_at(2);
        let (a, b) = (bench.thread("Small", |_| {}), bench.thread("Big", |_| {}));
        let turns = [
            turn(&bench, id, b, NOW, 500),
            turn(&bench, id, a, NOW - words::DAY_MS, 20),
            turn(&bench, id, b, NOW, 100),
            turn(&bench, other, a, NOW, 9_000),
            turn(&bench, id, a, NOW - 7 * words::DAY_MS, 70_000),
        ];
        let used = used(&bench.index, &turns, id, 7, NOW);
        assert_eq!((used.tokens, used.billed), (620, None));
        let heavy = used.heaviest.iter();
        let heavy: Vec<_> = heavy.map(|it| (it.title.as_str(), it.tokens)).collect();
        assert_eq!(heavy, [("Big", 600), ("Small", 20)]);
        assert_eq!(used.heaviest[0].project, "api-server");
        let days: Vec<_> = used.days.iter().map(|day| day.tokens).collect();
        assert_eq!(days, [0, 0, 0, 0, 0, 20, 600]);
    }

    #[test]
    fn a_threads_turns_become_one_a_day_and_add_up_the_same() {
        let (mut bench, id) = bench(Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        });
        let (a, b) = (bench.thread("Small", |_| {}), bench.thread("Big", |_| {}));
        let turns = vec![
            turn(&bench, id, a, NOW - words::DAY_MS, 20),
            turn(&bench, id, b, NOW, 500),
            turn(&bench, id, b, NOW, 100),
            turn(&bench, id, a, NOW, 3),
            turn(&bench, ProfileId::made_at(2), b, NOW, 9_000),
        ];
        let report = UsageReport {
            turns: turns.clone(),
            ..UsageReport::default()
        };
        let days = by_day(report).turns;
        assert_eq!(days.len(), 4);
        let used = |turns: &[UsedTurn]| used(&bench.index, turns, id, 7, NOW);
        assert_eq!(used(&days), used(&turns));
    }

    #[test]
    fn what_devices_said_is_there_after_a_restart_until_its_forgotten() {
        let folder = Folder::new();
        let cache = folder.cache();
        let (mut bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let thread = bench.thread("One", |_| {});
        let device = *bench.index.workers.keys().next().unwrap();
        bench.index.workers.get_mut(&device).unwrap().online = true;
        let report = UsageReport {
            turns: vec![turn(&bench, id, thread, NOW, 5)],
            ..UsageReport::default()
        };

        let mut reports = Reports::on_disk(&cache);
        assert!(reports.ask(&bench.index).contains(&device));
        assert_eq!(reports.ask(&bench.index), [], "it's asked once at a time");
        assert!(reports.waits_for_a_first_answer());
        reports.answered(&bench.index, device, Some(report.clone()));
        cache.flush();

        let mut again = Reports::on_disk(&cache);
        assert_eq!(again.known(&bench.index), [&report]);
        assert!(again.ask(&bench.index).contains(&device));
        again.answered(&bench.index, device, None);
        assert_eq!(again.known(&bench.index), [&report], "it couldn't be asked");
        bench.index.workers.get_mut(&device).unwrap().online = false;
        assert_eq!(again.known(&bench.index), [&report], "it went offline");
        bench.index.workers.get_mut(&device).unwrap().online = true;

        assert!(again.ask(&bench.index).contains(&device));
        again.forget();
        cache.clear();
        again.answered(&bench.index, device, Some(report));
        cache.flush();
        assert_eq!(again.known(&bench.index), [] as [&UsageReport; 0]);
        assert_eq!(Reports::on_disk(&cache).known(&bench.index).len(), 0);
    }

    #[test]
    fn a_device_that_was_removed_isnt_counted() {
        let folder = Folder::new();
        let (mut bench, _) = bench(Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        });
        let device = *bench.index.workers.keys().next().unwrap();
        bench.index.workers.get_mut(&device).unwrap().online = true;
        let mut reports = Reports::on_disk(&folder.cache());
        reports.ask(&bench.index);
        reports.answered(&bench.index, device, Some(UsageReport::default()));
        assert_eq!(reports.known(&bench.index).len(), 1);
        bench.index.workers.remove(&device);
        assert_eq!(reports.known(&bench.index).len(), 0);
    }

    #[test]
    fn money_shows_only_where_its_billed() {
        let (mut bench, id) = bench(Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        });
        let thread = bench.thread("One", |_| {});
        let turns = [
            turn(&bench, id, thread, NOW, 1),
            turn(&bench, id, thread, NOW, 1),
        ];
        let used = used(&bench.index, &turns, id, 7, NOW);
        assert_eq!(used.billed.as_deref(), Some("$2.00"));
    }
}
