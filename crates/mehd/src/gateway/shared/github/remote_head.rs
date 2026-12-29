use super::{GitHub, clones::Remote, identity::LookError, unreachable};
use crate::{gateway::shared::error::Error, timed_command::answer_within};
use meh_daemon_common::{
    git_command::is_full_id,
    git_credentials::{Credential, CredentialSource, Denied, first_with_access},
};
use meh_proto::remote::github_repository;
use reqwest::header::{AUTHORIZATION, LOCATION, USER_AGENT};
use std::{path::Path, time::Duration};
use url::Url;

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const MOST_REDIRECTS: usize = 3;
const AS_GIT: &str = "git/2.43";
const SERVES_REFS: &str = "/info/refs";
const NO_ACCESS: [&str; 5] = [
    "could not read Username",
    "could not read Password",
    "Authentication failed",
    "not found",
    "returned error: 403",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteHead {
    pub name: String,
    pub commit: String,
    pub source: CredentialSource,
}

enum Followed {
    To(String, String),
    StoppedAt(String),
}

enum Said {
    Commit(String),
    Moved,
}

type Attempt<T> = std::result::Result<T, Denied<Error>>;

fn failed(why: Error) -> Denied<Error> {
    Denied::Failed(why)
}

fn why_it_failed(said: &str) -> Attempt<Said> {
    match () {
        () if said.contains("returned error: 30") => Ok(Said::Moved),
        () if said.contains("returned error: 429") => Err(Denied::Throttled(unreachable(()))),
        () if NO_ACCESS.iter().any(|why| said.contains(why)) => Err(Denied::NoAccess),
        () => Err(failed(unreachable(()))),
    }
}

fn head_in(listed: &str) -> Option<&str> {
    let mut lines = listed.lines();
    let commit = lines.find_map(|line| line.strip_suffix("\tHEAD"))?;
    is_full_id(commit).then_some(commit)
}

fn name_in(location: &str, site: &str) -> Option<String> {
    let path = location.strip_prefix(site).unwrap_or(location);
    let (name, _) = path.strip_prefix('/')?.split_once(SERVES_REFS)?;
    github_repository(&format!("https://github.com/{name}"))
}

impl GitHub {
    pub(super) async fn credential(
        &self,
        source: CredentialSource,
        name: &str,
        retries_now: bool,
    ) -> Option<Option<Credential>> {
        match source {
            CredentialSource::Anonymous => Some(None),
            CredentialSource::CredentialHelper => {
                let url = format!("{}/{name}.git", self.site()).parse().ok()?;
                let helper = self.0.credential_helper.get()?;
                helper.credential(&url, retries_now).await.map(Some)
            }
            CredentialSource::SignIn => {
                let token = self.token().ok()?;
                Some(Some(Credential::new("x-access-token", &token.0)))
            }
        }
    }

    async fn ls_remote(&self, name: &str, credential: Option<Credential>) -> Attempt<Said> {
        let mut git = Remote::of(self, name, credential).command(Path::new("/"));
        git.args(["ls-remote", "origin", "HEAD"]);
        let span = meh_telemetry::process("git", "ls-remote");
        let answer = answer_within(ANSWERS_WITHIN, git).await;
        let answer = answer.ok_or_else(|| failed(unreachable(())))?;
        let answer = answer.map_err(|_| {
            let why = "git can't be run on the gateway's computer";
            failed(Error::Refused(why.into()))
        })?;
        meh_telemetry::answered(&span, answer.status.code());
        if !answer.status.success() {
            return why_it_failed(&String::from_utf8_lossy(&answer.stderr));
        }
        let listed = String::from_utf8_lossy(&answer.stdout);
        let commit = head_in(&listed).ok_or_else(|| {
            let why = format!("{name} has no commits on its default branch");
            failed(Error::Refused(why))
        })?;
        Ok(Said::Commit(commit.to_owned()))
    }

    async fn moved_to(&self, name: &str, credential: Option<Credential>) -> Attempt<String> {
        let site = Url::parse(self.site()).map_err(|why| failed(unreachable(why)))?;
        let header = credential.map(|its| (AUTHORIZATION, its.authorization()));
        let sender = self.git_sender();
        let keyed = sender.with(&site, header);
        let keyed = keyed.map_err(|why| failed(unreachable(why)))?;
        let at = format!(
            "{}/{name}.git{SERVES_REFS}?service=git-upload-pack",
            self.site()
        );
        let ask = sender.client().get(at).header(USER_AGENT, AS_GIT);
        let ask = ask.timeout(ANSWERS_WITHIN);
        let reply = keyed.sends(ask).await;
        let reply = reply.map_err(|why| failed(unreachable(why)))?;
        let to = reply.headers().get(LOCATION);
        let to = to.and_then(|to| name_in(to.to_str().ok()?, self.site()));
        to.ok_or_else(|| failed(unreachable(())))
    }

    async fn head_as(
        &self,
        name: &str,
        source: CredentialSource,
        (follows_with_sign_in, retries_now): (bool, bool),
    ) -> Attempt<Followed> {
        let follows = follows_with_sign_in || source == CredentialSource::Anonymous;
        let mut name = name.to_owned();
        for _ in 0..=MOST_REDIRECTS {
            let credential = self.credential(source, &name, retries_now).await;
            let credential = credential.ok_or(Denied::NoAccess)?;
            match self.ls_remote(&name, credential.clone()).await? {
                Said::Commit(commit) => return Ok(Followed::To(name, commit)),
                Said::Moved => name = self.moved_to(&name, credential).await?,
            }
            if !follows {
                return Ok(Followed::StoppedAt(name));
            }
        }
        Err(failed(unreachable(())))
    }

    fn no_access(&self, name: &str) -> Error {
        let git = format!("git on the gateway's computer can't read {name}");
        Error::NotFound(match self.is_signed_in() {
            true => format!("{git}, and neither can your GitHub account"),
            false => format!("{git}. If it's private, signing in to GitHub in meh can fix that"),
        })
    }

    pub(super) async fn remote_head(
        &self,
        name: &str,
        allowed: &[CredentialSource],
        remembered: Option<CredentialSource>,
        (follows_with_sign_in, retries_now): (bool, bool),
    ) -> Result<RemoteHead, LookError> {
        let how = (follows_with_sign_in, retries_now);
        let attempt = |source| self.head_as(name, source, how);
        match first_with_access(allowed, remembered, attempt).await {
            Ok((_, Followed::StoppedAt(to))) => Err(LookError::Moved(to)),
            Ok((source, Followed::To(name, commit))) => Ok(RemoteHead {
                name,
                commit,
                source,
            }),
            Err(Denied::NoAccess) => Err(self.no_access(name).into()),
            Err(Denied::Throttled(why) | Denied::Failed(why)) => Err(why.into()),
        }
    }
}
