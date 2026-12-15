//! Adds up what every computer reported, for the Usage page (US3).

use crate::{project_name, words};
use meh_link::api::{Index, UsageReport};
use meh_proto::{
    event::Usage,
    id::{ProfileId, ThreadId},
    profile::Account,
    quota::Reading,
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub profiles: Vec<OfProfile>,
    /// Tokens on each day, oldest first, with a label such as "Mon".
    pub days: Vec<(String, u64)>,
    pub projects: Vec<(String, u64)>,
    /// The heaviest threads, by title.
    pub threads: Vec<(ThreadId, String, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OfProfile {
    pub profile: ProfileId,
    pub name: String,
    /// Uses a ChatGPT plan, which doesn't say what's left.
    pub on_chatgpt: bool,
    pub tokens: u64,
    /// "$4.12", or "$4.12 at API prices, not billed" (US2).
    pub cost: Option<String>,
    pub windows: Vec<Window>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub name: String,
    /// What's left now, or `None` when it's not known (Q3).
    pub left: Option<f64>,
    pub note: String,
    /// Percent used, over time.
    pub used: Vec<f64>,
}

pub fn total(usage: &Usage) -> u64 {
    usage.input + usage.output + usage.cache_read + usage.cache_write
}

pub fn page(index: &Index, reports: &[UsageReport], days: u64, now: u64) -> Page {
    const HEAVIEST: usize = 10;
    let mut by_profile: BTreeMap<ProfileId, (u64, Option<u64>)> = BTreeMap::new();
    let mut by_project: BTreeMap<String, u64> = BTreeMap::new();
    let mut by_thread: BTreeMap<ThreadId, u64> = BTreeMap::new();
    let mut by_day: BTreeMap<u64, u64> = BTreeMap::new();
    // Every day has a bar, so a quiet one shows as quiet.
    let today = words::start_of_day(now);
    for back in 0..days {
        // From noon, because clocks change at night.
        let noon = (today + words::DAY_MS / 2).saturating_sub(back * words::DAY_MS);
        by_day.insert(words::start_of_day(noon), 0);
    }
    for turn in reports.iter().flat_map(|report| &report.turns) {
        let tokens = total(&turn.usage);
        let profile = by_profile.entry(turn.profile).or_default();
        profile.0 += tokens;
        if let Some(cost) = turn.usage.cost_micros {
            *profile.1.get_or_insert(0) += cost;
        }
        *by_project
            .entry(project_name(index, turn.project))
            .or_default() += tokens;
        *by_thread.entry(turn.thread).or_default() += tokens;
        if let Some(day) = by_day.get_mut(&words::start_of_day(turn.at_ms)) {
            *day += tokens;
        }
    }

    let mut profiles: Vec<_> = index
        .state
        .profiles
        .iter()
        .map(|(&id, profile)| {
            let (tokens, cost) = by_profile.get(&id).copied().unwrap_or_default();
            let billed = matches!(profile.account, Account::ApiKey { .. });
            let cost = cost.map(words::dollars);
            let cost = if billed {
                cost
            } else {
                cost.map(|cost| format!("{cost} at API prices, not billed"))
            };
            let latest = index.quotas.get(&id).map_or(&[][..], |readings| readings);
            let past = reports
                .iter()
                .filter_map(|report| report.readings.get(&id))
                .flatten();
            let windows = windows(latest, past.collect(), now);
            OfProfile {
                profile: id,
                name: profile.name.clone(),
                on_chatgpt: matches!(profile.account, Account::ChatGpt { .. }),
                tokens,
                cost,
                windows,
            }
        })
        .collect();
    profiles.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));

    let title = |id: &ThreadId| {
        index
            .threads
            .get(id)
            .map(|listed| listed.summary.title.clone())
    };
    let mut threads: Vec<_> = by_thread
        .into_iter()
        .filter_map(|(id, tokens)| Some((id, title(&id)?, tokens)))
        .collect();
    threads.sort_by_key(|(_, _, tokens)| std::cmp::Reverse(*tokens));
    threads.truncate(HEAVIEST);
    let mut projects: Vec<_> = by_project
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .collect();
    projects.sort_by_key(|(_, tokens)| std::cmp::Reverse(*tokens));
    let label = |day: u64| {
        words::local(day)
            .strftime(if days > 7 { "%-d %b" } else { "%a" })
            .to_string()
    };
    let days = by_day
        .into_iter()
        .map(|(day, tokens)| (label(day), tokens))
        .collect();
    Page {
        profiles,
        days,
        projects,
        threads,
    }
}

fn windows(latest: &[Reading], mut past: Vec<&Reading>, now: u64) -> Vec<Window> {
    past.sort_by_key(|reading| reading.as_of_ms);
    let one = |reading: &Reading| {
        let its =
            |other: &&&Reading| other.limit == reading.limit && other.window == reading.window;
        let used = past
            .iter()
            .filter(its)
            .map(|reading| reading.used_percent)
            .collect();
        let general = matches!(reading.limit.as_str(), "claude" | "codex");
        let name = if general {
            reading.window.clone()
        } else {
            format!("{}, {}", reading.window, reading.limit)
        };
        let left = reading.left_percent(now);
        let note = match (left, reading.resets_at_ms) {
            (None, _) => "It has reset since the last reading.".into(),
            (Some(_), Some(at)) => {
                format!(
                    "Resets {}. As of {}.",
                    words::when(at, now),
                    words::ago(reading.as_of_ms, now)
                )
            }
            (Some(_), None) => format!("As of {}.", words::ago(reading.as_of_ms, now)),
        };
        Window {
            name,
            left,
            note,
            used,
        }
    };
    latest.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{api::UsedTurn, shared::Profile};
    use meh_proto::profile::Harness;

    const NOW: u64 = 1_797_300_000_000;

    #[test]
    fn adds_up_every_computers_turns() {
        let mut bench = Bench::new();
        let (a, b) = (bench.thread("Big", |_| {}), bench.thread("Small", |_| {}));
        let profile = ProfileId::new(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let shared = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            choice: None,
            runs_on: None,
        };
        bench.index.state.profiles.insert(profile, shared);
        let turn = |thread, at_ms, input| {
            let usage = Usage {
                input,
                cost_micros: Some(1_000_000),
                ..Usage::default()
            };
            UsedTurn {
                at_ms,
                thread,
                project: bench.project,
                profile,
                usage,
            }
        };
        let reports = [
            UsageReport {
                turns: vec![turn(a, NOW, 500), turn(b, NOW - words::DAY_MS, 20)],
                ..UsageReport::default()
            },
            UsageReport {
                turns: vec![turn(a, NOW, 100)],
                ..UsageReport::default()
            },
        ];
        let page = page(&bench.index, &reports, 7, NOW);
        assert_eq!(page.projects, [("api-server".to_owned(), 620)]);
        assert_eq!(
            page.threads,
            [(a, "Big".to_owned(), 600), (b, "Small".to_owned(), 20)]
        );
        assert_eq!(page.days.len(), 7);
        assert_eq!(
            page.days.iter().map(|(_, n)| *n).collect::<Vec<_>>()[5..],
            [20, 600]
        );
        assert_eq!(
            page.profiles[0].cost.as_deref(),
            Some("$3.00 at API prices, not billed")
        );
    }

    #[test]
    fn a_window_that_reset_has_no_number() {
        let reading = Reading {
            limit: "claude".into(),
            window: "5-hour".into(),
            used_percent: 40.0,
            resets_at_ms: Some(NOW),
            as_of_ms: NOW - 1000,
        };
        assert_eq!(
            windows(std::slice::from_ref(&reading), vec![&reading], NOW)[0].left,
            None
        );
        let now = NOW - 500;
        let shown = &windows(std::slice::from_ref(&reading), vec![&reading], now)[0];
        assert_eq!(
            (shown.left, shown.used.as_slice()),
            (Some(60.0), &[40.0][..])
        );
    }
}
