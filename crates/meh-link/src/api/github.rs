use super::{Hidden, endpoint::endpoint};
use meh_proto::{
    known::Known,
    pr::{NotAPr, PrDetail, PrId},
};
use serde::{Deserialize, Serialize};

const A_MINUTE: u64 = 60;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitHub {
    pub who: Option<String>,
    pub is_over: bool,
    pub cannot_sign_in: bool,
}

impl GitHub {
    pub fn is_signed_in(&self) -> bool {
        self.who.is_some() && !self.is_over
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubRepository {
    pub name: String,
    pub remote: String,
    #[serde(default)]
    pub pushed_ms: u64,
}

fn a_minute() -> u64 {
    A_MINUTE
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartGitHubSignIn {
    pub redirect: String,
}

endpoint!(StartGitHubSignIn: POST "/v2/github/sign-in" (), Admin => GitHubSignInStarted);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubSignInStarted {
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishGitHubSignIn {
    pub back: Hidden,
}

endpoint!(FinishGitHubSignIn: POST "/v2/github/sign-in/finish" (), Admin => ());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignOutOfGitHub {}

endpoint!(SignOutOfGitHub: POST "/v2/github/sign-out" (), Admin => SignedOutOfGitHub);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedOutOfGitHub {
    #[serde(default)]
    pub may_still_be_live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetRepositories {
    #[serde(default = "a_minute")]
    pub at_most: u64,
}

impl Default for GetRepositories {
    fn default() -> Self {
        Self { at_most: A_MINUTE }
    }
}

endpoint!(
    GetRepositories: GET "/v2/github/repositories" (), Admin => Known<Vec<GitHubRepository>>
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetPullRequest {
    pub owner: String,
    pub repository: String,
    pub number: u64,
    #[serde(default = "a_minute")]
    pub at_most: u64,
}

impl GetPullRequest {
    pub fn of(pr: &PrId) -> Self {
        let its = pr.repository().to_string();
        let (owner, repository) = its.rsplit_once('/').unwrap_or_default();
        Self {
            owner: owner.to_owned(),
            repository: repository.to_owned(),
            number: pr.number(),
            at_most: A_MINUTE,
        }
    }

    pub fn id(&self) -> Result<PrId, NotAPr> {
        let is_one_part = |part: &str| !part.contains('/');
        let are_parts = is_one_part(&self.owner) && is_one_part(&self.repository);
        let its = are_parts.then(|| format!("{}/{}", self.owner, self.repository));
        PrId::new(&its.ok_or(NotAPr)?, self.number)
    }
}

endpoint!(
    GetPullRequest:
        GET "/v2/pulls/{owner}/{repository}/{number}" (owner, repository, number),
        Admin => Known<PrDetail> {
        }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::endpoint;

    #[test]
    fn a_pull_request_is_in_the_path_and_how_old_it_may_be_in_the_query() {
        let id = PrId::new("Acme/api", 482).unwrap();
        let asked = GetPullRequest {
            at_most: 0,
            ..GetPullRequest::of(&id)
        };
        let path = endpoint::write(&asked).unwrap().path;
        assert_eq!(path, "/v2/pulls/acme/api/482?at_most=0");
        let in_path = [("owner", "acme"), ("repository", "api"), ("number", "482")];
        let in_path = in_path.map(|(name, text)| (name.to_owned(), text.to_owned()));
        let read: GetPullRequest = endpoint::read(&in_path, "at_most=0", b"").unwrap();
        assert_eq!((read.id().unwrap(), read.at_most), (id.clone(), 0));
        let read: GetPullRequest = endpoint::read(&in_path, "", b"").unwrap();
        assert_eq!(read, GetPullRequest::of(&id));
        let odd = GetPullRequest {
            owner: "..".into(),
            ..asked
        };
        assert!(odd.id().is_err());
        let elsewhere = PrId::new("git.acme.dev/Group/team/api", 7).unwrap();
        let asked = GetPullRequest::of(&elsewhere);
        assert!(asked.id().is_err(), "this one only knows GitHub");
        let odd = GetPullRequest {
            owner: "github.com/acme".into(),
            ..GetPullRequest::of(&id)
        };
        assert!(odd.id().is_err());
    }

    #[test]
    fn where_github_sent_you_back_to_is_told_but_never_shown() {
        let asked = FinishGitHubSignIn {
            back: Hidden("http://127.0.0.1/?code=the-code".into()),
        };
        assert!(!format!("{asked:?}").contains("the-code"));
    }
}
