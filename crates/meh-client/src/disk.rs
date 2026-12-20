use crate::{
    Named, project_name,
    words::{ago, all, bytes, count, day, local, span},
};
use meh_link::{
    api::{Index, Listed},
    disk::{CleanUp, Why},
    load::{LoadReport, ThreadLoad},
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::Does,
};
use std::{cmp::Reverse, collections::BTreeMap};

pub const DAYS: usize = 14;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const WORTH_SAYING: u64 = 1_000_000;
const NAMED: usize = 3;
const BIGGEST: usize = 5;
const NEWEST: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub bytes: u64,
}

impl Part {
    pub fn says(&self) -> String {
        format!("{} {}", self.name, bytes(self.bytes))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Big {
    pub thread: ThreadId,
    pub title: String,
    pub about: String,
    pub goes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Freed {
    pub bytes: u64,
    pub words: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gone {
    pub thread: ThreadId,
    pub title: String,
    pub about: String,
    pub size: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanedUp {
    pub sums: Vec<(String, String)>,
    pub days: Vec<Freed>,
    pub newest: Vec<Gone>,
}

pub fn is_measured(report: &LoadReport) -> bool {
    let taken = report.threads.iter().any(|its| its.taken.all_bytes() > 0);
    taken || !report.cleaned.is_empty()
}

pub fn temporary_bytes(report: &LoadReport) -> u64 {
    report.threads.iter().map(|its| its.taken.all_bytes()).sum()
}

pub fn parts(report: &LoadReport, name_of: impl Fn(&str) -> String) -> Vec<Part> {
    let (mut worktrees, mut files) = (0, 0);
    let mut extensions = BTreeMap::<&str, u64>::new();
    for its in report.threads.iter().map(|its| &its.taken) {
        worktrees += its.worktree_bytes;
        files += its.files_bytes;
        for (id, held) in &its.extensions {
            *extensions.entry(id).or_default() += held.goes_bytes + held.stays_bytes;
        }
    }
    let mut extensions: Vec<_> = extensions.into_iter().collect();
    extensions.sort_by_key(|(_, bytes)| Reverse(*bytes));
    let rest = extensions.iter().skip(NAMED).map(|(_, bytes)| bytes).sum();
    let part = |name: &str, bytes| Part {
        name: name.to_owned(),
        bytes,
    };
    let named = extensions.iter().take(NAMED);
    let named = named.map(|(id, bytes)| part(&name_of(id), *bytes));
    let used = report.load.disk.used_bytes();
    let others = used.saturating_sub(temporary_bytes(report));
    let parts = std::iter::once(part("Worktrees", worktrees))
        .chain(named)
        .chain([
            part("Other extensions", rest),
            part("Files sent to threads", files),
            part("Everything else", others),
        ]);
    parts.filter(|part| part.bytes >= WORTH_SAYING).collect()
}

fn how_it_is(listed: &Listed, now_ms: u64) -> String {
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

fn when_it_goes(its: &ThreadLoad, now_ms: u64) -> String {
    match its.goes_at_ms {
        None => "Stays".to_owned(),
        Some(at_ms) if at_ms <= now_ms => "Goes next".to_owned(),
        Some(at_ms) => format!("Goes in {}", span(at_ms - now_ms)),
    }
}

pub fn biggest(index: &Index, report: &LoadReport, now_ms: u64) -> Vec<Big> {
    let mut threads: Vec<_> = report.threads.iter().collect();
    threads.retain(|its| its.taken.all_bytes() >= WORTH_SAYING);
    threads.sort_by_key(|its| Reverse(its.taken.all_bytes()));
    let named = Named::new(index, &report.not_on_the_list);
    let big = threads.into_iter().filter_map(|its| {
        let listed = named.get(its.thread)?;
        let project = project_name(index, listed.project);
        let size = bytes(its.taken.all_bytes());
        Some(Big {
            thread: its.thread,
            title: listed.summary.title.clone(),
            about: format!("{project}, {}", how_it_is(listed, now_ms)),
            goes: format!("{}, {size}", when_it_goes(its, now_ms)),
        })
    });
    big.take(BIGGEST).collect()
}

fn because(why: Why) -> &'static str {
    match why {
        Why::Archived => "archived",
        Why::Unused => "finished and unused",
        Why::LowDisk => "the disk was low",
        Why::OverLimit => "past the limit",
    }
}

fn freed_on(its: &[&CleanUp], at_ms: u64, now_ms: u64) -> Freed {
    let mut by_why = BTreeMap::<&str, u64>::new();
    for it in its {
        *by_why.entry(because(it.why)).or_default() += it.bytes;
    }
    let bytes_freed = its.iter().map(|it| it.bytes).sum();
    let mostly = if by_why.len() > 1 { "mostly " } else { "" };
    let most = by_why.into_iter().max_by_key(|(_, bytes)| *bytes);
    let on = sentence(&day(at_ms, now_ms));
    let words = match most {
        None => format!("{on}: nothing"),
        Some((why, _)) => format!("{on}: {}, {mostly}{why}", bytes(bytes_freed)),
    };
    Freed {
        bytes: bytes_freed,
        words,
    }
}

fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_uppercase());
    first.into_iter().flatten().chain(letters).collect()
}

pub fn cleaned_up(
    index: &Index,
    report: &LoadReport,
    name_of: impl Fn(&str) -> String,
    now_ms: u64,
) -> CleanedUp {
    let today = local(now_ms).date();
    let days_ago = |at_ms| (today - local(at_ms).date()).get_days();
    let recent = report.cleaned.iter();
    let recent = recent.filter(|it| (0..DAYS as i32).contains(&days_ago(it.at_ms)));
    let recent: Vec<_> = recent.collect();
    if recent.is_empty() {
        return CleanedUp::default();
    }
    let days = (0..DAYS as u64).rev().map(|back| {
        let its = recent.iter().copied();
        let its: Vec<_> = its.filter(|it| days_ago(it.at_ms) == back as i32).collect();
        let at_ms = its.first().map(|it| it.at_ms);
        freed_on(&its, at_ms.unwrap_or(now_ms - back * DAY_MS), now_ms)
    });
    let days = days.collect();
    let named = Named::new(index, &report.not_on_the_list);
    let newest = recent.iter().rev().filter_map(|it| {
        let title = named.get(it.thread)?.summary.title.clone();
        let what = it.extensions.iter().map(|id| name_of(id));
        let what: Vec<_> = std::iter::once("Worktree".to_owned()).chain(what).collect();
        let back = if it.came_back {
            ". Brought back since"
        } else {
            ""
        };
        let when = sentence(&ago(it.at_ms, now_ms));
        Some(Gone {
            thread: it.thread,
            title,
            about: format!("{}, {}{back}", all(&what), because(it.why)),
            size: match it.bytes {
                0 => when,
                freed => format!("{when}, {}", bytes(freed)),
            },
        })
    });
    let newest = newest.take(NEWEST).collect();
    let freed = recent.iter().map(|it| it.bytes).sum();
    let back = recent.iter().filter(|it| it.came_back).count();
    let times = count(recent.len() as u64, "clean-up");
    let (number, clean_ups) = times.split_once(' ').unwrap_or((&times, ""));
    CleanedUp {
        sums: vec![
            (bytes(freed), format!("freed in {DAYS} days")),
            (number.to_owned(), clean_ups.to_owned()),
            (back.to_string(), "brought back".to_owned()),
        ],
        days,
        newest,
    }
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
    use crate::sidebar::tests::Bench;
    use meh_link::{
        disk::{Held, Taken},
        load::{Load, Room},
    };
    use meh_proto::event::Archived;
    use meh_testing::Pretend as _;

    const GB: u64 = 1_000_000_000;
    const HOUR: u64 = 60 * 60 * 1000;
    const NOW: u64 = 1_797_300_000_000;

    fn load(thread: ThreadId, taken: Taken, goes_at_ms: Option<u64>) -> ThreadLoad {
        ThreadLoad {
            thread,
            memory_bytes: 0,
            taken,
            goes_at_ms,
        }
    }

    fn name(id: &str) -> String {
        id.to_uppercase()
    }

    #[test]
    fn a_disk_is_split_into_what_threads_left_and_everything_else() {
        let held = |goes_bytes, stays_bytes| Held {
            goes_bytes: goes_bytes * GB,
            stays_bytes: stays_bytes * GB,
        };
        let taken = Taken {
            worktree_bytes: 50 * GB,
            extensions: [
                ("a".to_owned(), held(1, 1)),
                ("b".to_owned(), held(3, 0)),
                ("c".to_owned(), held(0, 4)),
                ("d".to_owned(), held(0, 1)),
            ]
            .into(),
            ..Taken::default()
        };
        let report = LoadReport {
            load: Load {
                disk: Room {
                    left_bytes: 40 * GB,
                    all_bytes: 200 * GB,
                },
                ..Load::default()
            },
            threads: vec![load(ThreadId::made_at(1), taken, None)],
            ..LoadReport::default()
        };
        let said: Vec<_> = parts(&report, name).iter().map(Part::says).collect();
        let wanted = [
            "Worktrees 50 GB",
            "C 4.0 GB",
            "B 3.0 GB",
            "A 2.0 GB",
            "Other extensions 1.0 GB",
            "Everything else 100 GB",
        ];
        assert_eq!(said, wanted);
        assert!(is_measured(&report) && !is_measured(&LoadReport::default()));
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
        let report = LoadReport {
            threads: vec![
                load(pinned, gb(1), None),
                load(done, gb(30), Some(NOW + 21 * HOUR)),
                load(old, gb(5), Some(NOW - HOUR)),
                load(ThreadId::made_at(9), gb(90), None),
            ],
            ..LoadReport::default()
        };
        let big = biggest(&bench.index, &report, NOW);
        let said: Vec<_> = big.iter().map(|it| (&*it.about, &*it.goes)).collect();
        let wanted = [
            (
                "api-server, finished 3 hours ago",
                "Goes in 21 hours, 30 GB",
            ),
            ("api-server, archived 2 hours ago", "Goes next, 5.0 GB"),
            ("api-server, finished 1 hour ago", "Stays, 1.0 GB"),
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
    fn clean_ups_are_summed_by_day_and_the_newest_are_named() {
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
        let cleaned = cleaned_up(&bench.index, &report, name, NOW);
        let sums: Vec<_> = cleaned
            .sums
            .iter()
            .map(|(n, of)| format!("{n} {of}"))
            .collect();
        assert_eq!(
            sums,
            ["32 GB freed in 14 days", "2 clean-ups", "1 brought back"]
        );
        assert_eq!(cleaned.days.len(), DAYS);
        assert_eq!(cleaned.days[DAYS - 2].bytes, 32 * GB);
        assert_eq!(
            cleaned.days[DAYS - 2].words,
            "Yesterday: 32 GB, mostly finished and unused"
        );
        assert_eq!(cleaned.days[DAYS - 1].words, "Today: nothing");
        let newest: Vec<_> = cleaned
            .newest
            .iter()
            .map(|it| (&*it.about, &*it.size))
            .collect();
        let wanted = [
            (
                "Worktree and PHONE, finished and unused",
                "Yesterday, 30 GB",
            ),
            (
                "Worktree and PHONE, archived. Brought back since",
                "Yesterday, 2.0 GB",
            ),
        ];
        assert_eq!(newest, wanted);
        let none = cleaned_up(&bench.index, &LoadReport::default(), name, NOW);
        assert_eq!(none, CleanedUp::default());
    }
}
