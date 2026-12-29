#[cfg(test)]
mod tests;

use crate::git_command::{self, GitError, fed, without_display, without_prompts};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    path::Path,
    pin::Pin,
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const RETRIED_AFTER: Duration = Duration::from_secs(60 * 60);
const RETRIED_AFTER_HANGING: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialSource {
    Anonymous,
    CredentialHelper,
    SignIn,
}

impl CredentialSource {
    pub const ALL: &[Self] = &[Self::Anonymous, Self::CredentialHelper, Self::SignIn];
}

#[derive(Debug, PartialEq)]
pub enum Denied<E> {
    NoAccess,
    Throttled(E),
    Failed(E),
}

pub async fn first_with_access<T, E, F: Future<Output = Result<T, Denied<E>>>>(
    allowed: &[CredentialSource],
    remembered: Option<CredentialSource>,
    mut attempt: impl FnMut(CredentialSource) -> F,
) -> Result<(CredentialSource, T), Denied<E>> {
    let remembered = remembered.filter(|source| allowed.contains(source));
    let others = allowed.iter().copied();
    let others = others.filter(|source| Some(*source) != remembered);
    let mut throttled = None;
    for source in remembered.into_iter().chain(others) {
        match attempt(source).await {
            Ok(done) => return Ok((source, done)),
            Err(Denied::NoAccess) => {}
            Err(Denied::Throttled(why)) if Some(source) != remembered => throttled = Some(why),
            Err(why) => return Err(why),
        }
    }
    Err(throttled.map_or(Denied::NoAccess, Denied::Throttled))
}

#[derive(Clone, PartialEq, Eq)]
pub struct Credential(String);

impl Credential {
    pub fn new(username: &str, password: &str) -> Self {
        Self(STANDARD.encode(format!("{username}:{password}")))
    }

    pub fn authorization(&self) -> String {
        format!("Basic {}", self.0)
    }

    fn parse(answer: &[u8]) -> Option<Self> {
        let answer = str::from_utf8(answer).ok()?;
        let value = |name: &str| {
            let mut lines = answer.lines();
            lines.find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        };
        let password = value("password").filter(|its| !its.is_empty())?;
        Some(Self::new(value("username")?, password))
    }
}

pub type Variable = (String, String);
pub type SearchPath = Pin<Box<dyn Future<Output = Option<Variable>> + Send>>;

#[derive(Clone)]
pub struct CredentialHelper {
    search_path: Arc<dyn Fn() -> SearchPath + Send + Sync>,
    environment: Vec<Variable>,
    limit: Duration,
    rests_until: Arc<Mutex<BTreeMap<String, Instant>>>,
}

impl CredentialHelper {
    pub fn new(search_path: impl Fn() -> SearchPath + Send + Sync + 'static) -> Self {
        Self {
            search_path: Arc::new(search_path),
            environment: vec![],
            limit: ANSWERS_WITHIN,
            rests_until: Arc::default(),
        }
    }

    fn command(&self, search_path: Option<Variable>) -> Command {
        let mut git = without_display(without_prompts(git_command::command()));
        git.envs(search_path).envs(self.environment.iter().cloned());
        git
    }

    fn rests(&self, site: &str, url: &Url) -> bool {
        let rests_until = self.rests_until.lock().unwrap();
        let mut both = [site, url.as_str()].into_iter();
        both.any(|its| {
            let until = rests_until.get(its);
            until.is_some_and(|until| *until > Instant::now())
        })
    }

    pub async fn credential(&self, url: &Url, retries_now: bool) -> Option<Credential> {
        let host = url.host_str()?;
        let host = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let site = format!("{}://{host}", url.scheme());
        if self.rests(&site, url) && !retries_now {
            return None;
        }
        let path = url.path().trim_start_matches('/');
        let asked = format!("protocol={}\nhost={host}\npath={path}\n\n", url.scheme());
        let git = self.command((self.search_path)().await);
        let limit = self.limit;
        let answer = meh_telemetry::blocking(move || {
            fed(
                limit,
                git,
                Path::new("/"),
                asked.as_bytes(),
                ["credential", "fill"],
            )
        });
        let answer = answer.await.ok()?;
        let hung =
            matches!(&answer, Err(GitError::Spawn(why)) if why.kind() == ErrorKind::TimedOut);
        let credential = answer.ok().and_then(|answer| Credential::parse(&answer));
        let mut rests_until = self.rests_until.lock().unwrap();
        match (&credential, hung) {
            (Some(_), _) => {
                rests_until.remove(&site);
                rests_until.remove(url.as_str());
            }
            (None, true) => {
                tracing::warn!(site, "git's credential helper didn't answer");
                rests_until.insert(site, Instant::now() + RETRIED_AFTER_HANGING);
            }
            (None, false) => {
                rests_until.insert(url.to_string(), Instant::now() + RETRIED_AFTER);
            }
        }
        credential
    }

    #[cfg(any(test, feature = "test"))]
    pub fn with_config(config: &Path, limit: Duration) -> Self {
        let variable = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        Self {
            environment: vec![
                variable("GIT_CONFIG_GLOBAL", config.to_str().unwrap()),
                variable("GIT_CONFIG_NOSYSTEM", "1"),
            ],
            limit,
            ..Self::new(|| Box::pin(async { None }))
        }
    }
}
