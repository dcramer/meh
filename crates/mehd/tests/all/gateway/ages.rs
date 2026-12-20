use super::*;
use meh_link::{
    api::{NewVersion, Report, UpdateThere, WorkerInfo},
    concern::Concern,
    release::Version,
};
use meh_proto::thread::Summary;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub(super) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as u64
}

struct Old {
    net: Net,
    app: Client,
    id: DeviceId,
    link: u64,
    info: WorkerInfo,
}

impl Old {
    async fn new() -> Self {
        let net = Net::new().await;
        let app = net.join("laptop", DeviceKind::App).await;
        let worker = net.join("gpu-01", DeviceKind::Computer).await;
        let id = worker.paired().device;
        let (link, _) = net.gateway.link(id);
        let info = WorkerInfo {
            update: UpdateThere {
                release: "0.0.1".into(),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        let old = Self {
            net,
            app,
            id,
            link,
            info,
        };
        old.says_hello(BTreeMap::new());
        old
    }

    fn reports(&self, report: Report) {
        let gateway = &self.net.gateway;
        assert!(gateway.report(self.id, self.link, vec![report]).unwrap());
    }

    fn says_hello(&self, threads: BTreeMap<ThreadId, (ProjectId, Summary)>) {
        self.reports(Report::Hello {
            info: self.info.clone(),
            threads,
            projects: BTreeMap::new(),
            profiles: BTreeMap::new(),
        });
    }

    fn says(&self) {
        let info = self.info.clone();
        self.reports(Report::Info { info });
    }

    fn is_outdated(&self, now: u64) -> bool {
        self.net.gateway.look_at_ages(now);
        let device = &self.net.gateway.index().state.devices[&self.id];
        assert_eq!(device.takes_threads(), !device.is_outdated());
        assert!(device.may_have_keys(), "what's running can finish");
        device.is_outdated()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_two_weeks_behind_takes_no_threads_until_its_updated() {
    let mut old = Old::new().await;
    let start = now_ms() + MINUTE;
    assert!(!old.is_outdated(start + 13 * DAY));
    let due = start + 14 * DAY;
    assert!(!old.is_outdated(due), "it gets time to update by itself");
    assert!(!old.is_outdated(due + HOUR - 1));
    assert!(old.is_outdated(due + HOUR));

    let itself = Op::DeviceConcern {
        id: old.id,
        concern: Concern::Outdated,
        since_ms: None,
    };
    let changes = signed(&old.app, [itself]).await;
    let refused = old.app.post::<Value>("/v1/changes", &changes).await;
    assert!(refusal(refused).contains("once the device is updated"));

    old.info.update.release = Version::own().to_string();
    old.says();
    let device = &old.net.gateway.index().state.devices[&old.id];
    assert!(!device.is_outdated(), "at once, not at the next look");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_off_gets_an_hour_from_when_its_back() {
    let old = Old::new().await;
    let due = now_ms() + 30 * DAY;
    old.net.gateway.unlink(old.id, old.link);
    assert!(!old.is_outdated(due), "it's off, so there's no hurry");
    let (link, _) = old.net.gateway.link(old.id);
    let old = Old { link, ..old };
    old.says_hello(BTreeMap::new());
    assert!(!old.is_outdated(due + DAY));
    assert!(old.is_outdated(due + DAY + HOUR));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_thats_coming_is_waited_for_and_one_that_failed_isnt() {
    let mut old = Old::new().await;
    let due = now_ms() + 15 * DAY;
    let new = NewVersion {
        version: Version::own().to_string(),
        ..NewVersion::default()
    };
    old.info.update.next = Some(new.clone());
    old.says();
    assert!(!old.is_outdated(due));
    assert!(!old.is_outdated(due + 5 * HOUR), "it's downloading");
    let problem = Some("the disk is full".to_owned());
    old.info.update.next = Some(NewVersion { problem, ..new });
    old.says();
    assert!(old.is_outdated(due + 6 * HOUR));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_waits_for_an_update_you_have_to_start() {
    let mut old = Old::new().await;
    old.net
        .gateway
        .set(Op::AutomaticUpdates { on: false })
        .unwrap();
    old.info.update.next = Some(NewVersion {
        version: Version::own().to_string(),
        ..NewVersion::default()
    });
    old.says();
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
    old.says_hello([(thread, (listed.project, listed.summary))].into());
    let due = now_ms() + 15 * DAY;
    old.is_outdated(due);
    assert!(old.is_outdated(due + HOUR));
    let more = ThreadCommand::Send {
        seen: None,
        id: None,
        content: vec![Block::text("more")],
        from: None,
    };
    let path = format!("/v1/threads/{thread}");
    let sent = old.app.post::<Value>(&path, &more).await;
    let Err(ClientError::Refused { code, message }) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(code, ErrorCode::DeviceTooOld);
    assert_eq!(message, "gpu-01 has to update first");
}
