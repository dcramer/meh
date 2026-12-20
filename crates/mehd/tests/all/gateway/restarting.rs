use super::*;
use meh_proto::thread::{Doing, HeldBy, Later};
use mehd::update::hold::Hold;

const FIRST: &str = "Fix the header";
const NEXT: &str = "Now on phones";
const NEW: &str = "Try pnpm";

fn said(desk: &Desk, thread: ThreadId) -> Vec<String> {
    let all = desk.worker().after(thread, 0, 1000).unwrap();
    let said = all.into_iter().filter_map(|event| match event.kind {
        EventKind::UserMessage { content, .. } => match &content[..] {
            [Block::Text { text }] => Some(text.clone()),
            _ => None,
        },
        _ => None,
    });
    said.collect()
}

fn has_answered(desk: &Desk, thread: ThreadId, times: usize) -> bool {
    let all = desk.worker().after(thread, 0, 1000).unwrap_or_default();
    let is_over = |event: &&Event| matches!(event.kind, EventKind::TurnFinished { .. });
    all.iter().filter(is_over).count() == times
}

impl Remote {
    async fn goes(&self) {
        self.desk.set_info(|info| info.update.is_restarting = true);
        let info = async || self.net.gateway.index().workers[&self.worker].clone();
        meh_testing::until(info, |info| info.update.is_restarting).await;
        self.link.abort();
        meh_testing::until(info, |info| !info.online).await;
        self.desk.worker().stop().await;
    }

    pub(super) fn comes_back(&self) -> Desk {
        let desk = self.net.desk(self.worker, "gpu-01");
        let (client, linked) = (self.client.clone(), desk.clone());
        tokio::spawn(
            async move { link::stay_linked(client, linked, Default::default(), |_| {}).await },
        );
        desk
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
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_update_holds_is_a_wait_everywhere_and_starts_after_it() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let old = remote.start(FIRST).await;
    settled(remote.desk.worker()).await;

    let hold = Hold::new(remote.desk.worker(), u64::MAX);
    remote
        .desk
        .set_info(|info| info.threads.hold = Some(hold.told()));
    remote.send(old, NEXT).await.unwrap();
    let new = remote.start(NEW).await;
    let is_in_line = async || hold.told().threads;
    meh_testing::until(is_in_line, |held| held.len() == 2).await;
    remote
        .desk
        .set_info(|info| info.threads.hold = Some(hold.told()));
    let held = Doing::Later(Later::Held(HeldBy::Update));
    let is_held = |index: &Index, thread| {
        let listed = index.threads.get(&thread);
        listed.is_some_and(|listed| listed.summary.now().doing == held)
    };
    let both = |index: &Index| [old, new].iter().all(|it| is_held(index, *it));
    until(&mut news, &mut index, both).await;
    assert_eq!(said(&remote.desk, old), [FIRST, NEXT], "it's on its disk");
    assert_eq!(said(&remote.desk, new), [NEW]);

    hold.until_it_restarts();
    remote.goes().await;
    assert!(both(&remote.net.gateway.index()), "it still waits");
    let desk = remote.comes_back();
    let both_ran = async || has_answered(&desk, old, 2) && has_answered(&desk, new, 1);
    meh_testing::until(both_ran, |ran| *ran).await;
    let neither = |index: &Index| ![old, new].iter().any(|it| is_held(index, *it));
    until(&mut news, &mut index, neither).await;
    assert_eq!(said(&desk, old), [FIRST, NEXT]);
    assert_eq!(said(&desk, new), [NEW]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_you_send_while_a_device_restarts_gets_there_once_its_back() {
    let remote = remote().await;
    remote.ready().await;
    let old = remote.start(FIRST).await;
    settled(remote.desk.worker()).await;
    remote.goes().await;

    let start = remote.new_thread(NEW);
    let new = start.id;
    let (app, sender) = (remote.app.clone(), remote.app.clone());
    let starting = tokio::spawn(async move { app.post::<ThreadId>("/v1/threads", &start).await });
    let path = format!("/v1/threads/{old}");
    let send = json!({"do": "send", "content": [Block::text(NEXT)]});
    let sending = tokio::spawn(async move { sender.post::<Value>(&path, &send).await });
    let is_asked = async || {
        let audited = remote.net.gateway.audited(100).unwrap();
        let did = |what: &str| audited.iter().any(|it| it.what.contains(what));
        did(&new.to_string()) && did(&format!("sent a message to thread {old}"))
    };
    meh_testing::until(is_asked, |is_asked| *is_asked).await;
    assert!(!starting.is_finished() && !sending.is_finished());

    let desk = remote.comes_back();
    soon(starting).await.unwrap().unwrap();
    soon(sending).await.unwrap().unwrap();
    let both_ran = async || has_answered(&desk, old, 2) && has_answered(&desk, new, 1);
    meh_testing::until(both_ran, |ran| *ran).await;
    assert_eq!(said(&desk, old), [FIRST, NEXT]);
    assert_eq!(said(&desk, new), [NEW]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_still_gets_there_when_its_app_closes_meanwhile() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start(FIRST).await;
    settled(remote.desk.worker()).await;
    remote.goes().await;
    let (app, path) = (remote.app.clone(), format!("/v1/threads/{thread}"));
    let send = json!({"do": "send", "content": [Block::text(NEXT)]});
    let sending = tokio::spawn(async move { app.post::<Value>(&path, &send).await });
    let is_asked = async || {
        let audited = remote.net.gateway.audited(100).unwrap();
        audited.iter().any(|it| it.what.contains("sent a message"))
    };
    meh_testing::until(is_asked, |is_asked| *is_asked).await;
    sending.abort();
    let desk = remote.comes_back();
    meh_testing::until(async || said(&desk, thread), |said| said.len() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_stays_away_is_offline_and_takes_no_messages() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start(FIRST).await;
    settled(remote.desk.worker()).await;
    remote.goes().await;
    let gateway = &remote.net.gateway;
    let gone = gateway.index().workers[&remote.worker].gone_ms.unwrap();
    let is_restarting = || gateway.index().workers[&remote.worker].update.is_restarting;
    gateway.tick(gone + 5 * 60_000);
    assert!(is_restarting(), "it may still roll back");
    gateway.tick(gone + 6 * 60_000 + 1);
    assert!(!is_restarting());
    let refused = remote.send(thread, NEXT).await.unwrap_err();
    assert_eq!(refused.to_string(), "gpu-01 is offline");
}
