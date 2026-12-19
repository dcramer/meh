use super::*;
use meh_link::{
    api::devices::GetLoad,
    load::{LoadReport, MOMENT_MS, Moment, ThreadLoad, moment_of},
};

const GIB: u64 = 1 << 30;

fn now_ms() -> u64 {
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    since.as_millis() as u64
}

async fn load_of(app: &Client, worker: DeviceId) -> LoadReport {
    app.ask(GetLoad { device: worker }).await.unwrap()
}

async fn until_moments(remote: &Remote, expected: &[u64]) -> LoadReport {
    let at = |report: &LoadReport| report.moments.iter().map(|it| it.at_ms).collect::<Vec<_>>();
    let report = async || load_of(&remote.app, remote.worker).await;
    meh_testing::until(report, |report| at(report) == expected).await
}

pub async fn leaves(remote: &Remote, news: &mut Stream<News>, index: &mut Index) {
    remote.link.abort();
    let is_off = |index: &Index| !index.workers[&remote.worker].online;
    until(news, index, is_off).await;
}

pub fn comes_back(remote: &mut Remote) {
    let (client, desk) = (remote.client.clone(), remote.desk.clone());
    let linked = link::stay_linked(client, desk, Default::default(), |_| {});
    remote.link = tokio::spawn(linked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_devices_day_is_there_while_its_off_with_what_it_measured_alone() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, load) = (remote.worker, nearly_out_of_memory());
    assert_eq!(load_of(&remote.app, worker).await, LoadReport::default());

    let thread = remote.start("hello").await;
    let now = moment_of(now_ms());
    let at = [3, 2, 1, 0].map(|back| now - back * MOMENT_MS);
    let memory = |bytes: u64| BTreeMap::from([(thread, bytes), (ThreadId::made_at(9), GIB)]);
    remote.desk.set_load(load.clone());
    remote
        .desk
        .has_measured_folders([(thread, 12 * GIB)].into());
    remote.desk.has_measured(at[0], &load, memory(9 * GIB));
    let first = until_moments(&remote, &at[..1]).await;
    let its = |memory_bytes| ThreadLoad {
        thread,
        memory_bytes,
        disk_bytes: 12 * GIB,
    };
    let moment = Moment {
        at_ms: at[0],
        cpu_percent: 34,
        memory_bytes: 61 * GIB,
        threads_bytes: 10 * GIB,
    };
    assert_eq!((&first.load, &first.moments), (&load, &vec![moment]));
    assert_eq!(first.threads, [its(9 * GIB)], "only its own threads");

    leaves(&remote, &mut news, &mut index).await;
    assert_eq!(load_of(&remote.app, worker).await, first);
    for (at, gib) in [(at[1], 5), (at[2], 6), (at[3], 7)] {
        remote.desk.has_measured(at, &load, memory(gib * GIB));
    }
    comes_back(&mut remote);
    let all = until_moments(&remote, &at).await;
    assert_eq!(all.threads, [its(7 * GIB)]);

    leaves(&remote, &mut news, &mut index).await;
    assert_eq!(load_of(&remote.app, worker).await, all);
    change(&remote.app, [Op::DeviceGone { id: worker }]).await;
    assert_eq!(load_of(&remote.app, worker).await, LoadReport::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_thread_uses_goes_once_its_stopped_or_deleted() {
    let remote = remote().await;
    remote.ready().await;
    let (thread, load) = (remote.start("hello").await, nearly_out_of_memory());
    settled(remote.desk.worker()).await;
    remote.desk.set_load(load.clone());
    remote.desk.has_measured_folders([(thread, GIB)].into());
    remote
        .desk
        .has_measured(now_ms(), &load, [(thread, GIB)].into());
    let uses = async || {
        let threads = load_of(&remote.app, remote.worker).await.threads;
        threads.first().map(|it| (it.memory_bytes, it.disk_bytes))
    };
    meh_testing::until(uses, |uses| *uses == Some((GIB, GIB))).await;
    remote.desk.has_stopped_all_of(thread);
    meh_testing::until(uses, |uses| *uses == Some((0, GIB))).await;
    remote.desk.worker().delete(thread).await.unwrap();
    meh_testing::until(uses, Option::is_none).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_app_can_ask_how_busy_a_device_was() {
    let remote = remote().await;
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    for other in [&phone, &remote.client] {
        let refused = other
            .ask(GetLoad {
                device: remote.worker,
            })
            .await;
        assert!(refused.is_err(), "{refused:?}");
    }
}
