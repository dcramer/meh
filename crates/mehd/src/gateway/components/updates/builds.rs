use super::{
    State, changed, fetching, fleet,
    handing::{Asking, KeptBuild, TurnedDown, is_whole},
    put_handed, remember, show,
};
use crate::{
    arriving::{self, Arriving, SentFile},
    aside::aside,
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::{
            Tx,
            kept::{KeptKind, keep, kept},
        },
        shared::{access::Caller, api::tells},
    },
    update::Updates as Itself,
};
use meh_link::{
    answer::Failure,
    api::{
        AskedUpdate, for_worker, order,
        updates::{BuildTaken, GiveBuildPart, OfferBuilds, Offered, Percent, UpdateDevices},
    },
    build::{Build, MOST, PART, unpack},
    release::name,
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const STEP: Percent = 5;
const STALLED: Duration = Duration::from_secs(60);
const STARTS_WITHIN: Duration = Duration::from_secs(2 * 60);

type Place = Arc<Mutex<Option<Arriving>>>;

pub struct Builds {
    pub(super) folder: PathBuf,
    kept: BTreeMap<String, KeptBuild>,
    wanted: BTreeMap<String, Wanted>,
    places: BTreeMap<String, Place>,
    broken: BTreeSet<String>,
    turned_down: Option<TurnedDown>,
    pub(super) sending: Option<(DeviceId, Percent)>,
    pub(super) asks: Vec<tokio::sync::oneshot::Sender<()>>,
}

struct Wanted {
    build: Build,
    asked_for: BTreeSet<DeviceId>,
    is_fetched: bool,
    percent: Option<Percent>,
    heard: Instant,
}

impl Wanted {
    fn is_arriving(&self) -> bool {
        self.percent.is_some() && self.heard.elapsed() < STALLED
    }
}

fn slot(build: &Build) -> String {
    match build.proof.is_some() {
        true => format!("{}/release", build.file),
        false => build.file.clone(),
    }
}

pub fn percent(at: u64, size: u64) -> Percent {
    let percent = (at * 100 / size.max(1)) as Percent;
    percent - percent % STEP
}

impl Builds {
    pub fn load(tx: &Tx, folder: PathBuf) -> Result<Self> {
        arriving::clear(&folder);
        let mut kept: BTreeMap<String, KeptBuild> = kept(tx, KeptKind::Build)?;
        let is_there = |it: &KeptBuild| {
            let file = folder.join(&it.name).metadata();
            file.is_ok_and(|file| file.len() == it.build.size)
        };
        let gone: Vec<_> = kept.iter().filter(|(_, it)| !is_there(it)).collect();
        let gone: Vec<_> = gone.into_iter().map(|(kind, _)| kind.clone()).collect();
        for kind in gone {
            kept.remove(&kind);
            keep(tx, KeptKind::Build, &kind, None::<&KeptBuild>)?;
        }
        for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if kept.values().all(|it| it.name != name) {
                let _ = std::fs::remove_file(file.path());
            }
        }
        Ok(Self {
            folder,
            kept,
            wanted: BTreeMap::new(),
            places: BTreeMap::new(),
            broken: BTreeSet::new(),
            turned_down: None,
            sending: None,
            asks: vec![],
        })
    }

    pub fn has(&self, sum: &str) -> Option<&KeptBuild> {
        self.kept.values().find(|kept| kept.build.sum == sum)
    }

    pub fn on_offer(&self, itself: &Itself) -> Vec<&Build> {
        let kept = self.kept.values().map(|it| &it.build);
        kept.filter(|build| itself.allows(build).is_ok()).collect()
    }

    fn outdone_by(&self, new: &Build) -> Vec<String> {
        let kept = self.kept.iter().filter(|(_, it)| {
            let is_older = it.build.version() <= new.version();
            new.proof.is_some() && it.build.file == new.file && is_older
        });
        let own = slot(new);
        let others = kept.map(|(slot, _)| slot.clone());
        others.filter(|other| *other != own).collect()
    }

    pub fn arriving(&self) -> BTreeMap<&str, (&Build, Percent)> {
        let is_bringing = self.wanted.values().any(Wanted::is_arriving);
        let is_next =
            |it: &Wanted| it.percent.is_none() && (is_bringing || it.heard.elapsed() < STALLED);
        let wanted = self.wanted.iter();
        let arriving = wanted.filter(|(_, it)| it.is_arriving() || is_next(it));
        arriving
            .map(|(kind, it)| (kind.as_str(), (&it.build, it.percent.unwrap_or_default())))
            .collect()
    }

    pub fn turned_down(&self, itself: &Itself) -> Option<&TurnedDown> {
        let turned_down = self.turned_down.as_ref();
        turned_down.filter(|it| itself.allows(&it.build).is_ok())
    }

    fn is_known(&self, build: &Build) -> bool {
        let kept = self.kept.get(&slot(build));
        let was_given = kept.is_some_and(|kept| {
            let is_that_number = kept.build.version() == build.version();
            kept.build.sum == build.sum || (is_that_number && kept.had.contains(&build.sum))
        });
        let arrives = self.wanted.get(&build.file).filter(|it| it.is_arriving());
        let is_arriving = arrives.is_some_and(|it| {
            let (its, new) = (it.build.version(), build.version());
            match it.build.sum == build.sum {
                true => it.is_fetched,
                false => its >= new,
            }
        });
        was_given
            || self.has(&build.sum).is_some()
            || is_arriving
            || self.broken.contains(&build.sum)
    }

    fn wants(&mut self, build: Build, asked_for: BTreeSet<DeviceId>) {
        let there = self.wanted.get_mut(&build.file);
        if let Some(there) = there.filter(|it| it.build.sum == build.sum) {
            there.build = build;
            there.heard = Instant::now();
            there.asked_for.extend(asked_for);
            return;
        }
        let kind = build.file.clone();
        let new = Wanted {
            build,
            asked_for,
            is_fetched: false,
            percent: None,
            heard: Instant::now(),
        };
        self.wanted.insert(kind, new);
    }

    pub(super) fn is_bringing(&self, kind: &str) -> bool {
        self.arriving().contains_key(kind)
    }

    pub(super) fn is_fetching(&self, build: &Build) -> bool {
        let wanted = self.wanted.get(&build.file);
        wanted.is_some_and(|it| it.is_fetched && it.build.sum == build.sum)
    }

    pub(super) fn fetches(&mut self, build: Build) {
        let kind = build.file.clone();
        self.wants(build, BTreeSet::new());
        if let Some(wanted) = self.wanted.get_mut(&kind) {
            (wanted.is_fetched, wanted.percent) = (true, Some(0));
        }
    }

    pub(super) fn stops_fetching(&mut self, build: &Build) -> bool {
        self.is_fetching(build) && self.wanted.remove(&build.file).is_some()
    }

    fn has_come(&mut self, kept: KeptBuild) {
        let kind = kept.build.file.clone();
        self.turned_down.take_if(|it| it.build.file == kind);
        if self.is_what_was_wanted(&kept.build) {
            self.wanted.remove(&kind);
        }
        for outdone in self.outdone_by(&kept.build) {
            self.kept.remove(&outdone);
        }
        self.kept.insert(slot(&kept.build), kept);
    }

    fn is_what_was_wanted(&self, build: &Build) -> bool {
        let wanted = self.wanted.get(&build.file);
        wanted.is_some_and(|it| it.build.version() <= build.version())
    }
}

fn say(error: impl ToString) -> GatewayError {
    Failure::from(error.to_string()).into()
}

struct Asks {
    of: Vec<(DeviceId, String)>,
    said: String,
}

impl Asks {
    fn put(&self, step: &mut Step) -> Result<()> {
        for (id, version) in &self.of {
            put_handed(step, *id, |handed| handed.asked(version))?;
        }
        step.log_anyway(self.said.clone());
        Ok(())
    }
}

fn also_if_unsaved<'a>(
    view: &mut View,
    saved: Result<()>,
    asks: impl IntoIterator<Item = &'a Asks>,
) -> Result<()> {
    match saved {
        Err(GatewayError::Store(error)) => {
            meh_telemetry::report!(error, "couldn't save that an update was asked for");
            for (id, version) in asks.into_iter().flat_map(|asks| &asks.of) {
                remember(view, *id, |handed| handed.asked(version));
            }
            Ok(())
        }
        saved => saved,
    }
}

struct Asked<'a> {
    build: &'a Build,
    asks: Asks,
}

fn asked_for<'a>(
    view: &View,
    device: DeviceId,
    builds: &'a [Build],
    refused: &[std::result::Result<(), String>],
) -> Result<Asked<'a>> {
    let info = view.index().workers.get(&device);
    let kind = info.and_then(|info| info.update.build.as_ref());
    let kind = kind.map(|running| running.file.as_str());
    let its = builds.iter().zip(refused);
    let mut its = its.filter(|(build, _)| kind == Some(&build.file));
    let its = its.next().or(builds.first().zip(refused.first()));
    let (build, refused) = its.ok_or_else(|| say("there's nothing in it"))?;
    refused.as_ref().map_err(say)?;
    let fleet = fleet(view);
    fleet.why_not_asked(device, build).map_err(say)?;
    let first = match fleet.needs_the_gateway_first(device, build) {
        true => view.own(),
        false => device,
    };
    let name_of_it = view.index().state.device_name(device);
    let who = BTreeSet::from([first, device]).into_iter();
    let asks = Asks {
        of: who.map(|id| (id, build.version.clone())).collect(),
        said: format!("gave meh {} for {name_of_it}", name(&build.version)),
    };
    Ok(Asked { build, asks })
}

pub async fn offer(gateway: Gateway, caller: Caller, offer: OfferBuilds) -> Result<Offered> {
    let OfferBuilds {
        mut builds,
        asked_for: device,
    } = offer;
    builds.retain(is_whole);
    for Build { file, size, .. } in builds.iter().filter(|build| build.size > MOST) {
        tracing::warn!(%file, size, "an app brought a mehd that's too big for any device");
    }
    let itself = gateway.with(|core| core.view().mine::<State>().itself.clone());
    let learned = builds.iter().map(|build| {
        itself.learn_from(build)?;
        itself.allows(build)
    });
    let refused: Vec<_> = learned
        .map(|allowed| allowed.map_err(|error| error.to_string()))
        .collect();
    let is_allowed = builds.iter().zip(&refused);
    let is_allowed = is_allowed.filter(|(_, refused)| refused.is_ok());
    let allowed: Vec<_> = is_allowed.map(|(build, _)| build.clone()).collect();
    gateway.with(|core| {
        let view = core.view();
        let asked = device.map(|device| asked_for(&view, device, &builds, &refused));
        let asked = asked.transpose()?;
        let known = &view.mine::<State>().builds;
        let mut wanted = fleet(&view).wants(&allowed, |build| known.is_known(build));
        let is_there = |build: &Build| known.has(&build.sum).is_some();
        if let Some(Asked { build, .. }) = &asked
            && !is_there(build)
            && wanted.iter().all(|it| it.sum != build.sum)
        {
            wanted.push(build);
        }
        let wanted: Vec<_> = wanted.into_iter().cloned().collect();
        let goes_out = asked.as_ref().filter(|its| is_there(its.build));
        let goes_out = goes_out.map(|its| &its.asks);
        let saved = core.act(&caller, Keep::ForSure, |step| match (goes_out, &asked) {
            (Some(asks), _) => asks.put(step),
            (None, Some(Asked { asks, .. })) => {
                step.log_anyway(asks.said.clone());
                Ok(())
            }
            (None, None) => Ok(()),
        });
        let mut view = core.view();
        also_if_unsaved(&mut view, saved, goes_out)?;
        let wants = wanted.iter().map(|build| build.sum.clone()).collect();
        for build in wanted {
            let its = asked.as_ref().filter(|its| its.build.sum == build.sum);
            let who = its.into_iter().flat_map(|its| &its.asks.of);
            let who = who.map(|(id, _)| *id).collect();
            view.mine_mut::<State>().builds.wants(build, who);
        }
        changed(&mut view);
        Ok(Offered { wants })
    })
}

enum Look {
    Has(BuildTaken),
    Takes {
        build: Build,
        folder: PathBuf,
        place: Place,
    },
}

fn look_for(gateway: &Gateway, sum: &str) -> Result<Look> {
    gateway.with(|core| {
        let mut view = core.view();
        view.still_works()?;
        let builds = &mut view.mine_mut::<State>().builds;
        if let Some(kept) = builds.has(sum) {
            let at = kept.build.size;
            return Ok(Look::Has(BuildTaken { at }));
        }
        let mut wanted = builds.wanted.values();
        let wanted = wanted.find(|it| it.build.sum == sum);
        let wanted = wanted.ok_or_else(|| say("the gateway doesn't need that one any more"))?;
        let build = wanted.build.clone();
        let place = builds.places.entry(build.file.clone()).or_default();
        Ok(Look::Takes {
            build,
            folder: builds.folder.clone(),
            place: place.clone(),
        })
    })
}

pub async fn take_part(gateway: Gateway, _: Caller, part: GiveBuildPart) -> Result<BuildTaken> {
    let place = match look_for(&gateway, &part.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { place, .. } => place,
    };
    let mut arriving = place.lock().await;
    let (build, folder) = match look_for(&gateway, &part.sum)? {
        Look::Has(all) => return Ok(all),
        Look::Takes { build, folder, .. } => (build, folder),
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
    let (at, whole) = aside(|| {
        let its = arriving.take().filter(|it| it.is_for(&build));
        let mut its = match its {
            Some(its) => its,
            None => Arriving::start(&folder, build.clone())?,
        };
        let is_whole = its.is_next(part.at, bytes) && its.take(part.at, bytes).map_err(say)?;
        let at = its.at();
        if !is_whole {
            *arriving = Some(its);
            return Ok((at, None));
        }
        Ok::<_, GatewayError>((at, Some(its.finish().map_err(say)?)))
    })?;
    let Some((build, file)) = whole else {
        say_how_much_arrived(&gateway, &build, at);
        return Ok(BuildTaken { at });
    };
    has_arrived(&gateway, build, &file).await?;
    Ok(BuildTaken { at })
}

pub(super) async fn has_arrived(gateway: &Gateway, build: Build, file: &SentFile) -> Result<()> {
    let itself = gateway.with(|core| core.view().mine::<State>().itself.clone());
    if let Err(error) = itself.starts_here(&build, file.path()).await {
        let why = error.to_string();
        gateway.with(|core| {
            let mut view = core.view();
            let builds = &mut view.mine_mut::<State>().builds;
            builds.wanted.remove(&build.file);
            if error.may_pass() {
                changed(&mut view);
                return;
            }
            builds.broken.insert(build.sum.clone());
            builds.turned_down = Some(TurnedDown { build, why });
            changed(&mut view);
        });
        return Err(say(error));
    }
    itself.allows(&build).map_err(say)?;
    keep_build(gateway, build, file.path())
}

pub(super) fn say_how_much_arrived(gateway: &Gateway, build: &Build, at: u64) {
    gateway.with(|core| {
        let mut view = core.view();
        let wanted = &mut view.mine_mut::<State>().builds.wanted;
        let wanted = wanted.get_mut(&build.file);
        let Some(wanted) = wanted.filter(|it| it.build.sum == build.sum) else {
            return;
        };
        wanted.percent = Some(percent(at, build.size));
        wanted.heard = Instant::now();
        show(&mut view);
    });
}

fn keep_build(gateway: &Gateway, build: Build, file: &Path) -> Result<()> {
    let version = build.version.clone();
    let kind = build.file.clone();
    gateway.with(|core| {
        let view = core.view();
        view.still_works()?;
        let folder = view.mine::<State>().builds.folder.clone();
        let name = format!("{}-{}", build.file, &build.sum[..16]);
        aside(|| std::fs::rename(file, folder.join(&name)))?;
        let gone = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let builds = &step.mine::<State>().builds;
            let slot = slot(&build);
            let outdone = builds.outdone_by(&build);
            let gone = outdone.iter().chain([&slot]);
            let gone = gone.filter_map(|slot| builds.kept.get(slot));
            let gone: Vec<_> = gone
                .map(|it| it.name.clone())
                .filter(|it| *it != name)
                .collect();
            let before = builds.kept.get(&slot);
            let same_number = before.filter(|it| it.build.version() == build.version());
            let mut had = same_number.map(|it| it.had.clone()).unwrap_or_default();
            had.insert(build.sum.clone());
            let wanted = builds.wanted.get(&build.file);
            let wanted = wanted.filter(|_| builds.is_what_was_wanted(&build));
            let kept = KeptBuild { build, name, had };
            for outdone in &outdone {
                keep(step.tx(), KeptKind::Build, outdone, None::<&KeptBuild>)?;
            }
            keep(step.tx(), KeptKind::Build, &slot, Some(&kept))?;
            for id in wanted.into_iter().flat_map(|it| &it.asked_for) {
                put_handed(step, *id, |handed| handed.asked(&kept.build.version))?;
            }
            step.change(move |state: &mut State| state.builds.has_come(kept));
            Ok(gone)
        })?;
        for name in gone {
            let _ = aside(|| std::fs::remove_file(folder.join(name)));
        }
        changed(&mut core.view());
        Ok::<_, GatewayError>(())
    })?;
    tracing::info!(version, kind, "a new mehd is here");
    Ok(())
}

pub fn forget_build(gateway: &Gateway, build: &Build) {
    let forgotten = gateway.with(|core| {
        let forgotten = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let slot = slot(build);
            let kept = step.mine::<State>().builds.kept.get(&slot);
            if kept.is_some_and(|kept| kept.build.sum == build.sum) {
                keep(step.tx(), KeptKind::Build, &slot, None::<&KeptBuild>)?;
            }
            Ok(())
        });
        let mut view = core.view();
        let kept = &mut view.mine_mut::<State>().builds.kept;
        kept.retain(|_, kept| kept.build.sum != build.sum);
        changed(&mut view);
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

enum Starts {
    ByItself(AskedUpdate),
    OnceSent(AskedUpdate, Asks),
    Not(AskedUpdate),
}

fn ask_for(view: &View, id: DeviceId) -> Starts {
    let index = view.index();
    let info = index.workers.get(&id);
    let name_of_it = index.state.device_name(id);
    let asking = match info.is_some_and(|info| info.online) {
        true => fleet(view).ask(id),
        false => Err(GatewayError::Offline(name_of_it.to_owned()).to_string()),
    };
    let mut answer = AskedUpdate::default();
    match asking {
        Err(problem) => {
            answer.problem = Some(problem);
            Starts::Not(answer)
        }
        Ok(Asking::Start) => {
            let known = info.and_then(|info| info.update.next.as_ref());
            answer.version = known.map(|new| new.version.clone()).unwrap_or_default();
            Starts::ByItself(answer)
        }
        Ok(Asking::Hand {
            version,
            after,
            first,
        }) => {
            let first = first.map(|first| (view.own(), first));
            let asks = Asks {
                of: [(id, version.clone())].into_iter().chain(first).collect(),
                said: format!("asked for meh {} on {name_of_it}", name(&version)),
            };
            (answer.version, answer.after) = (version, after);
            Starts::OnceSent(answer, asks)
        }
    }
}

pub async fn update_devices(
    gateway: Gateway,
    caller: Caller,
    UpdateDevices { devices }: UpdateDevices,
) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
    let devices = BTreeSet::from_iter(devices);
    let (mut answers, mut starts) = (BTreeMap::new(), vec![]);
    let own = gateway.with(|core| {
        let view = core.view();
        let own = view.own();
        let mut all_asks = vec![];
        for id in devices {
            let answer = match ask_for(&view, id) {
                Starts::Not(answer) => answer,
                Starts::ByItself(answer) => {
                    starts.push(id);
                    answer
                }
                Starts::OnceSent(answer, asks) => {
                    all_asks.push(asks);
                    answer
                }
            };
            answers.insert(id, answer);
        }
        let saved = core.act(&caller, Keep::ForSure, |step| {
            all_asks.iter().try_for_each(|asks| asks.put(step))
        });
        let mut view = core.view();
        also_if_unsaved(&mut view, saved, &all_asks)?;
        fetching::try_again(&mut view);
        changed(&mut view);
        Ok::<_, GatewayError>(own)
    })?;
    starts.sort_by_key(|id| *id == own);
    for id in starts {
        let command = for_worker::Update {}.into();
        let update = order::Worker { command }.into();
        let started = tells(&gateway, &caller, id, update, STARTS_WITHIN).await;
        let answer = answers.entry(id).or_default();
        match started {
            Err(error) => answer.problem = Some(error.to_string()),
            Ok(_) => answer.now = true,
        }
    }
    Ok(answers)
}
