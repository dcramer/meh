use crate::update::CANT_REPLACE;
use meh_link::{
    api::{
        Handout, Index, NewVersion, Step, WorkerInfo,
        updates::{Percent, UpdateState, Updates},
        work::{Doing, Key, Kind},
    },
    build::Build,
    release::{Version, name},
};
use meh_proto::{id::DeviceId, system::System};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const REST: Duration = Duration::from_secs(10 * 60);
const LONGEST_REST: Duration = Duration::from_secs(24 * 60 * 60);

const GATEWAY_FIRST: &str = "your gateway has to have this version first";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptBuild {
    pub build: Build,
    pub name: String,
    #[serde(default)]
    pub had: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnedDown {
    pub build: Build,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handed {
    runs: String,
    sum: String,
    ran: BTreeSet<String>,
    asked: Option<String>,
    tries: BTreeMap<String, Try>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Try {
    version: String,
    count: u32,
    at_ms: u64,
    has_it: bool,
    went_back: bool,
    failed_ms: Option<u64>,
    back_ms: u64,
    back_to: String,
    was_fixed: bool,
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
    fn again_ms(&self) -> u64 {
        let doubled = self.count.saturating_sub(1).min(16);
        let rest = LONGEST_REST.min(REST * 2_u32.pow(doubled));
        self.at_ms + rest.as_millis() as u64
    }

    fn rests_until(&self, now: u64) -> Option<u64> {
        let again = self.again_ms();
        (self.at_ms > 0 && self.at_ms <= now && now < again).then_some(again)
    }

    fn may_come_again(&self, now: u64) -> bool {
        let again = self.back_ms + LONGEST_REST.as_millis() as u64;
        read(&self.version).is_some_and(Version::is_release) && again <= now
    }
}

impl Handed {
    pub fn heard(&mut self, info: &WorkerInfo, now: u64) {
        let Some(running) = &info.update.build else {
            return;
        };
        let own = read(&info.update.release);
        if read(&self.runs) != own {
            self.ran.clear();
            let is_past = |it: &Try| read(&it.version) < own && (!it.went_back || it.was_fixed);
            self.tries.retain(|_, it| !is_past(it));
        }
        self.runs.clone_from(&info.update.release);
        self.sum.clone_from(&running.sum);
        for (sum, its) in &mut self.tries {
            let new = info.update.next.as_ref();
            let has_it = new.is_some_and(|new| new.sum == *sum && !new.went_back());
            let lost_it = its.has_it && !has_it;
            if lost_it && now.saturating_sub(its.at_ms) >= REST.as_millis() as u64 {
                its.count = 0;
            }
            its.has_it = has_it;
            let runs_that = !info.update.is_proving && its.version == info.update.release;
            its.was_fixed |= its.went_back && runs_that && its.back_to != running.sum;
        }
        let is_another = self.ran.insert(running.sum.clone());
        let has_it = self.asked.as_ref().is_some_and(|it| read(it) <= own);
        if is_another && has_it {
            self.asked = None;
        }
        if let Some(new) = info.update.next.as_ref().filter(|new| new.went_back()) {
            let which = match new.sum.is_empty() {
                true => new.version.clone(),
                false => new.sum.clone(),
            };
            let its = self.tries.entry(which).or_default();
            if !its.went_back || its.failed_ms != new.failed_ms {
                (its.version, its.went_back) = (new.version.clone(), true);
                (its.failed_ms, its.back_ms, its.was_fixed) = (new.failed_ms, now, false);
                its.back_to.clone_from(&running.sum);
                self.asked
                    .take_if(|asked| read(asked) == read(&new.version));
            }
        }
    }

    pub fn asked(&mut self, version: &str) {
        self.asked = Some(version.to_owned());
        for its in self.tries.values_mut() {
            (its.at_ms, its.count, its.problem) = (0, 0, None);
            if its.version == version {
                its.back_ms = 0;
            }
        }
    }

    pub fn starts(&mut self, build: &Build, now: u64) {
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

    fn holds_back(&self, build: &Build, now: u64) -> Option<bool> {
        let tries = self.tries.iter().filter(|(which, its)| {
            let is_it = **which == build.sum
                || (**which == its.version && read(&its.version) == build.version());
            its.went_back && is_it
        });
        tries.map(|(_, its)| !its.may_come_again(now)).max()
    }

    fn holds_back_release(&self, version: Version, now: u64) -> bool {
        self.tries.values().any(|its| {
            its.went_back && read(&its.version) == Some(version) && !its.may_come_again(now)
        })
    }

    fn keeps_from_others(&self, build: &Build) -> bool {
        self.tries.iter().any(|(sum, its)| {
            let is_it = *sum == build.sum && *sum != self.sum;
            let is_its_version = its.version == build.version && !its.was_fixed;
            its.went_back && (is_it || is_its_version)
        })
    }

    fn keeps_release_from_others(&self, version: Version) -> bool {
        let mut tries = self.tries.values();
        tries.any(|its| its.went_back && read(&its.version) == Some(version) && !its.was_fixed)
    }

    fn is_asked(&self, version: Option<Version>) -> bool {
        self.asked.as_deref().and_then(read) == version && version.is_some()
    }
}

#[derive(Debug, PartialEq)]
pub enum Next<'a> {
    Hand(DeviceId, &'a Build),
    Later(Option<u64>),
}

#[derive(Debug, PartialEq)]
pub enum Asking {
    Hand {
        version: String,
        after: Option<DeviceId>,
        first: Option<String>,
    },
    Start,
}

pub struct Fleet<'a> {
    pub index: &'a Index,
    pub gateway: DeviceId,
    pub is_proven: bool,
    pub offered: Option<Version>,
    pub kept: Vec<&'a Build>,
    pub handed: &'a BTreeMap<DeviceId, Handed>,
    pub sending: Option<(DeviceId, Percent)>,
    pub arriving: BTreeMap<&'a str, (&'a Build, Percent)>,
    pub turned_down: Option<&'a TurnedDown>,
    pub now: u64,
}

impl<'a> Fleet<'a> {
    fn info(&self, id: DeviceId) -> Option<&'a WorkerInfo> {
        self.index.workers.get(&id)
    }

    fn is_online(&self, id: DeviceId) -> bool {
        self.info(id).is_some_and(|info| info.online)
    }

    fn runs(&self, id: DeviceId) -> Option<Version> {
        read(&self.info(id)?.update.release)
    }

    fn its_kind(&self, id: DeviceId) -> Option<&'a str> {
        Some(self.info(id)?.update.build.as_ref()?.file.as_str())
    }

    fn takes(&self, id: DeviceId, build: &Build) -> bool {
        let handed = self.handed.get(&id);
        let is_asked = handed.is_some_and(|it| it.is_asked(build.version()));
        let ran = handed.is_some_and(|it| it.ran.contains(&build.sum));
        self.why_not(id, build).is_ok()
            && (is_asked || !ran)
            && self.info(id).is_some_and(|info| {
                let new = info.update.next.as_ref();
                let brings = new.is_some_and(|new| new.brings(build));
                let rests = new.is_some_and(|new| new.again_ms.is_some());
                !brings || (is_asked && !rests && !self.goes_by_itself(id))
            })
    }

    fn goes_by_itself(&self, id: DeviceId) -> bool {
        self.is_on_its_way(id).is_some()
    }

    fn why_not(&self, id: DeviceId, build: &Build) -> Result<(), String> {
        let info = self.info(id).ok_or("that device is gone")?;
        let running = info.update.build.as_ref().ok_or(CANT_REPLACE)?;
        let own = read(&info.update.release).ok_or("it doesn't say which version it runs")?;
        build
            .fits(running, own)
            .map_err(|error| error.to_string())?;
        let handed = self.handed.get(&id);
        let went_back = handed.and_then(|it| it.holds_back(build, self.now));
        let is_told = info.update.next.as_ref();
        let is_told = is_told.is_some_and(|new| new.went_back_from(build));
        match went_back.unwrap_or(is_told) {
            true => Err(format!("it went back from {} before", name(&build.version))),
            false => Ok(()),
        }
    }

    fn kept_of(&self, kind: &str) -> impl Iterator<Item = &'a Build> {
        let kept = self.kept.iter().copied();
        kept.filter(move |build| build.file == kind)
    }

    fn for_device(&self, id: DeviceId) -> Option<&'a Build> {
        let kept = self.kept_of(self.its_kind(id)?);
        let takes = kept.filter(|build| self.takes(id, build));
        takes.max_by_key(|build| build.version())
    }

    fn goes(&self, id: DeviceId, build: &Build) -> bool {
        let handed = self.handed.get(&id);
        let is_asked = handed.is_some_and(|it| it.is_asked(build.version()));
        !self.index.state.no_updates || is_asked
    }

    fn rests_until(&self, id: DeviceId, build: &Build) -> Option<u64> {
        let its = self.handed.get(&id)?.tries.get(&build.sum)?;
        its.rests_until(self.now)
    }

    fn is_on_its_way(&self, id: DeviceId) -> Option<&'a NewVersion> {
        let new = self.info(id)?.update.next.as_ref();
        new.filter(|new| !new.went_wrong())
    }

    fn gateway_gets(&self) -> [Option<Version>; 2] {
        let given = self.for_device(self.gateway).and_then(Build::version);
        let coming = self.is_on_its_way(self.gateway);
        [given, coming.and_then(|new| read(&new.version))]
    }

    fn newest_on_the_gateway(&self) -> Option<Version> {
        let gets = self.gateway_gets().into_iter().max().flatten();
        gets.max(self.runs(self.gateway))
    }

    fn is_proven_here(&self, build: &Build) -> bool {
        let (its, own) = (build.version(), self.runs(self.gateway));
        let is_there = its < own || (its == own && !self.gateway_gets().contains(&own));
        is_there && !self.went_back_here(build)
    }

    fn went_back_here(&self, build: &Build) -> bool {
        let handed = self.handed.get(&self.gateway);
        handed.is_some_and(|it| it.keeps_from_others(build))
    }

    fn is_after_the_gateway(&self, build: &Build) -> bool {
        let gets = self.gateway_gets().into_iter().max().flatten();
        !self.is_proven_here(build) && !self.went_back_here(build) && build.version() <= gets
    }

    fn release_for(&self, id: DeviceId) -> Option<Version> {
        let offered = self.offered.filter(|_| self.is_online(id))?;
        let comes = self.is_on_its_way(id).and_then(|new| read(&new.version));
        let handed = self.handed.get(&id);
        let is_held_back = handed.is_some_and(|it| it.holds_back_release(offered, self.now));
        let its_kind = self.its_kind(id)?;
        let is_turned_down = self
            .turned_down
            .is_some_and(|it| it.build.file == its_kind && it.build.version() == Some(offered));
        let is_newer = self.runs(id)? < offered && comes < Some(offered);
        (is_newer && !is_held_back && !is_turned_down).then_some(offered)
    }

    fn comes_after_the_gateway(&self, id: DeviceId) -> Option<bool> {
        let version = self.release_for(id)?;
        let mut kept = self.kept_of(self.its_kind(id)?);
        let is_missing =
            !kept.any(|build| build.version() >= Some(version) && self.why_not(id, build).is_ok());
        if id == self.gateway {
            return is_missing.then_some(false);
        }
        let first = self.handed.get(&self.gateway);
        if first.is_some_and(|it| it.keeps_release_from_others(version)) {
            return None;
        }
        let gets = self
            .release_for(self.gateway)
            .max(self.newest_on_the_gateway());
        match self.runs(self.gateway) >= Some(version) && self.is_proven {
            true => is_missing.then_some(false),
            false => (gets >= Some(version)).then_some(true),
        }
    }

    fn lacking(&self) -> impl Iterator<Item = (DeviceId, &'a str)> {
        let workers = self.index.workers.keys().copied();
        let lacks =
            |id: &DeviceId| self.is_proven && self.comes_after_the_gateway(*id) == Some(false);
        workers
            .filter(lacks)
            .filter_map(|id| Some((id, self.its_kind(id)?)))
    }

    pub fn fetches(&self) -> BTreeSet<&'a str> {
        self.lacking().map(|(_, kind)| kind).collect()
    }

    pub fn why_not_fetched(&self, build: &Build) -> Result<(), String> {
        let lacking = self.lacking().filter(|(_, kind)| *kind == build.file);
        let fits = lacking.map(|(id, _)| self.why_not(id, build));
        fits.reduce(|before, its| before.or(its)).unwrap_or(Ok(()))
    }

    fn fetching(&self) -> Option<&'a Doing> {
        self.index.work.get(&Key::new(Kind::Builds, ""))
    }

    pub fn still_goes(&self, id: DeviceId, build: &Build) -> bool {
        let is_its_turn = id == self.gateway || self.is_proven_here(build);
        let is_kept = self.kept.iter().any(|kept| kept.sum == build.sum);
        self.is_proven && is_kept && is_its_turn && self.takes(id, build) && self.goes(id, build)
    }

    pub fn next(&self) -> Next<'a> {
        if !self.is_proven || !self.is_online(self.gateway) {
            return Next::Later(None);
        }
        let workers = self.index.workers.keys().copied();
        let workers = workers.filter(|id| *id != self.gateway);
        let mut later: Option<u64> = None;
        for id in [self.gateway].into_iter().chain(workers) {
            let Some(build) = self.for_device(id).filter(|_| self.is_online(id)) else {
                continue;
            };
            if !self.still_goes(id, build) {
                continue;
            }
            match self.rests_until(id, build) {
                None => return Next::Hand(id, build),
                Some(again) => later = Some(later.map_or(again, |later| later.min(again))),
            }
        }
        Next::Later(later)
    }

    pub fn states(&self) -> Updates {
        let workers = self.index.workers.keys().copied();
        let all = workers.filter_map(|id| {
            let handout = self.handout(id);
            Some((id, UpdateState::of(self.index, id, handout.as_ref())?))
        });
        all.collect()
    }

    fn handout(&self, id: DeviceId) -> Option<Handout> {
        if self.info(id)?.update.is_proving {
            return None;
        }
        let of = |version: &str, step| Handout {
            version: version.to_owned(),
            step,
            ..Handout::default()
        };
        let Some(build) = self.for_device(id) else {
            let arriving = self.arriving_for(id);
            let arriving = arriving.or_else(|| self.release_waits(id));
            return arriving.or_else(|| {
                let TurnedDown { build, why } = self.turned_down_by(id)?;
                Some(Handout {
                    problem: Some(why.clone()),
                    ..of(&build.version, Step::Waiting)
                })
            });
        };
        if let Some((_, percent)) = self.sending.filter(|(to, _)| *to == id) {
            let step = Step::Sending;
            return Some(Handout {
                percent,
                ..of(&build.version, step)
            });
        }
        let is_after = id != self.gateway && self.is_after_the_gateway(build);
        if id != self.gateway && !is_after && !self.is_proven_here(build) {
            return None;
        }
        let its = self.handed.get(&id).and_then(|it| it.tries.get(&build.sum));
        let problem = its.and_then(|its| its.problem.clone());
        if !self.goes(id, build) {
            return Some(Handout {
                problem,
                ..of(&build.version, Step::Ready)
            });
        }
        let again_ms = self.rests_until(id, build);
        let in_line = self.sending.map(|(to, _)| to);
        let after = match is_after {
            true => Some(self.gateway),
            false if again_ms.is_none() => in_line,
            false => None,
        };
        Some(Handout {
            problem,
            again_ms,
            after,
            ..of(&build.version, Step::Waiting)
        })
    }

    fn turned_down_by(&self, id: DeviceId) -> Option<&'a TurnedDown> {
        let new = self.info(id)?.update.next.as_ref();
        let has_no_other = new.is_none_or(NewVersion::went_back);
        self.turned_down
            .filter(|it| id == self.gateway && has_no_other && self.takes(id, &it.build))
    }

    fn arriving_for(&self, id: DeviceId) -> Option<Handout> {
        let (build, percent) = *self.arriving.get(self.its_kind(id)?)?;
        let new = self.info(id)?.update.next.as_ref();
        let has_newer = new.is_some_and(|new| read(&new.version) > build.version());
        (self.takes(id, build) && !has_newer).then(|| Handout {
            version: build.version.clone(),
            step: Step::Arriving,
            percent,
            ..Handout::default()
        })
    }

    fn release_waits(&self, id: DeviceId) -> Option<Handout> {
        let is_after = self.comes_after_the_gateway(id)?;
        let doing = self.fetching().filter(|_| !is_after);
        let again_ms = doing.and_then(|doing| doing.again_ms);
        let problem = doing.and_then(|doing| doing.trouble.clone());
        let problem = problem.filter(|_| again_ms.is_some());
        let is_fetching = doing.is_some_and(|doing| doing.since_ms.is_some());
        if self.index.state.no_updates && problem.is_none() && !is_fetching {
            return None;
        }
        Some(Handout {
            version: self.offered?.to_string(),
            step: Step::Waiting,
            again_ms,
            after: is_after.then_some(self.gateway),
            problem,
            ..Handout::default()
        })
    }

    pub fn wants<'b>(
        &self,
        offered: &'b [Build],
        is_known: impl Fn(&Build) -> bool,
    ) -> Vec<&'b Build> {
        let own_kind = self.its_kind(self.gateway);
        let offered = offered.iter().filter(|build| is_whole(build));
        let (own, others): (Vec<_>, Vec<_>) =
            offered.partition(|build| Some(build.file.as_str()) == own_kind);
        let for_itself = own.iter().filter(|it| self.takes(self.gateway, it));
        let reach = for_itself.filter_map(|it| it.version()).max();
        let reach = reach.max(self.newest_on_the_gateway());
        let is_needed = |build: &&Build| {
            let mut all = self.index.workers.keys().copied();
            let goes = |id| id == self.gateway || !self.went_back_here(build);
            let gets_newer = |id| self.for_device(id).and_then(Build::version) > build.version();
            let needs = |id| goes(id) && self.takes(id, build) && !gets_newer(id);
            build.version() <= reach && all.any(needs)
        };
        let is_new = |build: &&Build| self.newer_alike(build).is_none() && !is_known(build);
        let wanted = others.into_iter().chain(own);
        wanted.filter(is_needed).filter(is_new).collect()
    }

    fn newer_alike(&self, build: &Build) -> Option<&'a Build> {
        let is_signed = build.proof.is_some();
        let mut alike = self
            .kept_of(&build.file)
            .filter(|kept| kept.proof.is_some() == is_signed);
        alike.find(|kept| kept.version() > build.version())
    }

    pub fn why_not_asked(&self, id: DeviceId, build: &Build) -> Result<(), String> {
        self.why_not(id, build)?;
        let gets = self.for_device(id);
        let gets_newer = gets.filter(|gets| gets.version() > build.version());
        if let Some(newer) = gets_newer.or_else(|| self.newer_alike(build)) {
            let has = name(&newer.version);
            return Err(format!("your gateway has a newer one for it, {has}"));
        }
        let gateway = self.gateway;
        if id != gateway && self.went_back_here(build) {
            let version = name(&build.version);
            return Err(format!("your gateway went back from {version} before"));
        }
        let comes_first = id != gateway && !self.is_proven_here(build);
        let is_for_both = self.its_kind(gateway) == Some(build.file.as_str())
            && self.why_not(gateway, build).is_ok();
        match comes_first && !is_for_both && !self.is_after_the_gateway(build) {
            true => Err(GATEWAY_FIRST.to_owned()),
            false => Ok(()),
        }
    }

    pub fn needs_the_gateway_first(&self, id: DeviceId, build: &Build) -> bool {
        id != self.gateway && !self.is_proven_here(build)
    }

    pub fn ask(&self, id: DeviceId) -> Result<Asking, String> {
        let build = self.for_device(id).or_else(|| self.held_back(id));
        let Some(build) = build else {
            return match self.turned_down_by(id) {
                Some(it) => Err(it.why.clone()),
                None => Ok(self.ask_for_the_release(id).unwrap_or(Asking::Start)),
            };
        };
        let version = build.version.clone();
        if id == self.gateway || self.is_proven_here(build) {
            return Ok(Asking::Hand {
                version,
                after: None,
                first: None,
            });
        }
        if !self.is_after_the_gateway(build) {
            return Ok(Asking::Start);
        }
        let first = match self.goes_by_itself(self.gateway) {
            true => None,
            false => Some(self.asked_first().ok_or(GATEWAY_FIRST)?),
        };
        Ok(Asking::Hand {
            version,
            after: Some(self.gateway),
            first,
        })
    }

    fn ask_for_the_release(&self, id: DeviceId) -> Option<Asking> {
        let is_after = self.comes_after_the_gateway(id)?;
        let version = self.offered?.to_string();
        let goes_first = is_after && self.release_for(self.gateway).is_some();
        Some(Asking::Hand {
            first: goes_first.then(|| version.clone()),
            after: is_after.then_some(self.gateway),
            version,
        })
    }

    fn held_back(&self, id: DeviceId) -> Option<&'a Build> {
        let info = self.info(id)?;
        let running = info.update.build.as_ref()?;
        let (own, handed) = (self.runs(id)?, self.handed.get(&id)?);
        let mut kept = self.kept_of(&running.file);
        kept.find(|build| {
            let is_release = build.fits(running, own).is_ok_and(Version::is_release);
            is_release && handed.holds_back(build, self.now) == Some(true)
        })
    }

    fn asked_first(&self) -> Option<String> {
        let kept = self.kept_of(self.its_kind(self.gateway)?);
        let fits = kept.filter(|build| self.why_not(self.gateway, build).is_ok());
        let newest = fits.max_by_key(|build| build.version())?;
        Some(newest.version.clone())
    }
}

pub fn is_whole(build: &Build) -> bool {
    let is_sum = build.sum.len() == 64 && build.sum.bytes().all(|it| it.is_ascii_hexdigit());
    System::that_runs(&build.file).is_some()
        && is_sum
        && build.size > 0
        && build.version().is_some()
}

#[cfg(test)]
mod tests;
