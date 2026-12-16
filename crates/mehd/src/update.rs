use crate::{
    desk::{Desk, Home},
    now_ms,
    trial::{self, Trial},
};
use meh_link::{
    api::NewVersion,
    notice::{Notice, Notices},
    release::{Feed, KEYS, LOOK, ReleaseError, Version},
};
use std::{
    io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

const QUIET: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("the new version doesn't start: {0}")]
    Broken(String),
    #[error(transparent)]
    Io(#[from] io::Error),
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

#[derive(Clone)]
pub struct Updates {
    wanted: watch::Sender<Option<Version>>,
    now: watch::Sender<bool>,
    reached: watch::Sender<bool>,
    proven: watch::Sender<bool>,
    decides: watch::Sender<bool>,
    notice: watch::Sender<Option<Notice>>,
    notices: Option<Notices>,
    feed: Feed,
}

pub struct Ready {
    pub program: PathBuf,
    pub version: Version,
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
        updates
    }

    fn heed(&self, notice: Notice) {
        notice.apply_to_reports();
        self.notice.send_if_modified(|now| {
            let is_new = now.as_ref() != Some(&notice);
            *now = Some(notice);
            is_new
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
            let is_new = *wanted != offered;
            *wanted = offered;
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

    pub fn want(&self, version: Version) {
        self.wanted.send_if_modified(|wanted| {
            let newer = version > wanted.unwrap_or(Version::own());
            if newer {
                *wanted = Some(version);
            }
            newer
        });
    }

    pub fn now(&self) -> Result<(), String> {
        if self.wanted.borrow().is_none() {
            return Err("There's no newer version to start".to_owned());
        }
        if !*self.proven.borrow() {
            let own = Version::own();
            return Err(format!(
                "It just updated to {own}, and is making sure that works. Try again in a few minutes"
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
        Ok(*self.wanted.borrow())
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

    pub async fn ready(&self, home: &Home, desk: &Desk) -> Ready {
        let Some(keys) = KEYS else {
            return std::future::pending().await;
        };
        self.proven().await;
        let mut wanted = self.wanted.subscribe();
        let mut since: Option<(Instant, u64)> = None;
        loop {
            let Some(version) = *wanted.borrow_and_update() else {
                since = None;
                self.now.send_replace(false);
                desk.set_info(|info| info.update = None);
                if wanted.changed().await.is_err() {
                    return std::future::pending().await;
                }
                continue;
            };
            let say = |by_ms, problem| {
                let version = version.to_string();
                let update = NewVersion {
                    version,
                    by_ms,
                    problem,
                };
                desk.set_info(|info| info.update = Some(update));
            };
            if !*self.now.borrow() {
                if let Some(failed) = trial::failed(home, version) {
                    say(None, Some(format!("It went back, because {}", failed.why)));
                    self.asked_within(LOOK / 6, &mut wanted).await;
                    continue;
                }
                if desk.state().no_updates {
                    say(None, None);
                    self.asked_within(QUIET, &mut wanted).await;
                    continue;
                }
            }
            match self.get(version, keys, home).await {
                Ok(program) => {
                    let day = || {
                        (
                            Instant::now() + PATIENCE,
                            now_ms() + PATIENCE.as_millis() as u64,
                        )
                    };
                    let (end, by_ms) = *since.get_or_insert_with(day);
                    say(Some(by_ms), None);
                    tracing::info!("{version} is ready, and starts once nothing is running");
                    tokio::select! {
                        () = self.quiet(desk, end) => return Ready { program, version },
                        _ = wanted.changed() => {}
                    }
                }
                Err(error) => {
                    tracing::error!("exception.message" = %error, %version, "couldn't update");
                    say(None, Some(format!("Couldn't get it: {error}")));
                    self.now.send_replace(false);
                    self.asked_within(LOOK, &mut wanted).await;
                }
            }
        }
    }

    async fn asked_within(&self, time: Duration, wanted: &mut watch::Receiver<Option<Version>>) {
        let mut now = self.now.subscribe();
        tokio::select! {
            _ = now.wait_for(|now| *now) => {}
            _ = wanted.changed() => {}
            () = tokio::time::sleep(time) => {}
        }
    }

    async fn quiet(&self, desk: &Desk, end: Instant) {
        let mut now = self.now.subscribe();
        while Instant::now() < end && !*now.borrow() {
            if desk.worker().hold_turns() {
                return;
            }
            let asked = now.wait_for(|now| *now);
            let _ = tokio::time::timeout(QUIET, asked).await;
        }
    }

    async fn get(&self, version: Version, keys: &str, home: &Home) -> Result<PathBuf, UpdateError> {
        let folder = home.0.join("updates");
        tokio::fs::create_dir_all(&folder).await?;
        let program = folder.join(format!("mehd-{version}"));
        self.feed.get(version, &file_name(), keys, &program).await?;
        tokio::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).await?;
        let output = tokio::process::Command::new(&program)
            .arg("--version")
            .output()
            .await?;
        let said = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || !says_it_is(&said, version) {
            return Err(UpdateError::Broken(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        Ok(program)
    }

    pub async fn prove(&self, trial: Option<&Trial>, home: &Home) -> String {
        if let Some(trial) = trial {
            tokio::time::sleep(trial::TIME).await;
            if !*self.reached.borrow() {
                return "it couldn't reach the gateway".to_owned();
            }
            trial.pass(home);
        }
        self.proven.send_replace(true);
        std::future::pending().await
    }
}

fn says_it_is(said: &str, version: Version) -> bool {
    let last = said.split_whitespace().last();
    last.and_then(|last| last.parse().ok()) == Some(version)
}

pub fn become_new(ready: &Ready, home: &Home, own: &Path) -> io::Error {
    let replaced = trial::begin(home, own, ready.version)
        .and_then(|()| trial::replace(&ready.program, own))
        .and_then(|()| std::fs::remove_file(&ready.program));
    if let Err(error) = replaced {
        return io::Error::new(
            error.kind(),
            format!("couldn't replace {}: {error}", own.display()),
        );
    }
    start_over(own)
}

pub fn go_back(trial: &Trial, home: &Home, own: &Path, why: &str) -> io::Error {
    tracing::error!("exception.message" = why, "the new version doesn't work");
    if let Err(error) = trial.give_up(home, own, why) {
        return error;
    }
    start_over(own)
}

pub fn start_over(own: &Path) -> io::Error {
    std::process::Command::new(own).exec()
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

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn it_never_wants_an_older_version() {
        let updates = Updates::default();
        updates.want(version("0.0.1"));
        updates.want(Version::own());
        assert_eq!(*updates.wanted.borrow(), None);
        assert!(updates.now().is_err(), "there's nothing to update to");
        updates.want(version("99.1.0"));
        updates.want(version("99.0.0"));
        assert_eq!(*updates.wanted.borrow(), Some(version("99.1.0")));
        assert!(updates.now().is_err(), "this one isn't proven yet");
        updates.proven.send_replace(true);
        assert_eq!(updates.now(), Ok(()));
    }

    #[test]
    fn a_withdrawn_version_isnt_wanted_any_more() {
        let updates = Updates::default();
        let wanted = || *updates.wanted.borrow();
        updates.offer(version("99.1.0"));
        assert_eq!(wanted(), Some(version("99.1.0")));
        updates.offer(version("99.0.0"));
        assert_eq!(wanted(), Some(version("99.0.0")));
        updates.offer(Version::own());
        assert_eq!(wanted(), None);
    }

    #[tokio::test]
    async fn only_a_gateway_looks_for_what_is_new() {
        let updates = Updates::default();
        assert_eq!(updates.look_now().await, Ok(None));
        updates.want(version("99.0.0"));
        assert_eq!(updates.look_now().await, Ok(Some(version("99.0.0"))));
    }

    #[test]
    fn a_program_is_replaced_whole() {
        let folder = std::env::temp_dir().join(format!("meh-replace-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (new, own) = (folder.join("mehd-9.9.9"), folder.join("mehd"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&own, "old").unwrap();
        assert!(can_replace(&own));
        trial::replace(&new, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_version_has_to_reach_its_gateway_and_keep_running() {
        let home =
            Home(std::env::temp_dir().join(format!("meh-prove-{:x}", rand::random::<u64>())));
        std::fs::create_dir_all(&home.0).unwrap();
        let own = home.0.join("mehd");
        std::fs::write(&own, "old").unwrap();
        trial::begin(&home, &own, Version::own()).unwrap();
        let trial = Trial::resume(&home);
        let updates = Updates::default();
        let why = updates.prove(trial.as_ref(), &home).await;
        assert_eq!(why, "it couldn't reach the gateway");

        updates.reached_gateway();
        let almost = trial::TIME - Duration::from_secs(1);
        let on_trial = tokio::time::timeout(almost, updates.prove(trial.as_ref(), &home));
        assert!(on_trial.await.is_err());
        assert!(!*updates.proven.borrow(), "reaching it isn't enough");
        assert!(Trial::resume(&home).is_some());

        let goes_on = tokio::time::timeout(trial::TIME * 2, updates.prove(trial.as_ref(), &home));
        assert!(goes_on.await.is_err(), "it works, so nothing ends it");
        assert!(*updates.proven.borrow());
        assert_eq!(Trial::resume(&home), None);

        let updates = Updates::default();
        let no_trial = tokio::time::timeout(Duration::ZERO, updates.prove(None, &home));
        assert!(no_trial.await.is_err());
        assert!(*updates.proven.borrow(), "nothing is on trial");
        std::fs::remove_dir_all(home.0).unwrap();
    }
}
