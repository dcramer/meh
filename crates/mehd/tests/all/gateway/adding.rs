use super::*;
use meh_link::{
    api::{
        GatewayEnvelope, GatewayRequest, Report, gateway_rpc,
        projects::{AddProject, AddProjectFrom},
    },
    rpc::RpcResult,
};

const API: &str = "https://github.com/acme/api.git";

fn from(remote: &str) -> AddProject {
    let remote = remote.to_owned();
    AddProject {
        project: ProjectId::made_at(1),
        from: AddProjectFrom::Remote { remote },
    }
}

fn at(device: DeviceId, path: &str) -> AddProject {
    let path = path.to_owned();
    AddProject {
        project: ProjectId::made_at(1),
        from: AddProjectFrom::Folder { device, path },
    }
}

async fn add(app: &Client, project: &AddProject) -> ProjectId {
    app.ask(project.clone()).await.unwrap().project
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
    let (name, remote) = ("site".to_owned(), remote.to_owned());
    let group = Some("Work".to_owned());
    let ops = [
        Asks::Cloned { id, name, remote },
        Asks::Set(Change::Group {
            of: Grouped::Project(id),
            group,
        }),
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
        assert_eq!(id, first.project);
        let there = r.net.projects();
        assert_eq!(add(&r.app, &first).await, id, "the answer was lost");
        let mut later = first;
        later.project = ProjectId::made_at(2);
        assert_eq!(add(&r.app, &later).await, id, "someone adds it again");
        assert_eq!(r.net.projects(), there);
    }

    let gone = from("https://github.com/acme/old");
    let id = add(&r.app, &gone).await;
    change(&r.app, [Asks::RemoveProject(id)]).await;
    let why = refusal(r.app.ask(gone).await);
    assert!(why.contains("was removed"), "{why}");

    let id = add(&r.app, &at(r.worker, &without)).await;
    change(&r.app, [Asks::RemoveProject(id)]).await;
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
    let refused = r.app.ask(nowhere).await;
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::NotARepository);
    assert_eq!(message, "/nowhere/at/all isn't a git repository");
    assert_eq!(r.net.projects(), there);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_a_worker_brings_joins_its_owners_group_too() {
    let remote = remote_of(Net::new().await, Some(API.to_owned())).await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    let idle = |index: &Index| {
        let its = index.threads.get(&thread);
        its.is_some_and(|its| its.summary.mark() == Mark::Idle)
            && index.state.projects[&remote.project].remote.is_some()
    };
    until(&mut news, &mut index, idle).await;

    let (_new, app, client) = moved_to_a_new_gateway(&remote, "gpu-01").await;
    has_in_work(&app, "https://github.com/acme/site").await;
    let _link = link_to(&client, &remote.local_device);
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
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
    orders: mpsc::Receiver<GatewayEnvelope>,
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

    pub async fn asked(&mut self) -> GatewayEnvelope {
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

    pub fn answers(&self, order: &GatewayEnvelope, result: RpcResult) {
        let order = order.id;
        let answer = vec![Report::Answer { order, result }];
        self.gateway.report(self.worker, self.link, answer).unwrap();
    }

    async fn sees(&mut self, remote: &str) {
        let order = self.asked().await;
        assert!(
            matches!(order.what, GatewayRequest::LookAtFolder(_)),
            "{order:?}"
        );
        let repository = json!({"name": "api", "remote": remote});
        let seen = json!({"path": "/srv/api", "repository": repository});
        self.answers(&order, Ok(seen));
    }

    async fn told_to_use(&mut self) -> (GatewayEnvelope, ProjectId) {
        let order = self.asked().await;
        let GatewayRequest::Worker(gateway_rpc::Worker {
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
    assert_eq!(first, folder.project);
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
    let adding = |folder: &AddProject| {
        let (app, folder) = (app.clone(), folder.clone());
        tokio::spawn(async move { app.ask(folder).await })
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
    let asked = adding(&at(worker.worker, "/srv/api"));
    worker.sees("https://github.com/acme/web").await;
    let (order, id) = worker.told_to_use().await;
    change(&net.itself(), [Asks::RemoveDevice(device)]).await;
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
    let local_device = net.local_device(worker, "gpu-01");
    let (session, mut reports) = local_device.open(None).await;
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
            match serde_json::from_value::<GatewayEnvelope>(order.clone()) {
                Ok(order) => session.handle_request(order).await,
                Err(_) => session.reject_unknown_request(&order).await,
            }
        }
    });
    let folder = at(worker, &net.folder("api", Some(API)));
    let refused = soon(app.ask(folder)).await;
    let Err(ClientError::Refused { code, message }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, ErrorCode::DeviceTooOld);
    assert_eq!(message, "that device's meh needs an update first");
    assert!(net.projects().is_empty());
    let away = at(DeviceId::made_at(9), "/srv/api");
    let error = app.ask(away).await.unwrap_err();
    assert_eq!(error.to_string(), "that device is offline");
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_added_twice_are_one_profile_each() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let account = |email: &str, group: Option<&str>| AddProfile {
        id: ProfileId::made_at(1),
        group: group.map(str::to_owned),
        from: ProfileSource::Found {
            harness: Harness::Codex,
            account: Account::Subscription {
                email: Some(email.into()),
                plan: None,
                organization: None,
            },
        },
    };
    let both = async |app: &Client, group| {
        let mut ids = vec![];
        for email in ["dana@acme.dev", "sam@client.co"] {
            ids.push(app.ask(account(email, group)).await.unwrap());
        }
        ids
    };
    let (ids, same) = tokio::join!(both(&app, Some("Work")), both(&desktop, Some("Work")));
    assert_eq!(ids, same);
    assert_eq!(both(&app, None).await, ids);
    let profiles = net.gateway.index().state.profiles;
    let of = |id| (profiles[id].name.as_str(), profiles[id].group.as_deref());
    assert_eq!(of(&ids[0]), ("Codex", Some("Work")));
    assert_eq!(of(&ids[1]), ("Codex (client.co)", Some("Work")));
    assert_eq!(profiles.len(), 2);

    let id = ids[0];
    change(&app, [Asks::RemoveProfile(id)]).await;
    let again = AddProfile {
        id,
        ..account("dana@acme.dev", None)
    };
    let why = refusal(app.ask(again).await);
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
            organization: None,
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
        profiles: brought.collect::<BTreeMap<_, _>>().into(),
        there: Default::default(),
        parts: 0,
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
async fn a_project_needs_a_real_address() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    for nothing in [" ", "hello"] {
        let why = refusal(app.ask(from(nothing)).await);
        assert!(why.contains("address"), "{why}");
    }
    let id = add(&app, &from(&format!(" {API} "))).await;
    assert_eq!(net.projects()[&id].remote.as_deref(), Some(API));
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
    let worker = r.local_device.worker();
    let its: std::collections::BTreeMap<ProjectId, String> = worker.setting("checkouts").unwrap();
    assert_eq!(its[&id], folders[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn added_folder_and_remote_projects_auto_discover_repo_icons_asynchronously() {
    const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#dc281e"/></svg>"##;
    let r = remote().await;
    r.net.works();
    drop(r.ready().await);

    let folder = r.net.folder("with-icon-folder", None);
    let public = std::path::Path::new(&folder).join("public");
    std::fs::create_dir_all(&public).unwrap();
    std::fs::write(public.join("favicon.svg"), ICON_SVG).unwrap();
    git(std::path::Path::new(&folder), "add .");
    git(std::path::Path::new(&folder), "commit -q -m init");

    let folder_id = add(&r.app, &at(r.worker, &folder)).await;
    let folder_icon = meh_testing::until(
        async || {
            r.net
                .projects()
                .get(&folder_id)
                .and_then(|it| it.icon.as_ref())
                .and_then(|it| it.image.clone())
        },
        Option::is_some,
    )
    .await
    .unwrap();
    let png = r
        .app
        .file(meh_link::api::icons::GetIcon {
            sum: folder_icon.sum.clone(),
        })
        .await
        .unwrap();
    assert!(!png.bytes.0.is_empty());

    let remote_url = "https://github.com/acme/with-icon-remote.git";
    let remote_folder = r.net.folder("user/with-icon-remote", Some(remote_url));
    let remote_public = std::path::Path::new(&remote_folder).join("public");
    std::fs::create_dir_all(&remote_public).unwrap();
    std::fs::write(remote_public.join("favicon.svg"), ICON_SVG).unwrap();
    git(std::path::Path::new(&remote_folder), "add .");
    git(std::path::Path::new(&remote_folder), "commit -q -m init");
    crate::an_agent_worked_in(
        &r.net.dir.join("user"),
        [std::path::PathBuf::from(&remote_folder)],
    );

    let remote_id = add(&r.app, &from(remote_url)).await;
    let remote_icon = meh_testing::until(
        async || {
            r.net
                .projects()
                .get(&remote_id)
                .and_then(|it| it.icon.as_ref())
                .and_then(|it| it.image.clone())
        },
        Option::is_some,
    )
    .await
    .unwrap();
    assert_eq!(remote_icon.sum, folder_icon.sum);
}
