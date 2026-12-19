pub mod hold;
mod starting;
pub mod trial;

pub use starting::{Broken, build_at};

use crate::{
    arriving::{self, Arriving, SentFile},
    desk::Desk,
    home::Home,
    now_ms, ports,
    spare::why_not_written,
};
use hold::Hold;
use meh_link::{
    api::NewVersion,
    build::{Build, Running, Unfit, sum_of},
    notice::{Notice, Notices},
    release::{Feed, FetchError, KEYS, LOOK, ReleaseError, Version},
};
use starting::starts;
use std::{
    io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::watch, time::Instant};
use trial::{Failed, LastFailure, Trial};

const QUIET: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);

const GOES_BACK: &str = "MEH_GOES_BACK";

pub const CANT_REPLACE: &str = "this meh can't replace its own file, so update it there";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("the new version can't be used: {0}")]
    Broken(Broken),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl UpdateError {
    fn is_this_devices(&self) -> Option<String> {
        match self {
            Self::Io(error) | Self::Release(ReleaseError::Fetch(FetchError::Io(error))) => {
                Some(why_not_written(error))
            }
            _ => None,
        }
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

pub fn file_name() -> String {
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let chip = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    format!("mehd-{system}-{chip}")
}

#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    version: Version,
    sent: Option<Arc<SentFile>>,
}

impl Wanted {
    fn from_us(version: Version) -> Self {
        Self {
            version,
            sent: None,
        }
    }
}

#[derive(Clone)]
pub struct Updates {
    wanted: watch::Sender<Option<Wanted>>,
    now: watch::Sender<bool>,
    reached: watch::Sender<bool>,
    proven: watch::Sender<bool>,
    decides: watch::Sender<bool>,
    notice: watch::Sender<Option<Notice>>,
    notices: Option<Notices>,
    feed: Feed,
    keys: Option<&'static str>,
    running: watch::Sender<Option<Running>>,
    arriving: Arc<Mutex<Option<Arriving>>>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            wanted: watch::Sender::new(None),
            now: watch::Sender::new(false),
            reached: watch::Sender::new(false),
            proven: watch::Sender::new(false),
            decides: watch::Sender::new(false),
            notice: watch::Sender::new(None),
            notices: None,
            feed: Feed::default(),
            keys: KEYS,
            running: watch::Sender::new(None),
            arriving: Arc::default(),
        }
    }
}

impl Updates {
    pub fn new(home: &Home) -> Self {
        let updates = Self {
            notices: Notices::new(&home.0),
            ..Self::default()
        };
        if let Some(kept) = updates.notices.as_ref().and_then(Notices::kept) {
            updates.heed(kept);
        }
        arriving::clear(&home.0.join("updates"));
        updates
    }

    pub fn checked_with(keys: &'static str, home: &Home) -> Self {
        Self {
            keys: Some(keys),
            notices: Some(Notices::checked_with(keys, &home.0)),
            ..Self::default()
        }
    }

    pub fn look_at_itself(&self) -> Option<Running> {
        let own = std::env::current_exe().ok()?.canonicalize().ok()?;
        if !can_replace(&own) {
            return None;
        }
        let running = Running {
            file: file_name(),
            sum: sum_of(&own).ok()?,
            takes_any: self.keys.is_none(),
            unpacks: true,
        };
        self.running.send_replace(Some(running.clone()));
        Some(running)
    }

    pub fn take_build(&self, home: &Home, build: Build) -> Result<(), String> {
        let running = self.running.borrow().clone();
        let running = running.ok_or(CANT_REPLACE)?;
        let say = |error: Unfit| error.to_string();
        build.fits(&running, Version::own()).map_err(say)?;
        self.learn_from(&build).map_err(say)?;
        self.allows(&build).map_err(say)?;
        let arriving = Arriving::start(&home.0.join("updates"), build);
        *self.arriving.lock().unwrap() = Some(arriving.map_err(|error| why_not_written(&error))?);
        Ok(())
    }

    pub fn learn_from(&self, build: &Build) -> Result<(), Unfit> {
        let (Some(_), Some(notices)) = (self.keys, &self.notices) else {
            return Ok(());
        };
        let proof = build.proof.as_ref().ok_or(Unfit::Unsigned)?;
        let notice = notices.take(&proof.notice)?;
        let offered = notice.version;
        let is_withdrawn = self.version().is_some_and(|wanted| wanted != offered);
        self.heed(notice);
        if is_withdrawn && *self.decides.borrow() {
            self.offer(offered);
        }
        Ok(())
    }

    pub fn allows(&self, build: &Build) -> Result<(), Unfit> {
        let Some(keys) = self.keys else {
            return Ok(());
        };
        let notice = self.notice.borrow();
        let offered = notice.as_ref().ok_or(Unfit::Unsigned)?.version;
        build.is_released(offered, keys)
    }

    pub async fn starts_here(&self, build: &Build, file: &Path) -> Result<(), UpdateError> {
        let running = self.running.borrow().clone();
        let is_our_kind = running.is_some_and(|running| running.file == build.file);
        match build.version().filter(|_| is_our_kind) {
            Some(version) => Ok(starts(file, version).await?),
            None => Ok(()),
        }
    }

    pub async fn take_part(&self, at: u64, bytes: &[u8]) -> Result<bool, String> {
        let whole = {
            let mut held = self.arriving.lock().unwrap();
            let mut arriving = held.take().ok_or("nothing is being sent. Send it again")?;
            if !arriving.is_next(at, bytes) {
                *held = Some(arriving);
                return Err("something else is being sent there too. Send it again".to_owned());
            }
            if !arriving.take(at, bytes)? {
                *held = Some(arriving);
                return Ok(false);
            }
            arriving.finish()?
        };
        let (build, file) = whole;
        let version = build
            .version()
            .ok_or("it doesn't say which version it is")?;
        let started = starts(file.path(), version).await;
        started.map_err(|broken| UpdateError::from(broken).to_string())?;
        if self.is_withdrawn(version) {
            return Err(format!("{} was withdrawn", version.name()));
        }
        tracing::info!("{version} was sent here");
        let sent = Some(Arc::new(file));
        self.wanted.send_replace(Some(Wanted { version, sent }));
        Ok(true)
    }

    fn is_withdrawn(&self, version: Version) -> bool {
        let notice = self.notice.borrow();
        self.keys.is_some() && notice.as_ref().is_some_and(|it| it.version < version)
    }

    fn heed(&self, notice: Notice) {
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
            let gone =
                |wanted: &mut Wanted| wanted.sent.is_some() && self.is_withdrawn(wanted.version);
            wanted.take_if(gone).is_some()
        });
    }

    pub fn notice(&self) -> watch::Receiver<Option<Notice>> {
        self.notice.subscribe()
    }

    pub fn take_notice(&self, text: &str) -> Result<(), ReleaseError> {
        if let Some(notices) = &self.notices {
            self.heed(notices.take(text)?);
        }
        Ok(())
    }

    fn offer(&self, version: Version) {
        let offered = Some(version).filter(|version| *version > Version::own());
        self.wanted.send_if_modified(|wanted| {
            let is_new = wanted.as_ref().map(|wanted| wanted.version) != offered;
            if is_new {
                *wanted = offered.map(Wanted::from_us);
            }
            is_new
        });
    }

    async fn look_for_notice(&self) -> Result<(), ReleaseError> {
        if let Some(notices) = &self.notices {
            let notice = notices.look().await?;
            self.offer(notice.version);
            self.heed(notice);
        }
        Ok(())
    }

    fn version(&self) -> Option<Version> {
        self.wanted.borrow().as_ref().map(|wanted| wanted.version)
    }

    pub fn want(&self, version: Version) {
        if self.keys.is_none() {
            return;
        }
        self.wanted.send_if_modified(|wanted| {
            let now = wanted.as_ref().map(|wanted| wanted.version);
            let newer = version > now.unwrap_or(Version::own());
            if newer {
                *wanted = Some(Wanted::from_us(version));
            }
            newer
        });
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

    pub async fn proven(&self) {
        let mut proven = self.proven.subscribe();
        let _ = proven.wait_for(|proven| *proven).await;
    }

    pub async fn look_now(&self) -> Result<Option<Version>, String> {
        if *self.decides.borrow() {
            let looked = self.look_for_notice().await;
            looked.map_err(|error| format!("Couldn't look for updates: {error}"))?;
        }
        Ok(self.version())
    }

    pub async fn look(self) {
        if self.notices.is_none() {
            return;
        }
        self.decides.send_replace(true);
        loop {
            if let Err(error) = self.look_for_notice().await {
                tracing::warn!("exception.message" = %error, "couldn't look for updates");
            }
            tokio::time::sleep(LOOK.mul_f32(rand::random_range(0.8..1.2))).await;
        }
    }

    pub async fn ready(&self, home: &Home, desk: &Desk, own: &Path) -> Version {
        self.proven().await;
        let mut wanted = self.wanted.subscribe();
        let mut since: Option<(Instant, u64)> = None;
        let mut hold: Option<Hold> = None;
        let mut last = LastFailure::of(home);
        loop {
            let Some(Wanted { version, sent }) = wanted.borrow_and_update().clone() else {
                (since, hold) = (None, None);
                self.now.send_replace(false);
                let failed = last.sent_one_that_went_back().cloned().map(Failed::told);
                desk.set_info(|info| (info.update.next, info.threads.hold) = (failed, None));
                if wanted.changed().await.is_err() {
                    return std::future::pending().await;
                }
                continue;
            };
            let say = |how: NewVersion, hold: Option<&Hold>| {
                let held = hold.map(Hold::told);
                let version = version.to_string();
                let update = NewVersion {
                    version,
                    was_sent: sent.is_some(),
                    sum: sent.as_ref().map_or("", |sent| sent.sum()).to_owned(),
                    ..how
                };
                desk.set_info(|info| (info.update.next, info.threads.hold) = (Some(update), held));
            };
            let sum = sent.as_ref().map(|sent| sent.sum());
            if !*self.now.borrow() {
                if let Some(failed) = last.keeps_back(version, sum) {
                    (since, hold) = (None, None);
                    say(failed.clone().told(), None);
                    self.asked_within(LOOK / 6, &mut wanted).await;
                    continue;
                }
                if sent.is_none() && desk.state().no_updates {
                    (since, hold) = (None, None);
                    say(NewVersion::default(), None);
                    self.asked_within(QUIET, &mut wanted).await;
                    continue;
                }
            }
            let program = match &sent {
                Some(sent) => Ok(sent.path().to_owned()),
                None => {
                    if *self.now.borrow() {
                        say(NewVersion::default(), hold.as_ref());
                    }
                    self.get(version, home).await
                }
            };
            let error = match program {
                Ok(program) => {
                    let day = || {
                        (
                            Instant::now() + PATIENCE,
                            now_ms() + PATIENCE.as_millis() as u64,
                        )
                    };
                    let (end, by_ms) = *since.get_or_insert_with(day);
                    let holding = hold
                        .take()
                        .unwrap_or_else(|| Hold::new(desk.worker(), by_ms));
                    let waits = NewVersion {
                        by_ms: Some(by_ms),
                        ..NewVersion::default()
                    };
                    say(waits, Some(&holding));
                    tracing::info!("{version} is ready, and starts once nothing is running");
                    let is_optional = sent.is_none();
                    let is_closed = tokio::select! {
                        biased;
                        is_closed = self.quiet(desk, end, &holding) => is_closed,
                        _ = wanted.changed() => {
                            hold = Some(holding);
                            continue;
                        }
                        () = turned_off(desk), if is_optional => continue,
                    };
                    match put_in_place(home, own, &program, version, sum).await {
                        Ok(()) => {
                            holding.until_it_restarts();
                            desk.set_info(|info| info.update.is_restarting = true);
                            return version;
                        }
                        Err(error) => {
                            if is_closed {
                                desk.worker().let_turns();
                            }
                            UpdateError::Io(error)
                        }
                    }
                }
                Err(error) => error,
            };
            meh_telemetry::report!(error, %version, "couldn't update");
            (since, hold) = (None, None);
            self.now.send_replace(false);
            if sent.is_none() {
                let _ = std::fs::remove_file(trial::downloaded(home, version));
            }
            if let Some(why) = error.is_this_devices() {
                last.note(Failed::to_install(version, sum, why));
                continue;
            }
            say(not_installed(&error), None);
            self.asked_within(LOOK, &mut wanted).await;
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

    async fn quiet(&self, desk: &Desk, end: Instant, hold: &Hold) -> bool {
        let mut now = self.now.subscribe();
        let mut line = desk.worker().room();
        while Instant::now() < end && !*now.borrow() {
            if desk.worker().hold_turns() {
                return true;
            }
            line.mark_unchanged();
            let held = hold.told();
            desk.set_info(|info| info.threads.hold = Some(held));
            tokio::select! {
                _ = now.wait_for(|now| *now) => {}
                _ = line.changed() => {}
                () = tokio::time::sleep(QUIET) => {}
            }
        }
        false
    }

    async fn get(&self, version: Version, home: &Home) -> Result<PathBuf, UpdateError> {
        let keys = self.keys.ok_or(ReleaseError::Signature)?;
        let program = trial::downloaded(home, version);
        tokio::fs::create_dir_all(home.0.join("updates")).await?;
        self.feed.get(version, &file_name(), keys, &program).await?;
        starts(&program, version).await?;
        Ok(program)
    }

    pub async fn prove(&self, trial: Option<&Trial>, home: &Home) -> String {
        if let Some(trial) = trial {
            let mut reached = self.reached.subscribe();
            let reaches = reached.wait_for(|reached| *reached);
            let in_time = tokio::time::timeout(trial::REACHES_WITHIN, reaches).await;
            if in_time.is_err() {
                return "couldn't reach the gateway".to_owned();
            }
            tokio::time::sleep(trial::STAYS_UP).await;
            trial.pass(home);
        }
        self.proven.send_replace(true);
        std::future::pending().await
    }
}

async fn turned_off(desk: &Desk) {
    while !desk.state().no_updates {
        tokio::time::sleep(QUIET).await;
    }
}

fn not_installed(error: &UpdateError) -> NewVersion {
    NewVersion {
        problem: Some(format!("Update failed: {error}")),
        failed_ms: Some(now_ms()),
        ..NewVersion::default()
    }
}

async fn put_in_place(
    home: &Home,
    own: &Path,
    program: &Path,
    version: Version,
    sent: Option<&str>,
) -> io::Result<()> {
    let (home, own, program) = (home.clone(), own.to_owned(), program.to_owned());
    let sent = sent.map(str::to_owned);
    let placed = meh_telemetry::blocking(move || {
        trial::put_in_place(&home, &own, &program, version, sent.as_deref()).map_err(|error| {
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

pub fn go_back(trial: &Trial, home: &Home, own: &Path, did: &str) -> io::Error {
    tracing::error!("exception.message" = did, "the new version doesn't work");
    if let Err(error) = trial.give_up(home, own, did) {
        return error;
    }
    start_over(own)
}

pub fn start_over(own: &Path) -> io::Error {
    start_over_with(own, None)
}

pub fn start_over_to_go_back(own: &Path, did: &str) -> io::Error {
    start_over_with(own, Some(did))
}

fn start_over_with(own: &Path, goes_back: Option<&str>) -> io::Error {
    let mut command = std::process::Command::new(own);
    match goes_back {
        Some(did) => command.env(GOES_BACK, format!("{}:{did}", std::process::id())),
        None => command.env_remove(GOES_BACK),
    };
    ports::not_handed_on(&mut command);
    ports::stop_listening();
    command.exec()
}

pub fn was_told_to_go_back() -> Option<String> {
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
    use aws_lc_rs::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use meh_link::{build::Proof, pairing::Bytes};

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn released() -> Updates {
        Updates {
            keys: Some(""),
            ..Updates::default()
        }
    }

    #[test]
    fn it_never_wants_an_older_version() {
        let updates = released();
        updates.want(version("0.0.1"));
        updates.want(Version::own());
        assert_eq!(updates.version(), None);
        assert!(updates.now().is_err(), "there's nothing to update to");
        updates.want(version("99.1.0"));
        updates.want(version("99.0.0"));
        assert_eq!(updates.version(), Some(version("99.1.0")));
        assert!(updates.now().is_err(), "this one isn't proven yet");
        updates.proven.send_replace(true);
        assert_eq!(updates.now(), Ok(()));
    }

    #[test]
    fn a_withdrawn_version_isnt_wanted_any_more() {
        let updates = Updates::default();
        let wanted = || updates.version();
        updates.offer(version("99.1.0"));
        assert_eq!(wanted(), Some(version("99.1.0")));
        updates.offer(version("99.0.0"));
        assert_eq!(wanted(), Some(version("99.0.0")));
        updates.offer(Version::own());
        assert_eq!(wanted(), None);
    }

    #[tokio::test]
    async fn only_a_gateway_looks_for_what_is_new() {
        let updates = released();
        assert_eq!(updates.look_now().await, Ok(None));
        updates.want(version("99.0.0"));
        assert_eq!(updates.look_now().await, Ok(Some(version("99.0.0"))));
    }

    fn sent(program: &Path, version: &str) -> Build {
        Build {
            file: file_name(),
            version: version.into(),
            sum: sum_of(program).unwrap(),
            size: program.metadata().unwrap().len(),
            proof: None,
        }
    }

    fn new_home() -> meh_testing::Within<Home> {
        meh_testing::Folder::new().holds(Home)
    }

    #[tokio::test]
    async fn a_build_that_was_sent_is_kept_once_it_starts() {
        let (home, updates) = (new_home(), Updates::default());
        let program = home.0.join("new");
        std::fs::write(&program, "#!/bin/sh\necho mehd 99.0.0-dev.7+abc\n").unwrap();
        let build = sent(&program, "99.0.0-dev.7+abc");
        let bytes = std::fs::read(&program).unwrap();
        assert!(updates.take_build(&home, build.clone()).is_err());
        assert!(updates.take_part(0, &bytes).await.is_err());

        updates.running.send_replace(Some(Running {
            file: file_name(),
            sum: "own".into(),
            takes_any: true,
            unpacks: true,
        }));
        updates.want(version("99.0.0"));
        assert_eq!(updates.version(), None, "it has no keys to check one with");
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
        let waiting = std::fs::read(wanted.sent.unwrap().path()).unwrap();
        assert_eq!(waiting, bytes, "the good one is still there");
        assert_eq!(updates.version(), Some(version("99.0.0-dev.7")));
    }

    #[tokio::test]
    async fn one_build_never_ends_up_in_anothers_file() {
        let (home, updates) = (new_home(), Updates::default());
        updates.running.send_replace(Some(Running {
            file: file_name(),
            sum: "own".into(),
            takes_any: true,
            unpacks: true,
        }));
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
        let path = wanted.sent.as_ref().unwrap().path().to_owned();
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
    fn a_release_takes_nothing_without_proof() {
        let (home, updates) = (new_home(), released());
        updates.running.send_replace(Some(Running {
            file: file_name(),
            sum: "own".into(),
            takes_any: false,
            unpacks: true,
        }));
        let program = home.0.join("new");
        std::fs::write(&program, "new").unwrap();
        let said = updates.take_build(&home, sent(&program, "99.0.0"));
        assert!(said.unwrap_err().contains("signed"));
    }

    struct Signer(EcdsaKeyPair);

    impl Signer {
        fn new() -> Self {
            let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
            let pair = EcdsaKeyPair::generate_pkcs8(kind, &SystemRandom::new()).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(kind, pair.as_ref()).unwrap())
        }

        fn sign(&self, text: &str) -> Vec<u8> {
            let signature = self.0.sign(&SystemRandom::new(), text.as_bytes());
            signature.unwrap().as_ref().to_vec()
        }

        fn notice(&self, at: u64, version: &str) -> String {
            let said = format!("meh notice {at}\nversion {version}\n");
            format!("{said}signed {}\n", STANDARD.encode(self.sign(&said)))
        }
    }

    #[tokio::test]
    async fn a_release_takes_the_one_thats_on_offer_from_anyone() {
        let (home, ours, other) = (new_home(), Signer::new(), Signer::new());
        let keys: &str = STANDARD.encode(ours.0.public_key().as_ref()).leak();
        let updates = Updates::checked_with(keys, &home);
        updates.running.send_replace(Some(Running {
            file: file_name(),
            sum: "own".into(),
            takes_any: false,
            unpacks: true,
        }));
        let program = home.0.join("new");
        std::fs::write(&program, "#!/bin/sh\necho mehd 99.0.0\n").unwrap();
        let bytes = std::fs::read(&program).unwrap();
        let build = sent(&program, "99.0.0");
        let release = format!("mehd 99.0.0\n{}  {}\n", build.sum, build.file);
        let proven = |signer: &Signer, notice: String| Build {
            proof: Some(Proof {
                release: release.clone(),
                signature: Bytes(signer.sign(&release)),
                notice,
            }),
            ..build.clone()
        };

        updates.decides.send_replace(true);
        let forged = proven(&other, ours.notice(1, "99.0.0"));
        assert!(updates.take_build(&home, forged).is_err());
        let unheard = proven(&ours, other.notice(1, "99.0.0"));
        assert!(updates.take_build(&home, unheard).is_err());
        let good = proven(&ours, ours.notice(1, "99.0.0"));
        updates.take_build(&home, good.clone()).unwrap();
        assert_eq!(updates.take_part(0, &bytes).await, Ok(true));
        assert!(updates.wanted.borrow().as_ref().unwrap().sent.is_some());

        let withdrawn = proven(&ours, ours.notice(2, "98.0.0"));
        assert!(updates.take_build(&home, withdrawn).is_err());
        assert_eq!(updates.version(), Some(version("98.0.0")));
        let replayed = updates.take_build(&home, good).unwrap_err();
        assert!(replayed.contains("98.0.0 is on offer"), "{replayed}");

        let worker = Updates::checked_with(keys, &home);
        worker
            .running
            .send_replace(updates.running.borrow().clone());
        let again = proven(&ours, ours.notice(3, "99.0.0"));
        worker.take_build(&home, again.clone()).unwrap();
        assert_eq!(worker.take_part(0, &bytes).await, Ok(true));
        worker.take_notice(&ours.notice(4, "99.1.0")).unwrap();
        assert_eq!(worker.version(), Some(version("99.0.0")), "it still works");
        worker.take_notice(&ours.notice(5, "98.0.0")).unwrap();
        assert_eq!(worker.version(), None, "it was waiting to start");
        worker.take_notice(&ours.notice(6, "99.0.0")).unwrap();
        let again = proven(&ours, ours.notice(7, "99.0.0"));
        worker.take_build(&home, again).unwrap();
        worker.take_notice(&ours.notice(8, "98.0.0")).unwrap();
        let said = worker.take_part(0, &bytes).await.unwrap_err();
        assert!(said.contains("withdrawn"), "{said}");
    }

    #[test]
    fn a_program_is_replaced_whole() {
        let folder = meh_testing::Folder::new();
        let (new, own) = (folder.join("mehd-9.9.9"), folder.join("mehd"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&own, "old").unwrap();
        assert!(can_replace(&own));
        trial::replace(&new, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    }

    #[test]
    fn a_rollback_is_known_as_one_and_an_older_app_still_reads_about_it() {
        let failed = |file| serde_json::from_value::<trial::Failed>(file).unwrap();
        let told = Failed::told(failed(serde_json::json!({
            "version": "0.4.4", "why": "it stopped 3 times", "did": "stopped 3 times", "at_ms": 7,
        })));
        assert_eq!(told.rolled_back.as_deref(), Some("stopped 3 times"));
        assert_eq!(told.failed_at(), Some(7));
        let sentence = "It went back, because it stopped 3 times";
        assert_eq!(told.problem.as_deref(), Some(sentence));

        let by_an_older_mehd = Failed::told(failed(serde_json::json!({
            "version": "0.4.4", "why": "it stopped 3 times", "at_ms": 7,
        })));
        assert_eq!(by_an_older_mehd.rolled_back, None);
        assert_eq!(by_an_older_mehd.failed_at(), Some(7));
        assert_eq!(by_an_older_mehd.problem.as_deref(), Some(sentence));

        let by_one_that_leaves_the_sentence_out = Failed::told(failed(serde_json::json!({
            "version": "0.4.4", "did": "stopped 3 times", "at_ms": 7,
        })));
        assert!(by_one_that_leaves_the_sentence_out.rolled_back.is_some());
    }

    #[test]
    fn a_full_disk_is_the_devices_trouble_and_a_bad_version_isnt() {
        let full = || io::Error::from(io::ErrorKind::StorageFull);
        let while_downloading = ReleaseError::Fetch(FetchError::Io(full()));
        for error in [UpdateError::Io(full()), while_downloading.into()] {
            let why = error.is_this_devices();
            assert_eq!(why.as_deref(), Some("the disk is full"));
        }
        let broken = UpdateError::Broken(Broken::Silent);
        assert_eq!(broken.is_this_devices(), None);
    }

    #[test]
    fn an_update_that_couldnt_be_installed_says_when() {
        let before = now_ms();
        let told = not_installed(&UpdateError::Broken(Broken::Silent));
        assert!(told.failed_ms.is_some_and(|at| at >= before));
        assert_eq!(told.rolled_back, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_version_has_to_reach_its_gateway_and_keep_running() {
        let home = meh_testing::Folder::new().holds(Home);
        let own = home.0.join("mehd");
        std::fs::write(&own, "old").unwrap();
        trial::begin(&home, &own, Version::own(), None).unwrap();
        let trial = Trial::resume(&home);
        let updates = Updates::default();
        let began = Instant::now();
        let why = updates.prove(trial.as_ref(), &home).await;
        assert_eq!(why, "couldn't reach the gateway");
        assert_eq!(began.elapsed(), trial::REACHES_WITHIN);

        updates.reached_gateway();
        let almost = trial::STAYS_UP - Duration::from_secs(1);
        let on_trial = tokio::time::timeout(almost, updates.prove(trial.as_ref(), &home));
        assert!(on_trial.await.is_err());
        assert!(!*updates.proven.borrow(), "reaching it isn't enough");
        assert!(Trial::resume(&home).is_some());

        let goes_on = tokio::time::timeout(
            trial::STAYS_UP + Duration::from_secs(1),
            updates.prove(trial.as_ref(), &home),
        );
        assert!(goes_on.await.is_err(), "it works, so nothing ends it");
        assert!(*updates.proven.borrow());
        assert_eq!(Trial::resume(&home), None);

        let updates = Updates::default();
        let no_trial = tokio::time::timeout(Duration::ZERO, updates.prove(None, &home));
        assert!(no_trial.await.is_err());
        assert!(*updates.proven.borrow(), "nothing is on trial");
    }
}
