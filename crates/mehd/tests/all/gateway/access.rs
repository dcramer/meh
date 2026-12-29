use super::*;
use meh_link::{
    api::{
        Scope,
        devices::GetReport,
        members::{Leave, RemoveDevice, ResumeDevice, SuspendDevice, TurnScope},
        notifications::{ListNotifications, SeeNotifications},
        settings::ChangeSettings,
    },
    trust_alert::TrustAlert,
};

const ONLY_THREADS: &str = "a phone can't do that";

async fn phone_code(by: &Client) -> NewCode {
    let kind = Some(DeviceKind::Phone);
    by.ask(MakeCode { kind }).await.unwrap()
}

pub(super) async fn phone(net: &Net, by: &Client) -> Client {
    let code = phone_code(by).await;
    net.join_with(code, "phone", DeviceKind::Phone).await
}

fn id_of(who: &Client) -> DeviceId {
    who.paired().device
}

#[track_caller]
fn is_refused<T: std::fmt::Debug>(answer: Result<T, ClientError>) {
    let why = refusal(answer);
    assert!(why.contains(ONLY_THREADS), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_manages_the_gateway_changes_settings_but_anyone_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let device = id_of(&laptop);
    let off = || ChangeSettings {
        changes: vec![Change::AutomaticUpdates { on: false }],
    };
    let resume = |device| ResumeDevice {
        device,
        since_ms: None,
    };
    for who in [&phone, &worker] {
        let own = id_of(who);
        for (what, refused) in [
            ("settings", who.ask(off()).await),
            ("another", who.ask(RemoveDevice { device }).await),
            ("itself", who.ask(resume(own)).await),
            ("suspending", who.ask(SuspendDevice { device }).await),
        ] {
            let Err(ClientError::Refused { code, .. }) = refused else {
                panic!("{what}: {refused:?}");
            };
            assert_eq!(code, ErrorCode::Refused, "{what}");
        }
        who.ask(Leave {}).await.unwrap();
        assert!(!net.gateway.index().state.devices.contains_key(&own));
        assert!(who.ask(Leave {}).await.is_err(), "it isn't one any more");
    }
    assert!(!net.gateway.index().state.no_updates);
    laptop.ask(off()).await.unwrap();
    assert!(net.gateway.index().state.no_updates);
    laptop.ask(RemoveDevice { device }).await.unwrap();
    assert!(!net.gateway.index().state.devices.contains_key(&device));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_for_one_kind_of_device_lets_nothing_else_in() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let all = [
        DeviceKind::App,
        DeviceKind::Script,
        DeviceKind::Computer,
        DeviceKind::Phone,
    ];
    for only in [DeviceKind::Phone, DeviceKind::Computer] {
        let made = laptop.ask(MakeCode { kind: Some(only) }).await.unwrap();
        let code = made.code.0.parse().unwrap();
        let before = net.gateway.index().state.devices;
        for kind in all.into_iter().filter(|kind| *kind != only) {
            let introduction = Introduction {
                id: DeviceId::made_at(1),
                key: DeviceKey::generate().public(),
                name: "thief".into(),
                kind,
            };
            let refused = client::pair(&net.address, &code, introduction).await;
            let why = refusal(refused.map(|_| ()));
            assert!(why.contains("another kind of device"), "{why}");
        }
        assert_eq!(net.gateway.index().state.devices, before);
        net.join_with(made, "the right one", only).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_isnt_somebody_who_can_say_whats_yours() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let is_new = |who: &Client| {
        let device = &net.gateway.index().state.devices[&id_of(who)];
        device.concerns.contains_key(&TrustAlert::Joined)
    };
    assert!(!is_new(&phone), "the laptop let it in");
    let gone = Asks::RemoveDevice(id_of(&laptop));
    change(&laptop, [gone]).await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(!is_new(&laptop), "a phone couldn't have answered");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reads_starts_and_answers_threads() {
    let remote = remote().await;
    drop(remote.ready().await);
    let phone = phone(&remote.net, &remote.app).await;
    let mut news = phone.follow(FollowNews::OURS).await.unwrap();
    news.next().await.unwrap();
    let start = StartThread {
        id: ThreadId::made_at(1),
        on: Where::Anywhere,
        project: remote.project,
        profile: remote.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("one")],
        parent: None,
        sender: None,
        title: None,
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let thread = phone.ask(start).await.unwrap().thread;
    let is_listed = async || remote.net.gateway.index().threads.contains_key(&thread);
    meh_testing::until(is_listed, |is_listed| *is_listed).await;

    let id = MessageId::made_at(2);
    let content = vec![Block::text("two")];
    let send = SendMessage {
        thread,
        id,
        content,
        seen: None,
    };
    phone.ask(send).await.unwrap();
    settled(remote.local_device.worker()).await;
    let log = ListEvents {
        thread,
        after: 0,
        limit: None,
        whole: false,
        widgets: false,
    };
    assert!(!phone.ask(log).await.unwrap().items.is_empty());
    let turns = ListTurns {
        thread,
        before: None,
        limit: None,
        widgets: false,
    };
    let seq = phone.ask(turns).await.unwrap().turns[0].first;
    phone.ask(ReadTurn { thread, seq }).await.unwrap();
    let trail = phone.ask(ReadTrail { thread }).await.unwrap();
    assert!(!trail.asks.is_empty());
    let follow = FollowThread {
        thread,
        after: 0,
        turns: None,
        widgets: false,
        widgets_after: None,
    };
    phone.follow(follow).await.unwrap();
    let words = SearchThreads {
        words: "one".into(),
        project: None,
        file: None,
    };
    phone.follow(words).await.unwrap();
    phone.ask(ListNotifications::default()).await.unwrap();
    phone.ask(SeeNotifications {}).await.unwrap();

    is_refused(phone.ask(ListPanels { thread }).await);
    is_refused(phone.ask(DeleteThread { thread }).await);

    let title = "mine".to_owned();
    phone
        .ask(RenameThread {
            thread,
            title,
            was: None,
        })
        .await
        .unwrap();
    phone.ask(ArchiveThread { thread }).await.unwrap();
    phone.ask(RestoreThread { thread }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_manages_profiles_without_admin_access() {
    use meh_link::api::profiles::{
        AddProfile, GroupProfile, ProfileSource, RemoveProfile, RenameProfile,
    };
    use meh_proto::profile::{Account, Harness};

    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let id = ProfileId::made_at(1);
    let added = phone
        .ask(AddProfile {
            id,
            group: None,
            from: ProfileSource::Found {
                harness: Harness::Antigravity,
                account: Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
            },
        })
        .await
        .unwrap();
    assert_eq!(added, id);
    assert_eq!(net.gateway.index().state.profiles[&id].name, "Antigravity");

    phone
        .ask(RenameProfile {
            profile: id,
            name: "Neon".into(),
        })
        .await
        .unwrap();
    assert_eq!(net.gateway.index().state.profiles[&id].name, "Neon");

    phone
        .ask(GroupProfile {
            profile: id,
            group: Some("Work".into()),
        })
        .await
        .unwrap();
    assert_eq!(
        net.gateway.index().state.profiles[&id].group.as_deref(),
        Some("Work")
    );

    let mut news = phone.follow(FollowNews::OURS).await.unwrap();
    news.next().await.unwrap();
    let turns = |on| TurnScope {
        device: id_of(&phone),
        scope: Scope::Manage,
        on,
    };
    is_refused(phone.ask(turns(false)).await);
    laptop.ask(turns(false)).await.unwrap();
    let mut ends = async || while news.next().await.is_ok() {};
    meh_testing::soon(ends()).await;
    let refused = refusal(phone.ask(RemoveProfile { profile: id }).await);
    assert!(refused.contains("turned off for this device"), "{refused}");
    let index = phone.ask(GetIndex::OURS).await.unwrap();
    assert!(index.device(id_of(&phone)).has_off(Scope::Manage));
    laptop.ask(turns(true)).await.unwrap();

    phone.ask(RemoveProfile { profile: id }).await.unwrap();
    assert!(!net.gateway.index().state.profiles.contains_key(&id));
    let device = net.gateway.id();
    is_refused(phone.ask(GetReport { device }).await);
}
