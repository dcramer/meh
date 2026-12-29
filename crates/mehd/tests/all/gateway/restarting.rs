use super::*;
use meh_link::api::worker_commands;
use std::task::{Context, Waker};

const FIRST: &str = "Fix the header";
const NEXT: &str = "Now on phones";
const NEW: &str = "Try pnpm";

fn said(local_device: &LocalDevice, thread: ThreadId) -> Vec<String> {
    let all = local_device.worker().after(thread, 0, 1000).unwrap();
    let said = all.into_iter().filter_map(|event| match event.kind {
        EventKind::UserMessage { content, .. } => match &content[..] {
            [Block::Text { text }] => Some(text.clone()),
            _ => None,
        },
        _ => None,
    });
    said.collect()
}

fn has_answered(local_device: &LocalDevice, thread: ThreadId, times: usize) -> bool {
    let all = local_device
        .worker()
        .after(thread, 0, 1000)
        .unwrap_or_default();
    let is_over = |event: &&Event| matches!(event.kind, EventKind::TurnFinished { .. });
    all.iter().filter(is_over).count() == times
}

fn next_for(thread: ThreadId) -> SendMessage {
    SendMessage {
        thread,
        id: MessageId::made_at(1),
        content: vec![Block::text(NEXT)],
        seen: None,
    }
}

impl Remote {
    pub(super) async fn goes(&self) {
        self.local_device
            .set_info(|info| info.update.is_restarting = true);
        let info = async || self.net.gateway.index().workers[&self.worker].clone();
        meh_testing::until(info, |info| info.update.is_restarting).await;
        self.link.abort();
        meh_testing::until(info, |info| !info.online).await;
        self.local_device.worker().stop().await;
    }

    pub(super) fn comes_back(&self) -> LocalDevice {
        let local_device = self.net.local_device(self.worker, "gpu-01");
        let (client, linked) = (self.client.clone(), local_device.clone());
        tokio::spawn(
            async move { link::stay_linked(client, linked, Default::default(), |_| {}).await },
        );
        local_device
    }

    pub(super) fn new_thread(&self, text: &str) -> StartThread {
        StartThread {
            id: ThreadId::made_at(1),
            on: Where::Computer { id: self.worker },
            project: self.project,
            profile: self.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: None,
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_you_send_while_a_device_restarts_gets_there_once_its_back() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    let old = remote.start(FIRST).await;
    settled(remote.local_device.worker()).await;
    remote.goes().await;

    let start = remote.new_thread(NEW);
    let new = start.id;
    let app = remote.app.clone();
    let starting = tokio::spawn(async move { app.ask(start).await });
    remote.app.ask(next_for(old)).await.unwrap();
    let is_asked = async || {
        let audited = remote.net.gateway.audited(100).unwrap();
        let did = |what: &str| audited.iter().any(|it| it.what.contains(what));
        did(&new.to_string()) && did(&format!("sent a message to thread {old}"))
    };
    meh_testing::until(is_asked, |is_asked| *is_asked).await;
    assert!(!starting.is_finished());

    let local_device = remote.comes_back();
    soon(starting).await.unwrap().unwrap();
    let both_ran =
        async || has_answered(&local_device, old, 2) && has_answered(&local_device, new, 1);
    meh_testing::until(both_ran, |ran| *ran).await;
    assert_eq!(said(&local_device, old), [FIRST, NEXT]);
    assert_eq!(said(&local_device, new), [NEW]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_still_gets_there_when_its_app_closes_meanwhile() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    let thread = remote.start(FIRST).await;
    settled(remote.local_device.worker()).await;
    remote.goes().await;
    let app = remote.app.clone();
    let sending = tokio::spawn(async move { app.ask(next_for(thread)).await });
    let is_asked = async || {
        let audited = remote.net.gateway.audited(100).unwrap();
        audited.iter().any(|it| it.what.contains("sent a message"))
    };
    meh_testing::until(is_asked, |is_asked| *is_asked).await;
    sending.abort();
    let local_device = remote.comes_back();
    meh_testing::until(async || said(&local_device, thread), |said| said.len() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_device_that_stays_away_waits_on_the_gateway() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start(FIRST).await;
    settled(remote.local_device.worker()).await;
    remote.goes().await;
    let gateway = &remote.net.gateway;
    let gone = gateway.index().workers[&remote.worker].gone_ms.unwrap();
    let is_restarting = || gateway.index().workers[&remote.worker].update.is_restarting;
    gateway.tick(gone + 5 * 60_000);
    assert!(is_restarting(), "it may still roll back");
    gateway.tick(gone + 6 * 60_000 + 1);
    assert!(!is_restarting());
    remote.send(thread, NEXT).await.unwrap();
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    let last = SendMessage {
        content: vec![Block::text(NEW)],
        ..next_for(thread)
    };
    phone.ask(last).await.unwrap();
    assert_eq!(gateway.index().held_messages[&thread].len(), 2);

    remote.net.works();
    let local_device = remote.comes_back();
    meh_testing::until(async || said(&local_device, thread), |said| said.len() == 3).await;
    assert_eq!(said(&local_device, thread), [FIRST, NEXT, NEW]);
    let all = local_device.worker().after(thread, 0, 1000).unwrap();
    let by = all.into_iter().filter_map(|event| match event.kind {
        EventKind::UserMessage { device, .. } => Some(device),
        _ => None,
    });
    let [laptop, phone] = [&remote.app, &phone].map(|its| Some(its.paired().device));
    assert_eq!(by.collect::<Vec<_>>(), [laptop, laptop, phone]);
    let held = async || gateway.index().held_messages.get(&thread).cloned();
    meh_testing::until(held, Option::is_none).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gateways_own_device_can_be_asked_before_it_has_said_hello() {
    let net = Net::new().await;
    let local_device = net.local_device(net.gateway.id(), "own");
    let own = local_device.own();
    let here = link::Here::joins(net.gateway.clone(), local_device);
    let command = worker_commands::KnownCloneFolders {};
    let mut asked = Box::pin(
        net.gateway
            .ask_worker(own, own, command, Duration::from_secs(20)),
    );
    let mut nothing_wakes = Context::from_waker(Waker::noop());
    let answer = asked.as_mut().poll(&mut nothing_wakes);
    assert!(answer.is_pending(), "it isn't refused: {answer:?}");
    tokio::spawn(link::stay_here(here));
    asked.await.unwrap();
}
