use crate::{Named, disk, formatting::bytes, project_name};
use meh_link::{
    api::{Index, devices::DeviceState},
    system_load::{
        LoadReport, LoadSample, MOMENT_MS, ResourcePressure, SystemLoad, ThreadLoad, day_until,
        memory_size,
    },
};
use meh_proto::id::{DeviceId, ThreadId};
use serde::Serialize;
use std::cmp::Reverse;

const MEMORY_WORTH_SAYING: u64 = 100_000_000;
const MOST_LISTED: usize = 5;

pub fn last_load<'a>(
    index: &'a Index,
    id: DeviceId,
    report: Option<&'a LoadReport>,
) -> Option<&'a SystemLoad> {
    let measured = report.map(|report| &report.load);
    let measured = measured.filter(|load| load.cores > 0);
    index.loads.get(&id).or(measured)
}

pub struct Step {
    pub at_ms: u64,
    pub moment: Option<LoadSample>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ThreadLine {
    pub thread: ThreadId,
    pub title: String,
    pub about: String,
    pub says: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub threads: String,
    pub others: String,
}

pub fn day(report: &LoadReport, now_ms: u64) -> Vec<Step> {
    let steps = day_until(now_ms).step_by(MOMENT_MS as usize);
    let step = |at_ms| Step {
        at_ms,
        moment: report.moments.iter().find(|it| it.at_ms == at_ms).copied(),
    };
    steps.map(step).collect()
}

pub fn running_agents(index: &Index, id: DeviceId) -> usize {
    index
        .threads
        .values()
        .filter(|it| it.worker == id && it.status.is_in_a_turn())
        .count()
}

pub fn agents_running(index: &Index, id: DeviceId, load: &SystemLoad) -> String {
    let running = running_agents(index, id);
    format!("{running} of {} agents running", load.most_turns)
}

pub fn opens_on(device: &DeviceState) -> ResourcePressure {
    device
        .short_of
        .first()
        .copied()
        .unwrap_or(ResourcePressure::Memory)
}

pub fn heading(what: ResourcePressure) -> &'static str {
    match what {
        ResourcePressure::Cpu => "Busiest threads",
        ResourcePressure::Memory => "Highest-memory threads",
        ResourcePressure::Disk => "Biggest threads",
    }
}

pub fn knows_threads_cpu(report: &LoadReport) -> bool {
    let last = report.moments.last();
    last.is_some_and(|it| it.threads_cpu_percent.is_some())
}

pub fn says_none(report: &LoadReport, what: ResourcePressure) -> &'static str {
    match what {
        ResourcePressure::Cpu if !knows_threads_cpu(report) => "Not measured yet",
        ResourcePressure::Cpu => "No thread is busy",
        ResourcePressure::Memory => "No thread uses much memory",
        ResourcePressure::Disk => "No thread takes up space",
    }
}

pub fn split(report: &LoadReport, load: &SystemLoad, what: ResourcePressure) -> Option<Split> {
    let threads = report.threads.iter();
    match what {
        ResourcePressure::Cpu if knows_threads_cpu(report) => {
            let each = threads.filter_map(|its| its.cpu_percent).map(u32::from);
            let threads = each.sum::<u32>().min(load.cpu_percent.into());
            Some(Split {
                threads: format!("{threads}%"),
                others: format!("{}%", u32::from(load.cpu_percent) - threads),
            })
        }
        ResourcePressure::Memory => {
            let used = load.memory.used_bytes();
            let threads = threads.map(|its| its.memory_bytes).sum::<u64>().min(used);
            Some(Split {
                threads: memory_size(threads),
                others: memory_size(used - threads),
            })
        }
        ResourcePressure::Cpu | ResourcePressure::Disk => None,
    }
}

pub fn lines(
    index: &Index,
    report: &LoadReport,
    what: ResourcePressure,
    now_ms: u64,
) -> Vec<ThreadLine> {
    let uses = |its: &ThreadLoad| match what {
        ResourcePressure::Cpu => its.cpu_percent.unwrap_or(0).into(),
        ResourcePressure::Memory => its.memory_bytes,
        ResourcePressure::Disk => its.taken.all_bytes(),
    };
    let worth_saying = match what {
        ResourcePressure::Cpu => 1,
        ResourcePressure::Memory => MEMORY_WORTH_SAYING,
        ResourcePressure::Disk => disk::WORTH_SAYING,
    };
    let mut threads: Vec<_> = report.threads.iter().collect();
    threads.retain(|its| uses(its) >= worth_saying);
    threads.sort_by_key(|its| Reverse(uses(its)));
    let named = Named::new(index, &report.not_on_the_list);
    let lines = threads.into_iter().filter_map(|its| {
        let listed = named.shown(its.thread)?;
        if what == ResourcePressure::Disk && listed.summary.has_expired() {
            return None;
        }
        let project = project_name(index, listed.target);
        let about = match what {
            ResourcePressure::Disk => {
                let how = Some(disk::how_it_is(listed, now_ms));
                let words = [Some(project), disk::when_it_goes(its, now_ms), how];
                words.into_iter().flatten().collect::<Vec<_>>().join(", ")
            }
            _ if listed.summary.archived.is_some() => format!("{project}, archived"),
            _ => project,
        };
        Some(ThreadLine {
            thread: its.thread,
            title: listed.summary.title.clone(),
            about,
            says: match what {
                ResourcePressure::Cpu => format!("{}%", uses(its)),
                ResourcePressure::Memory => memory_size(its.memory_bytes),
                ResourcePressure::Disk => bytes(its.taken.all_bytes()),
            },
        })
    });
    lines.take(MOST_LISTED).collect()
}

pub fn most_lines(index: &Index, report: &LoadReport, now_ms: u64) -> usize {
    let all = [
        ResourcePressure::Cpu,
        ResourcePressure::Memory,
        ResourcePressure::Disk,
    ];
    let counts = all.map(|what| lines(index, report, what, now_ms).len());
    counts.into_iter().max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        storage_usage::ThreadStorage,
        system_load::{Capacity, MOMENTS},
    };
    use meh_proto::event::Archived;

    const GIB: u64 = 1 << 30;

    #[test]
    fn a_day_has_a_step_for_every_quarter_and_gaps_where_it_was_off() {
        let now = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;
        let moment = |at_ms| LoadSample {
            at_ms,
            cpu_percent: 40,
            ..LoadSample::default()
        };
        let moments = vec![moment(now - 2 * MOMENT_MS), moment(now)];
        let report = LoadReport {
            moments,
            ..LoadReport::default()
        };
        let day = day(&report, now + 60_000);
        assert_eq!(day.len(), MOMENTS);
        let known: Vec<_> = day.iter().rev().map(|it| it.moment.is_some()).collect();
        assert_eq!(known[..4], [true, false, true, false]);
        assert_eq!(day[MOMENTS - 1].at_ms, now);
        assert_eq!(day[0].at_ms, now - 95 * MOMENT_MS);
    }

    #[test]
    fn how_busy_it_is_now_comes_before_what_it_last_said() {
        let mut bench = Bench::new();
        let id = DeviceId::made_at(1);
        let load = |cores| SystemLoad {
            cores,
            ..SystemLoad::default()
        };
        let report = |cores| LoadReport {
            load: load(cores),
            ..LoadReport::default()
        };
        let last = |bench: &Bench, report: &LoadReport| {
            last_load(&bench.index, id, Some(report)).map(|load| load.cores)
        };
        assert_eq!(last(&bench, &report(0)), None, "never measured");
        assert_eq!(last(&bench, &report(8)), Some(8));
        bench.index.loads.insert(id, load(16));
        assert_eq!(last(&bench, &report(8)), Some(16));
    }

    fn uses(thread: ThreadId, cpu_percent: u8, memory_bytes: u64) -> ThreadLoad {
        ThreadLoad {
            thread,
            cpu_percent: Some(cpu_percent),
            memory_bytes,
            taken: ThreadStorage::default(),
            goes_at_ms: None,
        }
    }

    #[test]
    fn a_meter_leaves_out_a_deleting_space() {
        let mut bench = Bench::new();
        let (space, thread) = bench.space("Home");
        let report = LoadReport {
            threads: vec![uses(thread, 50, 0)],
            ..LoadReport::default()
        };
        let count = |bench: &Bench| lines(&bench.index, &report, ResourcePressure::Cpu, 0).len();
        assert_eq!(count(&bench), 1);
        bench.index.spaces.get_mut(&space).unwrap().deleting = true;
        assert_eq!(count(&bench), 0);
    }

    #[test]
    fn each_meter_lists_the_threads_that_use_the_most_of_it() {
        let mut bench = Bench::new();
        let small = bench.thread("Fix a typo", |_| {});
        let big = bench.thread("Port the parser", |_| {});
        let old = bench.thread("Try pnpm", |it| it.archived = Some(Archived::Merged));
        let gone = ThreadId::made_at(9);
        let report = LoadReport {
            threads: vec![
                uses(small, 60, 40_000_000),
                uses(old, 0, 2 * GIB),
                uses(big, 5, 9 * GIB),
                uses(gone, 9, 20 * GIB),
            ],
            ..LoadReport::default()
        };
        let told = |what| {
            let lines = lines(&bench.index, &report, what, 0).into_iter();
            lines
                .map(|it| [it.title, it.about, it.says].join(" | "))
                .collect::<Vec<_>>()
        };
        let hungriest = [
            "Port the parser | api-server | 9 GB",
            "Try pnpm | api-server, archived | 2 GB",
        ];
        let busiest = [
            "Fix a typo | api-server | 60%",
            "Port the parser | api-server | 5%",
        ];
        assert_eq!(told(ResourcePressure::Memory), hungriest);
        assert_eq!(told(ResourcePressure::Cpu), busiest);
        assert_eq!(told(ResourcePressure::Disk), [""; 0]);
        assert_eq!(most_lines(&bench.index, &report, 0), 2);
    }

    #[test]
    fn what_an_expired_thread_leaves_counts_without_a_line_of_its_own() {
        let mut bench = Bench::new();
        let mut takes = |title: &str, expired_at_ms| {
            let thread = bench.thread(title, |it| {
                it.archived = Some(Archived::ByHand);
                it.expired_at_ms = expired_at_ms;
            });
            let mut its = uses(thread, 0, 0);
            its.taken.worktree_bytes = 2 * GIB;
            its
        };
        let threads = vec![takes("Try pnpm", None), takes("Try bun", Some(1))];
        let report = LoadReport {
            threads,
            ..LoadReport::default()
        };
        let lines = lines(&bench.index, &report, ResourcePressure::Disk, 0);
        let titles: Vec<_> = lines.iter().map(|it| it.title.as_str()).collect();
        assert_eq!(titles, ["Try pnpm"]);
        assert_eq!(disk::breakdown(&bench.index, &report).bytes, 4 * GIB);
    }

    #[test]
    fn what_threads_use_is_told_from_everything_else() {
        let load = SystemLoad {
            cpu_percent: 98,
            memory: Capacity {
                left_bytes: 24 * GIB,
                all_bytes: 64 * GIB,
            },
            ..SystemLoad::default()
        };
        let thread = ThreadId::made_at(1);
        let mut report = LoadReport {
            threads: vec![uses(thread, 60, 30 * GIB)],
            moments: vec![LoadSample::default()],
            ..LoadReport::default()
        };
        let told = |report: &LoadReport, what| {
            split(report, &load, what).map(|it| [it.threads, it.others].join(" and "))
        };
        let memory = Some("30 GB and 10 GB".to_owned());
        assert_eq!(told(&report, ResourcePressure::Memory), memory);
        assert_eq!(
            told(&report, ResourcePressure::Cpu),
            None,
            "an older mehd can't say"
        );
        assert_eq!(
            says_none(&report, ResourcePressure::Cpu),
            "Not measured yet"
        );
        report.moments[0].threads_cpu_percent = Some(50);
        assert_eq!(
            told(&report, ResourcePressure::Cpu),
            Some("60% and 38%".to_owned())
        );
        assert_eq!(
            says_none(&report, ResourcePressure::Cpu),
            "No thread is busy"
        );
        report.threads[0] = uses(thread, 100, 90 * GIB);
        assert_eq!(
            told(&report, ResourcePressure::Cpu),
            Some("98% and 0%".to_owned())
        );
        let all = Some("40 GB and 0 GB".to_owned());
        assert_eq!(told(&report, ResourcePressure::Memory), all);
    }

    #[test]
    fn it_opens_on_what_the_device_is_short_of() {
        let mut device = DeviceState::default();
        assert_eq!(opens_on(&device), ResourcePressure::Memory);
        device.short_of = vec![ResourcePressure::Disk, ResourcePressure::Cpu];
        assert_eq!(opens_on(&device), ResourcePressure::Disk);
    }
}
