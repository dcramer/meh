use super::*;
use meh_link::{
    answer::Answer,
    api::{Order, Report, What, order},
};

const API: &str = "https://github.com/acme/api.git";

fn from(remote: &str) -> Value {
    json!({"id": ProjectId::made_at(1), "from": {"remote": remote}})
}

fn at(worker: DeviceId, path: &str) -> Value {
    json!({"id": ProjectId::made_at(1), "from": {"worker": worker, "path": path}})
}

async fn add(app: &Client, project: &Value) -> ProjectId {
    app.post("/v1/projects", project).await.unwrap()
}

impl Net {
    pub fn projects(&self) -> std::collections::BTreeMap<ProjectId, meh_link::shared::Project> {
        self.gateway.index().state.projects
    }

    fn folder(&self, name: &str, remote: Option<&str>) -> String {
        let folder = self.dir.join(name);
        std::fs::create_dir_all(folder.join("src")).unwrap();
        git(&folder, "init -q -b main");
        if let Some(remote) = remote {
            git(&folder, &format!("remote add origin {remote}"));
        }
        let folder = folder.canonicalize().unwrap();
        folder.display().to_string()
    }
}

async fn has_in_work(app: &Client, remote: &str) {
    let id = ProjectId::made_at(1);
    let (name, remote) = ("site".to_owned(), Some(remote.to_owned()));
    let group = Some("Work".to_owned());
    let ops = [
        Op::Project { id, name },
        Op::ProjectRemote { id, remote },
        Op::ProjectGroup { id, group },
    ];
    change(app, ops).await;
}

pub async fn uses(remote: &Remote, project: ProjectId) {
    let gateway = &remote.net.gateway;
    meh_testing::until(
        async || gateway.index().workers[&remote.worker].projects.has.clone(),
        |projects| projects.contains(&project),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_that_add_one_repository_at_once_make_one_project() {
    let r = remote().await;
    drop(r.ready().await);
    let desktop = r.net.join("desktop", DeviceKind::App).await;
    let before = r.net.projects().len();
    let (one, other) = (from(API), from("git@github.com:acme/api.git"));
    let added = tokio::join!(add(&r.app, &one), add(&desktop, &other));
    assert_eq!(added.0, added.1);
    assert_eq!(r.net.projects()[&added.0].name, "api");
    assert_eq!(r.net.projects().len(), before + 1);

    for (n, remote) in [None, Some("https://github.com/acme/web")]
        .into_iter()
        .enumerate()
    {
        let folder = r.net.folder(&format!("both-{n}"), remote);
        let inside = format!("{folder}/src");
        let (one, other) = (at(r.worker, &folder), at(r.worker, &inside));
        let added = tokio::join!(add(&r.app, &one), add(&desktop, &other));
        assert_eq!(added.0, added.1, "{remote:?}");
        assert_eq!(r.net.projects().len(), before + 2 + n);
        uses(&r, added.0).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn adding_again_answers_with_the_project_thats_there() {
    let r = remote().await;
    drop(r.ready().await);
    let with = r.net.folder("web", Some("https://github.com/acme/web"));
    let without = r.net.folder("notes", None);
    for first in [from(API), at(r.worker, &with), at(r.worker, &without)] {
        let id = add(&r.app, &first).await;
        assert_eq!(json!(id), first["id"]);
        let there = r.net.projects();
        assert_eq!(add(&r.app, &first).await, id, "the answer was lost");
        let mut later = first;
        later["id"] = json!(ProjectId::made_at(2));
        assert_eq!(add(&r.app, &later).await, id, "someone adds it again");
        assert_eq!(r.net.projects(), there);
    }

    let gone = from("https://github.com/acme/old");
    let id = add(&r.app, &gone).await;
    change(&r.app, [Op::ProjectGone { id }]).await;
    let why = refusal(r.app.post("/v1/projects", &gone).await);
    assert!(why.contains("was removed"), "{why}");

    let id = add(&r.app, &at(r.worker, &without)).await;
    change(&r.app, [Op::ProjectGone { id }]).await;
    let new = add(&r.app, &at(r.worker, &without)).await;
    assert_ne!(new, id, "a removed one isn't what it's used for");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_joins_the_group_of_its_owners_projects() {
    let r = remote().await;
    drop(r.ready().await);
    has_in_work(&r.app, "git@github.com:acme/site.git").await;
    let folder = r.net.folder("typed", Some(API));
    let id = add(&r.app, &at(r.worker, &folder)).await;
    let project = &r.net.projects()[&id];
    assert_eq!(project.name, "typed");
    assert_eq!(project.remote.as_deref(), Some(API));
    assert_eq!(project.group.as_deref(), Some("Work"));
    uses(&r, id).await;
    let did = r.net.gateway.audited(4).unwrap();
    let did: Vec<_> = did.into_iter().rev().map(|it| it.what).collect();
    let used = format!("used {folder} for project {id} on gpu-01");
    let others = ["added project typed", "set where typed is cloned from"];
    let grouped = "put the project typed in the group Work";
    assert_eq!(did, [&used, others[0], others[1], grouped]);

    let nowhere = at(r.worker, "/nowhere/at/all");
    let there = r.net.projects();
    let refused = r.app.post::<Value>("/v1/projects", &nowhere).await;
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::NotARepository);
    assert_eq!(message, "/nowhere/at/all isn't a git repository");
    assert_eq!(r.net.projects(), there);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_a_worker_brings_joins_its_owners_group_too() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let its_remote = Op::ProjectRemote {
        id: remote.project,
        remote: Some(API.into()),
    };
    change(&remote.app, [its_remote]).await;
    let thread = remote.start("one").await;
    let idle = |index: &Index| {
        let its = index.threads.get(&thread);
        its.is_some_and(|its| its.summary.mark() == Mark::Idle)
            && index.state.projects[&remote.project].remote.is_some()
    };
    until(&mut news, &mut index, idle).await;

    let (_new, app, client) = moved_to_a_new_gateway(&remote, "gpu-01").await;
    has_in_work(&app, "https://github.com/acme/site").await;
    let _link = link_to(&client, &remote.desk);
    let mut news = app.stream::<News>("/v1/news").await.unwrap();
    let mut index = Index::default();
    let here = |index: &Index| index.state.projects.contains_key(&remote.project);
    until(&mut news, &mut index, here).await;
    let brought = &index.state.projects[&remote.project];
    assert_eq!(brought.group.as_deref(), Some("Work"));
}

pub struct ByHand {
    pub gateway: Gateway,
    pub worker: DeviceId,
    pub link: u64,
    orders: mpsc::UnboundedReceiver<Order>,
}

impl ByHand {
    pub async fn new(net: &Net) -> Self {
        let worker = net.join("gpu-01", DeviceKind::Computer).await;
        let (gateway, worker) = (net.gateway.clone(), worker.paired().device);
        let (link, orders) = gateway.link(worker);
        Self {
            gateway,
            worker,
            link,
            orders,
        }
    }

    pub async fn asked(&mut self) -> Order {
        soon(async {
            loop {
                let order = self.orders.recv().await.unwrap();
                if order.device.is_some() {
                    return order;
                }
            }
        })
        .await
    }

    pub fn answers(&self, order: &Order, result: Answer) {
        let order = order.id;
        let answer = vec![Report::Answer { order, result }];
        self.gateway.report(self.worker, self.link, answer).unwrap();
    }

    async fn sees(&mut self, remote: &str) {
        let order = self.asked().await;
        assert!(matches!(order.what, What::LookAtFolder(_)), "{order:?}");
        let repository = json!({"name": "api", "remote": remote});
        let seen = json!({"path": "/srv/api", "repository": repository});
        self.answers(&order, Ok(seen));
    }

    async fn told_to_use(&mut self) -> (Order, ProjectId) {
        let order = self.asked().await;
        let What::Worker(order::Worker {
            command: WorkerCommand::Checkout(checkout),
        }) = &order.what
        else {
            panic!("{order:?}");
        };
        assert_eq!(checkout.path, "/srv/api");
        let project = checkout.project;
        (order, project)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_goes_to_the_project_someone_else_added_meanwhile() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut worker = ByHand::new(&net).await;
    let folder = at(worker.worker, "/srv/api");
    let (asker, asked) = (app.clone(), folder.clone());
    let adding = tokio::spawn(async move { add(&asker, &asked).await });
    worker.sees(API).await;
    let (order, first) = worker.told_to_use().await;
    assert_eq!(json!(first), folder["id"]);
    assert!(net.projects().is_empty(), "not before the worker has it");
    let theirs = add(&app, &from("git@github.com:acme/api")).await;
    worker.answers(&order, Ok(Value::Null));
    let (order, then) = worker.told_to_use().await;
    assert_eq!(then, theirs);
    worker.answers(&order, Ok(Value::Null));
    assert_eq!(soon(adding).await.unwrap(), theirs);
    assert_eq!(net.projects().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_added_whole_or_not_at_all() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut worker = ByHand::new(&net).await;
    let folder = at(worker.worker, "/srv/api");
    let adding = |folder: &Value| {
        let (app, folder) = (app.clone(), folder.clone());
        tokio::spawn(async move { app.post::<Value>("/v1/projects", &folder).await })
    };

    let asked = adding(&folder);
    worker.sees(API).await;
    let (order, _) = worker.told_to_use().await;
    worker.answers(&order, Err("the disk is full".into()));
    assert_eq!(refusal(soon(asked).await.unwrap()), "the disk is full");
    assert!(net.projects().is_empty());

    let asked = adding(&folder);
    worker.sees(API).await;
    let (order, id) = worker.told_to_use().await;
    asked.abort();
    let _ = asked.await;
    worker.answers(&order, Ok(Value::Null));
    meh_testing::until(async || net.projects(), |all| all.contains_key(&id)).await;

    let device = app.paired().device;
    let gateway = net.gateway.clone();
    let add = serde_json::from_value(at(worker.worker, "/srv/api")).unwrap();
    let asked = tokio::spawn(async move { gateway.add_project(device, add).await });
    worker.sees("https://github.com/acme/web").await;
    let (order, id) = worker.told_to_use().await;
    net.gateway.set(Op::DeviceGone { id: device }).unwrap();
    worker.answers(&order, Ok(Value::Null));
    assert!(soon(asked).await.unwrap().is_err());
    assert!(!net.projects().contains_key(&id), "it was removed by then");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_from_before_folders_could_be_looked_at_needs_an_update() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let client = net.join("gpu-01", DeviceKind::Computer).await;
    let worker = client.paired().device;
    let desk = net.desk(worker, "gpu-01");
    let (session, mut reports) = desk.open();
    let (link, mut orders) = net.gateway.link(worker);
    let gateway = net.gateway.clone();
    tokio::spawn(async move {
        while let Some(report) = reports.recv().await {
            gateway.report(worker, link, vec![report]).unwrap();
        }
    });
    tokio::spawn(async move {
        while let Some(order) = orders.recv().await {
            let mut order = json!(order);
            if order["what"] == "look_at_folder" {
                order["what"] = json!("something_newer");
            }
            match serde_json::from_value::<Order>(order.clone()) {
                Ok(order) => session.take(order).await,
                Err(_) => session.refuse(&order).await,
            }
        }
    });
    let folder = at(worker, &net.folder("api", Some(API)));
    let refused = soon(app.post::<Value>("/v1/projects", &folder)).await;
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::DeviceTooOld);
    assert_eq!(message, "that device's meh needs an update first");
    assert!(net.projects().is_empty());
    let away = at(DeviceId::made_at(9), "/srv/api");
    let error = app.post::<Value>("/v1/projects", &away).await.unwrap_err();
    assert_eq!(error.to_string(), "that device is offline");
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_added_twice_are_one_profile_each() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let account = |email: &str| {
        let account = Account::Subscription {
            email: Some(email.into()),
            plan: None,
        };
        json!({"id": ProfileId::made_at(1), "harness": Harness::Codex, "account": account})
    };
    let both = |group: Value| {
        let accounts = ["dana@acme.dev", "sam@client.co"].map(account);
        json!({"accounts": accounts, "group": group})
    };
    let post = async |app: &Client, add: &Value| {
        let ids = app.post::<Vec<ProfileId>>("/v1/profiles", add).await;
        ids.unwrap()
    };
    let (one, other) = (both(json!("Work")), both(json!("Work")));
    let (ids, same) = tokio::join!(post(&app, &one), post(&desktop, &other));
    assert_eq!(ids, same);
    assert_eq!(post(&app, &both(Value::Null)).await, ids);
    let profiles = net.gateway.index().state.profiles;
    let of = |id| (profiles[id].name.as_str(), profiles[id].group.as_deref());
    assert_eq!(of(&ids[0]), ("Codex", Some("Work")));
    assert_eq!(of(&ids[1]), ("Codex (client.co)", Some("Work")));
    assert_eq!(profiles.len(), 2);

    let id = ids[0];
    change(&app, [Op::ProfileGone { id }]).await;
    let mut again = account("dana@acme.dev");
    again["id"] = json!(id);
    let again = json!({"accounts": [again]});
    let why = refusal(app.post("/v1/profiles", &again).await);
    assert!(why.contains("was removed"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_a_worker_brings_gets_a_name_of_its_own() {
    let net = Net::new().await;
    let worker = ByHand::new(&net).await;
    let codex = |email: &str| meh_link::shared::Profile {
        name: "Codex".into(),
        harness: Harness::Codex,
        account: Account::Subscription {
            email: Some(email.into()),
            plan: None,
        },
        group: None,
    };
    let ids = [1, 2].map(ProfileId::made_at);
    let brought = ids
        .into_iter()
        .zip(["dana@acme.dev", "sam@client.co"].map(codex));
    let hello = Report::Hello {
        info: Default::default(),
        threads: Default::default(),
        projects: Default::default(),
        profiles: brought.collect(),
    };
    let taken = worker
        .gateway
        .report(worker.worker, worker.link, vec![hello]);
    assert!(taken.unwrap());
    let profiles = net.gateway.index().state.profiles;
    let names = ids.map(|id| profiles[&id].name.clone());
    assert_eq!(names, ["Codex", "Codex (client.co)"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_client_adds_projects_and_profiles() {
    let net = Net::new().await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let its_own = at(worker.paired().device, "/srv/api");
    let new = json!({"worker": worker.paired().device, "name": "api"});
    let new = json!({"id": ProjectId::made_at(1), "from": new});
    let none = json!({"accounts": []});
    for (path, body) in [
        ("/v1/projects", from(API)),
        ("/v1/projects", its_own),
        ("/v1/projects", new),
        ("/v1/profiles", none),
    ] {
        let why = refusal(worker.post(path, &body).await);
        assert!(why.contains("only a client"), "{path}: {why}");
    }
    let app = net.join("laptop", DeviceKind::App).await;
    for nothing in [" ", "hello"] {
        let why = refusal(app.post("/v1/projects", &from(nothing)).await);
        assert!(why.contains("address"), "{why}");
    }
    let id = add(&app, &from(&format!(" {API} "))).await;
    assert_eq!(net.projects()[&id].remote.as_deref(), Some(API));
}

#[tokio::test]
async fn a_device_that_doesnt_answer_holds_up_the_next_folder_for_a_minute() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut worker = ByHand::new(&net).await;
    let adding = |path: &str| {
        let add = serde_json::from_value(at(worker.worker, path)).unwrap();
        let (gateway, device) = (net.gateway.clone(), app.paired().device);
        tokio::spawn(async move { gateway.add_project(device, add).await })
    };
    let (stuck, next) = (adding("/guarded"), adding("/srv/api"));
    tokio::time::pause();
    let began = tokio::time::Instant::now();
    let first = worker.asked().await;
    let error = stuck.await.unwrap().unwrap_err();
    assert_eq!(error.to_string(), "gpu-01 took too long to answer");
    assert!(began.elapsed() < Duration::from_secs(70));
    tokio::time::resume();
    worker.sees(API).await;
    let (order, id) = worker.told_to_use().await;
    worker.answers(&first, Ok(Value::Null));
    worker.answers(&order, Ok(Value::Null));
    assert_eq!(next.await.unwrap().unwrap(), id);
}

#[tokio::test(flavor = "multi_thread")]
async fn of_two_checkouts_an_agent_worked_in_the_newest_is_used() {
    let r = remote().await;
    drop(r.ready().await);
    let folders =
        ["user/older", "user/newest", "user/oldest"].map(|at| r.net.folder(at, Some(API)));
    for (folder, age) in folders.iter().zip([2, 3, 1]) {
        let head = std::fs::File::open(format!("{folder}/.git/HEAD")).unwrap();
        let then = std::time::UNIX_EPOCH + Duration::from_secs(age);
        head.set_modified(then).unwrap();
    }
    let worked_in = folders.each_ref().map(std::path::PathBuf::from);
    crate::an_agent_worked_in(&r.net.dir.join("user"), worked_in);
    let id = add(&r.app, &from(API)).await;
    uses(&r, id).await;
    let worker = r.desk.worker();
    let its: std::collections::BTreeMap<ProjectId, String> = worker.setting("checkouts").unwrap();
    assert_eq!(its[&id], folders[1]);
}
