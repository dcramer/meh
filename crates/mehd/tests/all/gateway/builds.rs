use super::*;
use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::release::Feed;
use meh_link::{
    answer::Answer,
    api::{
        AskedUpdate, NewVersion, Report, UpdateThere, What, WorkerInfo,
        agents::{AgentFile, AskForAgent},
        for_worker, order,
        settings::Change,
        updates::{
            Act, Again, CheckAgent, CheckAgents, Failing, GiveBuildPart, LookForRelease, Of,
            OfferBuilds, Stage, Underway, UpdateAgent, UpdateAgents, UpdateDevices, UpdateState,
            Updating,
        },
    },
    build::{Build, PART, Proof, Running as Runs, hex, pack, unpack},
};
use mehd::update::Updates;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LINUX: &str = "mehd-linux-x64";
const MAC: &str = "mehd-darwin-arm64";

struct New {
    build: Build,
    bytes: Vec<u8>,
}

fn new(kind: &str, version: &str, size: usize) -> New {
    let seed = format!("{kind} {version} ");
    made_of(kind, version, seed.bytes().cycle().take(size).collect())
}

fn made_of(kind: &str, version: &str, bytes: Vec<u8>) -> New {
    let build = Build {
        file: kind.into(),
        version: version.into(),
        sum: hex(Sha256::new_with_prefix(&bytes)),
        size: bytes.len() as u64,
        proof: None,
    };
    New { build, bytes }
}

async fn offer(app: &Client, all: &[&New], asked_for: Option<DeviceId>) -> Vec<String> {
    let builds = all.iter().map(|it| it.build.clone()).collect();
    let offer = OfferBuilds { builds, asked_for };
    app.ask(offer).await.unwrap().wants
}

async fn part(app: &Client, new: &New, at: u64) -> Result<u64, ClientError> {
    let left = &new.bytes[at as usize..];
    let part = &left[..left.len().min(PART)];
    let packed = pack(part).unwrap();
    let part = GiveBuildPart {
        sum: new.build.sum.clone(),
        at,
        bytes: Bytes(packed),
        packed: true,
    };
    Ok(app.ask(part).await?.at)
}

async fn give(app: &Client, all: &[&New]) -> Vec<String> {
    let wants = offer(app, all, None).await;
    for sum in &wants {
        let new = all.iter().find(|it| it.build.sum == *sum).unwrap();
        send(app, new).await;
    }
    wants
}

async fn send(app: &Client, new: &New) {
    let mut at = 0;
    while at < new.build.size {
        at = part(app, new, at).await.unwrap();
    }
}

async fn ask(app: &Client, devices: &[DeviceId]) -> BTreeMap<DeviceId, AskedUpdate> {
    let devices = devices.to_vec();
    app.ask(UpdateDevices { devices }).await.unwrap()
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Works,
    RollsBack,
    Refuses,
    GoesQuietAfterOnePart,
}

type Got = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

fn is_ready(version: &str) -> Updating {
    Updating::Ready {
        version: version.into(),
        is_same_number: false,
    }
}

struct Fake {
    gateway: Gateway,
    id: DeviceId,
    info: Arc<Mutex<WorkerInfo>>,
    got: Got,
    link: Mutex<Option<(u64, JoinHandle<()>)>>,
}

impl Fake {
    fn new(gateway: &Gateway, id: DeviceId, kind: &str, version: &str) -> Self {
        let running = Runs {
            file: kind.into(),
            sum: "0".repeat(64),
            takes_any: true,
            unpacks: true,
        };
        let info = WorkerInfo {
            update: UpdateThere {
                release: version.into(),
                build: Some(running),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        Self {
            gateway: gateway.clone(),
            id,
            info: Arc::new(Mutex::new(info)),
            got: Arc::default(),
            link: Mutex::default(),
        }
    }

    async fn joins(net: &Net, name: &str, kind: &str, version: &str) -> Self {
        let client = net.join(name, DeviceKind::Computer).await;
        Self::new(&net.gateway, client.paired().device, kind, version)
    }

    fn is_on(&self, how: How) {
        let (gateway, id) = (self.gateway.clone(), self.id);
        let (info, got) = (self.info.clone(), self.got.clone());
        let (link, mut orders) = gateway.link(id);
        let hello = Report::Hello {
            info: info.lock().unwrap().clone(),
            threads: BTreeMap::new(),
            projects: BTreeMap::new(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        };
        assert!(gateway.report(id, link, vec![hello]).unwrap());
        let task = tokio::spawn(async move {
            let mut coming: Option<(Build, Vec<u8>)> = None;
            while let Some(asked) = orders.recv().await {
                let What::Worker(order::Worker { command }) = asked.what else {
                    continue;
                };
                let mut after = None;
                let mut whole = None;
                let answer: Answer = match command {
                    WorkerCommand::TakeBuild(_) if how == How::Refuses => {
                        Err("the disk is full".to_owned().into())
                    }
                    WorkerCommand::TakeBuild(for_worker::TakeBuild { build }) => {
                        coming = Some((build, vec![]));
                        Ok(Value::Null)
                    }
                    WorkerCommand::LookForUpdate(_) => Ok(json!("1.1.0")),
                    WorkerCommand::Update(_) => {
                        Err("There's nothing newer to install".to_owned().into())
                    }
                    WorkerCommand::TakePart(part) => {
                        let (build, bytes) = coming.as_mut().unwrap();
                        assert_eq!(part.at, bytes.len() as u64);
                        match part.packed {
                            true => bytes.extend(unpack(&part.bytes.0).unwrap()),
                            false => bytes.extend(part.bytes.0),
                        }
                        let is_whole = bytes.len() as u64 == build.size;
                        if is_whole {
                            let (build, bytes) = coming.take().unwrap();
                            assert_eq!(hex(Sha256::new_with_prefix(&bytes)), build.sum);
                            whole = Some((build.version.clone(), bytes));
                            after = Some(build);
                        } else if how == How::GoesQuietAfterOnePart {
                            std::future::pending::<()>().await;
                        }
                        Ok(json!(is_whole))
                    }
                    _ => continue,
                };
                let order = asked.id;
                let answer = Report::Answer {
                    order,
                    result: answer,
                };
                let _ = gateway.report(id, link, vec![answer]);
                if let Some(build) = after {
                    let info = {
                        let mut info = info.lock().unwrap();
                        info.update.next = Some(NewVersion {
                            version: build.version.clone(),
                            sum: build.sum.clone(),
                            rolled_back: (how == How::RollsBack).then(|| "didn't start".into()),
                            ..NewVersion::default()
                        });
                        info.clone()
                    };
                    let _ = gateway.report(id, link, vec![Report::Info { info }]);
                }
                got.lock().unwrap().extend(whole);
            }
        });
        let before = self.link.lock().unwrap().replace((link, task));
        if let Some((_, task)) = before {
            task.abort();
        }
    }

    fn is_off(&self) {
        if let Some((link, task)) = self.link.lock().unwrap().take() {
            task.abort();
            self.gateway.unlink(self.id, link);
        }
    }

    fn restarts_as_new(&self) {
        self.is_off();
        {
            let mut info = self.info.lock().unwrap();
            let new = info.update.next.take().unwrap();
            info.update.release = new.version;
            info.update.build.as_mut().unwrap().sum = new.sum;
        }
        self.is_on(How::Works);
    }

    #[track_caller]
    fn gets(&self, versions: &[&str]) -> impl Future<Output = Vec<String>> {
        meh_testing::until(async || self.versions(), move |got| got == versions)
    }

    #[track_caller]
    fn shows(&self, is_wanted: impl Fn(&Updating) -> bool) -> impl Future<Output = UpdateState> {
        let shown = async || self.update().unwrap_or_default();
        meh_testing::until(shown, move |shown| is_wanted(&shown.is))
    }

    fn versions(&self) -> Vec<String> {
        let got = self.got.lock().unwrap();
        got.iter().map(|(version, _)| version.clone()).collect()
    }

    fn update(&self) -> Option<UpdateState> {
        self.gateway.index().update_of(self.id)
    }

    fn is(&self) -> Updating {
        self.update().unwrap().is
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.is_off();
    }
}

struct Handed {
    net: Net,
    app: Client,
    own: Fake,
    handing: JoinHandle<()>,
}

impl Handed {
    async fn new() -> Self {
        Self::with(|_| Updates::default()).await
    }

    async fn with(updates: impl FnOnce(&Home) -> Updates) -> Self {
        let net = Net::new().await;
        let updates = updates(&Home(net.dir.join("atlas")));
        updates::has_updates(&net.gateway, updates);
        let app = net.join("laptop", DeviceKind::App).await;
        let own = Fake::new(&net.gateway, net.gateway.id(), LINUX, "1.0.0");
        own.is_on(How::Works);
        updates::is_proven(&net.gateway);
        let handing = tokio::spawn(updates::hand_out(net.gateway.clone()));
        Self {
            net,
            app,
            own,
            handing,
        }
    }

    #[track_caller]
    fn is_done(&self) -> impl Future<Output = ()> {
        soon(updates::handed_out(&self.net.gateway))
    }

    async fn updates_are_off(&self) {
        change(
            &self.app,
            [Asks::Set(Change::AutomaticUpdates { on: false })],
        )
        .await;
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        self.handing.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_shows_its_update_while_the_app_still_sends_anothers() {
    let group = Handed::new().await;
    let mac = Fake::joins(&group.net, "studio", MAC, "1.0.0").await;
    mac.is_on(How::Works);
    let (linux, darwin) = (new(LINUX, "1.1.0", 10), new(MAC, "1.1.0", 2 * PART));
    let arriving = |percent| Updating::Arriving {
        version: "1.1.0".into(),
        percent,
    };
    offer(&group.app, &[&linux, &darwin], None).await;
    assert_eq!((group.own.is(), mac.is()), (arriving(0), arriving(0)));
    part(&group.app, &darwin, 0).await.unwrap();
    assert_eq!((group.own.is(), mac.is()), (arriving(0), arriving(50)));
    let going = |device| Underway {
        of: Of::Device { device },
        is: Stage::Going,
    };
    let mut index = group.app.ask(GetIndex {}).await.unwrap();
    let mut both = vec![going(group.own.id), going(mac.id)];
    for rows in [&mut index.underway, &mut both] {
        rows.sort_by(|one, other| one.of.cmp(&other.of));
    }
    assert_eq!(index.underway, both);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gives_a_build_once_and_can_close() {
    let group = Handed::new().await;
    let same = Fake::joins(&group.net, "atlas-2", LINUX, "1.0.0").await;
    let mac = Fake::joins(&group.net, "studio", MAC, "0.9.0").await;
    same.is_on(How::Works);
    mac.is_on(How::Works);
    let (linux, darwin) = (new(LINUX, "1.1.0", PART + 9), new(MAC, "1.1.0", 2 * PART));
    let unneeded = new("mehd-linux-arm64", "1.1.0", 10);
    let wants = give(&group.app, &[&linux, &unneeded, &darwin]).await;
    assert_eq!(
        wants,
        [&darwin, &linux].map(|it| it.build.sum.clone()),
        "its own comes last"
    );
    let Handed { app, .. } = &group;
    assert!(give(app, &[&linux, &unneeded, &darwin]).await.is_empty());

    group.own.gets(&["1.1.0"]).await;
    group.is_done().await;
    assert!(same.versions().is_empty() && mac.versions().is_empty());
    let waits = Updating::Waits {
        version: "1.1.0".into(),
        after: Some(group.own.id),
        again_ms: None,
    };
    assert_eq!(mac.is(), waits);

    group.own.restarts_as_new();
    same.gets(&["1.1.0"]).await;
    mac.gets(&["1.1.0"]).await;
    assert_eq!(mac.got.lock().unwrap()[0].1, darwin.bytes);
    for fake in [&same, &mac] {
        fake.restarts_as_new();
    }
    group.is_done().await;
    assert_eq!(group.net.gateway.index().updates, Some(BTreeMap::new()));
    for fake in [&group.own, &same, &mac] {
        assert_eq!(fake.versions(), ["1.1.0"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_can_bring_the_same_or_another_one() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let other = group.net.join("phone-2", DeviceKind::App).await;
    let size = 3 * PART;
    let first = new(LINUX, "1.1.0", size);
    let sum = std::slice::from_ref(&first.build.sum);
    assert_eq!(offer(&group.app, &[&first], None).await, sum);
    let at = part(&group.app, &first, 0).await.unwrap();
    assert_eq!(offer(&other, &[&first], None).await, sum);
    assert_eq!(part(&other, &first, 0).await.unwrap(), at, "that's there");
    let at = part(&other, &first, at).await.unwrap();
    assert_eq!(at, 2 * PART as u64);

    let same_number = New {
        build: Build {
            sum: "c".repeat(64),
            ..first.build.clone()
        },
        bytes: vec![],
    };
    assert!(offer(&other, &[&same_number], None).await.is_empty());
    let older = new(LINUX, "1.0.5", size);
    assert!(offer(&other, &[&older], None).await.is_empty());

    let newer = new(LINUX, "1.2.0", size);
    assert_eq!(give(&other, &[&newer]).await.len(), 1);
    let error = part(&group.app, &first, at).await.unwrap_err();
    assert!(error.to_string().contains("doesn't need"), "{error}");
    assert!(offer(&group.app, &[&first], None).await.is_empty());
    assert_eq!(group.own.is(), is_ready("1.2.0"));

    let files = std::fs::read_dir(group.net.dir.join("atlas/builds")).unwrap();
    assert_eq!(files.count(), 1, "it keeps one of each kind");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_build_isnt_kept() {
    let group = Handed::new().await;
    let good = new(LINUX, "1.1.0", 100);
    let bad = New {
        build: good.build.clone(),
        bytes: vec![b'x'; 100],
    };
    offer(&group.app, &[&bad], None).await;
    let error = part(&group.app, &bad, 0).await.unwrap_err();
    assert!(error.to_string().contains("damaged"), "{error}");
    let files = std::fs::read_dir(group.net.dir.join("atlas/builds")).unwrap();
    assert_eq!(files.count(), 0);
    send(&group.app, &good).await;
    group.own.gets(&["1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_off_gets_it_when_its_back() {
    let group = Handed::new().await;
    let away = Fake::joins(&group.net, "away", LINUX, "1.0.0").await;
    away.is_on(How::Works);
    away.is_off();
    give(&group.app, &[&new(LINUX, "1.1.0", 1000)]).await;
    group.own.gets(&["1.1.0"]).await;
    group.own.restarts_as_new();
    group.is_done().await;
    assert!(away.versions().is_empty());
    away.is_on(How::Works);
    away.gets(&["1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_rolled_back_isnt_sent_there_again() {
    let group = Handed::new().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "1.0.0").await;
    worker.is_on(How::RollsBack);
    give(&group.app, &[&new(LINUX, "1.1.0-dev.2", 1000)]).await;
    group.own.gets(&["1.1.0-dev.2"]).await;
    group.own.restarts_as_new();
    worker.gets(&["1.1.0-dev.2"]).await;
    worker.info.lock().unwrap().update.next = None;
    worker.is_off();
    worker.is_on(How::Works);
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.1.0-dev.2"]);
    let answer = &ask(&group.app, &[worker.id]).await[&worker.id];
    let problem = answer.problem.as_deref();
    assert_eq!(problem, Some("There's nothing newer to install"));
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.1.0-dev.2"]);

    let next = Handed::new().await;
    let below = Fake::joins(&next.net, "gpu-01", LINUX, "1.0.0").await;
    below.is_on(How::Works);
    next.own.is_on(How::RollsBack);
    give(&next.app, &[&new(LINUX, "1.1.0-dev.2", 1000)]).await;
    next.own.gets(&["1.1.0-dev.2"]).await;
    next.is_done().await;
    assert_eq!(next.own.versions(), ["1.1.0-dev.2"]);
    assert!(below.versions().is_empty(), "its gateway couldn't run it");
}

#[tokio::test(flavor = "multi_thread")]
async fn with_updates_off_it_waits_until_someone_asks() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "1.0.0").await;
    worker.is_on(How::Works);
    let one = new(LINUX, "1.1.0", 1000);
    give(&group.app, &[&one]).await;
    group.is_done().await;
    assert!(group.own.versions().is_empty() && worker.versions().is_empty());
    assert_eq!(group.own.is(), is_ready("1.1.0"));

    let answers = ask(&group.app, &[worker.id]).await;
    assert_eq!(answers[&worker.id].after, Some(group.own.id));
    assert_eq!(answers[&worker.id].version, "1.1.0");
    group.own.gets(&["1.1.0"]).await;
    group.own.restarts_as_new();
    worker.gets(&["1.1.0"]).await;

    let two = new(LINUX, "1.2.0", 1000);
    let wants = offer(&group.app, &[&two], Some(group.own.id)).await;
    assert_eq!(wants, std::slice::from_ref(&two.build.sum));
    send(&group.app, &two).await;
    group.own.gets(&["1.1.0", "1.2.0"]).await;
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.1.0"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_someone_asks_for_goes_out_also_while_the_gateways_disk_is_full() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let one = new(LINUX, "1.1.0", 1000);
    give(&group.app, &[&one]).await;
    group.is_done().await;
    let database = rusqlite::Connection::open(group.net.dir.join("atlas/gateway.db")).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON kept
                  BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(refuse).unwrap();
    let answers = ask(&group.app, &[group.own.id]).await;
    assert_eq!(answers[&group.own.id].problem, None);
    group.own.gets(&["1.1.0"]).await;
    group.is_done().await;

    group.own.info.lock().unwrap().update.next = None;
    group.own.is_on(How::Works);
    let wants = offer(&group.app, &[&one], Some(group.own.id)).await;
    assert!(wants.is_empty(), "it's there");
    group.own.gets(&["1.1.0", "1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_looks_for_updates() {
    let group = Handed::new().await;
    group.net.works();
    let (app, agent) = (&group.app, Harness::Codex);
    let found = app.ask(LookForRelease {}).await.unwrap();
    assert_eq!(found.as_deref(), Some("1.1.0"));
    let behind = app.ask(UpdateAgent { agent }).await.unwrap();
    assert!(behind.is_empty());
    app.ask(CheckAgent { agent }).await.unwrap();
    assert!(app.ask(CheckAgents {}).await.unwrap().is_empty());
    let on = [(agent, vec![group.own.id])].into();
    assert!(app.ask(UpdateAgents { on }).await.unwrap().is_empty());
    let odd = AskForAgent {
        harness: agent,
        system: "plan 9".into(),
        oldest: "0.150.0".into(),
    };
    let refused = async |client: &Client| {
        let file = client.get::<AgentFile>(&odd.path()).await;
        file.unwrap_err().to_string()
    };
    let worker = group.net.join("gpu-02", DeviceKind::Computer).await;
    assert_eq!(refused(&worker).await, "meh has no agents for plan 9");
    assert_ne!(
        refused(app).await,
        "meh has no agents for plan 9",
        "only a worker may"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_one_says_why_and_goes_again_when_asked() {
    let group = Handed::new().await;
    group.own.is_on(How::Refuses);
    give(&group.app, &[&new(LINUX, "1.1.0", 1000)]).await;
    let shown = group.own.shows(|it| it.why_it_failed().is_some()).await;
    assert_eq!(shown.is.why_it_failed().unwrap(), "the disk is full");
    assert!(matches!(
        shown.is,
        Updating::Failed {
            how: Failing::NotSent,
            again: Some(Again::At { .. }),
            ..
        }
    ));
    group.own.is_on(How::Works);
    group.is_done().await;
    assert!(group.own.versions().is_empty(), "it rests first");
    ask(&group.app, &[group.own.id]).await;
    group.own.gets(&["1.1.0"]).await;
}

struct Restarts {
    dir: meh_testing::Folder,
    own: DeviceId,
    key: DeviceKey,
}

impl Restarts {
    fn new() -> Self {
        let dir = meh_testing::Folder::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        Self { dir, own, key }
    }

    async fn open(&self) -> (Gateway, Client) {
        let key = self.key.clone();
        let gateway = Gateway::open_with(&self.dir, self.own, key, "atlas", nowhere());
        let gateway = gateway.unwrap();
        updates::is_proven(&gateway);
        let at = ["127.0.0.1:0".parse().unwrap()];
        let listening = http::serve(gateway.clone(), &at).await.unwrap();
        let address = listening[0].to_string();
        let app = asks::itself(&gateway, address);
        (gateway, app)
    }
}

async fn offers(app: &Client, new: &New) -> usize {
    offer(app, &[new], None).await.len()
}

async fn takes(app: &Client, new: &New, at: u64) -> u64 {
    part(app, new, at).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_one_arrives_takes_it_from_the_start() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 2 * PART);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&app, &new).await, 1);
    assert_eq!(takes(&app, &new, 0).await, PART as u64);
    drop((own, gateway, app));

    let (gateway, app) = restarts.open().await;
    let files = || {
        std::fs::read_dir(restarts.dir.join("builds"))
            .unwrap()
            .count()
    };
    assert_eq!(files(), 0, "half of one is of no use");
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&app, &new).await, 1);
    assert_eq!(takes(&app, &new, 0).await, PART as u64);
    assert_eq!(takes(&app, &new, PART as u64).await, 2 * PART as u64);
    assert_eq!((files(), offers(&app, &new).await), (1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_it_hands_one_out_goes_on_by_itself() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 2 * PART);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::GoesQuietAfterOnePart);
    offers(&app, &new).await;
    let at = takes(&app, &new, 0).await;
    takes(&app, &new, at).await;
    let handing = tokio::spawn(updates::hand_out(gateway.clone()));
    own.shows(|it| matches!(it, Updating::Sending { .. })).await;
    handing.abort();
    let _ = handing.await;
    drop((own, gateway, app));

    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    let handing = tokio::spawn(updates::hand_out(gateway.clone()));
    let rests = |is: &Updating| {
        matches!(
            is,
            Updating::Waits {
                again_ms: Some(_),
                ..
            }
        )
    };
    own.shows(rests).await;
    let asked = ask(&app, &[own.id]).await;
    assert_eq!(asked[&own.id].problem, None);
    own.gets(&["1.1.0"]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_thats_damaged_on_disk_is_brought_again() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 1000);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    offers(&app, &new).await;
    takes(&app, &new, 0).await;
    let file = std::fs::read_dir(restarts.dir.join("builds"));
    let file = file.unwrap().next().unwrap().unwrap().path();
    std::fs::write(file, vec![0; 1000]).unwrap();
    let handing = tokio::spawn(updates::hand_out(gateway.clone()));
    meh_testing::until(async || offers(&app, &new).await, |wanted| *wanted == 1).await;
    assert!(own.versions().is_empty());
    takes(&app, &new, 0).await;
    own.gets(&["1.1.0"]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_worker_gets_parts_it_can_read() {
    let group = Handed::new().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "0.9.0").await;
    worker
        .info
        .lock()
        .unwrap()
        .update
        .build
        .as_mut()
        .unwrap()
        .unpacks = false;
    worker.is_on(How::Works);
    let silent = Fake::joins(&group.net, "gpu-02", LINUX, "0.8.0").await;
    silent.info.lock().unwrap().update.build = None;
    silent.is_on(How::Works);
    give(&group.app, &[&new(LINUX, "1.0.0", PART + 1)]).await;
    group.own.gets(&["1.0.0"]).await;
    group.own.restarts_as_new();
    worker.gets(&["1.0.0"]).await;
    group.is_done().await;
    assert!(silent.versions().is_empty(), "it can't take one");
}

struct Signer(EcdsaKeyPair);

impl Signer {
    fn new() -> Self {
        let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
        let pair = EcdsaKeyPair::generate_pkcs8(kind, &SystemRandom::new()).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(kind, pair.as_ref()).unwrap())
    }

    fn keys(&self) -> &'static str {
        STANDARD.encode(self.0.public_key().as_ref()).leak()
    }

    fn sign(&self, text: &str) -> Vec<u8> {
        let signature = self.0.sign(&SystemRandom::new(), text.as_bytes());
        signature.unwrap().as_ref().to_vec()
    }

    fn notice(&self, at: u64, version: &str) -> String {
        let said = format!("meh notice {at}\nversion {version}\n");
        format!("{said}signed {}\n", STANDARD.encode(self.sign(&said)))
    }

    fn signs(&self, new: &New, notice: String) -> New {
        let Build {
            file,
            version,
            sum,
            size,
            ..
        } = &new.build;
        let release = format!("mehd {version}\n{sum}  {file}  {size}\n");
        let proof = Proof {
            signature: Bytes(self.sign(&release)),
            release,
            notice,
        };
        let proof = Some(proof);
        New {
            build: Build {
                proof,
                ..new.build.clone()
            },
            bytes: new.bytes.clone(),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_with_release_keys_keeps_only_what_is_signed_and_on_offer() {
    let (us, others) = (Signer::new(), Signer::new());
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let updates = Updates::checked_with(us.keys(), &Home(net.dir.join("atlas")));
    updates::has_updates(&net.gateway, updates.clone());
    let own = Fake::new(&net.gateway, net.gateway.id(), LINUX, "1.0.0");
    own.info
        .lock()
        .unwrap()
        .update
        .build
        .as_mut()
        .unwrap()
        .takes_any = false;
    own.is_on(How::Works);
    let new = new(LINUX, "1.1.0", 2 * PART);
    let forged = others.signs(&new, us.notice(1, "1.1.0"));
    for bad in [&new, &forged] {
        assert!(offer(&app, &[bad], None).await.is_empty());
        let asked = OfferBuilds {
            builds: vec![bad.build.clone()],
            asked_for: Some(own.id),
        };
        let refused = app.ask(asked).await;
        assert!(refused.unwrap_err().to_string().contains("signed"));
    }

    let good = us.signs(&new, us.notice(2, "1.1.0"));
    assert_eq!(offer(&app, &[&good], None).await.len(), 1);
    let at = part(&app, &good, 0).await.unwrap();
    updates.take_notice(&us.notice(3, "1.0.0")).unwrap();
    let withdrawn = part(&app, &good, at).await.unwrap_err();
    assert!(withdrawn.to_string().contains("on offer"), "{withdrawn}");

    let again = us.signs(&new, us.notice(4, "1.1.0"));
    assert_eq!(give(&app, &[&again]).await.len(), 1);
    updates.take_notice(&us.notice(5, "1.0.0")).unwrap();
    updates::is_proven(&net.gateway);
    let handing = tokio::spawn(updates::hand_out(net.gateway.clone()));
    soon(updates::handed_out(&net.gateway)).await;
    assert!(own.versions().is_empty(), "it was withdrawn");
    assert_eq!(own.update(), None);

    let notice = us.notice(6, "1.1.0");
    updates.take_notice(&notice).unwrap();
    updates::pass_on(&net.gateway, notice);
    own.gets(&["1.1.0"]).await;
    handing.abort();
}

async fn release_group() -> (Handed, Fake) {
    let us = Signer::new();
    let group = Handed::with(|home| Updates::checked_with(us.keys(), home)).await;
    group.updates_are_off().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "1.0.0").await;
    for fake in [&group.own, &worker] {
        let mut info = fake.info.lock().unwrap();
        info.update.build.as_mut().unwrap().takes_any = false;
    }
    group.own.is_on(How::Works);
    worker.is_on(How::Works);
    let new = us.signs(&new(LINUX, "1.1.0", 1000), us.notice(1, "1.1.0"));
    assert_eq!(give(&group.app, &[&new]).await.len(), 1);
    (group, worker)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_lost_its_update_before_installing_gets_it_again() {
    let (group, worker) = release_group().await;
    ask(&group.app, &[group.own.id]).await;
    group.own.gets(&["1.1.0"]).await;
    group.own.restarts_as_new();
    worker.shows(|it| *it == is_ready("1.1.0")).await;
    ask(&group.app, &[worker.id]).await;
    worker.gets(&["1.1.0"]).await;

    worker.is_off();
    worker.info.lock().unwrap().update.next = None;
    worker.is_on(How::Works);
    group.is_done().await;
    ask(&group.app, &[worker.id]).await;
    worker.gets(&["1.1.0", "1.1.0"]).await;
}

#[derive(Clone, Default)]
struct Releases {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Releases {
    async fn serves(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let its = self.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut asked = vec![0; 4096];
                let read = socket.read(&mut asked).await.unwrap_or_default();
                let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                let path = asked.split(' ').nth(1).unwrap_or_default().to_owned();
                let file = its.files.lock().unwrap().get(&path).cloned();
                its.asked.lock().unwrap().push(path);
                let status = file.as_ref().map_or("404 Not Found", |_| "200 OK");
                let body = file.unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(&[head.as_bytes(), &body].concat()).await;
            }
        });
        address
    }

    fn has(&self, us: &Signer, version: &str, all: &[&New]) {
        let listed = all.iter().map(|new| {
            let Build {
                sum, file, size, ..
            } = &new.build;
            format!("{sum}  {file}  {size}\n")
        });
        let release = format!("mehd {version}\n{}", listed.collect::<String>());
        let mut files = self.files.lock().unwrap();
        files.insert(format!("/{version}/release.txt.sig"), us.sign(&release));
        files.insert(format!("/{version}/release.txt"), release.into());
    }

    fn uploads(&self, new: &New) {
        let path = format!("/{}/{}", new.build.version, new.build.file);
        self.files.lock().unwrap().insert(path, new.bytes.clone());
    }

    fn was_asked_for(&self, new: &New) -> usize {
        let asked = self.asked.lock().unwrap();
        let is_it = |path: &&String| path.ends_with(&new.build.file);
        asked.iter().filter(is_it).count()
    }
}

struct Released {
    group: Handed,
    us: Signer,
    releases: Releases,
    updates: Updates,
}

impl Released {
    async fn new() -> Self {
        let (us, releases) = (Signer::new(), Releases::default());
        let feed = Feed::at(releases.serves().await);
        let mut given = None;
        let group = Handed::with(|home| {
            let updates = Updates::checked_with(us.keys(), home).reading(feed);
            given.insert(updates).clone()
        });
        let group = group.await;
        group.net.works();
        Self {
            group,
            us,
            releases,
            updates: given.unwrap(),
        }
    }

    fn offers(&self, at: u64, version: &str) {
        let notice = self.us.notice(at, version);
        self.updates.take_notice(&notice).unwrap();
        updates::pass_on(&self.group.net.gateway, notice);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_fetches_a_release_and_hands_it_on_without_any_app() {
    let released = Released::new().await;
    let Released {
        group, releases, ..
    } = &released;
    group.own.info.lock().unwrap().update.release = "1.0.0-dev.9".into();
    group.own.is_on(How::Works);
    let mac = Fake::joins(&group.net, "studio", MAC, "1.0.0").await;
    mac.info
        .lock()
        .unwrap()
        .update
        .build
        .as_mut()
        .unwrap()
        .takes_any = false;
    mac.is_on(How::Works);
    let (linux, darwin) = (new(LINUX, "1.1.0", 2 * PART), new(MAC, "1.1.0", PART + 9));
    releases.has(&released.us, "1.1.0", &[&linux, &darwin]);
    releases.uploads(&linux);
    releases.uploads(&darwin);

    released.offers(1, "1.1.0");
    group.own.gets(&["1.1.0"]).await;
    group.is_done().await;
    assert_eq!(releases.was_asked_for(&darwin), 0, "the gateway goes first");
    group.own.restarts_as_new();
    mac.gets(&["1.1.0"]).await;
    assert_eq!(mac.got.lock().unwrap()[0].1, darwin.bytes);
    mac.restarts_as_new();
    group.is_done().await;
    assert_eq!(group.net.gateway.index().updates, Some(BTreeMap::new()));
    for new in [&linux, &darwin] {
        assert_eq!(releases.was_asked_for(new), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_that_cant_be_fetched_says_why_and_comes_when_someone_asks() {
    let released = Released::new().await;
    let Released {
        group, releases, ..
    } = &released;
    group.updates_are_off().await;
    let linux = new(LINUX, "1.1.0", 1000);
    releases.has(&released.us, "1.1.0", &[&linux]);
    released.offers(1, "1.1.0");
    let shown = group.own.shows(|it| it.why_it_failed().is_some()).await;
    let why = shown.is.why_it_failed().unwrap();
    assert!(why.contains("404"), "{why}");
    assert_eq!(shown.can, Some(Act::TryAgain));

    releases.uploads(&linux);
    let asked = ask(&group.app, &[group.own.id]).await;
    assert_eq!(asked[&group.own.id].problem, None);
    group.own.gets(&["1.1.0"]).await;
}

fn program(kind: &str, says: &str, version: &str) -> New {
    let script = format!("#!/bin/sh\necho mehd {says}\n");
    made_of(kind, version, script.into_bytes())
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_isnt_what_it_says_shows_why_until_another_works() {
    let updates = Updates::default();
    let kind = updates.look_at_itself().unwrap().file;
    let group = Handed::with(|_| updates).await;
    group
        .own
        .info
        .lock()
        .unwrap()
        .update
        .build
        .as_mut()
        .unwrap()
        .file = kind.clone();
    group.own.is_on(How::Works);

    let lies = program(&kind, "1.0.5", "99.0.0");
    assert_eq!(offer(&group.app, &[&lies], None).await.len(), 1);
    let error = part(&group.app, &lies, 0).await.unwrap_err();
    assert!(error.to_string().contains("1.0.5"), "{error}");
    let why = "the new version can't be used: it's 1.0.5, not 99.0.0";
    let shown = group.own.shows(|it| it.why_it_failed().is_some()).await.is;
    assert_eq!(
        (shown.version(), shown.why_it_failed().as_deref()),
        (Some("99.0.0"), Some(why))
    );
    let answers = ask(&group.app, &[group.own.id]).await;
    assert_eq!(answers[&group.own.id].problem.as_deref(), Some(why));
    assert!(offer(&group.app, &[&lies], None).await.is_empty());
    assert!(group.own.update().is_some(), "it's still not used");
    let asked = offer(&group.app, &[&lies], Some(group.own.id)).await;
    assert_eq!(asked.len(), 1, "someone can still try again");

    group.own.is_on(How::RollsBack);
    let real = program(&kind, "1.1.0", "1.1.0");
    assert_eq!(offer(&group.app, &[&real], None).await.len(), 1);
    send(&group.app, &real).await;
    group.own.gets(&["1.1.0"]).await;
    group.is_done().await;
    let went_back = group.own.is();
    assert_eq!(went_back.version(), Some("1.1.0"));
    assert_eq!(
        went_back.why_it_failed().unwrap(),
        "1.1.0 didn't start, so meh rolled it back."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_size_doesnt_block_the_real_one() {
    let group = Handed::new().await;
    let real = new(LINUX, "1.1.0", 2 * PART);
    let wrong = New {
        build: Build {
            size: real.build.size + 1,
            ..real.build.clone()
        },
        bytes: real.bytes.clone(),
    };
    offer(&group.app, &[&wrong], None).await;
    part(&group.app, &wrong, 0).await.unwrap();
    offer(&group.app, &[&real], None).await;
    send(&group.app, &real).await;
    group.own.gets(&["1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_that_ask_for_the_same_build_both_get_it() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let one = Fake::joins(&group.net, "one", MAC, "0.9.0").await;
    let two = Fake::joins(&group.net, "two", MAC, "0.9.0").await;
    one.is_on(How::Works);
    two.is_on(How::Works);
    let new = new(MAC, "1.0.0", 2 * PART);
    offer(&group.app, &[&new], Some(one.id)).await;
    let at = part(&group.app, &new, 0).await.unwrap();
    offer(&group.app, &[&new], Some(two.id)).await;
    part(&group.app, &new, at).await.unwrap();
    one.gets(&["1.0.0"]).await;
    two.gets(&["1.0.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_can_send_the_last_part_together() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let other = group.net.join("phone-2", DeviceKind::App).await;
    for minor in 1..20 {
        let new = new(LINUX, &format!("1.{minor}.0"), 1000);
        assert_eq!(offer(&group.app, &[&new], None).await.len(), 1);
        let both = tokio::join!(part(&group.app, &new, 0), part(&other, &new, 0));
        assert_eq!((both.0.unwrap(), both.1.unwrap()), (1000, 1000));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_it_cant_read_doesnt_stop_the_gateway() {
    let restarts = Restarts::new();
    drop(restarts.open().await);
    let store = rusqlite::Connection::open(restarts.dir.join("gateway.db")).unwrap();
    let rows = [("build", LINUX), ("handed", &restarts.own.to_string())];
    for (kind, id) in rows {
        let row = "INSERT INTO kept (kind, id, held) VALUES (?1, ?2, '[7]')";
        store.execute(row, [kind, id]).unwrap();
    }
    drop(store);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&app, &new(LINUX, "1.1.0", 1000)).await, 1);
}
