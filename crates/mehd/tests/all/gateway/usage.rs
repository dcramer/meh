use super::*;
use meh_link::api::usage::{self, UsageKept};

async fn kept(app: &Client, starts: &[u64]) -> UsageKept {
    app.get(&usage::path(starts)).await.unwrap()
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
    let gone = [Op::DeviceGone { id: remote.worker }];
    change(&remote.app, gone).await;
    until_used(&remote.app, 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_about_usage_needs_periods_in_order() {
    let remote = remote().await;
    for since in ["", "x", "2,1", "1,1"] {
        let path = format!("/v1/usage?since={since}");
        let refused = remote.app.get::<UsageKept>(&path).await.unwrap_err();
        let ClientError::Refused { code, .. } = refused else {
            panic!("{refused}");
        };
        assert_eq!(code, ErrorCode::Unreadable, "{since}");
    }
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    assert!(phone.get::<UsageKept>(&usage::path(&[1])).await.is_err());
}
