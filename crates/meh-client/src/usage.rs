use crate::{project_name, words};
use meh_link::api::{Index, UsedTurn};
use meh_proto::{
    event::Usage,
    id::{ProfileId, ThreadId},
    profile::Account,
};
use std::{cmp::Reverse, collections::BTreeMap};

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

pub fn total(usage: &Usage) -> u64 {
    usage.input + usage.output + usage.cache_read + usage.cache_write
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
        let tokens = total(&turn.usage);
        all += tokens;
        if let Some(micros) = turn.usage.cost_micros {
            *cost.get_or_insert(0) += micros;
        }
        let project = || project_name(index, turn.project);
        let thread = by_thread.entry(turn.thread);
        thread.or_insert_with(|| (0, project())).0 += tokens;
        if let Some(day) = by_day.get_mut(&words::start_of_day(turn.at_ms)) {
            *day += tokens;
        }
    }
    let is_billed = index.state.profiles.get(&id).is_some_and(|profile| {
        matches!(
            profile.account,
            Account::ApiKey { .. } | Account::AgentPlatform { .. }
        )
    });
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
    use crate::sidebar::tests::Bench;
    use meh_link::shared::Profile;
    use meh_proto::profile::Harness;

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
