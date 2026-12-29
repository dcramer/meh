use super::sets::Held;
use meh_daemon_common::update::Offer;
use meh_link::{
    api::{
        Index, WorkerInfo,
        background_jobs::{JobKey, JobKind, JobStatus},
        updates::{Again, Blocked, Failing, NewVersion, Percent, UpdateState, Updates, Updating},
    },
    build::{Build, Unfit},
    release::{BuildNumber, Channel, Version},
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const REST: Duration = Duration::from_secs(10 * 60);
const MOST_TRIES: usize = 8;
const LONGEST_REST: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct TurnedDown {
    pub sum: String,
    pub version: String,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handed {
    asked: Option<String>,
    tries: BTreeMap<String, Try>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Try {
    version: String,
    count: u32,
    at_ms: u64,
    failed_ms: Option<u64>,
    went_back_ms: Option<u64>,
    problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    Took,
    CutOff,
    Stopped,
    Refused(String),
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

impl Try {
    fn rests_until(&self, now: u64) -> Option<u64> {
        let doubled = self.count.saturating_sub(1).min(16);
        let rest = LONGEST_REST.min(REST * 2_u32.pow(doubled));
        let again = self.at_ms + rest.as_millis() as u64;
        (self.at_ms > 0 && self.at_ms <= now && now < again).then_some(again)
    }
}

impl Handed {
    pub fn heard(&mut self, info: &WorkerInfo, now: u64) {
        let Some(running) = &info.update.build else {
            return;
        };
        self.tries.remove(&running.sum);
        self.asked
            .take_if(|asked| read(asked) == read(&info.update.release));
        let Some(new) = info.update.next.as_ref().filter(|new| new.has_stopped()) else {
            return;
        };
        let its = self.tries.entry(new.sum.clone()).or_default();
        if its.failed_ms != new.failed_ms || its.version != new.version {
            its.version.clone_from(&new.version);
            (its.failed_ms, its.went_back_ms) = (new.failed_ms, Some(now));
            self.asked
                .take_if(|asked| read(asked) == read(&new.version));
        }
    }

    pub fn asked(&mut self, version: &str) {
        self.asked = Some(version.to_owned());
        for its in self.tries.values_mut() {
            (its.at_ms, its.count, its.problem) = (0, 0, None);
            if read(&its.version) == read(version) {
                its.went_back_ms = None;
            }
        }
    }

    pub fn starts(&mut self, build: &Build, now: u64) {
        while self.tries.len() >= MOST_TRIES && !self.tries.contains_key(&build.sum) {
            let last = |its: &Try| its.at_ms.max(its.went_back_ms.unwrap_or_default());
            let oldest = self.tries.iter().min_by_key(|(_, its)| last(its));
            let Some(oldest) = oldest.map(|(sum, _)| sum.clone()) else {
                break;
            };
            self.tries.remove(&oldest);
        }
        let its = self.tries.entry(build.sum.clone()).or_default();
        its.version.clone_from(&build.version);
        (its.at_ms, its.problem) = (now, None);
    }

    pub fn ended(&mut self, build: &Build, how: Ended, now: u64) {
        let Some(its) = self.tries.get_mut(&build.sum) else {
            return;
        };
        its.at_ms = now;
        match how {
            Ended::Took => its.count += 1,
            Ended::CutOff => {}
            Ended::Stopped => its.at_ms = 0,
            Ended::Refused(why) => (its.count, its.problem) = (its.count + 1, Some(why)),
        }
    }

    fn went_back_from(&self, held: &Held, sum: &str, now: u64) -> bool {
        let its = self.tries.get(sum).and_then(|its| its.went_back_ms);
        its.is_some_and(|went_back| match held.is_own() {
            true => went_back >= held.since_ms(),
            false => now < went_back + LONGEST_REST.as_millis() as u64,
        })
    }

    fn is_asked(&self, version: Version) -> bool {
        self.asked.as_deref().and_then(read) == Some(version)
    }
}

fn not_sent(version: String, why: String, again_ms: Option<u64>) -> Updating {
    Updating::Failed {
        version,
        how: Failing::NotSent,
        why,
        again: again_ms.map(|at_ms| Again::At { at_ms }),
        at_ms: None,
    }
}

#[derive(Debug, PartialEq)]
pub enum Next {
    Hand(DeviceId, Box<Build>),
    Later(Option<u64>),
}

#[derive(Debug, PartialEq)]
pub enum Asking {
    Hand {
        version: String,
        after: Option<DeviceId>,
    },
    Start,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lacking {
    pub list: bool,
    pub files: BTreeSet<String>,
}

pub struct Fleet<'a> {
    pub index: &'a Index,
    pub gateway: DeviceId,
    pub channel: Channel,
    pub is_proven: bool,
    pub offered: Option<Offer>,
    pub running: Option<&'a Held>,
    pub coming: Option<&'a Held>,
    pub handed: &'a BTreeMap<DeviceId, Handed>,
    pub sending: Option<(DeviceId, Percent)>,
    pub arriving: Option<(&'a str, &'a str, Percent)>,
    pub turned_down: Option<&'a TurnedDown>,
    pub now: u64,
}

impl<'a> Fleet<'a> {
    pub fn could_go_on(&self, elsewhere: DeviceId) -> bool {
        let runs = |device| self.index.workers.get(&device);
        let Some(there) = runs(elsewhere) else {
            return true;
        };
        let is_known =
            |held: &&Held| runs(self.gateway).is_some_and(|own| own.update.runs(&held.set));
        match self.running.filter(is_known) {
            Some(held) => there.update.runs(&held.set),
            None => there
                .update
                .number()
                .is_none_or(|number| number >= BuildNumber::own()),
        }
    }

    fn info(&self, id: DeviceId) -> Option<&'a WorkerInfo> {
        self.index.workers.get(&id)
    }

    fn is_online(&self, id: DeviceId) -> bool {
        self.info(id).is_some_and(|info| info.online)
    }

    fn allows(&self, held: &Held) -> bool {
        let is_offered = |offer: &Offer| offer.version == held.set.version;
        match self.channel {
            Channel::Dev => true,
            _ => !held.is_own() && self.offered.as_ref().is_some_and(is_offered),
        }
    }

    fn fits(&self, info: &WorkerInfo, held: &Held) -> Result<Build, Blocked> {
        let running = info.update.build.as_ref().ok_or(Blocked::Unknown)?;
        if running.cant_be_replaced {
            return Err(Blocked::CantReplaceItself);
        }
        let build = held.build(&running.file, self.channel);
        let build = build.ok_or(Blocked::NothingForIt)?;
        if !held.is_release() && info.update.only_takes_releases() {
            return Err(Blocked::OnlyTakesReleases);
        }
        let own = info.update.number().ok_or(Blocked::Unknown)?;
        match build.fits(running, own) {
            Ok(()) => Ok(build),
            Err(Unfit::Older) => Err(Blocked::WaitsForTheNext),
            Err(_) => Err(Blocked::Unknown),
        }
    }

    fn takes(&self, id: DeviceId, held: &Held) -> Option<Build> {
        let build = self.fits(self.info(id)?, held).ok()?;
        let handed = self.handed.get(&id);
        let went_back = handed.is_some_and(|it| it.went_back_from(held, &build.sum, self.now));
        (!went_back).then_some(build)
    }

    fn blocked(&self, id: DeviceId) -> Option<Blocked> {
        let info = self.info(id).filter(|info| info.online && self.is_proven)?;
        let is_the_gateway = id == self.gateway;
        let held = match is_the_gateway {
            true => self.coming,
            false => self
                .running
                .filter(|held| self.is_what_the_gateway_runs(held)),
        }?;
        if info.update.runs(&held.set) {
            return None;
        }
        let by = match self.fits(info, held) {
            Err(Blocked::CantReplaceItself) => Blocked::CantReplaceItself,
            _ if !self.allows(held) => {
                let offer = self.offered.as_ref()?;
                let comes_after_the_gateway = offer.build > held.set.number;
                (!comes_after_the_gateway).then_some(Blocked::WaitsForTheNext)?
            }
            fits => fits.err()?,
        };
        let is_known = by != Blocked::Unknown;
        (is_known && (by.needs_you() || !is_the_gateway)).then_some(by)
    }

    pub fn could_give(&self, info: &WorkerInfo) -> bool {
        let held = self.running.filter(|held| self.allows(held));
        held.is_some_and(|held| {
            self.is_what_the_gateway_runs(held) && self.fits(info, held).is_ok()
        })
    }

    pub fn is_what_the_gateway_runs(&self, held: &Held) -> bool {
        let info = self.info(self.gateway);
        info.is_some_and(|info| info.update.runs(&held.set))
    }

    fn for_the_gateway(&self) -> Option<(&'a Held, Build)> {
        let held = self.coming.filter(|held| self.allows(held))?;
        Some((held, self.takes(self.gateway, held)?))
    }

    fn for_a_worker(&self, id: DeviceId) -> Option<(&'a Held, Build)> {
        let held = self.running.filter(|held| self.allows(held))?;
        if !self.is_proven || !self.is_what_the_gateway_runs(held) {
            return None;
        }
        Some((held, self.takes(id, held)?))
    }

    fn target(&self, id: DeviceId) -> Option<(&'a Held, Build)> {
        match id == self.gateway {
            true => self.for_the_gateway(),
            false => self
                .for_a_worker(id)
                .filter(|_| !self.waits_for_the_gateway(id)),
        }
    }

    fn is_asked(&self, id: DeviceId, version: Version) -> bool {
        let handed = self.handed.get(&id);
        handed.is_some_and(|it| it.is_asked(version))
    }

    fn goes(&self, id: DeviceId, version: Version) -> bool {
        self.channel == Channel::Dev || !self.index.state.no_updates || self.is_asked(id, version)
    }

    fn gateway_gets(&self) -> Option<Version> {
        let given = self.for_the_gateway().map(|(held, _)| held.set.version);
        let gets = given.or_else(|| {
            self.lacks_the_list()
                .then(|| self.offered_version())
                .flatten()
        })?;
        self.goes(self.gateway, gets).then_some(gets)
    }

    fn offered_version(&self) -> Option<Version> {
        self.offered.as_ref().map(|offer| offer.version)
    }

    fn waits_for_the_gateway(&self, id: DeviceId) -> bool {
        id != self.gateway && self.after_the_gateway(id).is_some()
    }

    fn after_the_gateway(&self, id: DeviceId) -> Option<Version> {
        let info = self.info(id)?;
        let gets = self.gateway_gets()?;
        let takes = match self.for_the_gateway() {
            Some((held, _)) => self.takes(id, held).is_some(),
            None => {
                let offer = self.offered.as_ref()?;
                info.update.number().is_some_and(|own| own < offer.build)
            }
        };
        takes.then_some(gets)
    }

    fn has_it(&self, id: DeviceId, build: &Build) -> bool {
        let new = self.info(id).and_then(|info| info.update.next.as_ref());
        new.is_some_and(|new| new.brings(build))
    }

    fn rests_until(&self, id: DeviceId, build: &Build) -> Option<u64> {
        let its = self.handed.get(&id)?.tries.get(&build.sum)?;
        its.rests_until(self.now)
    }

    fn lacks_the_list(&self) -> bool {
        let Some(offer) = self.offered.as_ref() else {
            return false;
        };
        let is_it = |held: &Held| !held.is_own() && held.set.version == offer.version;
        let mut kept = self.running.into_iter().chain(self.coming);
        let runs = self
            .info(self.gateway)
            .and_then(|info| info.update.number());
        !kept.any(is_it) && runs.is_some_and(|runs| runs <= offer.build)
    }

    pub fn lacking(&self) -> Lacking {
        if self.channel == Channel::Dev || !self.is_proven {
            return Lacking::default();
        }
        let workers = self.index.workers.keys().copied();
        let workers = workers.filter(|id| self.is_online(*id));
        let is_turned_down = |sum: &str| self.turned_down.is_some_and(|it| it.sum == sum);
        let files = workers.filter_map(|id| {
            let (held, build) = self.target(id)?;
            let lacks = !held.has(&build.file) && !is_turned_down(&build.sum);
            lacks.then_some(build.file)
        });
        Lacking {
            list: self.lacks_the_list(),
            files: files.collect(),
        }
    }

    pub fn lacks(&self, file: &str) -> Option<Build> {
        if !self.lacking().files.contains(file) {
            return None;
        }
        let workers = self.index.workers.keys().copied();
        let mut builds = workers.filter_map(|id| Some(self.target(id)?.1));
        builds.find(|build| build.file == file)
    }

    fn fetching(&self) -> Option<&'a JobStatus> {
        self.index.work.get(&JobKey::new(JobKind::Builds, ""))
    }

    pub fn still_goes(&self, id: DeviceId, build: &Build) -> bool {
        let target = self.target(id);
        self.is_proven
            && target.is_some_and(|(held, its)| {
                its.sum == build.sum && held.has(&its.file) && self.goes(id, held.set.version)
            })
    }

    pub fn next(&self) -> Next {
        if !self.is_proven || !self.is_online(self.gateway) {
            return Next::Later(None);
        }
        let workers = self.index.workers.keys().copied();
        let workers = workers.filter(|id| *id != self.gateway);
        let mut later: Option<u64> = None;
        for id in [self.gateway].into_iter().chain(workers) {
            let Some((held, mut build)) = self.target(id).filter(|_| self.is_online(id)) else {
                continue;
            };
            if !self.still_goes(id, &build) || self.has_it(id, &build) {
                continue;
            }
            match self.rests_until(id, &build) {
                None => {
                    build.goes = held.is_own() || self.is_asked(id, held.set.version);
                    return Next::Hand(id, Box::new(build));
                }
                Some(again) => later = Some(later.map_or(again, |later| later.min(again))),
            }
        }
        Next::Later(later)
    }

    pub fn states(&self) -> Updates {
        let workers = self.index.workers.keys().copied();
        let all = workers.filter_map(|id| {
            let blocked = || {
                let is = Updating::Blocked {
                    by: self.blocked(id)?,
                };
                Some(UpdateState {
                    is,
                    ..UpdateState::default()
                })
            };
            let state = UpdateState::of(self.index, id, self.gets(id));
            Some((id, state.or_else(blocked)?))
        });
        all.collect()
    }

    fn gets(&self, id: DeviceId) -> Option<Updating> {
        let info = self.info(id).filter(|info| !info.update.is_proving)?;
        if let Some(version) = self.after_the_gateway(id).filter(|_| id != self.gateway) {
            return Some(Updating::Waits {
                version: version.to_string(),
                after: Some(self.gateway),
                again_ms: None,
            });
        }
        let Some((held, build)) = self.target(id) else {
            return self.on_its_way_here(id).or_else(|| self.list_waits(id));
        };
        let version = build.version.clone();
        if let Some((_, percent)) = self.sending.filter(|(to, _)| *to == id) {
            return Some(Updating::Sending { version, percent });
        }
        if self.has_it(id, &build) {
            return None;
        }
        if let Some(it) = self.turned_down.filter(|it| it.sum == build.sum) {
            return Some(not_sent(version, it.why.clone(), None));
        }
        if !held.has(&build.file) {
            return self.file_waits(&build);
        }
        if !self.goes(id, held.set.version) {
            return Some(Updating::Ready {
                is_same_number: read(&info.update.release) == Some(held.set.version),
                version,
            });
        }
        let its = self.handed.get(&id).and_then(|it| it.tries.get(&build.sum));
        let again_ms = self.rests_until(id, &build);
        let problem = its.and_then(|its| its.problem.clone());
        if let Some(why) = problem.filter(|_| again_ms.is_some()) {
            return Some(not_sent(version, why, again_ms));
        }
        let in_line = self.sending.map(|(to, _)| to);
        Some(Updating::Waits {
            version,
            after: in_line.filter(|_| again_ms.is_none()),
            again_ms,
        })
    }

    fn on_its_way_here(&self, id: DeviceId) -> Option<Updating> {
        let (version, _, percent) = self.arriving.filter(|_| id == self.gateway)?;
        let is_installing = self.info(id)?.update.is_installing();
        (!is_installing).then(|| Updating::Arriving {
            version: version.to_owned(),
            percent,
        })
    }

    fn file_waits(&self, build: &Build) -> Option<Updating> {
        let version = build.version.clone();
        let arriving = self.arriving.filter(|(_, file, _)| *file == build.file);
        match arriving {
            Some((_, _, percent)) => Some(Updating::Arriving { version, percent }),
            None => self.fetch_waits(version),
        }
    }

    fn list_waits(&self, id: DeviceId) -> Option<Updating> {
        let is_first = id == self.gateway && self.lacks_the_list();
        let version = self.offered_version().filter(|_| is_first)?;
        self.fetch_waits(version.to_string())
    }

    fn fetch_waits(&self, version: String) -> Option<Updating> {
        let doing = self.fetching();
        let again_ms = doing.and_then(|doing| doing.again_ms);
        let problem = doing.and_then(|doing| doing.trouble.clone());
        if let Some(why) = problem.filter(|_| again_ms.is_some()) {
            return Some(not_sent(version, why, again_ms));
        }
        let is_fetching = doing.is_some_and(|doing| doing.since_ms.is_some());
        let goes = is_fetching || !self.index.state.no_updates;
        goes.then_some(Updating::Waits {
            version,
            after: None,
            again_ms,
        })
    }

    pub fn ask(&self, id: DeviceId) -> Result<Asking, String> {
        let info = self.info(id).ok_or("that device is gone")?;
        let hands = |version: Version, after| {
            Ok(Asking::Hand {
                version: version.to_string(),
                after,
            })
        };
        let fits = |held: &Held| self.fits(info, held).is_ok();
        let has = |held: &Held| {
            let build = self.fits(info, held);
            build.is_ok_and(|build| self.has_it(id, &build))
        };
        let coming = self.coming.filter(|held| self.allows(held));
        let running = self.running.filter(|held| self.allows(held));
        let running = running.filter(|held| self.is_what_the_gateway_runs(held));
        let coming_fits = coming
            .filter(|held| fits(held))
            .map(|held| held.set.version);
        let its_list_comes = || {
            let offer = self.offered.as_ref().filter(|_| self.lacks_the_list())?;
            let is_newer = info.update.number().is_some_and(|own| own < offer.build);
            is_newer.then_some(offer.version)
        };
        if id == self.gateway {
            if let Some(it) = self.turned_down {
                return Err(it.why.clone());
            }
            return match coming_fits.or_else(its_list_comes) {
                Some(_) if coming.is_some_and(has) => Ok(Asking::Start),
                Some(version) => hands(version, None),
                None => Ok(Asking::Start),
            };
        }
        if let Some(version) = coming_fits.or_else(its_list_comes) {
            return hands(version, Some(self.gateway));
        }
        match running.filter(|held| fits(held) && !has(held)) {
            Some(held) => hands(held.set.version, None),
            None => Ok(Asking::Start),
        }
    }
}

pub fn has_ended(new: Option<&NewVersion>, held: &Held, file: &str) -> bool {
    let sum = held.set.sum_of(file);
    new.is_some_and(|new| {
        let is_it = sum == Some(new.sum.as_str());
        let is_since = new.failed_ms.is_some_and(|at| at >= held.since_ms());
        is_it && new.went_back() && is_since
    })
}

#[cfg(test)]
mod tests;
