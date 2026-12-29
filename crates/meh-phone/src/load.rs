use meh_client::{
    client_state::ClientState,
    disk,
    formatting::{bytes, clock, count},
    load,
    query::{LiveQuery, Shows},
};
use meh_link::{
    api::{Index, devices::GetLoad},
    system_load::{LoadReport, LoadSample, ResourcePressure, SystemLoad, disk_size, memory_size},
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};

const PARTS: usize = 4;

#[derive(Default)]
pub struct DeviceLoad {
    shown: Option<LiveQuery<GetLoad>>,
}

impl DeviceLoad {
    pub fn looks_at(&mut self, board: &ClientState, device: Option<DeviceId>) {
        let shown = self.shown.as_ref();
        match shown.filter(|its| Some(its.of().device) == device) {
            Some(shown) => shown.is_old(),
            None => self.shown = device.map(|device| board.shows(GetLoad { device })),
        }
    }

    pub fn looks_again(&self) {
        if let Some(shown) = &self.shown {
            shown.asks_again();
        }
    }

    pub fn news(&self, board: &ClientState, is_looked_at: bool, now_ms: u64) -> Option<Value> {
        let shown = self.shown.as_ref()?;
        let (device, load) = (shown.of().device, shown.seen(is_looked_at));
        Some(said(&board.index, device, &load, board.as_of(), now_ms))
    }
}

fn short_name(what: ResourcePressure) -> &'static str {
    match what {
        ResourcePressure::Cpu => "cpu",
        ResourcePressure::Memory => "memory",
        ResourcePressure::Disk => "disk",
    }
}

fn wanted(load: &SystemLoad) -> String {
    let cores = count(load.cores.into(), "core");
    format!("Load {:.0} on {cores}", load.average)
}

fn meter(
    index: &Index,
    id: DeviceId,
    load: &SystemLoad,
    is_now: bool,
    what: ResourcePressure,
) -> Value {
    let device = index.device(id);
    let is_short = is_now && device.is_short_of(what);
    let (name, value, percent, note) = match what {
        ResourcePressure::Cpu => (
            "CPU",
            if is_now {
                format!("{}%", load.cpu_percent)
            } else {
                String::new()
            },
            if is_now { load.cpu_percent } else { 0 },
            if is_now { wanted(load) } else { String::new() },
        ),
        ResourcePressure::Memory => (
            "Memory",
            if is_now {
                format!("{} left", load.memory_left())
            } else {
                String::new()
            },
            if is_now {
                load.memory.percent_used()
            } else {
                0
            },
            format!("Of {}", load.memory_in_all()),
        ),
        ResourcePressure::Disk => (
            "Disk",
            if is_now {
                format!("{} left", load.disk_left())
            } else {
                String::new()
            },
            if is_now { load.disk.percent_used() } else { 0 },
            format!("Of {}", load.disk_in_all()),
        ),
    };
    json!({
        "kind": short_name(what),
        "name": name,
        "value": value,
        "percent": percent,
        "note": note,
        "is_short": is_short,
        "needs_you": is_short && what == ResourcePressure::Disk,
    })
}

fn shares(what: ResourcePressure, moment: &LoadSample, load: &SystemLoad) -> [f32; 2] {
    let of_memory = |amount: u64| amount as f32 / load.memory.all_bytes.max(1) as f32;
    match what {
        ResourcePressure::Memory => {
            let others = moment.memory_bytes.saturating_sub(moment.threads_bytes);
            [of_memory(moment.threads_bytes), of_memory(others)]
        }
        ResourcePressure::Cpu | ResourcePressure::Disk => {
            let threads = moment.threads_cpu_percent.unwrap_or(0);
            let others = moment.cpu_percent.saturating_sub(threads);
            [f32::from(threads) / 100., f32::from(others) / 100.]
        }
    }
}

fn scale(what: ResourcePressure, load: &SystemLoad) -> [String; 3] {
    match what {
        ResourcePressure::Memory => {
            let half = memory_size(load.memory.all_bytes.next_multiple_of(1 << 30) / 2);
            [load.memory_in_all(), half, "0".into()]
        }
        ResourcePressure::Cpu | ResourcePressure::Disk => ["100%".into(), "50%".into(), "0".into()],
    }
}

fn day_pane(
    index: &Index,
    report: &LoadReport,
    load: &SystemLoad,
    is_now: bool,
    what: ResourcePressure,
    now_ms: u64,
) -> Value {
    let day = load::day(report, now_ms);
    let has_data = day.iter().any(|step| step.moment.is_some());
    let steps: Vec<Option<[f32; 2]>> = day
        .iter()
        .map(|step| step.moment.as_ref().map(|m| shares(what, m, load)))
        .collect();
    let step_by = (day.len() / PARTS).max(1);
    let times: Vec<String> = day
        .iter()
        .step_by(step_by)
        .take(PARTS)
        .map(|step| clock(step.at_ms))
        .collect();
    let split = load::split(report, load, what);
    json!({
        "title": "Last 24 hours",
        "has_data": has_data,
        "threads_label": is_now.then(|| split.as_ref().map(|s| s.threads.clone())).flatten(),
        "others_label": is_now.then(|| split.as_ref().map(|s| s.others.clone())).flatten(),
        "has_split": split.is_some(),
        "scale": scale(what, load),
        "times": times,
        "steps": steps,
        "heading": load::heading(what),
        "none": load::says_none(report, what),
        "threads": load::lines(index, report, what, now_ms),
    })
}

fn disk_pane(index: &Index, report: &LoadReport, now_ms: u64) -> Value {
    let its = disk::breakdown(index, report);
    let used = disk_size(report.load.disk.used_bytes());
    let parts: Vec<Value> = its
        .parts
        .iter()
        .map(|part| {
            json!({
                "name": part.name,
                "size": bytes(part.bytes),
                "share": part.bytes as f32 / its.bytes.max(1) as f32,
                "holds": part.holds,
            })
        })
        .collect();
    json!({
        "title": its.title,
        "total": bytes(its.bytes),
        "of_used": format!("of {used} used"),
        "parts": parts,
        "heading": load::heading(ResourcePressure::Disk),
        "none": load::says_none(report, ResourcePressure::Disk),
        "threads": load::lines(index, report, ResourcePressure::Disk, now_ms),
    })
}

fn said(
    index: &Index,
    id: DeviceId,
    shown: &Shows<LoadReport>,
    as_of: Option<String>,
    now_ms: u64,
) -> Value {
    let report = shown.here().map(|its| &**its);
    let load = load::last_load(index, id, report);
    let is_now = index.loads.contains_key(&id);
    let as_of = as_of.filter(|_| is_now);
    let device = index.device(id);
    let meters: Vec<Value> = match load {
        Some(load) => [
            ResourcePressure::Cpu,
            ResourcePressure::Memory,
            ResourcePressure::Disk,
        ]
        .into_iter()
        .map(|what| {
            let mut meter = meter(index, id, load, is_now, what);
            if as_of.is_some() {
                meter["is_short"] = json!(false);
                meter["needs_you"] = json!(false);
            }
            meter
        })
        .collect(),
        None => vec![],
    };
    let running = load
        .filter(|_| is_now)
        .map(|load| load::agents_running(index, id, load));
    let (cpu, memory, disk, cleaned, has_threads) = match (report, load) {
        (Some(report), Some(load)) => {
            let cleaned = disk::cleaned_up(index, report, now_ms).map(|it| {
                json!({
                    "freed": it.freed,
                    "threads": it.newest,
                })
            });
            (
                Some(day_pane(
                    index,
                    report,
                    load,
                    is_now,
                    ResourcePressure::Cpu,
                    now_ms,
                )),
                Some(day_pane(
                    index,
                    report,
                    load,
                    is_now,
                    ResourcePressure::Memory,
                    now_ms,
                )),
                Some(disk_pane(index, report, now_ms)),
                cleaned,
                load::most_lines(index, report, now_ms) > 0,
            )
        }
        _ => (None, None, None, None, false),
    };
    json!({
        "heard": "device_load",
        "device": id,
        "is_now": is_now,
        "opens_on": short_name(load::opens_on(&device)),
        "beside": running.filter(|_| as_of.is_none()),
        "is_old": as_of.is_some(),
        "why_none": shown.why_not().filter(|_| report.is_none()),
        "meters": meters,
        "cpu": cpu,
        "memory": memory,
        "disk": disk,
        "cleaned": cleaned,
        "has_threads": has_threads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::{client_state::Stores, link::stub_gateway::Says, query::Fresh};
    use meh_link::{
        api::{News, endpoint::Endpoint},
        storage_usage::{HostStorage, ThreadStorage},
        system_load::{Capacity, LoadSample, ThreadLoad},
    };
    use meh_proto::id::ThreadId;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    const GIB: u64 = 1 << 30;
    const NOW: u64 = 1_797_300_000_000;

    #[test]
    fn live_meters_show_even_without_a_full_report() {
        let mut index = Index::default();
        let id = DeviceId::made_at(1);
        index.loads.insert(
            id,
            SystemLoad {
                cores: 14,
                cpu_percent: 42,
                average: 6.0,
                memory: Capacity {
                    left_bytes: 18 * GIB,
                    all_bytes: 64 * GIB,
                },
                disk: Capacity {
                    left_bytes: 395_000_000_000,
                    all_bytes: 1_000_000_000_000,
                },
                most_turns: 8,
            },
        );
        let value = said(&index, id, &Shows::NotYet { is_slow: false }, None, NOW);
        assert_eq!(value["heard"], "device_load");
        assert_eq!(value["beside"], "0 of 8 agents running");
        assert_eq!(value["meters"].as_array().unwrap().len(), 3);
        assert_eq!(value["meters"][0]["value"], "42%");
        assert_eq!(value["meters"][1]["value"], "18 GB left");
        assert_eq!(value["cpu"], Value::Null);

        let [as_of, why] = ["As of 5 minutes ago", "Can't reach atlas."].map(String::from);
        let value = said(&index, id, &Shows::Not { why }, Some(as_of), NOW);
        assert_eq!(value["beside"], Value::Null);
        assert_eq!(value["is_old"], true);
        assert_eq!(value["meters"][0]["value"], "42%");
        assert_eq!(value["why_none"], "Can't reach atlas.");
    }

    #[tokio::test]
    async fn a_page_that_stays_open_gets_the_load_again_each_time_it_asks_while_its_seen() {
        let asked = Arc::new(AtomicUsize::new(0));
        let counts = asked.clone();
        let says = Says::with(move |name, _| {
            assert_eq!(name, GetLoad::NAME);
            counts.fetch_add(1, Ordering::Relaxed);
            Ok(json!(LoadReport::default()))
        });
        let (mut board, mut happened) = ClientState::new(Stores::memory());
        board.connects(says.link());
        board.hears(News::All {
            index: Box::default(),
        });
        let (mut load, device) = (DeviceLoad::default(), DeviceId::made_at(1));
        for times in 1..=2 {
            load.looks_at(&board, Some(device));
            let shown = load.shown.as_ref().unwrap();
            while !matches!(shown.now(), Shows::Here { is: Fresh::Now, .. }) {
                let next = meh_testing::soon(happened.recv()).await;
                board.happened(next.unwrap());
            }
            assert_eq!(asked.load(Ordering::Relaxed), times);
        }
        for _ in 0..3 {
            load.looks_at(&board, Some(device));
            load.news(&board, false, NOW);
            while let Ok(next) = happened.try_recv() {
                board.happened(next);
            }
            meh_testing::comes_to_rest().await;
        }
        let while_away = asked.load(Ordering::Relaxed);
        assert_eq!(while_away, 3, "once since it was last seen");
    }

    #[test]
    fn report_includes_day_chart_and_disk_breakdown() {
        let index = Index::default();
        let id = DeviceId::made_at(2);
        let report = LoadReport {
            load: SystemLoad {
                cores: 8,
                cpu_percent: 50,
                average: 4.0,
                memory: Capacity {
                    left_bytes: 16 * GIB,
                    all_bytes: 32 * GIB,
                },
                disk: Capacity {
                    left_bytes: 200_000_000_000,
                    all_bytes: 500_000_000_000,
                },
                most_turns: 4,
            },
            moments: vec![LoadSample {
                at_ms: NOW / meh_link::system_load::MOMENT_MS * meh_link::system_load::MOMENT_MS,
                cpu_percent: 50,
                threads_cpu_percent: Some(20),
                memory_bytes: 16 * GIB,
                threads_bytes: 6 * GIB,
            }],
            threads: vec![ThreadLoad {
                thread: ThreadId::made_at(3),
                cpu_percent: Some(20),
                memory_bytes: 6 * GIB,
                taken: ThreadStorage {
                    worktree_bytes: 2 * GIB,
                    ..ThreadStorage::default()
                },
                goes_at_ms: None,
            }],
            own: Some(HostStorage {
                conversations_bytes: GIB,
                ..HostStorage::default()
            }),
            ..LoadReport::default()
        };
        let shown = Shows::Here {
            answer: report.into(),
            is: Fresh::Now,
        };
        let value = said(&index, id, &shown, None, NOW);
        assert_eq!(value["cpu"]["has_data"], true);
        assert_eq!(value["memory"]["has_data"], true);
        assert_eq!(value["disk"]["title"], "Used by meh");
        assert_eq!(value["disk"]["parts"].as_array().unwrap().len(), 2);
    }
}
