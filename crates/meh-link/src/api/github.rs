use super::{
    Hidden,
    endpoint::{BeforeV2, endpoint},
};
use meh_proto::{
    known::Known,
    pr::{NotAPr, PrDetail, PrId},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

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

fn told(path: &str, body: serde_json::Value) -> Option<BeforeV2> {
    Some(BeforeV2 {
        path: path.to_owned(),
        body: Some(body),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartGitHubSignIn {
    pub redirect: String,
}

endpoint!(StartGitHubSignIn: POST "/v2/github/sign-in" (), Admin => GitHubSignInStarted {
    fn before_v2(&self) -> Option<BeforeV2> {
        told("/v1/github", json!(self))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubSignInStarted {
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishGitHubSignIn {
    pub back: Hidden,
}

endpoint!(FinishGitHubSignIn: POST "/v2/github/sign-in/finish" (), Admin => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        told("/v1/github/finish", json!(self))
    }
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignOutOfGitHub {}

endpoint!(SignOutOfGitHub: POST "/v2/github/sign-out" (), Admin => SignedOutOfGitHub {
    fn before_v2(&self) -> Option<BeforeV2> {
        told("/v1/github/leave", json!(self))
    }
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<Said>")]
pub struct SignedOutOfGitHub {
    pub may_still_be_live: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Said {
    may_still_be_live: bool,
}

impl From<Option<Said>> for SignedOutOfGitHub {
    fn from(said: Option<Said>) -> Self {
        let Said { may_still_be_live } = said.unwrap_or_default();
        Self { may_still_be_live }
    }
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
    GetRepositories: GET "/v2/github/repositories" (), Admin => Known<Vec<GitHubRepository>> {
        fn before_v2(&self) -> Option<BeforeV2> {
            let path = format!("/v1/repositories?at_most={}", self.at_most);
            Some(BeforeV2::read_at(&path))
        }
    }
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
        Self {
            owner: pr.owner().to_owned(),
            repository: pr.repository().to_owned(),
            number: pr.number(),
            at_most: A_MINUTE,
        }
    }

    pub fn id(&self) -> Result<PrId, NotAPr> {
        PrId::new(&format!("{}/{}", self.owner, self.repository), self.number)
    }
}

endpoint!(
    GetPullRequest:
        GET "/v2/pulls/{owner}/{repository}/{number}" (owner, repository, number),
        Admin => Known<PrDetail> {
            fn before_v2(&self) -> Option<BeforeV2> {
                let id = self.id().ok()?;
                let (owner, repository, number) = (id.owner(), id.repository(), id.number());
                let at_most = self.at_most;
                let path = format!("/v1/pulls/{owner}/{repository}/{number}?at_most={at_most}");
                Some(BeforeV2::read_at(&path))
            }
        }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::endpoint::{self, Endpoint};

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
        let before = asked.before_v2().unwrap();
        assert_eq!(before.path, "/v1/pulls/acme/api/482?at_most=0");
        let odd = GetPullRequest {
            owner: "..".into(),
            ..asked
        };
        assert!(odd.id().is_err() && odd.before_v2().is_none());
    }

    #[test]
    fn an_older_gateway_that_says_nothing_signed_you_out() {
        let out = |said: serde_json::Value| {
            let read: SignedOutOfGitHub = serde_json::from_value(said).unwrap();
            read.may_still_be_live
        };
        assert!(!out(json!(null)) && !out(json!({})));
        assert!(out(json!({"may_still_be_live": true})));
        let live = SignedOutOfGitHub {
            may_still_be_live: true,
        };
        assert_eq!(json!(live), json!({"may_still_be_live": true}));
    }

    #[test]
    fn where_github_sent_you_back_to_is_told_but_never_shown() {
        let asked = FinishGitHubSignIn {
            back: Hidden("http://127.0.0.1/?code=c0de".into()),
        };
        assert!(!format!("{asked:?}").contains("c0de"));
        let BeforeV2 { path, body } = asked.before_v2().unwrap();
        assert_eq!(path, "/v1/github/finish");
        assert_eq!(body, Some(json!({"back": "http://127.0.0.1/?code=c0de"})));
    }
}
