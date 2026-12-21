mod time;

pub use time::{Slice, Time, Waited};

use crate::{
    cache::{Cache, Shelf, pack, unpack},
    project_name, words,
};
use meh_link::api::{
    Index,
    usage::{self, GetUsage, Periods, UsageKept},
};
use meh_proto::{
    event::Usage,
    id::{DeviceId, ProfileId, ThreadId},
};
use std::{cmp::Reverse, collections::BTreeMap};

pub const DAYS_SHOWN: u64 = 14;
const DAYS_KEPT: u64 = 31;
const MOST_NAMED: usize = 3;
pub(crate) const KEPT_BYTES: u64 = 4 << 20;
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

pub fn each_day_kept(now: u64) -> GetUsage {
    let since = Periods::starting(days(now, DAYS_KEPT));
    let since = since.expect("the days kept are in order, and not too many");
    GetUsage { since }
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

fn is_billed(index: &Index, id: ProfileId) -> bool {
    let profile = index.state.profiles.get(&id);
    profile.is_some_and(|profile| profile.account.pays_per_use())
}

fn dollars<'a>(used: impl IntoIterator<Item = &'a Usage>) -> Option<String> {
    let costs = used.into_iter().filter_map(|used| used.cost_micros);
    let micros: u64 = costs.sum();
    (micros > 0).then(|| words::dollars(micros))
}

fn billed<'a>(
    index: &Index,
    id: ProfileId,
    used: impl IntoIterator<Item = &'a usage::Used>,
) -> Option<String> {
    let used = used.into_iter().map(|used| &used.usage);
    is_billed(index, id).then(|| dollars(used))?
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

pub fn used(index: &Index, kept: &UsageKept, id: ProfileId, most: u64, now: u64) -> Used {
    const HEAVIEST: usize = 3;
    let mut by_thread: BTreeMap<ThreadId, (u64, String)> = BTreeMap::new();
    let days = days(now, most).into_iter();
    let mut by_day: BTreeMap<u64, u64> = days.map(|day| (day, 0)).collect();
    let (mut all, mut counted) = (0, vec![]);
    for its in kept.used.iter().filter(|its| its.profile == id) {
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
            let listed = index.threads.get(&thread);
            let title = listed.map(|listed| &listed.summary.title);
            let title = title.or_else(|| kept.titles.get(&thread))?.clone();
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

#[derive(Clone, Debug, PartialEq)]
pub struct OfThread {
    pub time: Option<Time>,
    pub tokens: Option<String>,
    pub billed: Option<String>,
    pub turns: Vec<u64>,
    pub below: Vec<OneBelow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OneBelow {
    pub thread: Option<ThreadId>,
    pub title: String,
    pub tokens: u64,
}

pub fn of_thread(index: &Index, kept: &usage::ThreadUsed, now: u64) -> Option<OfThread> {
    const NAMED: usize = 5;
    let turns: Vec<_> = kept.turns.iter().map(Usage::total).collect();
    let count = kept.below.len() as u64;
    let in_below = kept.below.iter().map(|it| it.usage.total()).sum::<u64>();
    let tokens = turns.iter().sum::<u64>() + in_below;
    let time = time::of_time(&kept.time, now);
    if tokens == 0 && time.is_none() {
        return None;
    }
    let mut named: Vec<_> = kept
        .below
        .iter()
        .filter_map(|it| {
            Some(OneBelow {
                thread: Some(it.thread),
                title: it.title.clone()?,
                tokens: it.usage.total(),
            })
        })
        .collect();
    named.sort_by_key(|it| Reverse(it.tokens));
    let is_only_one_left = named.len() == NAMED + 1 && named.len() == kept.below.len();
    named.truncate(if is_only_one_left { NAMED + 1 } else { NAMED });
    let others = count - named.len() as u64;
    let shown: u64 = named.iter().map(|it| it.tokens).sum();
    let rest = (others > 0).then(|| OneBelow {
        thread: None,
        title: words::count(others, "other"),
        tokens: in_below - shown,
    });
    Some(OfThread {
        time,
        tokens: (tokens > 0).then(|| match count {
            0 => format!(
                "{} tokens in {}",
                words::tokens(tokens),
                words::count(turns.len() as u64, "turn")
            ),
            _ => format!(
                "{} tokens, {} in {}",
                words::tokens(tokens),
                words::tokens(in_below),
                words::count(count, "subthread")
            ),
        }),
        billed: billed_in_all(index, &kept.by_profile),
        turns,
        below: named.into_iter().chain(rest).collect(),
    })
}

fn billed_in_all(index: &Index, by_profile: &BTreeMap<ProfileId, Usage>) -> Option<String> {
    let its = by_profile.iter().filter(|(id, _)| is_billed(index, **id));
    dollars(its.map(|(_, usage)| usage)).map(|dollars| format!("{dollars} billed"))
}

pub fn uncounted(index: &Index, kept: &UsageKept, id: ProfileId) -> Vec<DeviceId> {
    let workers = index.workers.iter();
    let its = workers.filter(|(_, info)| info.agents.profiles.contains(&id));
    let uncounted = its.filter(|(worker, _)| !kept.devices.contains(worker));
    uncounted.map(|(worker, _)| *worker).collect()
}

pub fn without(devices: &[String]) -> Option<String> {
    (!devices.is_empty()).then(|| words::some(devices, MOST_NAMED))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::tests::Folder, sidebar::tests::Bench};
    use meh_link::shared::Profile;
    use meh_proto::profile::{Account, Harness};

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

    fn whole(used: &[usage::Used]) -> UsageKept {
        UsageKept {
            used: used.to_vec(),
            ..UsageKept::default()
        }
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
        let used = used(&bench.index, &whole(&kept), id, 7, NOW);
        assert_eq!((used.tokens, used.billed), (620, None));
        let heavy = used.heaviest.iter();
        let heavy: Vec<_> = heavy.map(|it| (it.title.as_str(), it.tokens)).collect();
        assert_eq!(heavy, [("Big", 600), ("Small", 20)]);
        assert_eq!(used.heaviest[0].project, "api-server");
        let days: Vec<_> = used.days.iter().map(|day| day.tokens).collect();
        assert_eq!(days, [0, 0, 0, 0, 0, 20, 600]);
    }

    fn tokens(input: u64) -> Usage {
        Usage {
            input,
            cost_micros: Some(input * 10_000),
            ..Usage::default()
        }
    }

    fn below(at: u64, title: Option<&str>, input: u64) -> usage::Below {
        usage::Below {
            thread: ThreadId::made_at(at),
            title: title.map(str::to_owned),
            usage: tokens(input),
        }
    }

    #[test]
    fn a_thread_counts_its_subthreads_and_names_the_heaviest() {
        let bench = Bench::new();
        let mut kept = usage::ThreadUsed {
            turns: vec![tokens(10), tokens(30)],
            ..usage::ThreadUsed::default()
        };
        let used = |kept: &_| of_thread(&bench.index, kept, NOW).unwrap();
        let alone = used(&kept);
        assert_eq!(alone.tokens.as_deref(), Some("40 tokens in 2 turns"));
        assert_eq!((alone.turns, alone.below), (vec![10, 30], vec![]));

        kept.below = (1..=6).map(|at| below(at, Some("It"), at)).collect();
        assert_eq!(
            used(&kept).below.len(),
            6,
            "one more is as short as its name"
        );

        kept.below.push(below(7, None, 100));
        let all = used(&kept);
        assert_eq!(
            all.tokens.as_deref(),
            Some("161 tokens, 121 in 7 subthreads")
        );
        let rows = all.below.iter().map(|it| (it.title.as_str(), it.tokens));
        let expected = [
            ("It", 6),
            ("It", 5),
            ("It", 4),
            ("It", 3),
            ("It", 2),
            ("2 others", 101),
        ];
        assert_eq!(rows.collect::<Vec<_>>(), expected);
        assert_eq!(
            of_thread(&bench.index, &usage::ThreadUsed::default(), NOW),
            None
        );
    }

    #[test]
    fn only_a_few_of_the_devices_it_doesnt_count_are_named() {
        let devices: Vec<_> = (1..=30).map(|at| format!("rack-{at}")).collect();
        let says = |many: usize| without(&devices[..many]);
        assert_eq!(says(0), None);
        assert_eq!(says(1).as_deref(), Some("rack-1"));
        assert_eq!(says(3).as_deref(), Some("rack-1, rack-2 and rack-3"));
        assert_eq!(says(4).as_deref(), Some("rack-1, rack-2 and 2 more"));
        assert_eq!(says(30).as_deref(), Some("rack-1, rack-2 and 28 more"));
    }

    #[test]
    fn a_threads_money_shows_only_where_its_billed() {
        let key = Account::ApiKey {
            organization: None,
            ends: "7Q2f".into(),
        };
        let plan = Account::Subscription {
            email: None,
            plan: None,
        };
        let (mut bench, id) = bench(key);
        let other = ProfileId::made_at(2);
        let shared = Profile {
            account: plan,
            ..bench.index.state.profiles[&id].clone()
        };
        bench.index.state.profiles.insert(other, shared);
        let says = |all: &[(ProfileId, u64)]| {
            let all = all.iter().map(|(id, input)| (*id, tokens(*input)));
            billed_in_all(&bench.index, &all.collect())
        };
        assert_eq!(says(&[(id, 150)]).as_deref(), Some("$1.50 billed"));
        assert_eq!(says(&[(other, 200)]), None);
        let both = says(&[(id, 150), (other, 200)]);
        assert_eq!(both.as_deref(), Some("$1.50 billed"));
        assert_eq!(says(&[(ProfileId::made_at(3), 9)]), None, "nobody knows");
    }

    #[test]
    fn a_deleted_threads_tokens_still_count() {
        let (bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let kept = [on_a_day(&bench, id, ThreadId::made_at(9), NOW, 5)];
        let used = used(&bench.index, &whole(&kept), id, 7, NOW);
        assert_eq!((used.tokens, used.heaviest), (5, vec![]));
    }

    #[test]
    fn a_thread_thats_not_on_the_list_comes_with_its_title() {
        let (bench, id) = bench(Account::Subscription {
            email: None,
            plan: None,
        });
        let old = ThreadId::made_at(9);
        let kept = UsageKept {
            used: vec![on_a_day(&bench, id, old, NOW, 5)],
            titles: [(old, "Fix the login".into())].into(),
            ..UsageKept::default()
        };
        let used = used(&bench.index, &kept, id, 7, NOW);
        let heavy = used.heaviest.iter();
        let heavy: Vec<_> = heavy.map(|it| (it.thread, it.title.as_str())).collect();
        assert_eq!(heavy, [(old, "Fix the login")]);
        assert_eq!(used.heaviest[0].project, "api-server");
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
        let used = used(&bench.index, &whole(&kept), id, 7, NOW);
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
        let kept = each_day_kept(NOW);
        let days = kept.since.starts();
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
