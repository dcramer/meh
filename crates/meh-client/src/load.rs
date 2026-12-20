use crate::{
    cache::{Cache, Shelf, pack, unpack},
    project_name,
};
use meh_link::{
    api::Index,
    load::{Load, LoadReport, MOMENT_MS, MOMENTS, Moment, disk_size, memory_size},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::{cmp::Reverse, collections::BTreeMap};

const WORTH_SAYING: u64 = 100_000_000;
const HEAVIEST: usize = 5;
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

#[derive(Debug, PartialEq, Eq)]
pub struct Heavy {
    pub thread: ThreadId,
    pub title: String,
    pub about: String,
    pub uses: String,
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

pub fn heaviest(index: &Index, load: &Load, report: &LoadReport) -> Vec<Heavy> {
    let share = |bytes: u64, all: u64| bytes.saturating_mul(1_000) / all.max(1);
    let mut all: Vec<_> = report
        .threads
        .iter()
        .filter_map(|its| {
            let sizes = [
                (its.memory_bytes, memory_size(its.memory_bytes), "memory"),
                (its.disk_bytes, disk_size(its.disk_bytes), "disk"),
            ];
            let said = sizes.iter().filter(|(bytes, ..)| *bytes >= WORTH_SAYING);
            let said: Vec<_> = said
                .map(|(_, size, what)| format!("{size} of {what}"))
                .collect();
            let listed = index.threads.get(&its.thread)?;
            let project = project_name(index, listed.project);
            let about = match listed.summary.archived {
                Some(_) => format!("{project}, archived"),
                None => project,
            };
            let weight = share(its.memory_bytes, load.memory.all_bytes)
                + share(its.disk_bytes, load.disk.all_bytes);
            let heavy = Heavy {
                thread: its.thread,
                title: listed.summary.title.clone(),
                about,
                uses: said.join(", "),
            };
            (!said.is_empty()).then_some((weight, heavy))
        })
        .collect();
    all.sort_by_key(|(weight, _)| Reverse(*weight));
    all.truncate(HEAVIEST);
    all.into_iter().map(|(_, heavy)| heavy).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::tests::Folder, sidebar::tests::Bench};
    use meh_link::load::{Room, ThreadLoad};
    use meh_proto::event::Archived;

    const GIB: u64 = 1 << 30;
    const GB: u64 = 1_000_000_000;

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

    #[test]
    fn the_threads_that_take_the_biggest_share_come_first() {
        let mut bench = Bench::new();
        let load = Load {
            memory: Room {
                left_bytes: 0,
                all_bytes: 64 * GIB,
            },
            disk: Room {
                left_bytes: 0,
                all_bytes: 1_000 * GB,
            },
            ..Load::default()
        };
        let small = bench.thread("Fix a typo", |_| {});
        let big = bench.thread("Port the parser", |_| {});
        let old = bench.thread("Try pnpm", |it| it.archived = Some(Archived::Merged));
        let gone = ThreadId::made_at(9);
        let uses = |thread, memory_bytes, disk_bytes| ThreadLoad {
            thread,
            memory_bytes,
            disk_bytes,
        };
        let report = LoadReport {
            threads: vec![
                uses(small, 40_000_000, 0),
                uses(old, 0, 90 * GB),
                uses(big, 9 * GIB, 12 * GB),
                uses(gone, 20 * GIB, 0),
            ],
            ..LoadReport::default()
        };
        let heavy = |thread, title: &str, about: &str, uses: &str| Heavy {
            thread,
            title: title.into(),
            about: about.into(),
            uses: uses.into(),
        };
        let told = [
            heavy(
                big,
                "Port the parser",
                "api-server",
                "9 GB of memory, 12 GB of disk",
            ),
            heavy(old, "Try pnpm", "api-server, archived", "90 GB of disk"),
        ];
        assert_eq!(heaviest(&bench.index, &load, &report), told);
    }
}
