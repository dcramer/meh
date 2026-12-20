use super::{
    Core, Gateway, GatewayError, Result,
    base::{Tx, db::keep},
    handing::{Asking, Ended, Fleet, Handed, KeptBuild, Next, Percent, TurnedDown, is_whole},
    save::Step,
    store::Store,
};
use crate::{
    arriving::{self, Arriving},
    aside::aside,
    now_ms,
    update::Updates,
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        AskedUpdate, News, WorkerCommand, WorkerInfo, for_worker, order,
        updates::{BuildTaken, GiveBuildPart, OfferBuilds, Offered},
    },
    build::{Build, PART, pack, sum_of, unpack},
    pairing::Bytes,
    release::name,
};
use meh_proto::id::DeviceId;
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    str::FromStr,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, sync::oneshot};
use tracing::{Instrument, Span, field::Empty};

const BUILD: &str = "build";
const HANDED: &str = "handed";
const STEP: Percent = 5;
const STALLED: Duration = Duration::from_secs(60);
const SLOWEST_PART: Duration = Duration::from_secs(2 * 60);
const LONGEST_HANDOUT: Duration = Duration::from_secs(60 * 60);
const TOO_SLOW: &str = "it took more than an hour";
const LOOKS_EVERY: Duration = Duration::from_secs(30);

pub(super) struct Builds {
    folder: PathBuf,
    kept: BTreeMap<String, KeptBuild>,
    handed: BTreeMap<DeviceId, Handed>,
    wanted: BTreeMap<String, Wanted>,
    broken: BTreeSet<String>,
    turned_down: Option<TurnedDown>,
    sending: Option<(DeviceId, Percent)>,
    asks: Vec<oneshot::Sender<()>>,
}

struct Wanted {
    build: Build,
    asked_for: BTreeSet<DeviceId>,
    percent: Option<Percent>,
    heard: Instant,
}

impl Wanted {
    fn is_arriving(&self) -> bool {
        self.percent.is_some() && self.heard.elapsed() < STALLED
    }
}

pub fn folder(home: &Path) -> PathBuf {
    home.join("builds")
}

fn readable<K, V>(store: &Store, kind: &str) -> Result<BTreeMap<K, V>>
where
    K: FromStr + Ord + ToString,
    V: DeserializeOwned,
{
    let mut all = BTreeMap::new();
    for (id, held) in store.kept::<K, serde_json::Value>(kind)? {
        match serde_json::from_value(held) {
            Ok(held) => drop(all.insert(id, held)),
            Err(error) => {
                meh_telemetry::report!(error, "couldn't read what was kept about updates");
                store.keep(kind, &id, None::<&serde_json::Value>)?;
            }
        }
    }
    Ok(all)
}

impl Builds {
    #[cfg(test)]
    pub fn handed(&self) -> BTreeMap<DeviceId, Handed> {
        self.handed.clone()
    }

    pub fn went(&mut self, device: DeviceId) {
        self.handed.remove(&device);
    }

    pub fn open(home: &Path, store: &Store) -> Result<Self> {
        let folder = folder(home);
        arriving::clear(&folder);
        let mut kept: BTreeMap<String, KeptBuild> = readable(store, BUILD)?;
        let is_there = |it: &KeptBuild| {
            let file = folder.join(&it.name).metadata();
            file.is_ok_and(|file| file.len() == it.build.size)
        };
        let gone: Vec<_> = kept.iter().filter(|(_, it)| !is_there(it)).collect();
        let gone: Vec<_> = gone.into_iter().map(|(kind, _)| kind.clone()).collect();
        for kind in gone {
            kept.remove(&kind);
            store.keep(BUILD, &kind, None::<&KeptBuild>)?;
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
            handed: readable(store, HANDED)?,
            wanted: BTreeMap::new(),
            broken: BTreeSet::new(),
            turned_down: None,
            sending: None,
            asks: Vec::new(),
        })
    }

    fn has(&self, sum: &str) -> Option<&KeptBuild> {
        self.kept.values().find(|kept| kept.build.sum == sum)
    }

    fn is_known(&self, build: &Build) -> bool {
        let kept = self.kept.get(&build.file);
        let was_given = kept.is_some_and(|kept| {
            let is_that_number = kept.build.version() == build.version();
            kept.build.sum == build.sum || (is_that_number && kept.had.contains(&build.sum))
        });
        let arrives = self.wanted.get(&build.file).filter(|it| it.is_arriving());
        let is_arriving = arrives.is_some_and(|it| {
            let (its, new) = (it.build.version(), build.version());
            it.build.sum != build.sum && its >= new
        });
        was_given || is_arriving || self.broken.contains(&build.sum)
    }
}

impl Core {
    fn fleet<'a>(&'a self, gateway: DeviceId, updates: &Updates) -> Fleet<'a> {
        let builds = &self.builds;
        let on_offer = builds.kept.iter();
        let on_offer = on_offer.filter(|(_, it)| updates.allows(&it.build).is_ok());
        let arriving = builds.wanted.iter().filter(|(_, it)| it.is_arriving());
        let arriving = arriving.map(|(kind, it)| {
            let percent = it.percent.unwrap_or_default();
            (kind.as_str(), (it.build.version.as_str(), percent))
        });
        Fleet {
            index: &self.index,
            gateway,
            is_proven: self.is_proven,
            kept: on_offer
                .map(|(kind, it)| (kind.as_str(), &it.build))
                .collect(),
            handed: &builds.handed,
            sending: builds.sending,
            arriving: arriving.collect(),
            turned_down: builds
                .turned_down
                .as_ref()
                .filter(|it| updates.allows(&it.build).is_ok()),
            now: now_ms(),
        }
    }

    fn write_down(&mut self, device: DeviceId, change: impl FnOnce(&mut Handed)) {
        if !self.settings.state().devices.contains_key(&device) {
            return;
        }
        let before = self.builds.handed.get(&device);
        let mut handed = before.cloned().unwrap_or_default();
        change(&mut handed);
        if before == Some(&handed) {
            return;
        }
        if let Err(error) = self.store.keep(HANDED, &device, Some(&handed)) {
            meh_telemetry::report!(error, "couldn't save how an update went");
        }
        self.builds.handed.insert(device, handed);
    }
}

pub(super) fn heard(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    let before = step.not_redone().builds.handed.get(&worker);
    let mut handed = before.cloned().unwrap_or_default();
    handed.heard(info, step.now_ms());
    if before != Some(&handed) {
        keep(step.tx(), HANDED, &worker, Some(&handed))?;
        step.after(move |_, core| drop(core.builds.handed.insert(worker, handed)));
    }
    Ok(())
}

pub(super) fn forget_handed(tx: &Tx, device: DeviceId) -> Result<()> {
    Ok(keep(tx, HANDED, &device, None::<&Handed>)?)
}

fn say(error: impl ToString) -> GatewayError {
    Failure::from(error.to_string()).into()
}

fn how(error: GatewayError) -> Ended {
    match error {
        GatewayError::Offline(_) | GatewayError::TooSlow(_) => Ended::CutOff,
        GatewayError::Worker(Failure {
            kind: FailureKind::Unreachable | FailureKind::TimedOut,
            ..
        }) => Ended::CutOff,
        error => Ended::Refused(error.to_string()),
    }
}

impl Gateway {
    pub fn has_updates(&self, updates: Updates) {
        let _ = self.0.updates.set(updates);
    }

    fn updates(&self) -> &Updates {
        self.0.updates.get_or_init(Updates::default)
    }

    pub fn is_proven(&self) {
        self.core().is_proven = true;
        self.0.builds_changed.notify_one();
    }

    pub fn offer_builds(&self, device: DeviceId, offer: OfferBuilds) -> Result<Offered> {
        let OfferBuilds {
            mut builds,
            asked_for,
        } = offer;
        builds.retain(is_whole);
        let updates = self.updates();
        let learned = builds.iter().map(|build| {
            updates.learn_from(build)?;
            updates.allows(build)
        });
        let refused: Vec<_> = learned.collect();
        let is_allowed = builds.iter().zip(&refused);
        let is_allowed = is_allowed.filter(|(_, refused)| refused.is_ok());
        let allowed: Vec<_> = is_allowed.map(|(build, _)| build.clone()).collect();

        let mut core = self.changing()?;
        let asked = match asked_for {
            None => None,
            Some(id) => {
                let info = core.index.workers.get(&id);
                let kind = info.and_then(|info| info.update.build.as_ref());
                let kind = kind.map(|running| running.file.as_str());
                let its = builds.iter().zip(&refused);
                let mut its = its.filter(|(build, _)| kind == Some(&build.file));
                let its = its.next().or(builds.first().zip(refused.first()));
                let (build, refused) = its.ok_or_else(|| say("there's nothing in it"))?;
                refused.as_ref().map_err(say)?;
                let fleet = core.fleet(self.0.own, updates);
                fleet.why_not_asked(id, build).map_err(say)?;
                let first = fleet.needs_the_gateway_first(id, build);
                let first = if first { self.0.own } else { id };
                let what = format!("gave meh {}", name(&build.version));
                let what = format!("{what} for {}", core.device_name(id));
                self.audit(&mut core, device, &what, false);
                Some((build, BTreeSet::from([first, id])))
            }
        };
        let fleet = core.fleet(self.0.own, updates);
        let mut wanted = fleet.wants(&allowed, |build| core.builds.is_known(build));
        if let Some((build, _)) = &asked
            && core.builds.has(&build.sum).is_none()
            && wanted.iter().all(|it| it.sum != build.sum)
        {
            wanted.push(build);
        }
        let wants = wanted.iter().map(|build| build.sum.clone()).collect();
        for build in wanted {
            let asked_for = asked.as_ref().filter(|(its, _)| its.sum == build.sum);
            let asked_for = asked_for.map(|(_, who)| who.clone()).unwrap_or_default();
            let there = core.builds.wanted.get_mut(&build.file);
            if let Some(there) = there.filter(|it| it.build.sum == build.sum) {
                there.build = build.clone();
                there.asked_for.extend(asked_for);
                continue;
            }
            let new = Wanted {
                build: build.clone(),
                asked_for,
                percent: None,
                heard: Instant::now(),
            };
            core.builds.wanted.insert(build.file.clone(), new);
        }
        if let Some((build, who)) = asked
            && core.builds.has(&build.sum).is_some()
        {
            for id in who {
                core.write_down(id, |handed| handed.asked(&build.version));
            }
        }
        drop(core);
        self.0.builds_changed.notify_one();
        Ok(Offered {
            wants,
            takes_v2: true,
        })
    }

    pub async fn take_build_part(&self, part: &GiveBuildPart) -> Result<BuildTaken> {
        let mut all = self.0.arriving.lock().await;
        let (build, folder) = {
            let core = self.changing()?;
            if let Some(kept) = core.builds.has(&part.sum) {
                let at = kept.build.size;
                return Ok(BuildTaken { at });
            }
            let mut wanted = core.builds.wanted.values();
            let wanted = wanted.find(|it| it.build.sum == part.sum);
            let wanted = wanted.ok_or_else(|| say("the gateway doesn't need that one any more"))?;
            (wanted.build.clone(), core.builds.folder.clone())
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
            let its = all.remove(&build.file).filter(|it| it.is_for(&build));
            let mut its = match its {
                Some(its) => its,
                None => Arriving::start(&folder, build.clone())?,
            };
            if !its.is_next(part.at, bytes) {
                let at = its.at();
                all.insert(build.file.clone(), its);
                return Ok((at, None));
            }
            let is_whole = its.take(part.at, bytes).map_err(say)?;
            let at = its.at();
            if !is_whole {
                all.insert(build.file.clone(), its);
                return Ok((at, None));
            }
            Ok::<_, GatewayError>((at, Some(its.finish().map_err(say)?)))
        })?;
        match whole {
            Some((build, file)) => {
                if let Err(error) = self.updates().starts_here(&build, file.path()).await {
                    let mut core = self.core();
                    core.builds.wanted.remove(&build.file);
                    core.builds.broken.insert(build.sum.clone());
                    let why = error.to_string();
                    core.builds.turned_down = Some(TurnedDown { build, why });
                    drop(core);
                    self.0.builds_changed.notify_one();
                    return Err(say(error));
                }
                self.keep_build(build, file.path())?;
            }
            None => self.say_how_much_arrived(&build, at),
        }
        Ok(BuildTaken { at })
    }

    fn say_how_much_arrived(&self, build: &Build, at: u64) {
        let mut core = self.core();
        let wanted = core.builds.wanted.get_mut(&build.file);
        let Some(wanted) = wanted.filter(|it| it.build.sum == build.sum) else {
            return;
        };
        let was_arriving = wanted.is_arriving();
        let before = wanted.percent.replace(percent(at, build.size));
        wanted.heard = Instant::now();
        if before != wanted.percent || !was_arriving {
            self.0.builds_changed.notify_one();
        }
    }

    fn keep_build(&self, build: Build, file: &Path) -> Result<()> {
        self.updates().allows(&build).map_err(say)?;
        let mut core = self.changing()?;
        let name_of_it = format!("{}-{}", build.file, &build.sum[..16]);
        aside(|| std::fs::rename(file, core.builds.folder.join(&name_of_it)))?;
        let before = core.builds.kept.get(&build.file).cloned();
        let same_number = before
            .as_ref()
            .filter(|it| it.build.version() == build.version());
        let mut had = same_number.map(|it| it.had.clone()).unwrap_or_default();
        had.insert(build.sum.clone());
        let kept = KeptBuild {
            build,
            name: name_of_it,
            had,
        };
        core.store.keep(BUILD, &kept.build.file, Some(&kept))?;
        if let Some(before) = before.filter(|before| before.name != kept.name) {
            let _ = aside(|| std::fs::remove_file(core.builds.folder.join(before.name)));
        }
        let is_its_kind = |it: &mut TurnedDown| it.build.file == kept.build.file;
        core.builds.turned_down.take_if(is_its_kind);
        let version = kept.build.version.clone();
        tracing::info!(version, kind = kept.build.file, "an app brought a new mehd");
        let build_kind = kept.build.file.clone();
        let wanted = core.builds.wanted.get(&build_kind);
        let is_it = wanted.is_some_and(|it| it.build.version() <= kept.build.version());
        let wanted = is_it
            .then(|| core.builds.wanted.remove(&build_kind))
            .flatten();
        core.builds.kept.insert(kept.build.file.clone(), kept);
        for id in wanted.into_iter().flat_map(|it| it.asked_for) {
            core.write_down(id, |handed| handed.asked(&version));
        }
        drop(core);
        self.0.builds_changed.notify_one();
        Ok(())
    }

    pub async fn update_devices(
        &self,
        device: DeviceId,
        devices: Vec<DeviceId>,
    ) -> Result<BTreeMap<DeviceId, AskedUpdate>> {
        let (mut answers, mut starts) = (BTreeMap::new(), vec![]);
        {
            let mut core = self.changing()?;
            for id in devices {
                let info = core.index.workers.get(&id);
                let known = info.and_then(|info| info.update.next.as_ref());
                let known = known.map(|new| new.version.clone());
                let asking = match info.is_some_and(|info| info.online) {
                    true => core.fleet(self.0.own, self.updates()).ask(id),
                    false => Err(GatewayError::Offline(core.device_name(id)).to_string()),
                };
                let mut answer = AskedUpdate::default();
                match asking {
                    Err(problem) => answer.problem = Some(problem),
                    Ok(Asking::Start) => {
                        answer.version = known.unwrap_or_default();
                        starts.push(id);
                    }
                    Ok(Asking::Hand {
                        version,
                        after,
                        first,
                    }) => {
                        core.write_down(id, |handed| handed.asked(&version));
                        if let Some(first) = first {
                            core.write_down(self.0.own, |handed| handed.asked(&first));
                        }
                        let what = format!("asked for meh {} on", name(&version));
                        let what = format!("{what} {}", core.device_name(id));
                        self.audit(&mut core, device, &what, false);
                        (answer.version, answer.after) = (version, after);
                    }
                }
                answers.insert(id, answer);
            }
        }
        self.0.builds_changed.notify_one();
        starts.sort_by_key(|id| *id == self.0.own);
        for id in starts {
            let update = WorkerCommand::from(for_worker::Update {});
            let started = self.command_worker(device, id, update);
            let started = tokio::time::timeout(SLOWEST_PART, started).await;
            let late = |_| GatewayError::TooSlow(self.core().device_name(id));
            let answer = answers.entry(id).or_default();
            match started.map_err(late).flatten() {
                Err(error) => answer.problem = Some(error.to_string()),
                Ok(_) => answer.now = true,
            }
        }
        Ok(answers)
    }

    async fn in_time(&self, worker: DeviceId, command: WorkerCommand) -> Result<()> {
        let what = order::Worker { command };
        let answer = self.relay(worker, None, what);
        let answered = tokio::time::timeout(SLOWEST_PART, answer).await;
        let late = |_| GatewayError::TooSlow(self.core().device_name(worker));
        answered.map_err(late)?.map(drop)
    }

    pub async fn hand_out(self) {
        self.core().builds.sending = None;
        let mut asks = Vec::new();
        loop {
            asks.append(&mut self.core().builds.asks);
            let wait = match self.next_to_hand() {
                Ok((id, build, file)) => {
                    let handing = self.hand_to(id, &build, &file);
                    tokio::pin!(handing);
                    let ended = loop {
                        tokio::select! {
                            ended = &mut handing => break ended,
                            () = self.0.builds_changed.notified() => {
                                self.show_handouts(&mut self.core());
                            }
                        }
                    };
                    self.has_handed(id, &build, ended);
                    continue;
                }
                Err(wait) => wait,
            };
            for ask in asks.drain(..) {
                let _: std::result::Result<(), ()> = ask.send(());
            }
            let _ = tokio::time::timeout(wait, self.0.builds_changed.notified()).await;
        }
    }

    pub async fn handed_out(&self) {
        let (ask, has_none_left) = oneshot::channel();
        self.core().builds.asks.push(ask);
        self.0.builds_changed.notify_one();
        let _ = has_none_left.await;
    }

    fn next_to_hand(&self) -> std::result::Result<(DeviceId, Build, PathBuf), Duration> {
        let mut core = self.core();
        let fleet = core.fleet(self.0.own, self.updates());
        let next = match fleet.next() {
            Next::Hand(id, build) if core.access.is_the_gateway().is_ok() => (id, build.clone()),
            Next::Hand(..) | Next::Later(None) => {
                self.show_handouts(&mut core);
                return Err(LOOKS_EVERY);
            }
            Next::Later(Some(at)) => {
                self.show_handouts(&mut core);
                let left = Duration::from_millis(at.saturating_sub(now_ms()) + 1);
                return Err(left.min(LOOKS_EVERY));
            }
        };
        let (id, build) = next;
        let file = core.builds.has(&build.sum).map(|kept| kept.name.clone());
        let file = core.builds.folder.join(file.ok_or(LOOKS_EVERY)?);
        core.write_down(id, |handed| handed.starts(&build, now_ms()));
        core.builds.sending = Some((id, 0));
        self.show_handouts(&mut core);
        let what = format!("sent meh {} to", name(&build.version));
        let what = format!("{what} {}", core.device_name(id));
        self.note(&core, self.0.own, &what, false);
        Ok((id, build, file))
    }

    async fn hand_to(&self, id: DeviceId, build: &Build, file: &Path) -> Ended {
        let span = tracing::info_span!(
            parent: None,
            "hand_out",
            sentry.op = "meh.hand_out",
            sentry.name = "hand out a build",
            otel.status_code = Empty,
            "error.type" = Empty,
            meh.bytes = build.size,
            meh.version = build.version,
        );
        let sending = async {
            let sent = self.send_parts(id, build, file);
            let sent = tokio::time::timeout(LONGEST_HANDOUT, sent).await;
            let ended = sent.unwrap_or_else(|_| Ended::Refused(TOO_SLOW.to_owned()));
            if !matches!(ended, Ended::Took) {
                meh_telemetry::failed(&Span::current(), "not_handed_out");
            }
            ended
        };
        sending.instrument(span).await
    }

    async fn send_parts(&self, id: DeviceId, build: &Build, path: &Path) -> Ended {
        let (path, sum) = (path.to_owned(), build.sum.clone());
        let checked = path.clone();
        let is_same = meh_telemetry::blocking(move || sum_of(&checked)).await;
        if !matches!(is_same, Ok(Ok(is)) if is == sum) {
            self.forget_build(build);
            return Ended::Stopped;
        }
        let is_packed = {
            let core = self.core();
            let info = core.index.workers.get(&id);
            let running = info.and_then(|info| info.update.build.as_ref());
            running.is_some_and(|running| running.unpacks)
        };
        let begin = for_worker::TakeBuild {
            build: build.clone(),
        };
        if let Err(error) = self.in_time(id, begin.into()).await {
            return how(error);
        }
        let mut file = match tokio::fs::File::open(&path).await {
            Ok(file) => file,
            Err(error) => return Ended::Refused(error.to_string()),
        };
        let (mut at, mut left) = (0, build.size);
        while left > 0 {
            let still_goes = {
                let core = self.core();
                core.fleet(self.0.own, self.updates()).still_goes(id, build)
            };
            if !still_goes {
                return Ended::Stopped;
            }
            let mut bytes = vec![0; left.min(PART as u64) as usize];
            if let Err(error) = file.read_exact(&mut bytes).await {
                return Ended::Refused(error.to_string());
            }
            let size = bytes.len() as u64;
            let bytes = match is_packed.then(|| pack(&bytes)) {
                None => bytes,
                Some(Ok(packed)) => packed,
                Some(Err(error)) => return Ended::Refused(error.to_string()),
            };
            let take = for_worker::TakePart {
                at,
                bytes: Bytes(bytes),
                packed: is_packed,
            };
            if let Err(error) = self.in_time(id, take.into()).await {
                return how(error);
            }
            (at, left) = (at + size, left - size);
            let sent = Some((id, percent(at, build.size)));
            let mut core = self.core();
            if std::mem::replace(&mut core.builds.sending, sent) != sent {
                self.show_handouts(&mut core);
            }
        }
        Ended::Took
    }

    fn has_handed(&self, id: DeviceId, build: &Build, ended: Ended) {
        let mut core = self.core();
        core.builds.sending = None;
        let version = &build.version;
        match &ended {
            Ended::Took => tracing::info!(%id, version, "a device has its new mehd"),
            how => tracing::warn!(%id, version, ?how, "couldn't send a device its new mehd"),
        }
        if core.index.workers.contains_key(&id) {
            core.write_down(id, |handed| handed.ended(build, ended, now_ms()));
        }
    }

    fn forget_build(&self, build: &Build) {
        let mut core = self.core();
        let is_it = |kept: &KeptBuild| kept.build.sum == build.sum;
        if !core.builds.kept.get(&build.file).is_some_and(is_it) {
            return;
        }
        tracing::warn!(
            kind = build.file,
            "a build was damaged, so an app has to bring it again"
        );
        if let Err(error) = core.store.keep(BUILD, &build.file, None::<&KeptBuild>) {
            meh_telemetry::report!(error, "couldn't forget a build");
        }
        core.builds.kept.remove(&build.file);
    }

    fn show_handouts(&self, core: &mut Core) {
        let handouts = core.fleet(self.0.own, self.updates()).handouts();
        if core.index.handouts.as_ref() != Some(&handouts) {
            core.index.show(News::Handouts { handouts });
        }
    }
}

fn percent(at: u64, size: u64) -> Percent {
    let percent = (at * 100 / size.max(1)) as Percent;
    percent - percent % STEP
}
