use super::*;
use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    answer::Answer,
    api::{
        AskedUpdate, Handout, NewVersion, Report, Step as Handing, UpdateThere, What, WorkerInfo,
        for_worker,
        members::Leave,
        order,
        settings::{Change, ChangeSettings},
        updates::{
            CheckAgent, GiveBuildPart, LookForRelease, OfferBuilds, UpdateAgent, UpdateDevices,
        },
    },
    build::{Build, PART, Proof, Running as Runs, hex, pack, unpack},
};
use mehd::update::Updates;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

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
    part_for(app, new, at, true).await
}

async fn part_for(app: &Client, new: &New, at: u64, takes_v2: bool) -> Result<u64, ClientError> {
    let left = &new.bytes[at as usize..];
    let part = &left[..left.len().min(PART)];
    let packed = pack(part).unwrap();
    let part = GiveBuildPart {
        sum: new.build.sum.clone(),
        at,
        bytes: Bytes(packed),
        packed: true,
        skips_v2: !takes_v2,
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
            profiles: BTreeMap::new(),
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
                            was_sent: true,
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
    fn shows(&self, is_wanted: impl Fn(&Handout) -> bool) -> impl Future<Output = Option<Handout>> {
        meh_testing::until(
            async || self.handout(),
            move |shown| shown.as_ref().is_some_and(&is_wanted),
        )
    }

    fn versions(&self) -> Vec<String> {
        let got = self.got.lock().unwrap();
        got.iter().map(|(version, _)| version.clone()).collect()
    }

    fn handout(&self) -> Option<Handout> {
        let handouts = self.gateway.index().handouts;
        handouts.unwrap().get(&self.id).cloned()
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
        net.gateway.has_updates(updates);
        let app = net.join("laptop", DeviceKind::App).await;
        let own = Fake::new(&net.gateway, net.gateway.id(), LINUX, "1.0.0");
        own.is_on(How::Works);
        net.gateway.is_proven();
        let handing = tokio::spawn(net.gateway.clone().hand_out());
        Self {
            net,
            app,
            own,
            handing,
        }
    }

    #[track_caller]
    fn is_done(&self) -> impl Future<Output = ()> {
        soon(self.net.gateway.handed_out())
    }

    async fn updates_are_off(&self) {
        change(&self.app, [Op::AutomaticUpdates { on: false }]).await;
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        self.handing.abort();
    }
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
    let waits = mac.handout().unwrap();
    assert_eq!(waits.step, Handing::Waiting);
    assert_eq!(waits.after, Some(group.own.id));

    group.own.restarts_as_new();
    same.gets(&["1.1.0"]).await;
    mac.gets(&["1.1.0"]).await;
    assert_eq!(mac.got.lock().unwrap()[0].1, darwin.bytes);
    for fake in [&same, &mac] {
        fake.restarts_as_new();
    }
    group.is_done().await;
    assert_eq!(group.net.gateway.index().handouts, Some(BTreeMap::new()));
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
    let shown = group.own.handout().unwrap();
    assert_eq!(
        (shown.version.as_str(), shown.step),
        ("1.2.0", Handing::Ready)
    );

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
    give(&group.app, &[&new(LINUX, "1.1.0", 1000)]).await;
    group.own.gets(&["1.1.0"]).await;
    group.own.restarts_as_new();
    worker.gets(&["1.1.0"]).await;
    worker.info.lock().unwrap().update.next = None;
    worker.is_off();
    worker.is_on(How::Works);
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.1.0"]);
    let answer = &ask(&group.app, &[worker.id]).await[&worker.id];
    let problem = answer.problem.as_deref();
    assert_eq!(problem, Some("There's nothing newer to install"));
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.1.0"]);

    let next = Handed::new().await;
    let below = Fake::joins(&next.net, "gpu-01", LINUX, "1.0.0").await;
    below.is_on(How::Works);
    next.own.is_on(How::RollsBack);
    give(&next.app, &[&new(LINUX, "1.1.0", 1000)]).await;
    next.own.gets(&["1.1.0"]).await;
    next.is_done().await;
    assert_eq!(next.own.versions(), ["1.1.0"]);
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
    assert_eq!(group.own.handout().unwrap().step, Handing::Ready);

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
async fn a_gateway_too_old_to_take_settings_is_updated_from_the_app() {
    for is_off in [false, true] {
        let group = Handed::new().await;
        if is_off {
            group.updates_are_off().await;
        }
        let app = requests::as_if_older(&group.net, &group.app).await;
        let changes = vec![Change::AutomaticUpdates { on: true }];
        let refused = app.ask(ChangeSettings { changes }).await.unwrap_err();
        let unknown = ErrorCode::UnknownRequest;
        assert!(
            matches!(refused, ClientError::Refused { code, .. } if code == unknown),
            "{refused:?}"
        );
        let newer = new(LINUX, "1.1.0", PART + 9);
        assert_eq!(give(&app, &[&newer]).await.len(), 1);
        if is_off {
            group.is_done().await;
            let answer = ask(&app, &[group.own.id]).await.remove(&group.own.id);
            assert_eq!(answer.unwrap().problem, None);
        }
        group.own.gets(&["1.1.0"]).await;
        group.own.restarts_as_new();
        group.app.ask(Leave {}).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_with_an_older_gateway_looks_for_updates_too() {
    let group = Handed::new().await;
    let older = requests::as_if_older(&group.net, &group.app).await;
    let agent = Harness::Codex;
    for app in [&group.app, &older] {
        let found = app.ask(LookForRelease {}).await.unwrap();
        assert_eq!(found.as_deref(), Some("1.1.0"));
        let behind = app.ask(UpdateAgent { agent }).await.unwrap();
        assert!(behind.is_empty());
        app.ask(CheckAgent { agent }).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_gateway_gets_every_part_where_it_took_the_offer() {
    let group = Handed::new().await;
    let older = requests::as_if_older(&group.net, &group.app).await;
    let mut bytes = vec![0; 3 * PART];
    aws_lc_rs::rand::fill(&mut bytes).unwrap();
    let new = made_of(LINUX, "1.1.0", bytes);
    let builds = vec![new.build.clone()];
    let offer = OfferBuilds {
        builds,
        asked_for: None,
    };
    let offered = older.ask(offer.clone()).await.unwrap();
    assert_eq!(offered.wants, std::slice::from_ref(&new.build.sum));
    assert!(!offered.takes_v2);
    let mut at = 0;
    while at < new.build.size {
        at = part_for(&older, &new, at, offered.takes_v2).await.unwrap();
    }
    let newer = group.app.ask(offer).await.unwrap();
    assert!(newer.wants.is_empty() && newer.takes_v2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_one_says_why_and_goes_again_when_asked() {
    let group = Handed::new().await;
    group.own.is_on(How::Refuses);
    give(&group.app, &[&new(LINUX, "1.1.0", 1000)]).await;
    let shown = group.own.shows(|it| it.problem.is_some()).await.unwrap();
    assert_eq!(shown.problem.as_deref(), Some("the disk is full"));
    assert!(shown.again_ms.is_some());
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

    fn open(&self) -> Gateway {
        let key = self.key.clone();
        let gateway = Gateway::open_with(&self.dir, self.own, key, "atlas", nowhere());
        let gateway = gateway.unwrap();
        gateway.is_proven();
        gateway
    }
}

fn offers(gateway: &Gateway, new: &New) -> usize {
    let offer = json!({"builds": [new.build]});
    let offer = serde_json::from_value(offer).unwrap();
    gateway
        .offer_builds(gateway.id(), offer)
        .unwrap()
        .wants
        .len()
}

async fn takes(gateway: &Gateway, new: &New, at: u64) -> u64 {
    let left = &new.bytes[at as usize..];
    let part = GiveBuildPart {
        sum: new.build.sum.clone(),
        at,
        bytes: Bytes(left[..left.len().min(PART)].to_vec()),
        packed: false,
        skips_v2: false,
    };
    gateway.take_build_part(&part).await.unwrap().at
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_one_arrives_takes_it_from_the_start() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 2 * PART);
    let gateway = restarts.open();
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&gateway, &new), 1);
    assert_eq!(takes(&gateway, &new, 0).await, PART as u64);
    drop((own, gateway));

    let gateway = restarts.open();
    let files = || {
        std::fs::read_dir(restarts.dir.join("builds"))
            .unwrap()
            .count()
    };
    assert_eq!(files(), 0, "half of one is of no use");
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&gateway, &new), 1);
    assert_eq!(takes(&gateway, &new, 0).await, PART as u64);
    assert_eq!(takes(&gateway, &new, PART as u64).await, 2 * PART as u64);
    assert_eq!((files(), offers(&gateway, &new)), (1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_it_hands_one_out_goes_on_by_itself() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 2 * PART);
    let gateway = restarts.open();
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::GoesQuietAfterOnePart);
    offers(&gateway, &new);
    let at = takes(&gateway, &new, 0).await;
    takes(&gateway, &new, at).await;
    let handing = tokio::spawn(gateway.clone().hand_out());
    own.shows(|it| it.step == Handing::Sending).await;
    handing.abort();
    let _ = handing.await;
    drop((own, gateway));

    let gateway = restarts.open();
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    let handing = tokio::spawn(gateway.clone().hand_out());
    let shown = own.shows(|_| true).await.unwrap();
    assert_eq!(shown.step, Handing::Waiting);
    assert!(shown.again_ms.is_some(), "it rests, so it can't loop");
    let asked = gateway.update_devices(own.id, vec![own.id]).await.unwrap();
    assert_eq!(asked[&own.id].problem, None);
    own.gets(&["1.1.0"]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_thats_damaged_on_disk_is_brought_again() {
    let restarts = Restarts::new();
    let new = new(LINUX, "1.1.0", 1000);
    let gateway = restarts.open();
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    offers(&gateway, &new);
    takes(&gateway, &new, 0).await;
    let file = std::fs::read_dir(restarts.dir.join("builds"));
    let file = file.unwrap().next().unwrap().unwrap().path();
    std::fs::write(file, vec![0; 1000]).unwrap();
    let handing = tokio::spawn(gateway.clone().hand_out());
    meh_testing::until(async || offers(&gateway, &new), |wanted| *wanted == 1).await;
    assert!(own.versions().is_empty());
    takes(&gateway, &new, 0).await;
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
            file, version, sum, ..
        } = &new.build;
        let release = format!("mehd {version}\n{sum}  {file}\n");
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
    net.gateway.has_updates(updates.clone());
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
    net.gateway.is_proven();
    let handing = tokio::spawn(net.gateway.clone().hand_out());
    soon(net.gateway.handed_out()).await;
    assert!(own.versions().is_empty(), "it was withdrawn");
    assert_eq!(own.handout(), None);

    let notice = us.notice(6, "1.1.0");
    updates.take_notice(&notice).unwrap();
    net.gateway.pass_on(notice);
    own.gets(&["1.1.0"]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_app_can_still_send_one_to_a_worker_itself() {
    let group = Handed::new().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "1.0.0").await;
    worker.is_on(How::Works);
    let new = new(LINUX, "1.0.0", 10);
    let to_it = format!("/v1/workers/{}", worker.id);
    let build = for_worker::TakeBuild {
        build: new.build.clone(),
    };
    let () = group
        .app
        .post(&to_it, &WorkerCommand::from(build))
        .await
        .unwrap();
    let part = for_worker::TakePart {
        at: 0,
        bytes: Bytes(new.bytes),
        packed: false,
    };
    let whole: bool = group
        .app
        .post(&to_it, &WorkerCommand::from(part))
        .await
        .unwrap();
    assert!(whole);
    worker.gets(&["1.0.0"]).await;
    group.is_done().await;
    assert_eq!(worker.versions(), ["1.0.0"], "the gateway leaves it alone");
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

fn is_out(worker: &Fake, problem: Option<&str>) {
    worker.info.lock().unwrap().update.next = Some(NewVersion {
        version: "1.1.0".into(),
        problem: problem.map(str::to_owned),
        failed_ms: problem.map(|_| 1),
        ..NewVersion::default()
    });
    worker.is_on(How::Works);
}

#[tokio::test(flavor = "multi_thread")]
async fn update_still_works_after_a_worker_restarted_before_installing() {
    let (group, worker) = release_group().await;
    ask(&group.app, &[group.own.id]).await;
    group.own.gets(&["1.1.0"]).await;
    group.own.restarts_as_new();
    is_out(&worker, Some("Update failed: couldn't reach meh.tools"));
    worker.shows(|it| it.step == Handing::Ready).await;
    ask(&group.app, &[worker.id]).await;
    worker.gets(&["1.1.0"]).await;

    worker.is_off();
    is_out(&worker, None);
    group.is_done().await;
    ask(&group.app, &[worker.id]).await;
    worker.gets(&["1.1.0", "1.1.0"]).await;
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
    let shown = group.own.shows(|it| it.problem.is_some()).await.unwrap();
    assert_eq!(
        (&*shown.version, shown.problem.as_deref()),
        ("99.0.0", Some(why))
    );
    let answers = ask(&group.app, &[group.own.id]).await;
    assert_eq!(answers[&group.own.id].problem.as_deref(), Some(why));
    assert!(offer(&group.app, &[&lies], None).await.is_empty());
    assert!(group.own.handout().is_some(), "it's still not used");
    let asked = offer(&group.app, &[&lies], Some(group.own.id)).await;
    assert_eq!(asked.len(), 1, "someone can still try again");

    group.own.is_on(How::RollsBack);
    let real = program(&kind, "1.1.0", "1.1.0");
    assert_eq!(offer(&group.app, &[&real], None).await.len(), 1);
    send(&group.app, &real).await;
    group.own.gets(&["1.1.0"]).await;
    group.is_done().await;
    assert_eq!(group.own.handout(), None, "even once that one went back");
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
    drop(restarts.open());
    let store = rusqlite::Connection::open(restarts.dir.join("gateway.db")).unwrap();
    let rows = [("build", LINUX), ("handed", &restarts.own.to_string())];
    for (kind, id) in rows {
        let row = "INSERT INTO kept (kind, id, held) VALUES (?1, ?2, '[7]')";
        store.execute(row, [kind, id]).unwrap();
    }
    drop(store);
    let gateway = restarts.open();
    let own = Fake::new(&gateway, restarts.own, LINUX, "1.0.0");
    own.is_on(How::Works);
    assert_eq!(offers(&gateway, &new(LINUX, "1.1.0", 1000)), 1);
}
