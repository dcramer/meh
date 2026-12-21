use super::{
    load::{comes_back, leaves},
    *,
};
use meh_link::api::{
    Report, WorkerInfo,
    agents::{self, Has, ModelsSaid, has},
};
use rusqlite::Connection;

fn said_by(index: &Index, profile: ProfileId) -> Vec<DeviceId> {
    let models = index.models.get(&profile).into_iter();
    models.flat_map(|its| its.said_by.iter().copied()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_which_models_it_has_also_for_a_key_its_lent() {
    let agents = install::Agents {
        installed: [Harness::Codex].into(),
        versions: [(
            Harness::Codex,
            AgentVersion {
                version: "0.200.0".into(),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let mut remote = remote().await;
    *remote.net.echoes.agents.lock().unwrap() = Some(agents);
    let (mut news, mut index) = remote.ready().await;
    let (worker, plan) = (remote.worker, remote.profile);
    until(&mut news, &mut index, |index| {
        said_by(index, plan) == [worker]
    })
    .await;
    assert_eq!(index.models[&plan].all[0].model.id, "big-1");
    assert!(remote.desk.without_current_models().is_empty());

    let typed = AddProfile {
        id: ProfileId::made_at(1),
        group: None,
        from: ProfileSource::Key {
            device: worker,
            harness: Harness::Codex,
            key: Hidden("sk-good-4f2a".into()),
        },
    };
    let key = remote.app.ask(typed).await.unwrap();
    until(&mut news, &mut index, |index| {
        said_by(index, key) == [worker]
    })
    .await;
    assert!(remote.desk.without_current_models().is_empty());
    let kept = async || {
        let kept = Store::open(&remote.net.dir.join("gpu-01/threads.db")).unwrap();
        kept.setting::<BTreeMap<ProfileId, ModelsSaid>>("models")
            .unwrap()
    };
    let kept = meh_testing::until(kept, |kept| kept.contains_key(&key)).await;
    assert_eq!(kept[&key].agent, "0.200.0");
    assert_eq!(
        kept.len(),
        1,
        "its own sign-ins are kept with their account"
    );

    let newer = install::Agents {
        installed: [Harness::Codex].into(),
        versions: [(
            Harness::Codex,
            AgentVersion {
                version: "0.201.0".into(),
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    *remote.net.echoes.agents.lock().unwrap() = Some(newer);
    let lacking = async || remote.desk.without_current_models();
    meh_testing::until(lacking, |lacking| *lacking == [plan, key].into()).await;
    remote.desk.look_for_models_of(&[plan, key].into()).await;
    assert!(remote.desk.without_current_models().is_empty());
    let kept = Store::open(&remote.net.dir.join("gpu-01/threads.db")).unwrap();
    let kept: BTreeMap<ProfileId, ModelsSaid> = kept.setting("models").unwrap();
    assert_eq!(kept[&key].agent, "0.201.0");

    leaves(&remote, &mut news, &mut index).await;
    let known = has(&index, worker, key, "big-1");
    assert_eq!(known, Has::Yes, "also while it's off");
    comes_back(&mut remote);
    let online = |index: &Index| index.workers[&worker].online;
    until(&mut news, &mut index, online).await;
    remote.desk.sign_in_changed(plan, false);
    until(&mut news, &mut index, |index| {
        !index.workers[&worker].agents.profiles.contains(&plan)
    })
    .await;
    assert_eq!(said_by(&index, key), [worker]);
    change(&remote.net.itself(), [Asks::RemoveProfile(key)]).await;
    until(&mut news, &mut index, |index| {
        said_by(index, key).is_empty()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_the_gateway_couldnt_keep_is_said_again_when_the_device_is_back() {
    let mut remote = remote().await;
    let database = Connection::open(remote.net.dir.join("atlas/gateway.db")).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON models
                  BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(refuse).unwrap();
    let (mut news, mut index) = remote.ready().await;
    finds_accounts(&remote.app, remote.worker).await;
    assert!(remote.net.gateway.index().models.is_empty());

    database.execute_batch("DROP TRIGGER refuse").unwrap();
    leaves(&remote, &mut news, &mut index).await;
    comes_back(&mut remote);
    let said = |index: &Index| said_by(index, remote.profile) == [remote.worker];
    until(&mut news, &mut index, said).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_a_device_doesnt_have_is_refused_there() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let gateway = &remote.net.gateway;
    let newer = remote.net.join("gpu-02", DeviceKind::Computer).await;
    let newer = newer.paired().device;
    let (link, _orders) = gateway.link(newer);
    let hello = Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: BTreeMap::new(),
        there: Default::default(),
        parts: 0,
    };
    let model = Model {
        id: "big-2".into(),
        name: "Big 2".into(),
        description: String::new(),
        efforts: vec![],
        default_effort: None,
        is_default: true,
        is_older: false,
    };
    let its = ModelsSaid {
        agent: "9.0.0".into(),
        models: vec![model],
    };
    let models = Report::Models {
        models: [(remote.profile, its)].into(),
    };
    gateway.report(newer, link, vec![hello, models]).unwrap();
    let both = |index: &Index| said_by(index, remote.profile).len() == 2;
    until(&mut news, &mut index, both).await;
    let usual = agents::usual(&index, remote.project, remote.profile, &Where::Anywhere);
    assert_eq!(usual.model, "big-1", "gpu-02 can't get this project");

    let choice = ModelChoice {
        model: "big-2".into(),
        effort: None,
    };
    let start = StartThread {
        id: ThreadId::made_at(1),
        on: Where::Computer { id: remote.worker },
        project: remote.project,
        profile: remote.profile,
        choice: choice.clone(),
        content: vec![Block::text("Hello")],
        parent: None,
        sender: None,
        title: None,
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
    };
    let refused = remote.app.ask(start).await;
    let is_no_model = |refused: ClientError| match refused {
        ClientError::Refused { code, message } => {
            assert_eq!(code, ErrorCode::NoModel);
            assert_eq!(message, "Big 2 isn't on gpu-01 yet");
        }
        other => panic!("{other}"),
    };
    is_no_model(refused.unwrap_err());
    assert!(gateway.index().threads.is_empty());

    let thread = remote.start("Hello").await;
    let tools = Tools::new();
    tools.connect(remote.desk.clone());
    let below = async |model: &str| {
        let start = json!({"prompt": "Check it", "model": model});
        tools.run(thread, "thread_start", start).await
    };
    let refused = below("big-2").await.unwrap_err().to_string();
    assert!(refused.contains("Big 2 isn't on gpu-01 yet"), "{refused}");
    assert_eq!(gateway.index().threads.len(), 1);
    below("big-1").await.unwrap();
    until(&mut news, &mut index, |index| index.threads.len() == 2).await;
    let choose = async |thread, choice| {
        remote
            .app
            .ask(ChooseModel {
                thread,
                choice,
                was: None,
            })
            .await
    };
    let refused = choose(thread, choice).await;
    is_no_model(refused.unwrap_err());
    let has_it = ModelChoice {
        model: "big-1".into(),
        effort: None,
    };
    choose(thread, has_it).await.unwrap();

    let default = ModelChoice {
        model: agents::EVERY_DEVICE_TAKES.into(),
        effort: None,
    };
    let start = StartThread {
        id: ThreadId::made_at(2),
        on: Where::Computer { id: remote.worker },
        project: remote.project,
        profile: remote.profile,
        choice: default.clone(),
        content: vec![Block::text("Default")],
        parent: None,
        sender: None,
        title: None,
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
    };
    let started = remote.app.ask(start).await.unwrap().thread;
    until(&mut news, &mut index, |index| {
        index.threads.contains_key(&started)
    })
    .await;
    assert_eq!(index.threads[&started].summary.choice.model, "big-1");
    assert_eq!(
        index.threads[&started].summary.choice.effort.as_deref(),
        Some("high")
    );

    let slower = ModelChoice {
        model: "big-1".into(),
        effort: Some("low".into()),
    };
    choose(started, slower).await.unwrap();
    until(&mut news, &mut index, |index| {
        index.threads[&started].summary.choice.effort.as_deref() == Some("low")
    })
    .await;
    choose(started, default).await.unwrap();
    until(&mut news, &mut index, |index| {
        index.threads[&started].summary.choice.effort.as_deref() == Some("high")
    })
    .await;
    assert_eq!(index.threads[&started].summary.choice.model, "big-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subthread_waits_while_the_gateway_is_away() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let parent = remote.start("Hello").await;
    leaves(&remote, &mut news, &mut index).await;
    let tools = Tools::new();
    tools.connect(remote.desk.clone());
    let starts = async move {
        let start = json!({"prompt": "Check it"});
        tools.run(parent, "thread_start", start).await
    };
    let starting = tokio::spawn(starts);
    comes_back(&mut remote);
    soon(starting).await.unwrap().unwrap();
}
