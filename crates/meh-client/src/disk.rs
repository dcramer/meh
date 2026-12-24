use crate::{
    Named,
    load::ThreadLine,
    words::{ago, all, bytes, local, span},
};
use meh_link::{
    api::{Index, Listed},
    disk::Why,
    load::{LoadReport, ThreadLoad},
};
use meh_proto::{id::DeviceId, thread::Does};
use std::{cmp::Reverse, collections::BTreeMap};

const DAYS: i32 = 14;
pub(crate) const WORTH_SAYING: u64 = 1_000_000;
pub const NAMED: usize = 5;
const NEWEST: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub bytes: u64,
    pub holds: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakdown {
    pub title: &'static str,
    pub bytes: u64,
    pub parts: Vec<Part>,
}

impl Part {
    fn new(name: &str, bytes: u64, holds: &str) -> Self {
        Self {
            name: name.to_owned(),
            bytes,
            holds: holds.to_owned(),
        }
    }

    pub fn says(&self) -> String {
        format!("{} {}", self.name, bytes(self.bytes))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanedUp {
    pub freed: String,
    pub newest: Vec<ThreadLine>,
}

pub fn breakdown(index: &Index, report: &LoadReport) -> Breakdown {
    let own = report.own.unwrap_or_default();
    let (mut worktrees, mut files) = (own.worktrees_bytes, 0);
    let mut extensions = BTreeMap::<&str, u64>::new();
    for its in report.threads.iter().map(|its| &its.taken) {
        worktrees += its.worktree_bytes;
        files += its.files_bytes;
        for (id, held) in &its.extensions {
            *extensions.entry(id).or_default() += held.goes_bytes + held.stays_bytes;
        }
    }
    let extensions = extensions.into_iter().map(|(id, bytes)| {
        let name = index.state.extension_name(id);
        Part::new(&name, bytes, &format!("What {name} keeps for threads"))
    });
    let mut parts = vec![
        Part::new("Worktrees", worktrees, "What threads work in"),
        Part::new("Files", files, "What was sent to threads"),
        Part::new(
            "Conversations",
            own.conversations_bytes.saturating_sub(own.output_bytes),
            "Messages and steps",
        ),
        Part::new(
            "Output",
            own.output_bytes,
            "What steps returned, and pictures",
        ),
        Part::new(
            "Agent sessions",
            own.sessions_bytes,
            "What agents keep per thread",
        ),
        Part::new("Agents", own.agents_bytes, "The agents that meh installed"),
        Part::new(
            "Accounts",
            own.accounts_bytes.saturating_sub(own.sessions_bytes),
            "What agents keep per account",
        ),
        Part::new(
            "Repositories",
            own.repositories_bytes,
            "Clones that worktrees are made from",
        ),
        Part::new(
            "Updates",
            own.updates_bytes,
            "Downloads, and versions to go back to",
        ),
    ];
    parts.extend(extensions);
    let bytes = parts.iter().map(|part| part.bytes).sum::<u64>() + own.other_bytes;
    parts.retain(|part| part.bytes >= WORTH_SAYING);
    parts.sort_by_key(|part| Reverse(part.bytes));
    let folded = parts.split_off(parts.len().min(NAMED));
    let named: u64 = parts.iter().map(|part| part.bytes).sum();
    parts.extend(other(&folded, bytes - named));
    Breakdown {
        title: match report.own {
            Some(_) => "Used by meh",
            None => "Temporary work",
        },
        bytes,
        parts,
    }
}

fn other(folded: &[Part], in_all: u64) -> Option<Part> {
    let rest = in_all - folded.iter().map(|part| part.bytes).sum::<u64>();
    let mut holds: Vec<_> = folded.iter().map(Part::says).collect();
    if rest >= WORTH_SAYING {
        holds.push(format!("{} of small things", bytes(rest)));
    }
    let is_worth_it = in_all >= WORTH_SAYING;
    is_worth_it.then(|| Part::new("Other", in_all, &all(&holds)))
}

pub(crate) fn how_it_is(listed: &Listed, now_ms: u64) -> String {
    let (summary, status) = (&listed.summary, &listed.status);
    if let Some(at_ms) = summary.archived.and(summary.archived_at_ms) {
        return format!("archived {}", ago(at_ms, now_ms));
    }
    match status.does {
        _ if status.needs.is_some() => "needs you".to_owned(),
        _ if status.is_away => "offline".to_owned(),
        _ if status.is_running => "running".to_owned(),
        Does::Nothing => format!("finished {}", ago(summary.last_active_ms, now_ms)),
        _ => "waiting".to_owned(),
    }
}

pub(crate) fn when_it_goes(its: &ThreadLoad, now_ms: u64) -> Option<String> {
    let at_ms = its.goes_at_ms?;
    Some(match at_ms <= now_ms {
        true => "worktree goes next".to_owned(),
        false => format!("worktree goes in {}", span(at_ms - now_ms)),
    })
}

fn because(why: Why) -> &'static str {
    match why {
        Why::Archived => "archived",
        Why::Unused => "finished and unused",
        Why::LowDisk => "the disk was low",
        Why::OverLimit => "past the limit",
    }
}

fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_uppercase());
    first.into_iter().flatten().chain(letters).collect()
}

pub fn cleaned_up(index: &Index, report: &LoadReport, now_ms: u64) -> Option<CleanedUp> {
    let today = local(now_ms).date();
    let days_ago = |at_ms| (today - local(at_ms).date()).get_days();
    let recent = report.cleaned.iter();
    let recent = recent.filter(|it| (0..DAYS).contains(&days_ago(it.at_ms)));
    let recent: Vec<_> = recent.collect();
    let named = Named::new(index, &report.not_on_the_list);
    let newest = recent.iter().rev().filter_map(|it| {
        let title = named.get(it.thread)?.summary.title.clone();
        let what = it
            .extensions
            .iter()
            .map(|id| index.state.extension_name(id));
        let what: Vec<_> = std::iter::once("Worktree".to_owned()).chain(what).collect();
        let back = if it.came_back {
            ". Brought back since"
        } else {
            ""
        };
        let when = sentence(&ago(it.at_ms, now_ms));
        Some(ThreadLine {
            thread: it.thread,
            title,
            about: format!("{}, {}{back}", all(&what), because(it.why)),
            says: match it.bytes {
                0 => when,
                freed => format!("{when}, {}", bytes(freed)),
            },
        })
    });
    let newest: Vec<_> = newest.take(NEWEST).collect();
    let freed = bytes(recent.iter().map(|it| it.bytes).sum());
    (!newest.is_empty()).then(|| CleanedUp {
        freed: format!("{freed} in {DAYS} days"),
        newest,
    })
}

pub fn on_devices(index: &Index) -> Vec<(DeviceId, String, String)> {
    let devices = index.state.devices.iter().filter_map(|(id, device)| {
        let taken = index.workers.get(id)?.threads.disk_bytes;
        let is_some = taken >= WORTH_SAYING;
        is_some.then(|| (*id, device.name.clone(), taken))
    });
    let mut devices: Vec<_> = devices.collect();
    devices.sort_by_key(|(_, _, taken)| Reverse(*taken));
    let devices = devices.into_iter();
    devices
        .map(|(id, name, taken)| (id, name, bytes(taken)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load::lines, sidebar::tests::Bench};
    use meh_link::{
        disk::{CleanUp, Held, Own, Taken},
        load::Short,
    };
    use meh_proto::{
        event::Archived,
        extension::{Kept, Package},
        id::ThreadId,
    };
    use meh_testing::Pretend as _;
    use serde_json::json;

    const GB: u64 = 1_000_000_000;
    const HOUR: u64 = 60 * 60 * 1000;
    const DAY_MS: u64 = 24 * HOUR;
    const NOW: u64 = 1_797_300_000_000;

    fn load(thread: ThreadId, taken: Taken, goes_at_ms: Option<u64>) -> ThreadLoad {
        ThreadLoad {
            thread,
            cpu_percent: None,
            memory_bytes: 0,
            taken,
            goes_at_ms,
        }
    }

    fn with_extensions(mut index: Index) -> Index {
        for (id, name) in [("a", "A"), ("b", "B"), ("phone", "Phone")] {
            let manifest = json!({"extensions": {"tools.meh": {"api": 11, "name": name}}});
            let kept = Kept::without_files(&Package::new(manifest.to_string(), ""));
            index.state.extensions.insert(id.to_owned(), kept);
        }
        index
    }

    fn told(report: &LoadReport) -> Vec<String> {
        let its = breakdown(&with_extensions(Index::default()), report);
        let parts = its.parts.iter().map(Part::says);
        let all = format!("{} {}", its.title, bytes(its.bytes));
        std::iter::once(all).chain(parts).collect()
    }

    #[test]
    fn what_meh_uses_is_told_by_its_five_biggest_parts() {
        let held = |goes_bytes, stays_bytes| Held {
            goes_bytes: goes_bytes * GB,
            stays_bytes: stays_bytes * GB,
        };
        let taken = Taken {
            worktree_bytes: 50 * GB,
            extensions: [("a".to_owned(), held(2, 4)), ("b".to_owned(), held(1, 0))].into(),
            ..Taken::default()
        };
        let own = Own {
            worktrees_bytes: 10 * GB,
            conversations_bytes: 5 * GB,
            output_bytes: 4 * GB,
            sessions_bytes: 8 * GB,
            agents_bytes: 7 * GB,
            updates_bytes: 3 * GB,
            accounts_bytes: 10 * GB,
            repositories_bytes: 400_000,
            other_bytes: GB / 2,
        };
        let mut report = LoadReport {
            threads: vec![load(ThreadId::made_at(1), taken, None)],
            own: Some(own),
            ..LoadReport::default()
        };
        let wanted = [
            "Used by meh 93 GB",
            "Worktrees 60 GB",
            "Agent sessions 8.0 GB",
            "Agents 7.0 GB",
            "A 6.0 GB",
            "Output 4.0 GB",
            "Other 7.5 GB",
        ];
        assert_eq!(told(&report), wanted);
        let other = breakdown(&with_extensions(Index::default()), &report)
            .parts
            .pop()
            .unwrap();
        let holds = "Updates 3.0 GB, Accounts 2.0 GB, Conversations 1.0 GB, B 1.0 GB and 500 MB of small things";
        assert_eq!(other.holds, holds);

        report.own = None;
        let from_an_older_mehd = [
            "Temporary work 57 GB",
            "Worktrees 50 GB",
            "A 6.0 GB",
            "B 1.0 GB",
        ];
        assert_eq!(told(&report), from_an_older_mehd);
        assert_eq!(told(&LoadReport::default()), ["Temporary work 0 bytes"]);
    }

    #[test]
    fn the_biggest_say_when_they_go() {
        let mut bench = Bench::new();
        let done = bench.thread("Port the parser", |it| it.last_active_ms = NOW - 3 * HOUR);
        let old = bench.thread("Try pnpm", |it| {
            it.archived = Some(Archived::ByHand);
            it.archived_at_ms = Some(NOW - 2 * HOUR);
        });
        let pinned = bench.thread("Main work", |it| it.last_active_ms = NOW - HOUR);
        let gb = |size| Taken::by_a_worktree(size * GB);
        let with_a_record = Taken {
            sessions_bytes: GB,
            output_bytes: GB,
            ..gb(1)
        };
        let report = LoadReport {
            threads: vec![
                load(pinned, with_a_record, None),
                load(done, gb(30), Some(NOW + 21 * HOUR)),
                load(old, gb(5), Some(NOW - HOUR)),
                load(ThreadId::made_at(9), gb(90), None),
            ],
            ..LoadReport::default()
        };
        let big = lines(&bench.index, &report, Short::Disk, NOW);
        let said: Vec<_> = big.iter().map(|it| (&*it.about, &*it.says)).collect();
        let wanted = [
            (
                "api-server, worktree goes in 21 hours, finished 3 hours ago",
                "30 GB",
            ),
            (
                "api-server, worktree goes next, archived 2 hours ago",
                "5.0 GB",
            ),
            ("api-server, finished 1 hour ago", "3.0 GB"),
        ];
        assert_eq!(said, wanted);
    }

    #[test]
    fn one_whose_device_went_isnt_said_to_run() {
        let mut bench = Bench::new();
        let runs = bench.thread("Port the parser", |it| it.pretend("running", true));
        let mut listed = bench.index.threads[&runs].clone();
        assert_eq!(how_it_is(&listed, NOW), "running");
        listed = listed.with(Default::default(), true);
        assert_eq!(how_it_is(&listed, NOW), "offline");
    }

    #[test]
    fn clean_ups_are_summed_and_the_newest_are_named() {
        let mut bench = Bench::new();
        let thread = bench.thread("Port the parser", |_| {});
        let clean_up = |back_ms: u64, why, size: u64, came_back| CleanUp {
            thread,
            at_ms: NOW - back_ms,
            why,
            bytes: size * GB,
            extensions: vec!["phone".to_owned()],
            came_back,
        };
        let report = LoadReport {
            cleaned: vec![
                clean_up(20 * DAY_MS, Why::LowDisk, 90, false),
                clean_up(DAY_MS, Why::Archived, 2, true),
                clean_up(DAY_MS, Why::Unused, 30, false),
            ],
            ..LoadReport::default()
        };
        let cleaned = cleaned_up(&with_extensions(bench.index.clone()), &report, NOW).unwrap();
        assert_eq!(cleaned.freed, "32 GB in 14 days");
        let newest: Vec<_> = cleaned
            .newest
            .iter()
            .map(|it| (&*it.about, &*it.says))
            .collect();
        let wanted = [
            (
                "Worktree and Phone, finished and unused",
                "Yesterday, 30 GB",
            ),
            (
                "Worktree and Phone, archived. Brought back since",
                "Yesterday, 2.0 GB",
            ),
        ];
        assert_eq!(newest, wanted);
        let none = cleaned_up(&bench.index, &LoadReport::default(), NOW);
        assert_eq!(none, None);
    }
}
