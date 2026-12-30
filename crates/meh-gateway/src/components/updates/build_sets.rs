use super::{
    State, changed, fleet, put_handed,
    rollout::{TurnedDown, has_ended},
    show,
};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
    shared::access::Caller,
};
use axum::body::Body;
use futures_core::Stream;
use meh_daemon_common::{
    blocking_mutex::block_in_place,
    incoming_file::{self, IncomingBuild, ReceivedFile},
};
use meh_link::{
    api::{
        WorkerInfo,
        updates::{BuildTaken, GiveBuildPart, OfferBuilds, Offered, Percent, UploadBuild},
    },
    build::{Build, MOST, PART, StreamUnpacker, unpack},
    release::{Channel, name},
    release_manifest::{ReleaseManifest, SignedManifest},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{id::DeviceId, system::System};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, time::timeout};

const STALLED: Duration = Duration::from_secs(60);
const STREAM_STALLS_AFTER: Duration = Duration::from_secs(40);
const LONGEST_UPLOAD: Duration = Duration::from_secs(30 * 60);
const RUNNING: &str = "running";
const COMING: &str = "coming";

type Place = Arc<Mutex<Option<IncomingBuild>>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptSet {
    of: SignedManifest,
    since_ms: u64,
    files: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub set: ReleaseManifest,
    kept: KeptSet,
}

impl Held {
    pub fn new(of: SignedManifest, set: ReleaseManifest, since_ms: u64) -> Self {
        let files = BTreeSet::new();
        Self {
            set,
            kept: KeptSet {
                of,
                since_ms,
                files,
            },
        }
    }

    fn read(kept: KeptSet) -> Option<Self> {
        let set = ReleaseManifest::read(&kept.of.text).ok()?;
        Some(Self { set, kept })
    }

    pub fn since_ms(&self) -> u64 {
        self.kept.since_ms
    }

    pub fn is_own(&self) -> bool {
        self.kept.of.signature.is_none()
    }

    pub fn is_release(&self) -> bool {
        !self.is_own() && self.set.is_for == Channel::Stable
    }

    pub fn build(&self, file: &str, channel: Channel) -> Option<Build> {
        self.kept.of.build(&self.set, file, channel)
    }

    pub fn has(&self, file: &str) -> bool {
        self.kept.files.contains(file)
    }

    #[cfg(test)]
    pub fn with(mut self, files: &[&str]) -> Self {
        self.kept.files = files.iter().map(|&file| file.to_owned()).collect();
        self
    }

    fn name_of(&self, file: &str) -> Option<String> {
        Some(on_disk(file, self.set.sum_of(file)?))
    }

    fn names(&self) -> BTreeSet<String> {
        let files = self.kept.files.iter();
        files.filter_map(|file| self.name_of(file)).collect()
    }
}

fn on_disk(file: &str, sum: &str) -> String {
    format!("{file}-{}", sum.get(..16).unwrap_or(sum))
}

struct Bringing {
    held: Held,
    wanted: Vec<Build>,
    at: u64,
    heard: Instant,
}

impl Bringing {
    fn goes_on(&self) -> bool {
        self.heard.elapsed() < STALLED
    }

    fn arrived(&self) -> u64 {
        let there = self.wanted.iter().filter(|it| self.held.has(&it.file));
        there.map(|it| it.size).sum()
    }

    fn percent(&self) -> Percent {
        let all = self.wanted.iter().map(|it| it.size).sum();
        percent(self.arrived() + self.at, all)
    }
}

struct Fetching {
    build: Build,
    percent: Percent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendingBuild {
    pub sum: String,
    pub percent: Percent,
    pub token: u64,
}

pub struct Sets {
    pub(super) folder: PathBuf,
    pub(super) running: Option<Held>,
    pub(super) coming: Option<Held>,
    bringing: Option<Bringing>,
    fetching: Option<Fetching>,
    place: Place,
    pub(super) turned_down: Option<TurnedDown>,
    pub(super) sending: BTreeMap<DeviceId, SendingBuild>,
    pub(super) next_send_token: u64,
    pub(super) asks: Vec<tokio::sync::oneshot::Sender<()>>,
}

pub fn percent(at: u64, size: u64) -> Percent {
    const STEP: u64 = 5;
    let percent = at.saturating_mul(100) / size.max(1);
    (percent.min(100) / STEP * STEP) as Percent
}

impl Sets {
    pub fn load(tx: &Tx, folder: PathBuf) -> Result<Self> {
        incoming_file::clear_temp_files(&folder);
        let mut all: BTreeMap<String, KeptSet> = load_all(tx, ValueKind::Build)?;
        let mut held = |which: &str| {
            let mut held = Held::read(all.remove(which)?)?;
            let is_whole = |file: &String| {
                let listed = held.set.files.get(file);
                listed.is_some_and(|its| {
                    let there = folder.join(on_disk(file, &its.sum)).metadata();
                    there.is_ok_and(|there| there.len() == its.size)
                })
            };
            let files = held.kept.files.iter().filter(|file| is_whole(file));
            let files = files.cloned().collect();
            held.kept.files = files;
            Some(held)
        };
        let (running, coming) = (held(RUNNING), held(COMING));
        let sets = Self {
            folder,
            running,
            coming,
            bringing: None,
            fetching: None,
            place: Arc::default(),
            turned_down: None,
            sending: BTreeMap::new(),
            next_send_token: 0,
            asks: vec![],
        };
        sets.forget_the_rest();
        Ok(sets)
    }

    pub fn sending_percents(&self) -> BTreeMap<DeviceId, Percent> {
        self.sending
            .iter()
            .map(|(id, it)| (*id, it.percent))
            .collect()
    }

    fn forget_the_rest(&self) {
        let kept = self.running.iter().chain(&self.coming);
        let bringing = self.bringing.as_ref().map(|it| &it.held);
        let names: BTreeSet<_> = kept.chain(bringing).flat_map(Held::names).collect();
        for file in std::fs::read_dir(&self.folder).into_iter().flatten() {
            let Ok(file) = file else { continue };
            let name = file.file_name().to_string_lossy().into_owned();
            let is_a_mehd = System::ALL.iter().any(|its| name.starts_with(its.mehd()));
            if is_a_mehd && !names.contains(&name) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    pub fn arriving(&self) -> Option<(&str, &str, Percent)> {
        let bringing = self.bringing.as_ref().filter(|it| it.goes_on());
        let brought = bringing.map(|it| (it.held.set.release.as_str(), "", it.percent()));
        let fetched = self.fetching.as_ref();
        brought.or_else(|| fetched.map(|it| (&*it.build.version, &*it.build.file, it.percent)))
    }

    pub fn file_of(&self, build: &Build) -> Option<PathBuf> {
        let mut held = self.running.iter().chain(&self.coming);
        let has = |it: &&Held| it.has(&build.file) && it.set.has(build);
        held.find(has)?;
        Some(self.folder.join(on_disk(&build.file, &build.sum)))
    }

    fn is_on_disk(&self, build: &Build) -> bool {
        let bringing = self.bringing.as_ref().map(|it| &it.held);
        let has = |it: &Held| it.has(&build.file) && it.set.has(build);
        self.file_of(build).is_some() || bringing.is_some_and(has)
    }

    fn size_of(&self, sum: &str) -> Option<u64> {
        let bringing = self.bringing.as_ref().map(|it| &it.held);
        let mut held = self.running.iter().chain(&self.coming).chain(bringing);
        held.find_map(|held| {
            let mut files = held.set.files.iter();
            let (_, listed) = files.find(|(file, its)| its.sum == sum && held.has(file))?;
            Some(listed.size)
        })
    }

    pub fn fetches(&mut self, build: Option<(&Build, Percent)>) {
        self.fetching = build.map(|(build, percent)| Fetching {
            build: build.clone(),
            percent,
        });
    }

    fn lists(&self, build: &Build) -> bool {
        let mut held = self.running.iter().chain(&self.coming);
        held.any(|held| held.set.has(build))
    }
}

pub fn say(error: impl ToString) -> GatewayError {
    RpcError::from(error.to_string()).into()
}

fn no_longer_needed() -> GatewayError {
    RpcError::new(
        RpcErrorKind::Gone,
        "the gateway doesn't need that one any more",
    )
    .into()
}

fn put(step: &mut Step, which: &'static str, held: Option<Held>) -> Result<()> {
    set(
        step.tx(),
        ValueKind::Build,
        &which,
        held.as_ref().map(|held| &held.kept),
    )?;
    step.change(move |state: &mut State| {
        match which {
            RUNNING => state.sets.running = held,
            _ => {
                state.sets.coming = held;
                state.sets.turned_down = None;
            }
        }
        block_in_place(|| state.sets.forget_the_rest());
    });
    Ok(())
}

pub fn comes(step: &mut Step, held: Option<Held>) -> Result<()> {
    put(step, COMING, held)
}

pub fn settle(step: &mut Step, info: &WorkerInfo) -> Result<()> {
    let state = step.mine::<State>();
    let Some(coming) = &state.sets.coming else {
        return Ok(());
    };
    if state.is_proven && info.update.has_settled_on(&coming.set) {
        let coming = coming.clone();
        put(step, RUNNING, Some(coming))?;
        return put(step, COMING, None);
    }
    let running = info.update.build.as_ref();
    let went_back = |file: &str| has_ended(info.update.next.as_ref(), coming, file);
    match coming.is_own() && running.is_some_and(|it| went_back(&it.file)) {
        true => put(step, COMING, None),
        false => Ok(()),
    }
}

fn is_whole(build: &Build) -> bool {
    let is_sum = build.sum.len() == 64 && build.sum.bytes().all(|it| it.is_ascii_hexdigit());
    is_sum && build.size > 0 && build.size <= MOST
}

fn why_not(view: &View, set: &ReleaseManifest) -> std::result::Result<(), RpcError> {
    let not_yet = |why: &str| RpcError::new(RpcErrorKind::NotYet, why);
    let state = view.mine::<State>();
    if let Some(keys) = state.itself.keys()
        && !set.trusts_one_of(keys)
    {
        let why = "it's built without the release keys of this gateway, so it could never go back to a release";
        return Err(why.into());
    }
    let is_bringing = state.sets.bringing.as_ref();
    if is_bringing.is_some_and(|it| it.goes_on() && it.held.set != *set) {
        return Err(
            "your gateway is getting another build right now. Try again in a minute".into(),
        );
    }
    let own = view.index().workers.get(&view.own());
    let running = own.and_then(|own| Some((&own.update, own.update.build.as_ref()?)));
    let (its, running) = running.ok_or_else(|| {
        not_yet("your gateway doesn't say what it runs yet. Try again in a minute")
    })?;
    if !state.is_proven || its.is_restarting || its.is_proving || its.is_installing() {
        return Err(not_yet(
            "your gateway is still trying another build. Try again in a few minutes",
        ));
    }
    let sum = set.sum_of(&running.file);
    let sum = sum.ok_or_else(|| format!("it has nothing for your gateway, {}", running.file))?;
    if running.cant_be_replaced && sum != running.sum {
        return Err(meh_daemon_common::update::CANT_REPLACE.into());
    }
    let held = state.sets.running.as_ref().map(|held| held.set.number);
    let runs = its.number().max(held);
    if let Some(runs) = runs.filter(|runs| set.number < *runs) {
        let number = set.number;
        return Err(format!(
            "it's build {number}, and your gateway runs {runs}, which has newer commits of main. Rebase on main, then try again"
        )
        .into());
    }
    Ok(())
}

pub async fn offer(gateway: Gateway, caller: Caller, offer: OfferBuilds) -> Result<Offered> {
    let OfferBuilds { builds, set: text } = offer;
    if builds.is_empty() && text.is_none() {
        return Ok(Offered { wants: vec![] });
    }
    let older = "that meh is older than your gateway, so it can't give it a build. Update it first";
    let text = text.ok_or_else(|| say(older))?;
    let set = ReleaseManifest::read(&text).map_err(say)?;
    let is_a_mehd = |build: &Build| System::that_runs(&build.file).is_some();
    let offered = |build: &Build| is_a_mehd(build) && set.has(build) && is_whole(build);
    let is_brought = |file: &str| builds.iter().any(|build| build.file == file);
    if !builds.iter().all(offered) || !set.mehds().all(is_brought) {
        return Err(say("its files aren't the ones in its list. Build it again"));
    }
    let wants = gateway.with(|core| {
        core.view().beyond_doubt(caller.device())?;
        why_not(&core.view(), &set)?;
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        let again = sets.bringing.take_if(|it| it.held.set == set);
        let held = Held::new(SignedManifest::own(text), set, 0);
        let mut held = again.map_or(held, |again| again.held);
        let is_there = |build: &&Build| sets.is_on_disk(build);
        let there = builds.iter().filter(is_there);
        held.kept.files.extend(there.map(|it| it.file.clone()));
        let left = builds.iter().filter(|build| !held.has(&build.file));
        let wants = left.map(|build| build.sum.clone()).collect::<Vec<_>>();
        sets.bringing = Some(Bringing {
            held,
            wanted: builds,
            at: 0,
            heard: Instant::now(),
        });
        show(&mut view);
        Ok::<_, GatewayError>(wants)
    })?;
    if wants.is_empty() {
        has_all(&gateway, &caller)?;
    }
    Ok(Offered { wants })
}

fn has_all(gateway: &Gateway, caller: &Caller) -> Result<()> {
    gateway.with(|core| {
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        let is_whole = |it: &Bringing| it.wanted.iter().all(|build| it.held.has(&build.file));
        let Some(brought) = sets.bringing.take_if(|it| is_whole(it)) else {
            return Ok(());
        };
        why_not(&core.view(), &brought.held.set)?;
        let version = name(&brought.held.set.release);
        core.act(caller, Keep::ForSure, |step| {
            let mut held = brought.held;
            held.kept.since_ms = step.now_ms();
            step.edit(|state| {
                state.channel = Some(Channel::Dev);
                Ok(())
            })?;
            step.log_anyway(format!("gave all devices {version}, a build of your own"));
            let release = held.set.release.clone();
            comes(step, Some(held))?;
            let devices: Vec<_> = step.settings().devices.keys().copied().collect();
            for device in devices {
                put_handed(step, device, |handed| handed.asked(&release))?;
            }
            Ok(())
        })?;
        core.save(While::ItsTheGateway, Keep::ForSure, settle_itself)?;
        changed(&mut core.view());
        Ok(())
    })
}

pub fn settle_itself(step: &mut Step) -> Result<()> {
    let own = step.index().workers.get(&step.own());
    own.map_or(Ok(()), |info| settle(step, info))
}

enum Look {
    Has(BuildTaken),
    Takes {
        build: Box<Build>,
        folder: PathBuf,
        place: Place,
    },
}

fn look_for(gateway: &Gateway, sum: &str) -> Result<Look> {
    gateway.with(|core| {
        let mut view = core.view();
        view.still_works()?;
        let sets = &mut view.mine_mut::<State>().sets;
        if let Some(at) = sets.size_of(sum) {
            return Ok(Look::Has(BuildTaken { at }));
        }
        let bringing = sets.bringing.as_ref();
        let build = bringing.and_then(|it| it.wanted.iter().find(|build| build.sum == sum));
        let build = build.ok_or_else(no_longer_needed)?;
        Ok(Look::Takes {
            build: Box::new(build.clone()),
            folder: sets.folder.clone(),
            place: sets.place.clone(),
        })
    })
}

pub async fn take_part(
    gateway: Gateway,
    caller: Caller,
    part: GiveBuildPart,
) -> Result<BuildTaken> {
    let place = match look_for(&gateway, &part.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { place, .. } => place,
    };
    let mut incoming_build = place.lock().await;
    let (build, folder) = match look_for(&gateway, &part.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { build, folder, .. } => (*build, folder),
    };
    let unpacked;
    let bytes = match part.packed {
        true => {
            unpacked = unpack(&part.bytes.0)?;
            &unpacked
        }
        false => &part.bytes.0,
    };
    if bytes.len() > PART {
        return Err(say("that's more than fits in a part"));
    }
    let (at, whole) = block_in_place(|| {
        let its = incoming_build.take().filter(|it| it.matches_build(&build));
        let mut its = match its {
            Some(its) => its,
            None => IncomingBuild::start(&folder, build.clone())?,
        };
        let is_whole =
            its.is_next_chunk(part.at, bytes) && its.write_chunk(part.at, bytes).map_err(say)?;
        let at = its.offset();
        if !is_whole {
            *incoming_build = Some(its);
            return Ok((at, None));
        }
        Ok::<_, GatewayError>((at, Some(its.finish().map_err(say)?)))
    })?;
    gateway.with(|core| {
        let mut view = core.view();
        if let Some(it) = &mut view.mine_mut::<State>().sets.bringing {
            (it.at, it.heard) = (at, Instant::now());
        }
        show(&mut view);
    });
    if let Some((build, file)) = whole {
        commit_brought(&gateway, &caller, &build, &file).await?;
    }
    Ok(BuildTaken { at })
}

struct ResetBringing<'a> {
    gateway: &'a Gateway,
    sum: String,
    active: bool,
}

impl Drop for ResetBringing<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.gateway.with(|core| {
            let mut view = core.view();
            let sets = &mut view.mine_mut::<State>().sets;
            if let Some(it) = &mut sets.bringing
                && it.wanted.iter().any(|b| b.sum == self.sum)
            {
                it.at = 0;
                show(&mut view);
            }
        });
    }
}

pub async fn take_stream(
    gateway: Gateway,
    caller: Caller,
    upload: UploadBuild,
    body: Body,
) -> Result<BuildTaken> {
    let place = match look_for(&gateway, &upload.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { place, .. } => place,
    };
    let mut incoming_build = place.lock().await;
    let (build, folder) = match look_for(&gateway, &upload.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { build, folder, .. } => (*build, folder),
    };
    *incoming_build = None;
    let mut reset = ResetBringing {
        gateway: &gateway,
        sum: build.sum.clone(),
        active: true,
    };
    let mut shown_percent = gateway.with(|core| {
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        let percent = if let Some(it) = &mut sets.bringing {
            (it.at, it.heard) = (0, Instant::now());
            it.percent()
        } else {
            0
        };
        show(&mut view);
        percent
    });
    let mut its = block_in_place(|| IncomingBuild::start(&folder, build.clone()))?;
    let mut unpacker = StreamUnpacker::new(build.size).map_err(say)?;
    let mut stream = body.into_data_stream();
    let deadline = Instant::now() + LONGEST_UPLOAD;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(say("the upload took too long. Try again"));
        }
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx));
        let Some(chunk) = timeout(STREAM_STALLS_AFTER.min(remaining), next)
            .await
            .map_err(|_| say("the upload stalled. Try again"))?
        else {
            break;
        };
        let chunk = chunk.map_err(|_| say("the upload broke off. Try again"))?;
        let still_wanted = gateway.with(|core| {
            let view = core.view();
            view.still_works().is_ok()
                && view
                    .mine::<State>()
                    .sets
                    .bringing
                    .as_ref()
                    .is_some_and(|it| it.held.set.has(&build))
        });
        if !still_wanted {
            return Err(no_longer_needed());
        }
        let at = block_in_place(|| {
            unpacker.push(&chunk, |bytes| {
                let offset = its.offset();
                its.write_chunk(offset, bytes).map(drop)
            })?;
            Ok::<_, String>(its.offset())
        })
        .map_err(say)?;
        gateway.with(|core| {
            let mut view = core.view();
            if let Some(it) = &mut view.mine_mut::<State>().sets.bringing
                && it.held.set.has(&build)
            {
                (it.at, it.heard) = (at, Instant::now());
                let now_percent = it.percent();
                if now_percent != shown_percent {
                    shown_percent = now_percent;
                    show(&mut view);
                }
            }
        });
    }
    let (build, file, at) = block_in_place(|| {
        unpacker.finish(|bytes| {
            let offset = its.offset();
            its.write_chunk(offset, bytes).map(drop)
        })?;
        let at = its.offset();
        let (build, file) = its.finish()?;
        Ok::<_, String>((build, file, at))
    })
    .map_err(say)?;
    commit_brought(&gateway, &caller, &build, &file).await?;
    reset.active = false;
    Ok(BuildTaken { at })
}

async fn commit_brought(
    gateway: &Gateway,
    caller: &Caller,
    build: &Build,
    file: &ReceivedFile,
) -> Result<()> {
    check_binary_here(gateway, build, file).await?;
    gateway.with(|core| {
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        let to = sets.folder.join(on_disk(&build.file, &build.sum));
        let bringing = sets.bringing.as_mut();
        let it = bringing.filter(|it| it.held.set.has(build));
        let it = it.ok_or_else(no_longer_needed)?;
        block_in_place(|| std::fs::rename(file.path(), to))?;
        it.held.kept.files.insert(build.file.clone());
        (it.at, it.heard) = (0, Instant::now());
        Ok::<_, GatewayError>(())
    })?;
    has_all(gateway, caller)
}

async fn check_binary_here(gateway: &Gateway, build: &Build, file: &ReceivedFile) -> Result<()> {
    let itself = gateway.with(|core| core.view().mine::<State>().itself.clone());
    let Err(error) = itself.check_binary_here(build, file.path()).await else {
        return Ok(());
    };
    gateway.with(|core| {
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        sets.bringing.take_if(|it| it.held.set.has(build));
        if sets.lists(build) && !error.may_pass() {
            sets.turned_down = Some(TurnedDown {
                sum: build.sum.clone(),
                why: error.to_string(),
            });
        }
        changed(&mut view);
    });
    Err(say(error))
}

pub async fn was_fetched(gateway: &Gateway, build: &Build, file: &ReceivedFile) -> Result<()> {
    check_binary_here(gateway, build, file).await?;
    let version = build.version.clone();
    gateway.with(|core| {
        let view = core.view();
        view.still_works()?;
        let folder = view.mine::<State>().sets.folder.clone();
        let to = folder.join(on_disk(&build.file, &build.sum));
        block_in_place(|| std::fs::rename(file.path(), to))?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            each_with(step, build, |held| {
                held.kept.files.insert(build.file.clone());
            })
        })?;
        changed(&mut core.view());
        Ok::<_, GatewayError>(())
    })?;
    tracing::info!(version, kind = build.file, "a new mehd is here");
    Ok(())
}

fn each_with(step: &mut Step, build: &Build, change: impl Fn(&mut Held)) -> Result<()> {
    let sets = &step.mine::<State>().sets;
    let all = [(RUNNING, &sets.running), (COMING, &sets.coming)];
    for (which, held) in all {
        if let Some(held) = held.as_ref().filter(|held| held.set.has(build)) {
            let mut held = held.clone();
            change(&mut held);
            put(step, which, Some(held))?;
        }
    }
    Ok(())
}

pub fn takes_list(gateway: &Gateway, of: SignedManifest, set: ReleaseManifest) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        if !fleet(&view).lacking().list {
            return Ok(());
        }
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            comes(step, Some(Held::new(of, set, step.now_ms())))
        })?;
        core.save(While::ItsTheGateway, Keep::ForSure, settle_itself)?;
        changed(&mut core.view());
        Ok(())
    })
}

pub fn forget_file(gateway: &Gateway, build: &Build) {
    let forgotten = gateway.with(|core| {
        let forgotten = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            each_with(step, build, |held| {
                held.kept.files.remove(&build.file);
            })
        });
        changed(&mut core.view());
        forgotten
    });
    tracing::warn!(
        kind = build.file,
        "a build was damaged, so it has to come again"
    );
    if let Err(error) = forgotten {
        meh_telemetry::report!(error, "couldn't forget a build");
    }
}

pub fn drops_what_comes(step: &mut Step) -> Result<()> {
    let own = step.index().workers.get(&step.own());
    let coming = step.mine::<State>().sets.coming.as_ref();
    if own.is_some_and(|own| coming.is_some_and(|held| own.update.runs(&held.set))) {
        return Ok(());
    }
    step.change(|state: &mut State| state.sets.bringing = None);
    comes(step, None)
}
