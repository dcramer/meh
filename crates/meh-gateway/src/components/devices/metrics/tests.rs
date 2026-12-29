use super::*;
use meh_link::{
    storage_usage::CleanupReason,
    system_load::{MOMENT_MS, MOMENTS},
};

const NOW: u64 = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;

fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(TABLES).unwrap();
    db.execute_batch(CLEAN_UPS).unwrap();
    db.execute_batch(CPU_AND_OWN).unwrap();
    db
}

fn moment(at_ms: u64, cpu_percent: u8, memory_bytes: u64, threads_bytes: u64) -> LoadSample {
    LoadSample {
        at_ms,
        cpu_percent,
        threads_cpu_percent: Some(cpu_percent / 2),
        memory_bytes,
        threads_bytes,
    }
}

fn with(moments: Vec<LoadSample>) -> worker_rpc::Measured {
    worker_rpc::Measured {
        load: SystemLoad {
            cores: 8,
            ..SystemLoad::default()
        },
        moments,
        memory: BTreeMap::new(),
        cpu: None,
        taken: None,
        own: None,
        cleaned: None,
    }
}

#[test]
fn a_moment_thats_sent_again_counts_once_and_keeps_the_most_memory() {
    let (db, worker) = (database(), DeviceId::made_at(1));
    let sends = |its| put(&db, worker, &with(vec![its]), NOW).unwrap();
    sends(moment(NOW, 10, 80, 60));
    sends(moment(NOW, 10, 80, 60));
    sends(moment(NOW, 30, 50, 50));
    let kept = |worker| moments(&db, worker, NOW).unwrap();
    assert_eq!(kept(worker), [moment(NOW, 30, 80, 60)]);
    sends(moment(NOW, 20, 90, 10));
    assert_eq!(kept(worker), [moment(NOW, 20, 90, 10)]);
    assert_eq!(kept(DeviceId::made_at(2)), []);
}

#[test]
fn only_a_day_is_kept_whatever_a_device_sends() {
    let (db, worker) = (database(), DeviceId::made_at(1));
    let all = (0..500).map(|back| moment(NOW - back * MOMENT_MS, 1, 1, 1));
    let odd = [NOW + 1, NOW + 2 * DAY_MS, u64::MAX].map(|at| moment(at, 1, 1, 1));
    let sent = with(all.chain(odd).collect());
    put(&db, worker, &sent, NOW).unwrap();
    let kept = moments(&db, worker, NOW).unwrap();
    assert_eq!(kept.len(), MOMENTS);
    assert_eq!(kept.last().unwrap().at_ms, NOW);

    let later = NOW + 10 * MOMENT_MS;
    let kept = moments(&db, worker, later).unwrap();
    assert_eq!(kept.len(), MOMENTS - 10);
    put(&db, worker, &with(vec![]), later).unwrap();
    let rows = "SELECT count(*) FROM moments";
    let rows: i64 = db.query_row(rows, [], |row| row.get(0)).unwrap();
    assert_eq!(rows as usize, MOMENTS - 10);
}

#[test]
fn folders_stay_as_they_were_until_theyre_measured_again() {
    let (db, worker) = (database(), DeviceId::made_at(1));
    let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
    let sends = |memory: u64, disk: Option<u64>| {
        let its = worker_rpc::Measured {
            memory: [(one, memory)].into(),
            taken: disk.map(|bytes| [(other, ThreadStorage::by_a_worktree(bytes))].into()),
            ..with(vec![])
        };
        put(&db, worker, &its, NOW).unwrap();
        let kept = measured(&db, worker).unwrap().unwrap();
        (
            kept.memory[&one],
            kept.taken.get(&other).map(ThreadStorage::all_bytes),
        )
    };
    assert_eq!(sends(1, None), (1, None));
    assert_eq!(sends(2, Some(7)), (2, Some(7)));
    assert_eq!(sends(3, None), (3, Some(7)));
    assert_eq!(sends(3, Some(5)), (3, Some(5)));
}

#[test]
fn clean_ups_stay_until_a_device_sends_others() {
    let (db, worker) = (database(), DeviceId::made_at(1));
    let thread = ThreadId::made_at(1);
    let clean_up = |at_ms| CleanUp {
        thread,
        at_ms,
        why: CleanupReason::Unused,
        bytes: 7,
        extensions: vec![],
        came_back: false,
    };
    let sends = |cleaned: Option<Vec<CleanUp>>| {
        let its = worker_rpc::Measured {
            cleaned,
            ..with(vec![])
        };
        put(&db, worker, &its, NOW).unwrap();
        measured(&db, worker).unwrap().unwrap().cleaned
    };
    assert_eq!(sends(None), []);
    assert_eq!(sends(Some(vec![clean_up(1)])), [clean_up(1)]);
    assert_eq!(sends(None), [clean_up(1)]);
    assert_eq!(sends(Some(vec![])), []);
}

#[test]
fn sizes_from_before_extensions_counted_are_measured_again() {
    let (db, worker) = (Connection::open_in_memory().unwrap(), DeviceId::made_at(1));
    db.execute_batch(TABLES).unwrap();
    let load = json(&SystemLoad::default());
    let old = params![
        worker.to_string(),
        load,
        "{}",
        format!("{{\"{}\":7}}", ThreadId::made_at(1))
    ];
    db.execute("INSERT INTO measured VALUES (?1, ?2, ?3, ?4)", old)
        .unwrap();
    db.execute_batch(CLEAN_UPS).unwrap();
    db.execute_batch(CPU_AND_OWN).unwrap();
    let kept = measured(&db, worker).unwrap().unwrap();
    assert!(kept.taken.is_empty() && kept.cleaned.is_empty());
}

#[test]
fn a_device_that_cant_measure_its_cpu_and_own_space_says_nothing_of_it() {
    let (db, worker) = (Connection::open_in_memory().unwrap(), DeviceId::made_at(1));
    db.execute_batch(TABLES).unwrap();
    db.execute_batch(CLEAN_UPS).unwrap();
    let id = worker.to_string();
    let load = json(&SystemLoad::default());
    db.execute(
        "INSERT INTO measured VALUES (?1, ?2, '{}', '{}', '[]')",
        params![id, load],
    )
    .unwrap();
    db.execute(
        "INSERT INTO moments VALUES (?1, ?2, 30, 80, 60)",
        params![id, whole(NOW)],
    )
    .unwrap();
    db.execute_batch(CPU_AND_OWN).unwrap();
    let kept = || measured(&db, worker).unwrap().unwrap();
    assert_eq!((kept().cpu, kept().own), (None, None));
    let before = moments(&db, worker, NOW).unwrap();
    assert_eq!(before[0].threads_cpu_percent, None);

    let (thread, own) = (
        ThreadId::made_at(1),
        HostStorage {
            agents_bytes: 7,
            ..HostStorage::default()
        },
    );
    let cpu = BTreeMap::from([(thread, 40)]);
    let its = worker_rpc::Measured {
        cpu: Some(cpu.clone()),
        own: Some(own),
        ..with(vec![moment(NOW, 30, 80, 60)])
    };
    put(&db, worker, &its, NOW).unwrap();
    assert_eq!((kept().cpu, kept().own), (Some(cpu), Some(own)));
    let after = moments(&db, worker, NOW).unwrap();
    assert_eq!(after, [moment(NOW, 30, 80, 60)]);

    put(&db, worker, &with(vec![]), NOW).unwrap();
    assert_eq!((kept().cpu, kept().own), (None, Some(own)));
}
