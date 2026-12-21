use crate::{
    Named,
    cache::{Cache, Shelf, pack, unpack},
    disk, project_name,
    words::bytes,
};
use meh_link::{
    api::{Index, devices::DeviceState},
    load::{Load, LoadReport, MOMENT_MS, MOMENTS, Moment, Short, ThreadLoad, memory_size},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::{cmp::Reverse, collections::BTreeMap};

const MEMORY_WORTH_SAYING: u64 = 100_000_000;
const MOST_LISTED: usize = 5;
const KEPT: &str = "load";
pub(crate) const KEPT_BYTES: u64 = 1 << 20;

pub struct Reports {
    shelf: Shelf,
    known: BTreeMap<DeviceId, LoadReport>,
    gateway: Asked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked(u64);

impl Reports {
    #[must_use]
    pub fn on_disk(cache: &Cache) -> Self {
        Self {
            shelf: cache.shelf(KEPT, KEPT_BYTES),
            known: BTreeMap::new(),
            gateway: Asked::default(),
        }
    }

    pub fn ask(&mut self, id: DeviceId) -> Asked {
        if !self.known.contains_key(&id)
            && let Some(kept) = self.shelf.get(id).and_then(|kept| unpack(&kept))
        {
            self.known.insert(id, kept);
        }
        self.gateway
    }

    pub fn answered(&mut self, asked: Asked, id: DeviceId, report: LoadReport) {
        if self.gateway != asked {
            return;
        }
        if let Some(packed) = pack(&report) {
            self.shelf.put(id, packed);
        }
        self.known.insert(id, report);
    }

    pub fn of(&self, id: DeviceId) -> Option<&LoadReport> {
        self.known.get(&id)
    }

    pub fn last_load<'a>(&'a self, index: &'a Index, id: DeviceId) -> Option<&'a Load> {
        let measured = || Some(&self.of(id)?.load).filter(|load| load.cores > 0);
        index.loads.get(&id).or_else(measured)
    }

    pub fn forget(&mut self) {
        self.known.clear();
        self.gateway.0 += 1;
    }
}

pub struct Step {
    pub at_ms: u64,
    pub moment: Option<Moment>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
    let now = now_ms / MOMENT_MS;
    let steps = (0..MOMENTS as u64).rev();
    let steps = steps.map(|back| now.saturating_sub(back) * MOMENT_MS);
    let step = |at_ms| Step {
        at_ms,
        moment: report.moments.iter().find(|it| it.at_ms == at_ms).copied(),
    };
    steps.map(step).collect()
}

pub fn agents_running(index: &Index, id: DeviceId, load: &Load) -> String {
    let its = index.threads.values().filter(|it| it.worker == id);
    let running = its.filter(|it| it.status.is_in_a_turn()).count();
    format!("{running} of {} agents running", load.most_turns)
}

pub fn opens_on(device: &DeviceState) -> Short {
    device.short_of.first().copied().unwrap_or(Short::Memory)
}

pub fn heading(what: Short) -> &'static str {
    match what {
        Short::Cpu => "Busiest threads",
        Short::Memory => "Hungriest threads",
        Short::Disk => "Biggest threads",
    }
}

pub fn knows_threads_cpu(report: &LoadReport) -> bool {
    let last = report.moments.last();
    last.is_some_and(|it| it.threads_cpu_percent.is_some())
}

pub fn says_none(report: &LoadReport, what: Short) -> &'static str {
    match what {
        Short::Cpu if !knows_threads_cpu(report) => "Not measured yet",
        Short::Cpu => "No thread is busy",
        Short::Memory => "No thread uses much memory",
        Short::Disk => "No thread takes up space",
    }
}

pub fn split(report: &LoadReport, load: &Load, what: Short) -> Option<Split> {
    let threads = report.threads.iter();
    match what {
        Short::Cpu if knows_threads_cpu(report) => {
            let each = threads.filter_map(|its| its.cpu_percent).map(u32::from);
            let threads = each.sum::<u32>().min(load.cpu_percent.into());
            Some(Split {
                threads: format!("{threads}%"),
                others: format!("{}%", u32::from(load.cpu_percent) - threads),
            })
        }
        Short::Memory => {
            let used = load.memory.used_bytes();
            let threads = threads.map(|its| its.memory_bytes).sum::<u64>().min(used);
            Some(Split {
                threads: memory_size(threads),
                others: memory_size(used - threads),
            })
        }
        Short::Cpu | Short::Disk => None,
    }
}

pub fn lines(index: &Index, report: &LoadReport, what: Short, now_ms: u64) -> Vec<ThreadLine> {
    let uses = |its: &ThreadLoad| match what {
        Short::Cpu => its.cpu_percent.unwrap_or(0).into(),
        Short::Memory => its.memory_bytes,
        Short::Disk => its.taken.all_bytes(),
    };
    let worth_saying = match what {
        Short::Cpu => 1,
        Short::Memory => MEMORY_WORTH_SAYING,
        Short::Disk => disk::WORTH_SAYING,
    };
    let mut threads: Vec<_> = report.threads.iter().collect();
    threads.retain(|its| uses(its) >= worth_saying);
    threads.sort_by_key(|its| Reverse(uses(its)));
    let named = Named::new(index, &report.not_on_the_list);
    let lines = threads.into_iter().filter_map(|its| {
        let listed = named.get(its.thread)?;
        let project = project_name(index, listed.project);
        let about = match what {
            Short::Disk => format!("{project}, {}", disk::how_it_is(listed, now_ms)),
            _ if listed.summary.archived.is_some() => format!("{project}, archived"),
            _ => project,
        };
        Some(ThreadLine {
            thread: its.thread,
            title: listed.summary.title.clone(),
            about,
            says: match what {
                Short::Cpu => format!("{}%", uses(its)),
                Short::Memory => memory_size(its.memory_bytes),
                Short::Disk => {
                    let size = bytes(its.taken.all_bytes());
                    format!("{}, {size}", disk::when_it_goes(its, now_ms))
                }
            },
        })
    });
    lines.take(MOST_LISTED).collect()
}

pub fn most_lines(index: &Index, report: &LoadReport, now_ms: u64) -> usize {
    let all = [Short::Cpu, Short::Memory, Short::Disk];
    let counts = all.map(|what| lines(index, report, what, now_ms).len());
    counts.into_iter().max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::tests::Folder, sidebar::tests::Bench};
    use meh_link::{disk::Taken, load::Room};
    use meh_proto::event::Archived;

    const GIB: u64 = 1 << 30;

    #[test]
    fn a_day_has_a_step_for_every_quarter_and_gaps_where_it_was_off() {
        let now = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;
        let moment = |at_ms| Moment {
            at_ms,
            cpu_percent: 40,
            ..Moment::default()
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
    fn a_devices_day_is_there_after_a_restart_until_its_forgotten() {
        let folder = Folder::new();
        let cache = folder.cache();
        let (id, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let report = LoadReport {
            load: Load {
                cores: 8,
                ..Load::default()
            },
            ..LoadReport::default()
        };
        let mut reports = Reports::on_disk(&cache);
        let asked = reports.ask(id);
        assert_eq!(reports.of(id), None);
        reports.answered(asked, id, report.clone());
        cache.flush();

        let mut again = Reports::on_disk(&cache);
        let before = again.ask(id);
        assert_eq!(again.of(id), Some(&report));
        assert_eq!(again.of(other), None);

        again.forget();
        cache.clear();
        again.answered(before, id, report);
        cache.flush();
        again.ask(id);
        assert_eq!(again.of(id), None, "that was another gateway's");
    }

    #[test]
    fn how_busy_it_is_now_comes_before_what_it_last_said() {
        let folder = Folder::new();
        let mut bench = Bench::new();
        let id = DeviceId::made_at(1);
        let load = |cores| Load {
            cores,
            ..Load::default()
        };
        let mut reports = Reports::on_disk(&folder.cache());
        let asked = reports.ask(id);
        reports.answered(asked, id, LoadReport::default());
        assert_eq!(reports.last_load(&bench.index, id), None, "never measured");
        let report = LoadReport {
            load: load(8),
            ..LoadReport::default()
        };
        reports.answered(asked, id, report);
        assert_eq!(reports.last_load(&bench.index, id), Some(&load(8)));
        bench.index.loads.insert(id, load(16));
        assert_eq!(reports.last_load(&bench.index, id), Some(&load(16)));
    }

    fn uses(thread: ThreadId, cpu_percent: u8, memory_bytes: u64) -> ThreadLoad {
        ThreadLoad {
            thread,
            cpu_percent: Some(cpu_percent),
            memory_bytes,
            taken: Taken::default(),
            goes_at_ms: None,
        }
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
        assert_eq!(told(Short::Memory), hungriest);
        assert_eq!(told(Short::Cpu), busiest);
        assert_eq!(told(Short::Disk), [""; 0]);
        assert_eq!(most_lines(&bench.index, &report, 0), 2);
    }

    #[test]
    fn what_threads_use_is_told_from_everything_else() {
        let load = Load {
            cpu_percent: 98,
            memory: Room {
                left_bytes: 24 * GIB,
                all_bytes: 64 * GIB,
            },
            ..Load::default()
        };
        let thread = ThreadId::made_at(1);
        let mut report = LoadReport {
            threads: vec![uses(thread, 60, 30 * GIB)],
            moments: vec![Moment::default()],
            ..LoadReport::default()
        };
        let told = |report: &LoadReport, what| {
            split(report, &load, what).map(|it| [it.threads, it.others].join(" and "))
        };
        let memory = Some("30 GB and 10 GB".to_owned());
        assert_eq!(told(&report, Short::Memory), memory);
        assert_eq!(told(&report, Short::Cpu), None, "an older mehd can't say");
        assert_eq!(says_none(&report, Short::Cpu), "Not measured yet");
        report.moments[0].threads_cpu_percent = Some(50);
        assert_eq!(told(&report, Short::Cpu), Some("60% and 38%".to_owned()));
        assert_eq!(says_none(&report, Short::Cpu), "No thread is busy");
        report.threads[0] = uses(thread, 100, 90 * GIB);
        assert_eq!(told(&report, Short::Cpu), Some("98% and 0%".to_owned()));
        let all = Some("40 GB and 0 GB".to_owned());
        assert_eq!(told(&report, Short::Memory), all);
    }

    #[test]
    fn it_opens_on_what_the_device_is_short_of() {
        let mut device = DeviceState::default();
        assert_eq!(opens_on(&device), Short::Memory);
        device.short_of = vec![Short::Disk, Short::Cpu];
        assert_eq!(opens_on(&device), Short::Disk);
    }
}
