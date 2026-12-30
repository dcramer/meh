mod binary_check;
pub mod rollback;

pub use binary_check::Broken;

use crate::{
    disk_reserve::describe_write_error,
    home::Home,
    incoming_file::{self, IncomingBuild, ReceivedFile},
    operation_lock::OperationLock,
    ports,
};
use binary_check::check_version;
use meh_link::{
    api::{NewVersion, updates::OfferBuilds},
    build::{Build, MOST, Running, Unfit, sum_of},
    client::Client,
    notice::{Notice, Notices, newest_nightly},
    pairing::Bytes,
    release::{
        BuildNumber, Channel, Coming, Feed, FetchError, LOOK, ReleaseError, ReleaseKeys, Version,
    },
    release_manifest::{ReleaseManifest, SignedManifest},
};
use meh_proto::system::System;
use rollback::{Failed, LastFailure, Trial};
use std::{
    convert::Infallible,
    ffi::CString,
    io,
    net::TcpListener,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

const ASK_AGAIN: Duration = Duration::from_secs(5);
const KEEPS_BACK: Duration = Duration::from_secs(60 * 60);
const GOES_BACK: &str = "MEH_GOES_BACK";

pub const CANT_REPLACE: &str = "this meh can't replace its own file, so update it there";

#[derive(Debug)]
pub enum LocalBuildError {
    Damaged,
    Other(String),
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the new version can't be used: {0}")]
    Broken(Broken),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl UpdateError {
    pub fn may_pass(&self) -> bool {
        matches!(self, Self::Io(_) | Self::Broken(Broken::Silent))
    }
}

impl From<Broken> for UpdateError {
    fn from(broken: Broken) -> Self {
        match broken {
            Broken::Io(error) => Self::Io(error),
            broken => Self::Broken(broken),
        }
    }
}

pub fn takes_own(home: &Path) -> PathBuf {
    home.join("takes-own-builds")
}

const HEARD_WITHIN: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub build: BuildNumber,
    is_for: Channel,
    notice: String,
}

impl Offer {
    #[cfg(any(test, feature = "test"))]
    pub fn pretend(version: Version, build: BuildNumber) -> Self {
        Self {
            version,
            build,
            is_for: Channel::Stable,
            notice: String::new(),
        }
    }

    fn of(notice: &Notice, is_for: Channel) -> Self {
        Self {
            version: notice.version,
            build: notice.build,
            is_for,
            notice: notice.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    version: Version,
    is_for: Channel,
    received: Arc<ReceivedFile>,
}

impl Wanted {
    fn is_withdrawn(&self, notice: Option<&Notice>) -> bool {
        notice.is_some_and(|notice| match self.is_for {
            Channel::Stable => notice.version < self.version,
            Channel::Nightly => notice.no_nightlies,
            Channel::Dev => false,
        })
    }
}

#[derive(Clone)]
pub struct Updater {
    wanted: watch::Sender<Option<Wanted>>,
    now: watch::Sender<bool>,
    reached: watch::Sender<bool>,
    proven: watch::Sender<bool>,
    channel: watch::Sender<Channel>,
    notice: watch::Sender<Option<Notice>>,
    heard: watch::Sender<Option<Instant>>,
    notices: Option<Notices>,
    nightly: watch::Sender<Option<Notice>>,
    nightlies: Option<Notices>,
    feed: Feed,
    keys: Option<ReleaseKeys>,
    running: watch::Sender<Option<Running>>,
    incoming_build: Arc<Mutex<Option<IncomingBuild>>>,
    local_install_ready: Arc<AtomicBool>,
    pull_generation: Arc<AtomicU64>,
}

impl Default for Updater {
    fn default() -> Self {
        Self {
            wanted: watch::Sender::new(None),
            now: watch::Sender::new(false),
            reached: watch::Sender::new(false),
            proven: watch::Sender::new(false),
            channel: watch::Sender::new(Channel::built_for()),
            notice: watch::Sender::new(None),
            heard: watch::Sender::new(None),
            notices: None,
            nightly: watch::Sender::new(None),
            nightlies: None,
            feed: Feed::default(),
            keys: ReleaseKeys::BUILT_IN,
            running: watch::Sender::new(None),
            incoming_build: Arc::default(),
            local_install_ready: Arc::default(),
            pull_generation: Arc::default(),
        }
    }
}

impl Updater {
    pub fn new(home: &Home) -> Self {
        let updates = match ReleaseKeys::BUILT_IN {
            Some(keys) => Self::checked_with(keys, home),
            None => Self::default(),
        };
        if let Some(kept) = updates.notices.as_ref().and_then(Notices::kept) {
            updates.apply_notice(kept);
        }
        let nightly = updates.nightlies.as_ref().and_then(Notices::kept);
        updates.nightly.send_replace(nightly);
        incoming_file::clear_temp_files(&home.0.join("updates"));
        updates
    }

    pub fn checked_with(keys: ReleaseKeys, home: &Home) -> Self {
        Self {
            keys: Some(keys),
            notices: Some(Notices::of_releases(keys, &home.0)),
            nightlies: Notices::of_nightlies(keys, &home.0),
            ..Self::default()
        }
    }

    pub fn reading(self, feed: Feed) -> Self {
        let reads = |notices: Option<Notices>| notices.map(|it| it.reading(feed.clone()));
        Self {
            notices: reads(self.notices),
            nightlies: reads(self.nightlies),
            feed,
            ..self
        }
    }

    pub fn follows(&self, channel: Channel) {
        self.channel.send_if_modified(|now| {
            let is_another = *now != channel;
            *now = channel;
            is_another
        });
    }

    pub fn keys(&self) -> Option<ReleaseKeys> {
        self.keys
    }

    pub fn has_nightlies(&self) -> bool {
        let is_stopped = self
            .notice
            .borrow()
            .as_ref()
            .is_some_and(|it| it.no_nightlies);
        self.nightly.borrow().is_some() && !is_stopped
    }

    pub fn has_heard_the_notice(&self) -> bool {
        self.notices.is_none() || self.heard.borrow().is_some()
    }

    pub fn running(&self) -> Option<Running> {
        self.running.borrow().clone()
    }

    pub fn offered(&self, channel: Channel) -> Option<Offer> {
        self.keys?;
        let release = self.notice.borrow().clone();
        let offers = |notice: &Notice| Offer::of(notice, Channel::Stable);
        match channel {
            Channel::Dev => None,
            Channel::Stable => release.as_ref().map(offers),
            Channel::Nightly => {
                let release = release?;
                let heard = *self.heard.borrow();
                let is_recent = heard.is_some_and(|heard| heard.elapsed() < HEARD_WITHIN);
                let nightly = self.nightly.borrow().clone();
                let nightly = nightly.as_ref().filter(|_| is_recent);
                let nightly = newest_nightly(&release, nightly);
                let nightly = nightly.map(|it| Offer::of(it, Channel::Nightly));
                Some(nightly.unwrap_or_else(|| offers(&release)))
            }
        }
    }

    pub async fn list_on(
        &self,
        channel: Channel,
    ) -> Result<Option<(SignedManifest, ReleaseManifest)>, ReleaseError> {
        let (Some(offer), Some(keys)) = (self.offered(channel), self.keys) else {
            return Ok(None);
        };
        let (text, signature) = self.feed.signed(offer.version).await?;
        let set = ReleaseManifest::signed(&text, &signature, keys)?;
        let is_it =
            set.version == offer.version && set.number == offer.build && set.is_for == offer.is_for;
        if !is_it {
            return Err(ReleaseError::Unreadable);
        }
        let text = SignedManifest {
            text: String::from_utf8(text).map_err(|_| ReleaseError::Unreadable)?,
            signature: Some(Bytes(signature)),
            notice: offer.notice,
        };
        Ok(Some((text, set)))
    }

    pub async fn open(&self, build: &Build) -> Result<Coming, FetchError> {
        let version = build.version().ok_or_else(|| FetchError::Download {
            url: build.file.clone(),
            error: "it doesn't say which version it is".to_owned(),
        })?;
        self.feed.open(version, &build.file).await
    }

    pub fn look_at_itself(&self) -> Option<Running> {
        let own = std::env::current_exe().ok()?.canonicalize().ok()?;
        let running = Running {
            file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
            sum: sum_of(&own).ok()?,
            unpacks: true,
            follows_channels: true,
            cant_be_replaced: !can_replace(&own),
            pulls_builds: true,
        };
        self.running.send_replace(Some(running.clone()));
        Some(running)
    }

    pub fn mark_local_install_ready(&self) {
        self.local_install_ready.store(true, Ordering::Release);
    }

    pub fn is_local_install_ready(&self) -> bool {
        self.local_install_ready.load(Ordering::Acquire)
    }

    fn validate_build(&self, build: &Build) -> Result<(), String> {
        let running = self.running.borrow().clone();
        let running = running.filter(|it| !it.cant_be_replaced);
        let running = running.ok_or(CANT_REPLACE)?;
        let say = |error: Unfit| error.to_string();
        build.fits(&running, BuildNumber::own()).map_err(say)?;
        self.allows(build).map_err(say)?;
        if build.size == 0 {
            return Err("it's empty".to_owned());
        }
        if build.size > MOST {
            return Err(Unfit::TooBig.to_string());
        }
        Ok(())
    }

    pub fn take_build(&self, home: &Home, build: Build) -> Result<(), String> {
        self.validate_build(&build)?;
        self.pull_generation.fetch_add(1, Ordering::AcqRel);
        let incoming_build = IncomingBuild::start(&home.0.join("updates"), build);
        *self.incoming_build.lock().unwrap() =
            Some(incoming_build.map_err(|error| describe_write_error(&error))?);
        Ok(())
    }

    pub fn prepare_pull(&self, home: &Home, build: Build) -> Result<(u64, IncomingBuild), String> {
        self.validate_build(&build)?;
        *self.incoming_build.lock().unwrap() = None;
        let generation = self.pull_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let incoming = IncomingBuild::start(&home.0.join("updates"), build)
            .map_err(|error| describe_write_error(&error))?;
        Ok((generation, incoming))
    }

    pub fn is_current_pull(&self, generation: u64) -> bool {
        self.pull_generation.load(Ordering::Acquire) == generation
    }

    pub async fn finish_pull(
        &self,
        generation: u64,
        build: Build,
        file: ReceivedFile,
    ) -> Result<(), String> {
        if !self.is_current_pull(generation) {
            return Err("another update started".to_owned());
        }
        self.finish_received(build, file, Some(generation)).await
    }

    pub async fn take_local_build(
        &self,
        home: &Home,
        build: Build,
        source: &Path,
    ) -> Result<(), LocalBuildError> {
        self.validate_build(&build)
            .map_err(LocalBuildError::Other)?;
        *self.incoming_build.lock().unwrap() = None;
        let generation = self.pull_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let folder = home.0.join("updates");
        let source = source.to_owned();
        let expected_sum = build.sum.clone();
        let staged = meh_telemetry::blocking(move || {
            let staged = ReceivedFile::stage_from(&folder, expected_sum.clone(), &source)
                .map_err(|error| LocalBuildError::Other(describe_write_error(&error)))?;
            let actual = sum_of(staged.path()).map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => LocalBuildError::Damaged,
                _ => LocalBuildError::Other(describe_write_error(&error)),
            })?;
            if actual != expected_sum {
                return Err(LocalBuildError::Damaged);
            }
            Ok(staged)
        })
        .await
        .map_err(|error| LocalBuildError::Other(error.to_string()))??;
        self.finish_received(build, staged, Some(generation))
            .await
            .map_err(LocalBuildError::Other)
    }

    fn allows(&self, build: &Build) -> Result<(), Unfit> {
        let channel = build.channel.unwrap_or(Channel::Stable);
        if channel == Channel::Dev {
            return Ok(());
        }
        let keys = self.keys.ok_or(Unfit::Unsigned)?;
        let set = build.is_signed_for(channel, keys)?;
        let proof = build.proof.as_ref().ok_or(Unfit::Unsigned)?;
        if set.is_for == Channel::Stable
            && let Some(notices) = &self.notices
        {
            self.apply_notice(notices.take(&proof.notice)?);
        }
        let notice = self.notice.borrow();
        let is_offered = match (set.is_for, notice.as_ref()) {
            (Channel::Stable, Some(notice)) => notice.version == set.version,
            (Channel::Stable, None) => false,
            (_, notice) => !notice.is_some_and(|notice| notice.no_nightlies),
        };
        match is_offered {
            true => Ok(()),
            false => Err(Unfit::NotOffered(build.version.clone())),
        }
    }

    pub async fn check_binary_here(&self, build: &Build, file: &Path) -> Result<(), UpdateError> {
        let running = self.running.borrow().clone();
        let is_our_kind = running.is_some_and(|running| running.file == build.file);
        match build.version().filter(|_| is_our_kind) {
            Some(version) => Ok(check_version(file, version).await?),
            None => Ok(()),
        }
    }

    pub async fn take_part(&self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        let whole = {
            let mut held = self.incoming_build.lock().unwrap();
            let mut incoming_build = held.take().ok_or("nothing is being sent. Send it again")?;
            if !incoming_build.is_next_chunk(at, bytes) {
                *held = Some(incoming_build);
                return Err("something else is being sent there too. Send it again".to_owned());
            }
            if !incoming_build.write_chunk(at, bytes)? {
                *held = Some(incoming_build);
                return Ok(false);
            }
            incoming_build.finish()?
        };
        let (build, file) = whole;
        self.finish_received(build, file, None).await?;
        Ok(true)
    }

    async fn finish_received(
        &self,
        build: Build,
        file: ReceivedFile,
        generation: Option<u64>,
    ) -> Result<(), String> {
        let version = build
            .version()
            .ok_or("it doesn't say which version it is")?;
        let started = check_version(file.path(), version).await;
        started.map_err(|broken| UpdateError::from(broken).to_string())?;
        if let Some(generation) = generation
            && !self.is_current_pull(generation)
        {
            return Err("another update started".to_owned());
        }
        let wanted = Wanted {
            version,
            is_for: match &build.proof {
                Some(proof) => {
                    ReleaseManifest::read(&proof.release).map_or(Channel::Nightly, |it| it.is_for)
                }
                None => Channel::Dev,
            },
            received: Arc::new(file),
        };
        if wanted.is_withdrawn(self.notice.borrow().as_ref()) {
            return Err(format!("{} was withdrawn", version.name()));
        }
        tracing::info!("{version} was sent here");
        if build.goes {
            self.now.send_replace(true);
        }
        self.wanted.send_replace(Some(wanted));
        Ok(())
    }

    fn apply_notice(&self, notice: Notice) {
        let mut is_old = false;
        self.notice.send_if_modified(|now| {
            is_old = now.as_ref().is_some_and(|now| now.at > notice.at);
            let is_new = !is_old && now.as_ref() != Some(&notice);
            if is_new {
                notice.apply_to_reports();
                *now = Some(notice);
            }
            is_new
        });
        if is_old {
            return;
        }
        self.wanted.send_if_modified(|wanted| {
            let notice = self.notice.borrow();
            wanted
                .take_if(|wanted| wanted.is_withdrawn(notice.as_ref()))
                .is_some()
        });
    }

    pub fn notice(&self) -> watch::Receiver<Option<Notice>> {
        self.notice.subscribe()
    }

    pub fn nightly(&self) -> watch::Receiver<Option<Notice>> {
        self.nightly.subscribe()
    }

    pub fn take_notice(&self, text: &str) -> Result<(), ReleaseError> {
        if let Some(notices) = &self.notices {
            self.apply_notice(notices.take(text)?);
        }
        Ok(())
    }

    async fn look_for_notice(&self) -> Result<(), ReleaseError> {
        if let Some(notices) = &self.notices {
            self.apply_notice(notices.look().await?);
            self.heard.send_replace(Some(Instant::now()));
        }
        let nightlies = self.nightlies.as_ref();
        let channel = *self.channel.borrow();
        let is_on = channel != Channel::Stable || !self.has_nightlies();
        let Some(nightlies) = nightlies.filter(|_| is_on) else {
            return Ok(());
        };
        match nightlies.look().await {
            Ok(nightly) => drop(self.nightly.send_replace(Some(nightly))),
            Err(error) if channel == Channel::Nightly => return Err(error),
            Err(error) => tracing::debug!("exception.message" = %error, "there are no nightlies"),
        }
        Ok(())
    }

    #[cfg(test)]
    fn version(&self) -> Option<Version> {
        self.wanted.borrow().as_ref().map(|wanted| wanted.version)
    }

    pub fn now(&self) -> Result<(), String> {
        if self.wanted.borrow().is_none() {
            return Err("There's nothing newer to install".to_owned());
        }
        if !*self.proven.borrow() {
            let own = Version::own();
            return Err(format!(
                "It just updated to {own} and is still checking that it works. Give it a minute"
            ));
        }
        self.now.send_replace(true);
        Ok(())
    }

    pub fn reached_gateway(&self) {
        self.reached.send_replace(true);
    }

    pub async fn can_be_replaced(self, gateway: Client) {
        let nothing = OfferBuilds {
            builds: vec![],
            set: None,
        };
        let asks = async {
            while let Err(error) = gateway.ask(nothing.clone()).await {
                tracing::warn!("exception.message" = %error, "the gateway doesn't take updates");
                tokio::time::sleep(ASK_AGAIN).await;
            }
            self.reached_gateway();
        };
        let _ = tokio::time::timeout(rollback::REACHES_WITHIN, asks).await;
    }

    pub fn has_reached_gateway(&self) -> bool {
        *self.reached.borrow()
    }

    pub async fn proven(&self) {
        let mut proven = self.proven.subscribe();
        let _ = proven.wait_for(|proven| *proven).await;
    }

    pub async fn look_now(&self) -> Result<Option<Version>, String> {
        let looked = self.look_for_notice().await;
        looked.map_err(|error| format!("Couldn't look for updates: {error}"))?;
        let offered = self.offered(*self.channel.borrow());
        let is_newer = |offer: &Offer| offer.build > BuildNumber::own();
        Ok(offered.filter(is_newer).map(|offer| offer.version))
    }

    pub async fn look(self) {
        if self.notices.is_none() {
            return;
        }
        let mut channel = self.channel.subscribe();
        let mut said = None;
        loop {
            channel.borrow_and_update();
            let looked = self.look_for_notice().await;
            let problem = looked.err().map(|error| error.to_string());
            if let Some(why) = problem.as_ref().filter(|_| problem != said) {
                tracing::warn!("exception.message" = why, "couldn't look for updates");
            }
            said = problem;
            let rest = LOOK.mul_f32(rand::random_range(0.8..1.2));
            let _ = tokio::time::timeout(rest, channel.changed()).await;
        }
    }

    pub async fn install_when_ready(
        &self,
        home: &Home,
        own: &Path,
        report: impl Fn(Option<NewVersion>),
    ) -> Version {
        self.proven().await;
        let mut wanted = self.wanted.subscribe();
        let mut notice = self.notice.subscribe();
        let mut last = LastFailure::of(home);
        loop {
            notice.borrow_and_update();
            let Some(Wanted {
                version,
                is_for,
                received,
            }) = wanted.borrow_and_update().clone()
            else {
                self.now.send_replace(false);
                let offered = notice.borrow().as_ref().map(|notice| notice.version);
                let failed = last.one_to_tell(offered);
                let failed = failed.cloned().map(Failed::told);
                report(failed);
                let ended = tokio::select! {
                    changed = wanted.changed() => changed,
                    changed = notice.changed() => changed,
                };
                if ended.is_err() {
                    return std::future::pending().await;
                }
                continue;
            };
            let say = |how: NewVersion| {
                let update = NewVersion {
                    version: version.to_string(),
                    sum: received.sum().to_owned(),
                    ..how
                };
                report(Some(update));
            };
            if !*self.now.borrow()
                && let Some(failed) = last.keeps_back(received.sum())
            {
                say(failed.clone().told());
                self.asked_within(KEEPS_BACK, &mut wanted).await;
                continue;
            }
            say(NewVersion::default());
            let lock = OperationLock::wait_for_update().await;
            if wanted.has_changed().unwrap_or(false) {
                continue;
            }
            tracing::info!("{version} is ready, installing");
            let error = match install(home, own, received.path(), version, received.sum()).await {
                Ok(()) => {
                    lock.keep_until_restart();
                    return version;
                }
                Err(error) => error,
            };
            drop(lock);
            meh_telemetry::report!(error, %version, "couldn't update");
            self.now.send_replace(false);
            last.note(Failed::to_install(
                version,
                is_for,
                received.sum(),
                describe_write_error(&error),
            ));
            if is_for != Channel::Stable {
                self.wanted.send_if_modified(|wanted| {
                    wanted
                        .take_if(|it| Arc::ptr_eq(&it.received, &received))
                        .is_some()
                });
            }
        }
    }

    async fn asked_within(&self, time: Duration, wanted: &mut watch::Receiver<Option<Wanted>>) {
        let mut now = self.now.subscribe();
        tokio::select! {
            _ = now.wait_for(|now| *now) => {}
            _ = wanted.changed() => {}
            () = tokio::time::sleep(time) => {}
        }
    }

    pub async fn prove(&self, trial: Option<&Trial>, home: &Home) -> String {
        if let Some(trial) = trial {
            let mut reached = self.reached.subscribe();
            let reaches = reached.wait_for(|reached| *reached);
            let within = tokio::time::timeout(rollback::REACHES_WITHIN, reaches);
            let is_in_time = within.await.is_ok();
            if !is_in_time {
                return "couldn't reach the gateway".to_owned();
            }
            tokio::time::sleep(rollback::STAYS_UP).await;
            let mut is_told = false;
            while let Err(error) = trial.pass(home) {
                if !std::mem::replace(&mut is_told, true) {
                    meh_telemetry::report!(error, "couldn't save that an update works");
                }
                tokio::time::sleep(ASK_AGAIN).await;
            }
        }
        let _ = std::fs::remove_file(takes_own(&home.0));
        self.proven.send_replace(true);
        std::future::pending().await
    }
}

pub async fn pass_on_each(
    mut notice: watch::Receiver<Option<Notice>>,
    heed: impl Fn(Option<Notice>),
) {
    while notice.changed().await.is_ok() {
        let new = notice.borrow_and_update().clone();
        heed(new);
    }
}

async fn install(
    home: &Home,
    own: &Path,
    program: &Path,
    version: Version,
    sum: &str,
) -> io::Result<()> {
    let (home, own, program) = (home.clone(), own.to_owned(), program.to_owned());
    let sum = sum.to_owned();
    let placed = meh_telemetry::blocking(move || {
        rollback::install(&home, &own, &program, version, &sum).map_err(|error| {
            let what = format!("the old one couldn't be replaced: {error}");
            io::Error::new(error.kind(), what)
        })?;
        if let Err(error) = std::fs::remove_file(&program) {
            tracing::warn!("exception.message" = %error, "couldn't remove what was installed");
        }
        Ok(())
    });
    placed.await.map_err(io::Error::other)?
}

pub fn roll_back(trial: &Trial, home: &Home, own: &Path, did: &str) -> io::Error {
    tracing::error!("exception.message" = did, "the new version doesn't work");
    if let Err(error) = trial.give_up(home, own, did) {
        return error;
    }
    restart(own)
}

pub fn restart(own: &Path) -> io::Error {
    restart_with(own, None, &[])
}

pub fn restart_to_roll_back(own: &Path, did: &str) -> io::Error {
    restart_with(own, Some(did), &[])
}

pub fn restart_with(own: &Path, goes_back: Option<&str>, reserved: &[TcpListener]) -> io::Error {
    exec_mehd(own, goes_back, reserved).unwrap_err()
}

fn exec_mehd(
    own: &Path,
    goes_back: Option<&str>,
    reserved: &[TcpListener],
) -> io::Result<Infallible> {
    let path = CString::new(own.as_os_str().as_bytes())?;
    let inherited = std::env::vars_os()
        .filter(|(name, _)| name != GOES_BACK && name != ports::HANDED_ON)
        .map(|(mut name, value)| {
            name.push("=");
            name.push(value);
            CString::new(name.into_vec())
        });
    let mut variables = inherited.collect::<Result<Vec<_>, _>>()?;
    if let Some(did) = goes_back {
        variables.push(CString::new(format!(
            "{GOES_BACK}={}:{did}",
            std::process::id()
        ))?);
    }
    let sockets = ports::hand_on(reserved)?;
    variables.push(CString::new(format!("{}={sockets}", ports::HANDED_ON))?);
    let mut envp: Vec<_> = variables.iter().map(|var| var.as_ptr()).collect();
    envp.push(std::ptr::null());
    let argv = [path.as_ptr(), std::ptr::null()];
    tracing::info!("replacing itself");
    unsafe { libc::execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr()) };
    Err(io::Error::last_os_error())
}

pub fn rollback_reason() -> Option<String> {
    let said = std::env::var(GOES_BACK).ok()?;
    let (to, did) = said.split_once(':')?;
    (to.parse() == Ok(std::process::id())).then(|| did.to_owned())
}

pub fn can_replace(own: &Path) -> bool {
    let probe = own.with_extension("new");
    let can = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(probe);
    can
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{build::Proof, pairing::Bytes};
    use meh_testing::Signer;
    use tokio::time::Instant;

    #[test]
    fn restarting_keeps_broken_pipes_from_killing_mehd() {
        use std::{io::Write, process::Command};

        const CHILD: &str = "MEH_TEST_RESTART";
        if std::env::var_os(CHILD).is_none() {
            let test = "update::tests::restarting_keeps_broken_pipes_from_killing_mehd";
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test])
                .env(CHILD, "yes")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && said.contains("1 passed"),
                "{output:?}"
            );
            return;
        }

        unsafe {
            let mut signals = std::mem::MaybeUninit::uninit();
            let set = signals.as_mut_ptr();
            assert_eq!(libc::sigemptyset(set), 0);
            assert_eq!(libc::sigaddset(set, libc::SIGPIPE), 0);
            let result = libc::pthread_sigmask(libc::SIG_UNBLOCK, set, std::ptr::null_mut());
            assert_eq!(result, 0);
        }
        let home = meh_testing::TestDir::new();
        let (reader, mut writer) = io::pipe().unwrap();
        drop(reader);
        let error = restart(&home.join("missing"));
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        let error = writer.write_all(b"closing").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn released() -> Updater {
        Updater {
            keys: Some(ReleaseKeys::of_releases("")),
            ..Updater::default()
        }
    }

    fn notice(at: u64, version: &str, build: u32) -> Notice {
        Notice {
            at,
            version: version.parse().unwrap(),
            build: BuildNumber::new(build),
            no_nightlies: false,
            newest_agents: Default::default(),
            newest_commands: Default::default(),
            reports: Default::default(),
            text: String::new(),
        }
    }

    #[tokio::test]
    async fn a_newer_notice_can_come_while_one_is_passed_on() {
        let updates = released();
        let its = updates.clone();
        let (tells, mut passed_on) = tokio::sync::mpsc::unbounded_channel();
        let passes_on = pass_on_each(updates.notice(), |new| {
            let at = new.unwrap().at;
            tells.send(at).unwrap();
            if at > 1 {
                return;
            }
            let (its, (takes, taken)) = (its.clone(), std::sync::mpsc::channel());
            std::thread::spawn(move || {
                its.apply_notice(notice(2, "0.3.0", 30));
                takes.send(())
            });
            meh_testing::next_from(&taken);
        });
        updates.apply_notice(notice(1, "0.2.0", 20));
        let both = async { [passed_on.recv().await, passed_on.recv().await] };
        tokio::select! {
            () = passes_on => panic!("it stopped"),
            both = meh_testing::soon(both) => assert_eq!(both, [Some(1), Some(2)]),
        }
    }

    #[tokio::test]
    async fn only_a_newer_version_thats_on_offer_is_new() {
        let updates = released();
        updates.follows(Channel::Stable);
        assert_eq!(updates.look_now().await, Ok(None));
        for (at, version, is_new) in [(1, "99.0.0", true), (2, "0.0.1", false)] {
            updates.apply_notice(notice(at, version, if is_new { 99_000 } else { 1 }));
            let new = updates.look_now().await.unwrap();
            assert_eq!(
                new.map(|it| it.to_string()).as_deref(),
                is_new.then_some(version)
            );
        }
    }

    #[tokio::test]
    async fn what_was_sent_starts_once_this_one_is_proven() {
        let (home, updates) = (new_home(), Updater::default());
        assert!(updates.now().is_err(), "there's nothing to update to");
        gets(&updates, &home, "99.0.0-dev.7").await;
        assert!(updates.now().is_err(), "this one isn't proven yet");
        updates.proven.send_replace(true);
        assert_eq!(updates.now(), Ok(()));
    }

    fn running() -> Running {
        Running {
            file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
            sum: "own".into(),
            unpacks: true,
            follows_channels: true,
            cant_be_replaced: false,
            pulls_builds: true,
        }
    }

    async fn gets(updates: &Updater, home: &Home, version: &str) {
        updates.running.send_replace(Some(running()));
        let program = home.0.join("new");
        std::fs::write(&program, format!("#!/bin/sh\necho mehd {version}\n")).unwrap();
        let bytes = std::fs::read(&program).unwrap();
        updates.take_build(home, sent(&program, version)).unwrap();
        assert_eq!(updates.take_part(0, &bytes).await, Ok(true));
    }

    fn sent(program: &Path, version: &str) -> Build {
        Build {
            file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
            version: version.into(),
            number: Some(BuildNumber::new(99_000)),
            sum: sum_of(program).unwrap(),
            size: program.metadata().unwrap().len(),
            proof: None,
            channel: Some(Channel::Dev),
            goes: true,
        }
    }

    fn new_home() -> meh_testing::Scoped<Home> {
        meh_testing::TestDir::new().holds(Home)
    }

    #[tokio::test]
    async fn a_build_that_was_sent_is_kept_once_it_starts() {
        let (home, updates) = (new_home(), Updater::default());
        let program = home.0.join("new");
        std::fs::write(&program, "#!/bin/sh\necho mehd 99.0.0-dev.7+abc\n").unwrap();
        let build = sent(&program, "99.0.0-dev.7+abc");
        let bytes = std::fs::read(&program).unwrap();
        assert!(updates.take_build(&home, build.clone()).is_err());
        assert!(updates.take_part(0, &bytes).await.is_err());

        updates.running.send_replace(Some(running()));
        updates.take_build(&home, build.clone()).unwrap();
        assert_eq!(updates.take_part(0, &bytes[..9]).await, Ok(false));
        assert_eq!(updates.version(), None);
        assert_eq!(updates.take_part(9, &bytes[9..]).await, Ok(true));
        assert_eq!(updates.version(), Some(version("99.0.0-dev.7")));

        let lies = Build {
            version: "99.0.0-dev.8".into(),
            ..build
        };
        updates.take_build(&home, lies).unwrap();
        let said = updates.take_part(0, &bytes).await.unwrap_err();
        assert_eq!(
            said,
            "the new version can't be used: it's build 7, not build 8"
        );
        let wanted = updates.wanted.borrow().clone().unwrap();
        let waiting = std::fs::read(wanted.received.path()).unwrap();
        assert_eq!(waiting, bytes, "the good one is still there");
        assert_eq!(updates.version(), Some(version("99.0.0-dev.7")));
    }

    #[tokio::test]
    async fn one_build_never_ends_up_in_anothers_file() {
        let (home, updates) = (new_home(), Updater::default());
        updates.running.send_replace(Some(running()));
        let began = home.0.join("began");
        let waits = format!(
            ": > '{began}'; while [ -e '{began}' ]; do sleep 0.01; done",
            began = began.display()
        );
        let [slow, other] = [&*waits, "exit 1"].map(|does| {
            let program = home.0.join("new");
            let script = format!("#!/bin/sh\n{does}\necho mehd 99.0.0-dev.7\n");
            std::fs::write(&program, &script).unwrap();
            (sent(&program, "99.0.0-dev.7"), script.into_bytes())
        });
        updates.take_build(&home, slow.0).unwrap();
        let (finished, begun) = tokio::join!(updates.take_part(0, &slow.1), async {
            meh_testing::until(async || began.exists(), |began| *began).await;
            updates.take_build(&home, other.0.clone())?;
            let begun = updates.take_part(0, &other.1[..9]).await;
            std::fs::remove_file(&began).unwrap();
            begun
        });
        assert_eq!((finished, begun), (Ok(true), Ok(false)));
        let wanted = updates.wanted.borrow().clone().unwrap();
        let path = wanted.received.path().to_owned();
        assert_eq!(std::fs::read(&path).unwrap(), slow.1);

        assert!(updates.take_part(5, &slow.1[5..]).await.is_err());
        let ended = updates.take_part(9, &other.1[9..]).await.unwrap_err();
        assert_eq!(
            ended,
            "the new version can't be used: it stopped with code 1"
        );
        updates.wanted.send_replace(None);
        assert!(path.exists(), "it's about to start");
        drop(wanted);
        assert!(!path.exists(), "nothing needs it");
    }

    #[test]
    fn only_a_gateway_on_dev_gives_something_without_proof() {
        let (home, updates) = (new_home(), released());
        updates.running.send_replace(Some(running()));
        let program = home.0.join("new");
        std::fs::write(&program, "new").unwrap();
        for channel in [None, Some(Channel::Stable), Some(Channel::Nightly)] {
            let build = Build {
                channel,
                ..sent(&program, "99.0.0")
            };
            let said = updates.take_build(&home, build);
            assert!(said.unwrap_err().contains("signed"));
        }
    }

    #[tokio::test]
    async fn a_release_takes_the_one_thats_on_offer_from_anyone() {
        let (home, ours, other) = (new_home(), Signer::new(), Signer::new());
        let keys = ReleaseKeys::of_releases(ours.public().leak());
        let notice = |at, version| ours.notice(at, version, 99_000);
        let updates = Updater::checked_with(keys, &home);
        updates.running.send_replace(Some(running()));
        let program = home.0.join("new");
        std::fs::write(&program, "#!/bin/sh\necho mehd 99.0.0\n").unwrap();
        let bytes = std::fs::read(&program).unwrap();
        let build = sent(&program, "99.0.0");
        let release = format!(
            "mehd 99.0.0\nbuild 99000\n{}  {}  {}\n",
            build.sum, build.file, build.size
        );
        let proven = |signer: &Signer, notice: String| Build {
            proof: Some(Proof {
                release: release.clone(),
                signature: Bytes(signer.sign(&release)),
                notice,
            }),
            channel: Some(Channel::Stable),
            ..build.clone()
        };

        let forged = proven(&other, notice(1, "99.0.0"));
        assert!(updates.take_build(&home, forged).is_err());
        let unheard = proven(&ours, other.notice(1, "99.0.0", 99_000));
        assert!(updates.take_build(&home, unheard).is_err());
        let good = proven(&ours, notice(1, "99.0.0"));
        updates.take_build(&home, good.clone()).unwrap();
        assert_eq!(updates.take_part(0, &bytes).await, Ok(true));
        assert_eq!(updates.version(), Some(version("99.0.0")));

        updates.take_notice(&notice(1, "98.0.0")).unwrap();
        updates.take_build(&home, build.clone()).unwrap();
        let taken = updates.take_part(0, &bytes).await;
        assert_eq!(taken, Ok(true), "it's no release");
        updates.wanted.send_replace(None);

        let withdrawn = proven(&ours, notice(2, "98.0.0"));
        assert!(updates.take_build(&home, withdrawn).is_err());
        assert_eq!(updates.version(), None);
        let replayed = updates.take_build(&home, good).unwrap_err();
        assert!(replayed.contains("isn't on offer"), "{replayed}");

        let worker = Updater::checked_with(keys, &home);
        worker
            .running
            .send_replace(updates.running.borrow().clone());
        let again = proven(&ours, notice(3, "99.0.0"));
        worker.take_build(&home, again.clone()).unwrap();
        assert_eq!(worker.take_part(0, &bytes).await, Ok(true));
        worker.take_notice(&notice(4, "99.1.0")).unwrap();
        assert_eq!(worker.version(), Some(version("99.0.0")), "it still works");
        worker.take_notice(&notice(5, "98.0.0")).unwrap();
        assert_eq!(worker.version(), None, "it was waiting to start");
        worker.take_notice(&notice(6, "99.0.0")).unwrap();
        let again = proven(&ours, notice(7, "99.0.0"));
        worker.take_build(&home, again).unwrap();
        worker.take_notice(&notice(8, "98.0.0")).unwrap();
        let said = worker.take_part(0, &bytes).await.unwrap_err();
        assert!(said.contains("withdrawn"), "{said}");
    }

    #[test]
    fn a_program_is_replaced_whole() {
        let folder = meh_testing::TestDir::new();
        let (new, own) = (folder.join("mehd-9.9.9"), folder.join("mehd"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&own, "old").unwrap();
        assert!(can_replace(&own));
        rollback::replace(&new, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    }

    #[test]
    fn a_rollback_is_known_as_one_and_an_older_app_still_reads_about_it() {
        let failed = |file| serde_json::from_value::<rollback::Failed>(file).unwrap();
        let told = Failed::told(failed(serde_json::json!({
            "version": "0.4.4", "why": "it stopped 3 times", "did": "stopped 3 times", "at_ms": 7,
        })));
        assert_eq!(told.rolled_back.as_deref(), Some("stopped 3 times"));
        assert_eq!(told.failed_ms, Some(7));
        let sentence = "It went back, because it stopped 3 times";
        assert_eq!(told.problem.as_deref(), Some(sentence));

        let by_one_that_leaves_the_sentence_out = Failed::told(failed(serde_json::json!({
            "version": "0.4.4", "did": "stopped 3 times", "at_ms": 7,
        })));
        assert!(by_one_that_leaves_the_sentence_out.rolled_back.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_version_has_to_reach_its_gateway_and_keep_running() {
        let home = meh_testing::TestDir::new().holds(Home);
        let own = home.0.join("mehd");
        std::fs::write(&own, "old").unwrap();
        rollback::begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        let trial = Trial::resume(&home);
        let updates = Updater::default();
        let began = Instant::now();
        let why = updates.prove(trial.as_ref(), &home).await;
        assert_eq!(why, "couldn't reach the gateway");
        assert_eq!(began.elapsed(), rollback::REACHES_WITHIN);

        updates.reached_gateway();
        let almost = rollback::STAYS_UP - Duration::from_secs(1);
        let on_trial = tokio::time::timeout(almost, updates.prove(trial.as_ref(), &home));
        assert!(on_trial.await.is_err());
        assert!(!*updates.proven.borrow(), "reaching it isn't enough");
        assert!(Trial::resume(&home).is_some());

        let goes_on = tokio::time::timeout(
            rollback::STAYS_UP + Duration::from_secs(1),
            updates.prove(trial.as_ref(), &home),
        );
        assert!(goes_on.await.is_err(), "it works, so nothing ends it");
        assert!(*updates.proven.borrow());
        assert_eq!(Trial::resume(&home), None);

        let updates = Updater::default();
        let no_trial = tokio::time::timeout(Duration::ZERO, updates.prove(None, &home));
        assert!(no_trial.await.is_err());
        assert!(*updates.proven.borrow(), "nothing is on trial");
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_version_on_trial_can_go_on_reporting_to_its_gateway() {
        let home = meh_testing::TestDir::new().holds(Home);
        let own = home.0.join("mehd");
        std::fs::write(&own, "old").unwrap();
        rollback::begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        let trial = Trial::resume(&home);
        let updates = Updater::default();
        updates.reached_gateway();
        let mut proves = std::pin::pin!(updates.prove(trial.as_ref(), &home));
        let on_trial = tokio::time::timeout(Duration::from_secs(1), &mut proves);
        assert!(on_trial.await.is_err());

        let (reports, answered) = std::sync::mpsc::channel();
        let its = updates.clone();
        std::thread::spawn(move || {
            its.reached_gateway();
            reports.send(())
        });
        meh_testing::next_from(&answered);
    }

    #[tokio::test]
    async fn take_local_build_stages_without_disturbing_source_and_reports_damaged_file() {
        let home = meh_testing::TestDir::new().holds(Home);
        let updates = Updater::default();
        updates.running.send_replace(Some(running()));
        let version = format!("0.1.0-dev.{}", BuildNumber::own().get() + 1);
        let source = home.0.join("builds-mehd");
        let content = format!("#!/bin/sh\necho mehd {version}\n");
        std::fs::write(&source, &content).unwrap();

        let mut build = sent(&source, &version);
        build.goes = true;
        updates
            .take_local_build(&home, build.clone(), &source)
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), content);
        assert!(updates.version().is_some());
        assert!(*updates.now.borrow());

        std::fs::write(&source, "corrupted bytes").unwrap();
        let damaged = updates.take_local_build(&home, build, &source).await;
        assert!(matches!(damaged, Err(LocalBuildError::Damaged)));
    }
}
