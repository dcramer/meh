use super::*;
use meh_link::load::{MOMENT_MS, MOMENTS};

const NOW: u64 = 1_797_300_000_000 / MOMENT_MS * MOMENT_MS;

fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(TABLES).unwrap();
    db
}

fn moment(at_ms: u64, cpu_percent: u8, memory_bytes: u64, threads_bytes: u64) -> Moment {
    Moment {
        at_ms,
        cpu_percent,
        memory_bytes,
        threads_bytes,
    }
}

fn with(moments: Vec<Moment>) -> ask::Measured {
    ask::Measured {
        load: Load {
            cores: 8,
            ..Load::default()
        },
        moments,
        memory: BTreeMap::new(),
        disk: None,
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
        let its = ask::Measured {
            memory: [(one, memory)].into(),
            disk: disk.map(|bytes| [(other, bytes)].into()),
            ..with(vec![])
        };
        put(&db, worker, &its, NOW).unwrap();
        let kept = measured(&db, worker).unwrap().unwrap();
        (kept.memory[&one], kept.disk.get(&other).copied())
    };
    assert_eq!(sends(1, None), (1, None));
    assert_eq!(sends(2, Some(7)), (2, Some(7)));
    assert_eq!(sends(3, None), (3, Some(7)));
    assert_eq!(sends(3, Some(5)), (3, Some(5)));
}
