use super::{
    builds::{Fake, Handed, How, LINUX, NEW, give, new},
    *,
};
use meh_link::{
    api::{NewVersion, UpdateThere, updates::Updating},
    release::Version,
    trust_alert::TrustAlert,
};
use std::time::{SystemTime, UNIX_EPOCH};

const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub(super) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as u64
}

struct Old {
    group: Handed,
    device: Fake,
}

impl Old {
    async fn new() -> Self {
        let group = Handed::new().await;
        give(&group.app, &[&new(LINUX, NEW, 1000)]).await;
        group.own.gets(&[NEW]).await;
        group.own.restarts_as_new();
        let old = Self::without_a_newer_one(group).await;
        let failed = |is: &Updating| is.why_it_failed().is_some();
        old.device.shows(failed).await;
        old
    }

    async fn without_a_newer_one(group: Handed) -> Self {
        let device = Fake::joins(&group.net, "gpu-01", LINUX, "0.1.0").await;
        device.is_on(How::Refuses);
        Self { group, device }
    }

    fn says(&self, change: impl FnOnce(&mut UpdateThere)) {
        change(&mut self.device.info.lock().unwrap().update);
        self.device.is_on(How::Refuses);
    }

    fn is_outdated(&self, now: u64) -> bool {
        let gateway = &self.group.net.gateway;
        gateway.tick(now);
        let device = &gateway.index().state.devices[&self.device.id];
        assert_eq!(device.takes_threads(), !device.is_outdated());
        assert!(device.may_have_keys(), "what's running can finish");
        device.is_outdated()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_two_weeks_behind_takes_no_threads_until_its_updated() {
    let old = Old::new().await;
    let start = now_ms() + MINUTE;
    assert!(!old.is_outdated(start + 13 * DAY));
    let due = start + 14 * DAY;
    assert!(!old.is_outdated(due), "it gets time to update by itself");
    assert!(!old.is_outdated(due + HOUR - 1));
    assert!(old.is_outdated(due + HOUR));

    let itself = Asks::Settle(old.device.id, TrustAlert::Outdated);
    let refused = itself.by(&old.group.app).await;
    assert!(refusal(refused).contains("once the device is updated"));

    old.says(|update| update.release = Version::own().to_string());
    let device = &old.group.net.gateway.index().state.devices[&old.device.id];
    assert!(!device.is_outdated(), "at once, not at the next look");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_off_gets_an_hour_from_when_its_back() {
    let old = Old::new().await;
    let due = now_ms() + 30 * DAY;
    old.device.is_off();
    assert!(!old.is_outdated(due), "it's off, so there's no hurry");
    old.device.is_on(How::Refuses);
    assert!(!old.is_outdated(due + DAY));
    assert!(old.is_outdated(due + DAY + HOUR));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_thats_coming_is_waited_for_and_one_that_failed_isnt() {
    let old = Old::new().await;
    let due = now_ms() + 15 * DAY;
    let new = NewVersion {
        version: Version::own().to_string(),
        ..NewVersion::default()
    };
    old.says(|update| update.next = Some(new.clone()));
    assert!(!old.is_outdated(due));
    assert!(!old.is_outdated(due + 5 * HOUR), "it's installing");
    let problem = Some("the disk is full".to_owned());
    old.says(|update| update.next = Some(NewVersion { problem, ..new }));
    assert!(old.is_outdated(due + 6 * HOUR));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_waits_for_an_update_you_have_to_start() {
    let old = Old::new().await;
    let off = Asks::Set(Change::AutomaticUpdates { on: false });
    change(&old.group.app, [off]).await;
    assert!(!old.is_outdated(now_ms() + 13 * DAY));
    assert!(old.is_outdated(now_ms() + 15 * DAY));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_an_outdated_device_takes_no_messages() {
    let (thread, listed) = {
        let remote = remote_in(Net::new().await).await;
        remote.ready().await;
        let thread = remote.start("One").await;
        let index = remote.net.gateway.index();
        (thread, index.threads[&thread].clone())
    };
    let old = Old::new().await;
    let its = (listed.project, listed.summary);
    old.device.threads.lock().unwrap().insert(thread, its);
    old.device.is_on(How::Refuses);
    let due = now_ms() + 15 * DAY;
    old.is_outdated(due);
    assert!(old.is_outdated(due + HOUR));
    let more = SendMessage {
        thread,
        id: MessageId::made_at(1),
        content: vec![Block::text("more")],
        seen: None,
    };
    let sent = old.group.app.ask(more).await;
    let Err(ClientError::Refused { code, message }) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(code, ErrorCode::DeviceTooOld);
    assert_eq!(message, "gpu-01 has to update first");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_the_gateway_has_nothing_for_isnt_outdated() {
    let old = Old::without_a_newer_one(Handed::new().await).await;
    let due = now_ms() + 15 * DAY;
    old.is_outdated(due);
    assert!(!old.is_outdated(due + HOUR));
}
