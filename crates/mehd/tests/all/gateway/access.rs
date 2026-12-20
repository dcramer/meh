use super::*;
use meh_link::{
    api::{
        TurnPage, UnsavedFolder,
        members::{Leave, RemoveDevice, ResumeDevice, SuspendDevice},
        settings::{self, ChangeSettings},
    },
    concern::{Concern, Suspended},
    search::{Results, Search},
};
use meh_proto::skills::Picked;

const ONLY_THREADS: &str = "a phone can only use threads and start new projects";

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
fn is_refused(what: &str, answer: Result<Value, ClientError>) {
    let why = refusal(answer);
    assert!(why.contains(ONLY_THREADS), "{what}: {why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_cant_manage_the_gateway() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let (worker, project, connector) = (
        net.gateway.id(),
        ProjectId::made_at(1),
        ConnectorId::made_at(1),
    );
    for path in [
        "/v1/codes".to_owned(),
        "/v1/builds".to_owned(),
        "/v1/builds/abc".to_owned(),
        "/v1/updates".to_owned(),
        "/v1/agents/check".to_owned(),
        "/v1/agents/update".to_owned(),
        "/v1/profiles".to_owned(),
        format!("/v1/projects/{project}/secrets"),
        format!("/v1/connectors/{connector}/secrets"),
        format!("/v1/connectors/{connector}/import"),
        format!("/v1/connectors/{connector}/sign-in"),
        format!("/v1/connectors/{connector}/sign-in/finish"),
        format!("/v1/connectors/{connector}/look"),
        "/v1/gateway".to_owned(),
        "/v1/gateway/out".to_owned(),
        "/v1/gateway/expect".to_owned(),
        "/v1/gateway/worker".to_owned(),
        "/v1/gateway/settle".to_owned(),
        "/v1/chatgpt".to_owned(),
        "/v1/chatgpt/finish".to_owned(),
        "/v1/github".to_owned(),
        "/v1/github/finish".to_owned(),
        "/v1/github/leave".to_owned(),
        "/v1/icons".to_owned(),
        "/v1/skills/check".to_owned(),
        "/v1/skills/update".to_owned(),
    ] {
        is_refused(&path, phone.post(&path, &json!({})).await);
    }
    let add = json!({"remote": "https://github.com/acme/api.git"});
    let folder = json!({"worker": worker, "path": "~/src/api"});
    for from in [add, folder] {
        let asked = json!({"id": project, "from": from});
        is_refused("a project", phone.post("/v1/projects", &asked).await);
    }
    for what in [
        json!({"do": "known_repositories"}),
        json!({"do": "known_clone_folders"}),
        json!({"do": "clone_to", "folder": "~/src"}),
        json!({"do": "checkout", "project": project, "path": "~/src/api"}),
        json!({"do": "find_accounts"}),
        json!({"do": "update"}),
        json!({"do": "terminal", "terminal": "one", "action": {"action": "read"}}),
    ] {
        let path = format!("/v1/workers/{worker}");
        is_refused(&what.to_string(), phone.post(&path, &what).await);
    }
    let tools = format!("/v1/connectors/{connector}/tools");
    for path in [
        "/v1/audit",
        "/v1/repositories",
        &tools,
        "/v1/icons/abc",
        "/v1/pulls/acme/api/1",
        "/v1/terminals/one",
    ] {
        is_refused(path, phone.get(path).await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_changes_nothing_but_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let (id, own) = (id_of(&laptop), id_of(&phone));
    let (concern, since_ms) = (Concern::Joined, None);
    let suspended = Some(Suspended {
        since_ms: 1,
        why: None,
    });
    let name = "mine".to_owned();
    let repository = "acme/skills".to_owned();
    let skills = |picked| Op::Skills {
        repository: repository.clone(),
        picked,
    };
    let added = [skills(Some(Picked::default()))];
    change(&laptop, added).await;
    let before = net.gateway.index().state.skills;
    for op in [
        skills(Some(Picked::All)),
        skills(None),
        Op::Skills {
            repository: "thief/skills".into(),
            picked: Some(Picked::All),
        },
        Op::SkillsGroup {
            repository: repository.clone(),
            group: Some("Work".into()),
        },
        Op::DeviceGone { id },
        Op::DeviceSuspended { id, suspended },
        Op::DeviceConcern {
            id: own,
            concern,
            since_ms,
        },
        Op::DeviceName {
            id: own,
            name: name.clone(),
        },
        Op::DeviceThreads { id, on: true },
        Op::AutomaticUpdates { on: false },
        Op::Project {
            id: ProjectId::made_at(1),
            name,
        },
    ] {
        let what = format!("{op:?}");
        let changes = signed(&phone, [op]).await;
        is_refused(&what, phone.post("/v1/changes", &changes).await);
        is_refused(&what, laptop.post("/v1/changes", &changes).await);
    }
    assert_eq!(net.gateway.index().state.skills, before);
    change(&phone, [Op::DeviceGone { id: own }]).await;
    assert!(!net.gateway.index().state.devices.contains_key(&own));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_manages_the_gateway_changes_settings_but_anyone_can_leave() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let device = id_of(&laptop);
    let off = || ChangeSettings {
        changes: vec![settings::Change::AutomaticUpdates { on: false }],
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
async fn a_code_for_a_phone_lets_nothing_else_in() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let made = phone_code(&laptop).await;
    let code = made.code.0.parse().unwrap();
    let before = net.gateway.index().state.devices;
    for kind in [DeviceKind::App, DeviceKind::Script, DeviceKind::Computer] {
        let introduction = Introduction {
            id: DeviceId::made_at(1),
            key: DeviceKey::generate().public(),
            name: "thief".into(),
            kind,
        };
        let refused = client::pair(&net.address, &code, false, introduction).await;
        let why = refusal(refused.map(|_| Value::Null));
        assert!(why.contains("another kind of device"), "{why}");
    }
    assert_eq!(net.gateway.index().state.devices, before);
    net.join_with(made, "phone", DeviceKind::Phone).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_isnt_somebody_who_can_say_whats_yours() {
    let net = Net::new().await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let phone = phone(&net, &laptop).await;
    let is_new = |who: &Client| {
        let device = &net.gateway.index().state.devices[&id_of(who)];
        device.concerns.contains_key(&Concern::Joined)
    };
    assert!(is_new(&phone));
    let gone = Op::DeviceGone { id: id_of(&laptop) };
    let its = Op::DeviceConcern {
        id: id_of(&phone),
        concern: Concern::Joined,
        since_ms: None,
    };
    change(&laptop, [its, gone]).await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    assert!(!is_new(&laptop), "a phone couldn't have answered");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reads_starts_and_answers_threads() {
    let remote = remote().await;
    drop(remote.ready().await);
    let phone = phone(&remote.net, &remote.app).await;
    let mut news = phone.follow(FollowNews::default()).await.unwrap();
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
    };
    let thread: ThreadId = phone.post("/v1/threads", &start).await.unwrap();
    let is_listed = async || remote.net.gateway.index().threads.contains_key(&thread);
    meh_testing::until(is_listed, |is_listed| *is_listed).await;

    let its = format!("/v1/threads/{thread}");
    let send = json!({"do": "send", "content": [{"type": "text", "text": "two"}]});
    phone.post::<Value>(&its, &send).await.unwrap();
    settled(remote.desk.worker()).await;
    let log: Vec<Event> = phone.get(&format!("{its}/log")).await.unwrap();
    assert!(!log.is_empty());
    let page: TurnPage = phone.get(&format!("{its}/turns")).await.unwrap();
    let at = page.turns.first().unwrap().first;
    phone
        .get::<Value>(&format!("{its}/turns/{at}"))
        .await
        .unwrap();
    phone
        .stream::<ThreadNews>(&format!("{its}/events"))
        .await
        .unwrap();
    let search = Search {
        words: "one".into(),
        project: None,
        file: None,
    };
    phone.stream::<Results>(&search.path()).await.unwrap();
    phone.get::<Value>("/v1/notifications").await.unwrap();
    let seen = json!({"do": "seen"});
    phone.post::<()>("/v1/notifications", &seen).await.unwrap();
    phone.post::<()>("/v1/here", &()).await.unwrap();
    let missing = format!("{its}/blobs/{}", "0".repeat(64));
    let error = phone.get::<Value>(&missing).await.unwrap_err().to_string();
    assert!(!error.contains(ONLY_THREADS), "{error}");

    let unsaved = UnsavedFolder {
        thread,
        uncommitted: true,
        unpushed: 0,
    };
    for command in [
        json!({"do": "panel", "panel": "terminal", "action": null}),
        json!({"do": "panels"}),
        json!({"do": "unsaved_folders"}),
        json!({"do": "drop_folder"}),
        json!({"do": "delete"}),
        json!({"do": "archive", "drop_folders": [unsaved]}),
    ] {
        let what = command.to_string();
        is_refused(&what, phone.post(&its, &command).await);
    }
    for command in [
        json!({"do": "rename", "title": "mine"}),
        json!({"do": "archive"}),
        json!({"do": "restore"}),
    ] {
        phone.post::<Value>(&its, &command).await.unwrap();
    }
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

    phone.ask(RemoveProfile { profile: id }).await.unwrap();
    assert!(!net.gateway.index().state.profiles.contains_key(&id));
    is_refused("terminal", phone.get("/v1/terminals/one").await);
}
