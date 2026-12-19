use crate::{
    cache::{Cache, Shelf, pack, unpack},
    project_name, words,
};
use meh_link::api::{
    Index,
    usage::{self, UsageKept},
};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};
use std::{cmp::Reverse, collections::BTreeMap};

pub const DAYS_SHOWN: u64 = 14;
const DAYS_KEPT: u64 = 31;
const KEPT_BYTES: u64 = 4 << 20;
const KEPT: &str = "usage";

#[derive(Default)]
pub struct Statistics {
    shelf: Option<Shelf>,
    known: Option<UsageKept>,
    problem: Option<String>,
    asked: Option<Asked>,
    asks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked(u64);

impl Statistics {
    #[must_use]
    pub fn on_disk(cache: &Cache) -> Self {
        let shelf = cache.shelf(KEPT, KEPT_BYTES);
        let known = shelf.get(KEPT).and_then(|kept| unpack(&kept));
        Self {
            shelf: Some(shelf),
            known,
            ..Self::default()
        }
    }

    pub fn ask(&mut self) -> Option<Asked> {
        if self.is_asked() {
            return None;
        }
        self.asks += 1;
        self.asked = Some(Asked(self.asks));
        self.asked
    }

    pub fn answered(&mut self, asked: Asked, answer: Result<UsageKept, String>) {
        if self.asked != Some(asked) {
            return;
        }
        self.asked = None;
        match answer {
            Ok(known) => {
                if let Some(shelf) = &self.shelf
                    && let Some(packed) = pack(&known)
                {
                    shelf.put(KEPT, packed);
                }
                (self.known, self.problem) = (Some(known), None);
            }
            Err(why) => self.problem = Some(why),
        }
    }

    pub fn known(&self) -> Option<&UsageKept> {
        self.known.as_ref()
    }

    pub fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn forget(&mut self) {
        (self.known, self.problem, self.asked) = (None, None, None);
    }
}

pub(crate) fn days_kept(now: u64) -> Vec<u64> {
    days(now, DAYS_KEPT)
}

fn days(now: u64, most: u64) -> Vec<u64> {
    let noon = words::start_of_day(now) + words::DAY_MS / 2;
    let back = (0..most).rev();
    back.map(|back| words::start_of_day(noon - back * words::DAY_MS))
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Used {
    pub tokens: u64,
    pub billed: Option<String>,
    pub days: Vec<Day>,
    pub heaviest: Vec<Heavy>,
}

fn billed<'a>(
    index: &Index,
    id: ProfileId,
    used: impl IntoIterator<Item = &'a usage::Used>,
) -> Option<String> {
    let profile = index.state.profiles.get(&id)?;
    let costs = used.into_iter().filter_map(|used| used.usage.cost_micros);
    let micros: u64 = costs.sum();
    (profile.account.pays_per_use() && micros > 0).then(|| words::dollars(micros))
}

pub fn spent(index: &Index, kept: &[usage::Used], id: ProfileId, now: u64) -> Option<String> {
    let month = |at_ms| words::local(at_ms).strftime("%Y-%m").to_string();
    let its = kept.iter().filter(|used| used.profile == id);
    let its = its.filter(|used| month(used.since_ms) == month(now));
    billed(index, id, its).map(|dollars| format!("{dollars} this month"))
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

pub fn used(index: &Index, kept: &[usage::Used], id: ProfileId, most: u64, now: u64) -> Used {
    const HEAVIEST: usize = 3;
    let mut by_thread: BTreeMap<ThreadId, (u64, String)> = BTreeMap::new();
    let days = days(now, most).into_iter();
    let mut by_day: BTreeMap<u64, u64> = days.map(|day| (day, 0)).collect();
    let (mut all, mut counted) = (0, vec![]);
    for its in kept.iter().filter(|its| its.profile == id) {
        let Some(day) = by_day.get_mut(&words::start_of_day(its.since_ms)) else {
            continue;
        };
        let tokens = its.usage.total();
        *day += tokens;
        all += tokens;
        counted.push(its);
        let project = || project_name(index, its.project);
        let thread = by_thread.entry(its.thread);
        thread.or_insert_with(|| (0, project())).0 += tokens;
    }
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
        billed: billed(index, id, counted),
        days: by_day.into_iter().map(named).collect(),
        heaviest,
    }
}

pub fn uncounted(index: &Index, kept: &UsageKept, id: ProfileId) -> Vec<DeviceId> {
    let workers = index.workers.iter();
    let its = workers.filter(|(_, info)| info.profiles.contains(&id));
    let uncounted = its.filter(|(worker, _)| !kept.devices.contains(worker));
    uncounted.map(|(worker, _)| *worker).collect()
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

    fn on_a_day(
        bench: &Bench,
        profile: ProfileId,
        thread: ThreadId,
        at_ms: u64,
        input: u64,
    ) -> usage::Used {
        usage::Used {
            since_ms: words::start_of_day(at_ms),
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
    fn adds_up_only_its_own_and_only_these_days() {
        let (mut bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let other = ProfileId::made_at(2);
        let (a, b) = (bench.thread("Small", |_| {}), bench.thread("Big", |_| {}));
        let kept = [
            on_a_day(&bench, id, b, NOW, 500),
            on_a_day(&bench, id, a, NOW - words::DAY_MS, 20),
            on_a_day(&bench, id, b, NOW, 100),
            on_a_day(&bench, other, a, NOW, 9_000),
            on_a_day(&bench, id, a, NOW - 7 * words::DAY_MS, 70_000),
        ];
        let used = used(&bench.index, &kept, id, 7, NOW);
        assert_eq!((used.tokens, used.billed), (620, None));
        let heavy = used.heaviest.iter();
        let heavy: Vec<_> = heavy.map(|it| (it.title.as_str(), it.tokens)).collect();
        assert_eq!(heavy, [("Big", 600), ("Small", 20)]);
        assert_eq!(used.heaviest[0].project, "api-server");
        let days: Vec<_> = used.days.iter().map(|day| day.tokens).collect();
        assert_eq!(days, [0, 0, 0, 0, 0, 20, 600]);
    }

    #[test]
    fn a_deleted_threads_tokens_still_count() {
        let (bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let kept = [on_a_day(&bench, id, ThreadId::made_at(9), NOW, 5)];
        let used = used(&bench.index, &kept, id, 7, NOW);
        assert_eq!((used.tokens, used.heaviest), (5, vec![]));
    }

    #[test]
    fn money_shows_only_where_its_billed() {
        let (mut bench, id) = bench(Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        });
        let thread = bench.thread("One", |_| {});
        let kept = [
            on_a_day(&bench, id, thread, NOW, 1),
            on_a_day(&bench, id, thread, NOW, 1),
        ];
        let used = used(&bench.index, &kept, id, 7, NOW);
        assert_eq!(used.billed.as_deref(), Some("$2.00"));
    }

    #[test]
    fn what_was_spent_is_this_months_and_only_where_its_billed() {
        let spent_by = |account| {
            let (mut bench, id) = bench(account);
            let thread = bench.thread("One", |_| {});
            let kept = [
                on_a_day(&bench, id, thread, NOW, 1),
                on_a_day(&bench, id, thread, NOW - words::DAY_MS, 1),
                on_a_day(&bench, id, thread, NOW - 31 * words::DAY_MS, 1),
                on_a_day(&bench, ProfileId::made_at(2), thread, NOW, 1),
            ];
            spent(&bench.index, &kept, id, NOW)
        };
        let key = Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        };
        assert_eq!(spent_by(key).as_deref(), Some("$2.00 this month"));
        let plan = Account::Subscription {
            email: None,
            plan: None,
        };
        assert_eq!(spent_by(plan), None);
    }

    #[test]
    fn every_day_is_there_once_and_in_order() {
        let days = days_kept(NOW);
        assert_eq!(days.len() as u64, DAYS_KEPT);
        assert!(days.is_sorted_by(|one, next| one < next));
        assert_eq!(days.last(), Some(&words::start_of_day(NOW)));
    }

    #[test]
    fn what_the_gateway_said_is_there_after_a_restart_until_its_forgotten() {
        let folder = Folder::new();
        let cache = folder.cache();
        let (mut bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let thread = bench.thread("One", |_| {});
        let kept = UsageKept {
            used: vec![on_a_day(&bench, id, thread, NOW, 5)],
            ..UsageKept::default()
        };

        let mut statistics = Statistics::on_disk(&cache);
        let asked = statistics.ask().unwrap();
        assert_eq!(statistics.ask(), None, "once at a time");
        statistics.answered(asked, Ok(kept.clone()));
        cache.flush();

        let mut again = Statistics::on_disk(&cache);
        assert_eq!(again.known(), Some(&kept));
        let asked = again.ask().unwrap();
        again.answered(asked, Err("it's away".into()));
        assert_eq!(again.known(), Some(&kept));
        assert_eq!(again.problem(), Some("it's away"));

        let before = again.ask().unwrap();
        again.forget();
        cache.clear();
        again.ask().unwrap();
        again.answered(before, Ok(kept));
        cache.flush();
        assert_eq!(again.known(), None, "that was another gateway's");
        assert_eq!(Statistics::on_disk(&cache).known(), None);
    }
}
