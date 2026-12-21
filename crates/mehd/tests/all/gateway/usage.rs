use super::*;
use meh_link::api::usage::{GetThreadUsage, GetUsage, Periods, ThreadUsed, UsageKept};
use meh_proto::event::Usage;

fn since(starts: &[u64]) -> GetUsage {
    let since = Periods::starting(starts.to_vec()).unwrap();
    GetUsage { since }
}

async fn kept(app: &Client, starts: &[u64]) -> UsageKept {
    app.ask(since(starts)).await.unwrap()
}

async fn until_used(app: &Client, turns: u64) -> UsageKept {
    let all = |kept: &UsageKept| kept.used.iter().map(|it| it.usage.output).sum::<u64>();
    let is_all = |kept: &UsageKept| all(kept) >= turns * EACH_TURN_USES;
    let kept = meh_testing::until(async || kept(app, &[0]).await, is_all).await;
    assert_eq!(all(&kept), turns * EACH_TURN_USES);
    kept
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_used_counts_once_even_if_nobody_saw_it_and_its_thread_is_gone() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    assert_eq!(kept(&remote.app, &[0]).await.used, []);
    let thread = remote.start("one").await;
    let kept = until_used(&remote.app, 1).await;
    let used = &kept.used[0];
    assert_eq!(
        (used.thread, used.project, used.profile),
        (thread, remote.project, remote.profile)
    );
    assert!(kept.devices.contains(&remote.worker));

    remote.link.abort();
    let is_off = |index: &Index| !index.workers[&remote.worker].online;
    until(&mut news, &mut index, is_off).await;
    let worker = remote.desk.worker();
    let content = vec![Block::text("two")];
    worker.send(thread, content, None).await.unwrap();
    settled(worker).await;
    worker.delete(thread).await.unwrap();
    until_used(&remote.app, 1).await;

    for _ in 0..2 {
        let (client, desk) = (remote.client.clone(), remote.desk.clone());
        let linked = link::stay_linked(client, desk, Default::default(), |_| {});
        remote.link = tokio::spawn(linked);
        until_used(&remote.app, 2).await;
        remote.link.abort();
    }
    let gone = [Asks::RemoveDevice(remote.worker)];
    change(&remote.app, gone).await;
    until_used(&remote.app, 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_about_usage_needs_periods_in_order() {
    let remote = remote().await;
    for since in ["", "x", "2,1", "1,1"] {
        let path = format!("/v2/usage?since={since}");
        let refused = remote.app.get::<UsageKept>(&path).await.unwrap_err();
        let ClientError::Refused { code, .. } = refused else {
            panic!("{refused}");
        };
        assert_eq!(code, ErrorCode::Unreadable, "{since}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_may_see_what_was_used_and_a_worker_may_not() {
    let net = Net::new().await;
    let phone = net.join("phone", DeviceKind::Phone).await;
    phone.ask(since(&[1])).await.unwrap();
    let thread = ThreadId::made_at(1);
    phone.ask(GetThreadUsage { thread }).await.unwrap();
    let worker = net.join("worker", DeviceKind::Computer).await;
    assert!(worker.ask(since(&[1])).await.is_err());
    assert!(worker.ask(GetThreadUsage { thread }).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_threads_usage_counts_what_ran_below_it_and_was_deleted_since() {
    let remote = remote().await;
    remote.ready().await;
    let worker = remote.desk.worker();
    let top = remote.start("top").await;
    settled(worker).await;
    let mut below = vec![];
    for text in ["one", "two", "three"] {
        below.push(remote.start_below(Some(top), text).await);
        settled(worker).await;
    }
    for thread in &below[1..] {
        worker.delete(*thread).await.unwrap();
    }
    let of_top = GetThreadUsage { thread: top };
    let has_forgotten = |used: &ThreadUsed| {
        let deleted = used.below.iter().filter(|below| below.title.is_none());
        used.below.len() == 3 && deleted.count() == 2
    };
    let look = async || remote.app.ask(of_top).await.unwrap();
    let used = meh_testing::until(look, has_forgotten).await;
    let named = used.below.iter().find_map(|below| below.title.as_deref());
    assert_eq!(named, Some("one"));
    assert_eq!(used.turns.len(), 1);
    assert!(!used.time.is_empty());
    let its = |usage: &Usage| usage.total();
    let all: u64 = used.by_profile.values().map(its).sum();
    let apart = used
        .turns
        .iter()
        .chain(used.below.iter().map(|it| &it.usage));
    assert_eq!(all, apart.map(its).sum::<u64>());
    assert_eq!(all, 4 * EACH_TURN_USES);
}
