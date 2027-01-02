use super::*;
use axum::{
    Router,
    http::{StatusCode, Uri},
};
use meh_daemon_common::update::Updater;
use meh_link::{
    api::{
        AskedUpdate, GatewayRequest, NewVersion, Report, UpdateThere, WorkerInfo,
        agents::{AgentFile, AskForAgent},
        gateway_rpc,
        settings::Change,
        updates::{
            Act, Again, Blocked, CheckAgent, CheckForUpdates, Failing, GetBuildPart,
            GetBuildsToJoin, GiveBuildPart, OfferBuilds, Stage, UpdateAgent, UpdateAgents,
            UpdateDevices, UpdateProgress, UpdateState, UpdateTarget, Updating, UploadBuild,
            UseChannel,
        },
        worker_commands,
    },
    build::{Build, PART, Running as Runs, StreamPacker, StreamUnpacker, hex, pack, unpack},
    release::{BuildNumber, Channel, Feed},
    release_manifest::ReleaseKeys,
    rpc::RpcResult,
    trust_alert::TrustAlert,
};
use meh_proto::thread::{Summary, ThreadTarget};
use meh_testing::Signer;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) const LINUX: &str = "mehd-linux-x64";
const MAC: &str = "mehd-darwin-arm64";
const OLD: &str = "2.0.0-dev.7";
pub(super) const NEW: &str = "2.0.0-dev.8";
const NEWER: &str = "2.0.0-dev.9";

pub(super) struct New {
    build: Build,
    bytes: Vec<u8>,
}

pub(super) fn new(kind: &str, version: &str, size: usize) -> New {
    let seed = format!("{kind} {version} ");
    made_of(kind, version, seed.bytes().cycle().take(size).collect())
}

fn made_of(kind: &str, version: &str, bytes: Vec<u8>) -> New {
    let build = Build {
        file: kind.into(),
        version: version.into(),
        sum: hex(Sha256::new_with_prefix(&bytes)),
        size: bytes.len() as u64,
        ..Build::default()
    };
    New { build, bytes }
}

fn number(version: &str) -> u32 {
    match version.split_once("-dev.") {
        Some((_, number)) => number.split('+').next().unwrap().parse().unwrap(),
        None => version.split('.').nth(1).unwrap().parse().unwrap(),
    }
}

fn keys(of: &Signer) -> ReleaseKeys {
    ReleaseKeys::of_releases(of.public().leak())
}

fn list(version: &str, is_for: Channel, all: &[&New]) -> String {
    let files = all.iter().map(|new| {
        let Build {
            sum, file, size, ..
        } = &new.build;
        format!("{sum}  {file}  {size}\n")
    });
    let number = number(version);
    let files = files.collect::<String>();
    format!("mehd {version}\nbuild {number}\nfor {is_for}\nkey ours\n{files}")
}

async fn try_offer(app: &Client, all: &[&New]) -> Result<Vec<String>, ClientError> {
    let offer = OfferBuilds {
        builds: all.iter().map(|it| it.build.clone()).collect(),
        set: Some(list(&all[0].build.version, Channel::Dev, all)),
    };
    Ok(app.ask(offer).await?.wants)
}

async fn offer(app: &Client, all: &[&New]) -> Vec<String> {
    try_offer(app, all).await.unwrap()
}

async fn is_busy(app: &Client, all: &[&New]) -> bool {
    let error = try_offer(app, all).await.unwrap_err();
    let busy = ErrorCode::Busy;
    matches!(error, ClientError::Refused { code, .. } if code == busy)
}

async fn refused(app: &Client, all: &[&New]) -> String {
    try_offer(app, all).await.unwrap_err().to_string()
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

pub(super) async fn give(app: &Client, all: &[&New]) -> Vec<String> {
    let wants = offer(app, all).await;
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
pub(super) enum How {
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

type Threads = BTreeMap<ThreadId, (ThreadTarget, Summary)>;

pub(super) struct Fake {
    gateway: Gateway,
    pub(super) id: DeviceId,
    pub(super) info: Arc<Mutex<WorkerInfo>>,
    pub(super) threads: Mutex<Threads>,
    got: Got,
    link: Mutex<Option<(u64, JoinHandle<()>)>>,
}

impl Fake {
    fn new(gateway: &Gateway, id: DeviceId, kind: &str, version: &str) -> Self {
        let running = Runs {
            file: kind.into(),
            sum: "0".repeat(64),
            unpacks: true,
            follows_channels: true,
            cant_be_replaced: false,
            pulls_builds: false,
        };
        let info = WorkerInfo {
            update: UpdateThere {
                release: version.into(),
                number: Some(BuildNumber::new(number(version))),
                build: Some(running),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        Self {
            gateway: gateway.clone(),
            id,
            info: Arc::new(Mutex::new(info)),
            threads: Mutex::default(),
            got: Arc::default(),
            link: Mutex::default(),
        }
    }

    pub(super) async fn joins(net: &Net, name: &str, kind: &str, version: &str) -> Self {
        let client = net.join(name, DeviceKind::Computer).await;
        Self::new(&net.gateway, client.paired().device, kind, version)
    }

    pub(super) fn is_on(&self, how: How) {
        let (gateway, id) = (self.gateway.clone(), self.id);
        let (info, got) = (self.info.clone(), self.got.clone());
        let (link, mut orders) = gateway.link(id);
        let hello = Report::Hello {
            info: info.lock().unwrap().clone(),
            threads: self.threads.lock().unwrap().clone(),
            projects: BTreeMap::new(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        };
        assert!(gateway.report(id, link, vec![hello]).unwrap());
        let task = tokio::spawn(async move {
            let mut coming: Option<(Build, Vec<u8>)> = None;
            while let Some(asked) = orders.recv().await {
                let GatewayRequest::Worker(gateway_rpc::Worker { command }) = asked.what else {
                    continue;
                };
                let mut after = None;
                let mut whole = None;
                let answer: RpcResult = match command {
                    WorkerCommand::TakeBuild(_) if how == How::Refuses => {
                        Err("the disk is full".to_owned().into())
                    }
                    WorkerCommand::TakeBuild(worker_commands::TakeBuild { build }) => {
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
                        assert!(part.packed);
                        bytes.extend(unpack(&part.bytes.0).unwrap());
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
                            failed_ms: (how == How::RollsBack).then(now_ms),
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

    pub(super) fn is_off(&self) {
        if let Some((link, task)) = self.link.lock().unwrap().take() {
            task.abort();
            self.gateway.unlink(self.id, link);
        }
    }

    pub(super) fn restarts_as_new(&self) {
        self.is_off();
        {
            let mut info = self.info.lock().unwrap();
            let new = info.update.next.take().unwrap();
            info.update.number = Some(BuildNumber::new(number(&new.version)));
            info.update.release = new.version;
            info.update.build.as_mut().unwrap().sum = new.sum;
        }
        self.is_on(How::Works);
    }

    #[track_caller]
    pub(super) fn gets(&self, versions: &[&str]) -> impl Future<Output = Vec<String>> {
        meh_testing::until(async || self.versions(), move |got| got == versions)
    }

    #[track_caller]
    pub(super) fn shows(
        &self,
        is_wanted: impl Fn(&Updating) -> bool,
    ) -> impl Future<Output = UpdateState> {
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

pub(super) struct Handed {
    pub(super) net: Net,
    pub(super) app: Client,
    pub(super) own: Fake,
    handing: JoinHandle<()>,
}

impl Handed {
    pub(super) async fn new() -> Self {
        Self::with(|_| Updater::default()).await
    }

    async fn with(updates: impl FnOnce(&Home) -> Updater) -> Self {
        let net = Net::new().await;
        let updates = updates(&Home(net.dir.join("atlas")));
        updates::has_updates(&net.gateway, updates);
        let app = net.join("laptop", DeviceKind::App).await;
        let own = Fake::new(&net.gateway, net.gateway.id(), LINUX, OLD);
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

    async fn another_app(&self) -> Client {
        let app = self.net.join("tablet", DeviceKind::App).await;
        let is_yours = Asks::Settle(app.paired().device, TrustAlert::Joined);
        change(&self.net.itself(), [is_yours]).await;
        app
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
async fn a_build_that_arrives_shows_on_the_gateway() {
    let group = Handed::new().await;
    let mac = Fake::joins(&group.net, "studio", MAC, OLD).await;
    mac.is_on(How::Works);
    let (linux, darwin) = (new(LINUX, NEW, PART), new(MAC, NEW, PART));
    let arriving = |percent| Updating::Arriving {
        version: NEW.into(),
        percent,
    };
    offer(&group.app, &[&linux, &darwin]).await;
    assert_eq!((group.own.is(), mac.update()), (arriving(0), None));
    part(&group.app, &darwin, 0).await.unwrap();
    assert_eq!(group.own.is(), arriving(50));
    let index = group.app.ask(GetIndex::OURS).await.unwrap();
    let going = UpdateProgress {
        of: UpdateTarget::Device {
            device: group.own.id,
        },
        is: Stage::Going,
        version: Some(NEW.into()),
        installs: false,
    };
    assert_eq!(index.underway, [going]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_installed_build_reaches_every_device_its_made_for_with_updates_off_too() {
    let group = Handed::new().await;
    group.updates_are_off().await;
    let same = Fake::joins(&group.net, "atlas-2", LINUX, OLD).await;
    let mac = Fake::joins(&group.net, "studio", MAC, OLD).await;
    let other = Fake::joins(&group.net, "pi", "mehd-linux-arm64", OLD).await;
    for fake in [&same, &mac, &other] {
        fake.is_on(How::Works);
    }
    let (linux, darwin) = (new(LINUX, NEW, PART + 9), new(MAC, NEW, 2 * PART));
    let wants = give(&group.app, &[&linux, &darwin]).await;
    assert_eq!(wants.len(), 2);
    group.own.gets(&[NEW]).await;
    group.is_done().await;
    assert!(same.versions().is_empty() && mac.versions().is_empty());
    let waits = Updating::Waits {
        version: NEW.into(),
        after: Some(group.own.id),
        again_ms: None,
    };
    assert_eq!(mac.is(), waits);

    group.own.restarts_as_new();
    same.gets(&[NEW]).await;
    mac.gets(&[NEW]).await;
    assert_eq!(mac.got.lock().unwrap()[0].1, darwin.bytes);
    for fake in [&same, &mac] {
        fake.restarts_as_new();
    }
    group.is_done().await;
    let by = Blocked::NothingForIt;
    let is = |fake: &Fake| fake.update().map(|update| update.is);
    assert_eq!(is(&other), Some(Updating::Blocked { by }));
    assert_eq!((is(&same), is(&mac), is(&group.own)), (None, None, None));
    assert!(other.versions().is_empty(), "there was none for it");
    let channel = group.net.gateway.index().state.channel;
    assert_eq!(channel, Some(Channel::Dev));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_install_of_a_number_wins_and_a_lower_number_is_refused() {
    let group = Handed::new().await;
    let again = ["2.0.0-dev.8+aaaaaaa.changed", "2.0.0-dev.8+aaaaaaa", NEW];
    let mut got = vec![];
    for version in again {
        let new = new(LINUX, version, 1000);
        give(&group.app, &[&new]).await;
        got.push(version);
        group.own.gets(&got).await;
        group.own.restarts_as_new();
        assert!(give(&group.app, &[&new]).await.is_empty(), "it's there");
    }
    let why = refused(&group.app, &[&new(LINUX, OLD, 1000)]).await;
    assert!(why.contains("build 7") && why.contains("Rebase"), "{why}");
    let files = std::fs::read_dir(group.net.dir.join("atlas/builds")).unwrap();
    assert_eq!(files.count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_installs_at_once_never_mix() {
    let group = Handed::new().await;
    let other = group.another_app().await;
    let first = new(LINUX, NEW, 3 * PART);
    offer(&group.app, &[&first]).await;
    let at = part(&group.app, &first, 0).await.unwrap();
    let why = refused(&other, &[&new(LINUX, NEWER, 1000)]).await;
    assert!(why.contains("installing another build"), "{why}");

    let sum = std::slice::from_ref(&first.build.sum);
    assert_eq!(offer(&other, &[&first]).await, sum, "the same one goes on");
    assert_eq!(part(&other, &first, 0).await.unwrap(), at, "that's there");
    let at = part(&other, &first, at).await.unwrap();
    part(&group.app, &first, at).await.unwrap();
    group.own.gets(&[NEW]).await;
    let why = refused(&other, &[&new(LINUX, NEWER, 1000)]).await;
    assert!(why.contains("still trying another build"), "{why}");
    assert!(
        is_busy(&other, &[&new(LINUX, NEWER, 1000)]).await,
        "so the command waits"
    );
    group.own.restarts_as_new();
    give(&other, &[&new(LINUX, NEWER, 1000)]).await;
    group.own.gets(&[NEW, NEWER]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_app_or_the_gateway_itself_installs_a_build_and_only_a_whole_one() {
    let group = Handed::new().await;
    let new = new(LINUX, NEW, 1000);
    let builds = vec![new.build.clone()];
    let before_sets = OfferBuilds { builds, set: None };
    let refused = group.app.ask(before_sets).await.unwrap_err();
    assert!(refused.to_string().contains("older than your gateway"));
    let mac_only = self::new(MAC, NEW, 1000);
    let why = self::refused(&group.app, &[&mac_only]).await;
    assert!(why.contains("no build for your gateway"), "{why}");

    let half = OfferBuilds {
        builds: vec![new.build.clone()],
        set: Some(list(NEW, Channel::Dev, &[&new, &mac_only])),
    };
    let refused = group.app.ask(half).await.unwrap_err();
    assert!(
        refused.to_string().contains("match the manifest"),
        "{refused}"
    );
    let no_mehd = self::new("meh-mac-arm64.dmg", NEW, 1000);
    let why = self::refused(&group.app, &[&new, &no_mehd]).await;
    assert!(why.contains("match the manifest"), "{why}");

    let bad = New {
        build: new.build.clone(),
        bytes: vec![b'x'; 1000],
    };
    offer(&group.app, &[&bad]).await;
    let error = part(&group.app, &bad, 0).await.unwrap_err();
    assert!(error.to_string().contains("damaged"), "{error}");
    send(&group.app, &new).await;
    group.own.gets(&[NEW]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_off_gets_the_last_install_when_its_back() {
    let group = Handed::new().await;
    let away = Fake::joins(&group.net, "away", LINUX, OLD).await;
    away.is_on(How::Works);
    away.is_off();
    for (version, got) in [(NEW, &[NEW][..]), (NEWER, &[NEW, NEWER])] {
        give(&group.app, &[&new(LINUX, version, 1000)]).await;
        group.own.gets(got).await;
        group.own.restarts_as_new();
    }
    group.is_done().await;
    assert!(away.versions().is_empty());
    away.is_on(How::Works);
    away.gets(&[NEWER]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_rolled_back_isnt_sent_there_again_until_its_installed_again() {
    let group = Handed::new().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, OLD).await;
    worker.is_on(How::RollsBack);
    let new = new(LINUX, NEW, 1000);
    give(&group.app, &[&new]).await;
    group.own.gets(&[NEW]).await;
    group.own.restarts_as_new();
    worker.gets(&[NEW]).await;
    worker.info.lock().unwrap().update.next = None;
    worker.is_off();
    worker.is_on(How::Works);
    group.is_done().await;
    assert_eq!(worker.versions(), [NEW]);
    assert!(give(&group.app, &[&new]).await.is_empty());
    worker.gets(&[NEW, NEW]).await;

    let next = Handed::new().await;
    let below = Fake::joins(&next.net, "gpu-01", LINUX, OLD).await;
    below.is_on(How::Works);
    next.own.is_on(How::RollsBack);
    give(&next.app, &[&new]).await;
    next.own.gets(&[NEW]).await;
    next.is_done().await;
    assert!(below.versions().is_empty(), "its gateway couldn't run it");
    next.own.is_on(How::Works);
    give(&next.app, &[&new]).await;
    next.own.gets(&[NEW, NEW]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_dev_stops_an_own_build_and_only_an_install_picks_it() {
    let group = Handed::new().await;
    let away = Fake::joins(&group.net, "away", LINUX, OLD).await;
    give(&group.app, &[&new(LINUX, NEW, 1000)]).await;
    group.own.gets(&[NEW]).await;
    group.own.restarts_as_new();
    let uses = |channel| group.app.ask(UseChannel { channel });
    uses(Channel::Stable).await.unwrap();
    away.is_on(How::Works);
    group.is_done().await;
    assert!(away.versions().is_empty(), "it waits for a release");
    assert!(uses(Channel::Dev).await.is_err());
    give(&group.app, &[&new(LINUX, NEWER, 1000)]).await;
    group.own.gets(&[NEW, NEWER]).await;
    let channel = group.net.gateway.index().state.channel;
    assert_eq!(channel, Some(Channel::Dev));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_joins_gets_the_build_its_gateway_runs() {
    let group = Handed::new().await;
    let app = &group.app;
    assert_eq!(app.ask(GetBuildsToJoin {}).await.unwrap(), None);
    let (linux, darwin) = (new(LINUX, NEW, 1000), new(MAC, NEW, PART + 9));
    give(app, &[&linux, &darwin]).await;
    group.own.gets(&[NEW]).await;
    let is_none = app.ask(GetBuildsToJoin {}).await.unwrap().is_none();
    assert!(is_none, "the gateway doesn't run it yet");
    group.own.restarts_as_new();
    let builds = app.ask(GetBuildsToJoin {}).await.unwrap().unwrap();
    let its = builds.iter().find(|it| it.file == MAC).unwrap();
    assert_eq!(its.sum, darwin.build.sum);
    let mut bytes = vec![];
    while bytes.len() < darwin.bytes.len() {
        let (sum, at) = (its.sum.clone(), bytes.len() as u64);
        let part = app.ask(GetBuildPart { sum, at }).await.unwrap();
        bytes.extend(part.unwrap().0);
    }
    assert!(bytes == darwin.bytes);
    let sum = "0".repeat(64);
    let unknown = app.ask(GetBuildPart { sum, at: 0 }).await.unwrap();
    assert_eq!(unknown, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_dev_while_the_gateway_tries_a_build_keeps_what_it_runs() {
    let group = Handed::new().await;
    let app = &group.app;
    let there = async || app.ask(GetBuildsToJoin {}).await.unwrap().is_some();
    give(app, &[&new(LINUX, NEW, 1000)]).await;
    group.own.gets(&[NEW]).await;
    group.own.info.lock().unwrap().update.is_proving = true;
    group.own.restarts_as_new();
    let channel = Channel::Stable;
    app.ask(UseChannel { channel }).await.unwrap();
    group.own.is_off();
    group.own.info.lock().unwrap().update.is_proving = false;
    group.own.is_on(How::Works);
    assert!(there().await, "a new device can still get it");

    group.own.is_off();
    let sum = "1".repeat(64);
    let its = |info: &mut WorkerInfo| info.update.build.as_mut().unwrap().sum = sum;
    its(&mut group.own.info.lock().unwrap());
    group.own.is_on(How::Works);
    assert!(!there().await, "it was replaced by hand");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_looks_for_updates() {
    let group = Handed::new().await;
    group.net.works();
    let (app, agent) = (&group.app, Harness::Codex);
    let found = app.ask(CheckForUpdates {}).await.unwrap();
    assert_eq!(found.release.as_deref(), Some("1.1.0"));
    assert_eq!(found.release_trouble, None);
    assert!(found.agents.is_empty() && found.skills.is_empty());
    let behind = app.ask(UpdateAgent { agent }).await.unwrap();
    assert!(behind.is_empty());
    app.ask(CheckAgent { agent }).await.unwrap();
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
    give(&group.app, &[&new(LINUX, NEW, 1000)]).await;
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
    group.own.gets(&[NEW]).await;
}

struct Restarts {
    dir: meh_testing::TestDir,
    own: DeviceId,
    key: DeviceKey,
}

impl Restarts {
    fn new() -> Self {
        let dir = meh_testing::TestDir::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        Self { dir, own, key }
    }

    async fn open(&self) -> (Gateway, Client) {
        let key = self.key.clone();
        let gateway = Gateway::open_with(&self.dir, self.own, key, "atlas", nowhere());
        let gateway = gateway.unwrap();
        updates::is_proven(&gateway);
        let at = ["127.0.0.1:0".parse().unwrap()];
        let listening = gateway_server::serve(gateway.clone(), None, &at)
            .await
            .unwrap();
        let address = listening[0].to_string();
        let app = asks::itself(&gateway, address);
        (gateway, app)
    }
}

async fn offers(app: &Client, new: &New) -> usize {
    offer(app, &[new]).await.len()
}

async fn takes(app: &Client, new: &New, at: u64) -> u64 {
    part(app, new, at).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_one_arrives_takes_it_from_the_start() {
    let restarts = Restarts::new();
    let new = new(LINUX, NEW, 2 * PART);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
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
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
    own.is_on(How::Works);
    assert_eq!(offers(&app, &new).await, 1);
    assert_eq!(takes(&app, &new, 0).await, PART as u64);
    assert_eq!(takes(&app, &new, PART as u64).await, 2 * PART as u64);
    assert_eq!((files(), offers(&app, &new).await), (1, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_restarts_while_it_hands_one_out_goes_on_by_itself() {
    let restarts = Restarts::new();
    let new = new(LINUX, NEW, 2 * PART);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
    own.is_on(How::GoesQuietAfterOnePart);
    give(&app, &[&new]).await;
    let handing = tokio::spawn(updates::hand_out(gateway.clone()));
    own.shows(|it| matches!(it, Updating::Sending { .. })).await;
    handing.abort();
    let _ = handing.await;
    drop((own, gateway, app));

    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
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
    own.gets(&[NEW]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_thats_damaged_on_disk_is_brought_again() {
    let restarts = Restarts::new();
    let new = new(LINUX, NEW, 1000);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
    own.is_on(How::Works);
    give(&app, &[&new]).await;
    let file = std::fs::read_dir(restarts.dir.join("builds"));
    let file = file.unwrap().next().unwrap().unwrap().path();
    std::fs::write(file, vec![0; 1000]).unwrap();
    let handing = tokio::spawn(updates::hand_out(gateway.clone()));
    meh_testing::until(async || offers(&app, &new).await, |wanted| *wanted == 1).await;
    assert!(own.versions().is_empty());
    takes(&app, &new, 0).await;
    own.gets(&[NEW]).await;
    handing.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_without_a_build_is_sent_none() {
    let group = Handed::new().await;
    let silent = Fake::joins(&group.net, "gpu-02", LINUX, OLD).await;
    silent.info.lock().unwrap().update.build = None;
    silent.is_on(How::Works);
    give(&group.app, &[&new(LINUX, NEW, PART + 1)]).await;
    group.own.gets(&[NEW]).await;
    group.own.restarts_as_new();
    group.is_done().await;
    assert!(silent.versions().is_empty(), "it can't take one");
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
        let answers = move |uri: Uri| {
            let path = uri.path().to_owned();
            let file = its.files.lock().unwrap().get(&path).cloned();
            its.asked.lock().unwrap().push(path);
            async { file.ok_or(StatusCode::NOT_FOUND) }
        };
        let router = Router::new().fallback(answers);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        address
    }

    fn has(&self, us: &Signer, version: &str, all: &[&New]) {
        let release = list(version, Channel::Stable, all);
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
    updates: Updater,
}

impl Released {
    async fn new() -> Self {
        let (us, releases) = (Signer::new(), Releases::default());
        let feed = Feed::at(releases.serves().await);
        let mut given = None;
        let group = Handed::with(|home| {
            let updates = Updater::checked_with(keys(&us), home).reading(feed);
            given.insert(updates).clone()
        });
        let group = group.await;
        group.net.works();
        let channel = Channel::Stable;
        group.app.ask(UseChannel { channel }).await.unwrap();
        {
            let mut info = group.own.info.lock().unwrap();
            info.update.release = "1.0.0".into();
            info.update.number = Some(BuildNumber::new(number("1.0.0")));
        }
        group.own.is_on(How::Works);
        Self {
            group,
            us,
            releases,
            updates: given.unwrap(),
        }
    }

    fn uploads(&self, version: &str, all: &[&New]) {
        self.releases.has(&self.us, version, all);
        for new in all {
            self.releases.uploads(new);
        }
    }

    fn offers(&self, at: u64, version: &str) {
        let notice = self.us.notice(at, version, number(version));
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
    let mac = Fake::joins(&group.net, "studio", MAC, "1.0.0").await;
    let first = mac.info.lock().unwrap().update.build.as_mut().map(|it| {
        it.follows_channels = false;
    });
    assert!(first.is_some());
    mac.is_on(How::Works);
    let (linux, darwin) = (new(LINUX, "1.1.0", 2 * PART), new(MAC, "1.1.0", PART + 9));
    released.uploads("1.1.0", &[&linux, &darwin]);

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
async fn looking_for_updates_works_while_there_are_no_nightlies() {
    let (us, releases) = (Signer::new(), Releases::default());
    let notice = us.notice(1, "1.1.0", number("1.1.0")).into();
    let path = "/notice".to_owned();
    releases.files.lock().unwrap().insert(path, notice);
    let folder = meh_testing::TestDir::new();
    let release = keys(&us).release;
    let keys = ReleaseKeys {
        release,
        nightly: release,
    };
    let feed = Feed::at(releases.serves().await);
    let updates = Updater::checked_with(keys, &Home(folder.to_path_buf())).reading(feed);
    updates.follows(Channel::Stable);
    let looking = tokio::spawn(updates.clone().look());
    let asked = async || releases.asked.lock().unwrap().clone();
    meh_testing::until(asked, |asked| asked.len() == 2).await;

    updates.look_now().await.unwrap();
    let offer = updates.offered(Channel::Stable).unwrap();
    assert_eq!(offer.version.to_string(), "1.1.0");
    assert!(updates.has_heard_the_notice());
    let kept = Updater::checked_with(keys, &Home(folder.to_path_buf()));
    assert!(!kept.has_heard_the_notice(), "it may be an old one");
    assert!(!updates.has_nightlies());
    updates.follows(Channel::Nightly);
    updates.look_now().await.unwrap_err();
    looking.abort();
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
    ask(&group.app, &[group.own.id]).await;
    let shown = group.own.shows(|it| it.why_it_failed().is_some()).await;
    let why = shown.is.why_it_failed().unwrap();
    assert!(why.contains("404"), "{why}");
    assert_eq!(shown.can, Some(Act::TryAgain));

    releases.uploads(&linux);
    let asked = ask(&group.app, &[group.own.id]).await;
    assert_eq!(asked[&group.own.id].problem, None);
    group.own.gets(&["1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_updates_off_a_release_waits_until_someone_asks_also_with_a_full_disk() {
    let released = Released::new().await;
    let group = &released.group;
    group.updates_are_off().await;
    let worker = Fake::joins(&group.net, "gpu-01", LINUX, "1.0.0").await;
    worker.is_on(How::Works);
    released.uploads("1.1.0", &[&new(LINUX, "1.1.0", 1000)]);
    released.offers(1, "1.1.0");
    group.own.shows(|it| *it == is_ready("1.1.0")).await;
    group.is_done().await;
    assert!(group.own.versions().is_empty());

    let database = rusqlite::Connection::open(group.net.dir.join("atlas/gateway.db")).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON kept
                  BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(refuse).unwrap();
    let answers = ask(&group.app, &[worker.id]).await;
    assert_eq!(answers[&worker.id].after, Some(group.own.id));
    assert_eq!(answers[&worker.id].version, "1.1.0");
    group.own.gets(&["1.1.0"]).await;
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    group.own.restarts_as_new();
    worker.gets(&["1.1.0"]).await;

    worker.is_off();
    worker.info.lock().unwrap().update.next = None;
    worker.is_on(How::Works);
    group.is_done().await;
    ask(&group.app, &[worker.id]).await;
    worker.gets(&["1.1.0", "1.1.0"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_thats_withdrawn_goes_no_further() {
    let released = Released::new().await;
    let group = &released.group;
    group.own.is_on(How::Refuses);
    released.uploads("1.1.0", &[&new(LINUX, "1.1.0", 1000)]);
    released.offers(1, "1.1.0");
    group.own.shows(|it| it.why_it_failed().is_some()).await;
    released.offers(2, "1.0.0");
    group.own.is_on(How::Works);
    ask(&group.app, &[group.own.id]).await;
    group.is_done().await;
    assert!(group.own.versions().is_empty());
    released.offers(3, "1.1.0");
    ask(&group.app, &[group.own.id]).await;
    group.own.gets(&["1.1.0"]).await;
}

fn program(kind: &str, says: &str, version: &str) -> New {
    let script = format!("#!/bin/sh\necho mehd {says}\n");
    made_of(kind, version, script.into_bytes())
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_isnt_what_it_says_is_refused_and_another_still_works() {
    let updates = Updater::default();
    let kind = updates.look_at_itself().unwrap().file;
    let group = Handed::with(|_| updates).await;
    let running = |file: String| {
        let mut info = group.own.info.lock().unwrap();
        info.update.build.as_mut().unwrap().file = file;
    };
    running(kind.clone());
    group.own.is_on(How::RollsBack);
    let lies = program(&kind, OLD, NEW);
    assert_eq!(offer(&group.app, &[&lies]).await.len(), 1);
    let error = part(&group.app, &lies, 0).await.unwrap_err();
    assert!(
        error.to_string().contains("it's build 7, not build 8"),
        "{error}"
    );
    group.is_done().await;
    assert!(group.own.versions().is_empty());

    let real = program(&kind, NEW, NEW);
    assert_eq!(offer(&group.app, &[&real]).await.len(), 1);
    send(&group.app, &real).await;
    group.own.gets(&[NEW]).await;
    group.is_done().await;
    let went_back = group.own.is();
    assert_eq!(went_back.version(), Some(NEW));
    let why = "build 8 didn't start, so meh rolled it back.";
    assert_eq!(went_back.why_it_failed().unwrap(), why);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_apps_can_send_the_last_part_together() {
    let group = Handed::new().await;
    let other = group.another_app().await;
    for at in 8..20 {
        let version = format!("2.0.0-dev.{at}");
        let new = new(LINUX, &version, 1000);
        assert_eq!(offer(&group.app, &[&new]).await.len(), 1);
        let both = tokio::join!(part(&group.app, &new, 0), part(&other, &new, 0));
        assert_eq!((both.0.unwrap(), both.1.unwrap()), (1000, 1000));
        let got = async || group.own.versions().last().cloned();
        meh_testing::until(got, |got| got.as_ref() == Some(&version)).await;
        group.own.restarts_as_new();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_works_once_it_takes_the_next_update() {
    let group = Handed::new().await;
    let script = group.net.join("ci", DeviceKind::Script).await;
    let updates = Updater::default();
    let refused = updates.clone().can_be_replaced(script);
    let soon = std::time::Duration::from_millis(200);
    assert!(tokio::time::timeout(soon, refused).await.is_err());
    assert!(!updates.has_reached_gateway());
    updates.clone().can_be_replaced(group.net.itself()).await;
    assert!(updates.has_reached_gateway());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_it_cant_read_doesnt_stop_the_gateway() {
    let restarts = Restarts::new();
    drop(restarts.open().await);
    let store = rusqlite::Connection::open(restarts.dir.join("gateway.db")).unwrap();
    let rows = [("build", "running"), ("handed", &restarts.own.to_string())];
    for (kind, id) in rows {
        let row = "INSERT INTO kept (kind, id, held) VALUES (?1, ?2, '[7]')";
        store.execute(row, [kind, id]).unwrap();
    }
    drop(store);
    let (gateway, app) = restarts.open().await;
    let own = Fake::new(&gateway, restarts.own, LINUX, OLD);
    own.is_on(How::Works);
    assert_eq!(offers(&app, &new(LINUX, NEW, 1000)).await, 1);
}

fn pack_stream(bytes: &[u8]) -> Vec<u8> {
    let mut packer = StreamPacker::default();
    let mut out = Vec::new();
    for chunk in bytes.chunks(32 * 1024) {
        out.extend(packer.push(chunk).unwrap());
    }
    out.extend(packer.finish().unwrap());
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn streamed_upload_delivers_builds_and_rejects_corrupt_streams() {
    let group = Handed::new().await;
    let build = new(LINUX, NEW, PART + 50_000);
    assert_eq!(
        offer(&group.app, &[&build]).await,
        std::slice::from_ref(&build.build.sum)
    );

    let upload = UploadBuild {
        sum: build.build.sum.clone(),
    };
    let bad = group
        .app
        .upload(&upload, || Ok(reqwest::Body::from(b"not-deflate".to_vec())))
        .await;
    assert!(bad.is_err());

    let packed = pack_stream(&build.bytes);
    let taken = group
        .app
        .upload(&upload, || Ok(reqwest::Body::from(packed.clone())))
        .await
        .unwrap();
    assert_eq!(taken.at, build.build.size);
    group.own.gets(&[NEW]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_hand_out_sends_to_multiple_workers_at_once() {
    let group = Handed::new().await;
    let attic = Fake::joins(&group.net, "attic", LINUX, OLD).await;
    let desk = Fake::joins(&group.net, "desk", LINUX, OLD).await;
    attic.is_on(How::GoesQuietAfterOnePart);
    desk.is_on(How::Works);

    let build = new(LINUX, NEW, PART + 1024);
    give(&group.app, &[&build]).await;
    group.own.gets(&[NEW]).await;
    group.own.restarts_as_new();

    desk.gets(&[NEW]).await;
    attic.is_off();
}

#[tokio::test(flavor = "multi_thread")]
async fn worker_pulls_build_over_http_and_unmatched_pull_is_refused() {
    let group = Handed::new().await;
    let client = group.net.join("puller", DeviceKind::Computer).await;
    let id = client.paired().device;
    let build = new(LINUX, NEW, PART + 33_000);
    give(&group.app, &[&build]).await;
    group.own.gets(&[NEW]).await;
    group.own.restarts_as_new();

    assert!(
        client
            .download(&format!("/link/builds/{}", build.build.sum))
            .await
            .is_err()
    );

    let (link, mut orders) = group.net.gateway.link(id);
    let mut info = WorkerInfo {
        update: UpdateThere {
            release: OLD.into(),
            number: Some(BuildNumber::new(number(OLD))),
            build: Some(Runs {
                file: LINUX.into(),
                sum: "0".repeat(64),
                unpacks: true,
                follows_channels: true,
                cant_be_replaced: false,
                pulls_builds: true,
            }),
            ..UpdateThere::default()
        },
        ..WorkerInfo::default()
    };
    let hello = Report::Hello {
        info: info.clone(),
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: Default::default(),
        there: Default::default(),
        parts: 0,
    };
    assert!(group.net.gateway.report(id, link, vec![hello]).unwrap());

    let asked = loop {
        let asked = orders.recv().await.unwrap();
        if let GatewayRequest::Worker(gateway_rpc::Worker {
            command: WorkerCommand::PullBuild(pull),
        }) = asked.what
        {
            break (asked.id, pull.build);
        }
    };
    assert_eq!(asked.1.sum, build.build.sum);

    let mut response = client
        .download(&format!("/link/builds/{}", asked.1.sum))
        .await
        .unwrap();
    let mut unpacker = StreamUnpacker::new(asked.1.size).unwrap();
    let mut received = Vec::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        unpacker
            .push(&chunk, |bytes| {
                received.extend_from_slice(bytes);
                Ok(())
            })
            .unwrap();
    }
    unpacker
        .finish(|bytes| {
            received.extend_from_slice(bytes);
            Ok(())
        })
        .unwrap();
    assert_eq!(received, build.bytes);

    let answer = Report::Answer {
        order: asked.0,
        result: Ok(Value::Null),
    };
    info.update.next = Some(NewVersion {
        version: build.build.version.clone(),
        sum: build.build.sum.clone(),
        ..NewVersion::default()
    });
    assert!(
        group
            .net
            .gateway
            .report(id, link, vec![answer, Report::Info { info }])
            .unwrap()
    );
    group.is_done().await;
    group.net.gateway.unlink(id, link);
}
