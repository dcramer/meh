use super::{
    Index, SkillsThere, WantSkills, Whose,
    endpoint::{BeforeV2, Means, endpoint},
    work::{Doing, Key, Kind},
};
use crate::shared::Where;
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetThreadSkills {
    pub thread: ThreadId,
    #[serde(default)]
    pub wait: bool,
}

endpoint!(GetThreadSkills: GET "/v2/threads/{thread}/skills" (thread), Read => SkillsThere {
    fn before_v2(&self) -> Option<BeforeV2> {
        let of = Whose::Thread { thread: self.thread };
        asked_before_v2(of, self.wait)
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProjectSkills {
    pub project: ProjectId,
    pub profile: ProfileId,
    pub on: On,
    #[serde(default)]
    pub wait: bool,
}

endpoint!(GetProjectSkills: GET "/v2/projects/{project}/skills" (project), Read => SkillsThere {
    fn before_v2(&self) -> Option<BeforeV2> {
        let of = Whose::New {
            project: self.project,
            profile: self.profile,
            on: self.on.0.clone(),
        };
        asked_before_v2(of, self.wait)
    }
});

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSkills {
    #[serde(default)]
    pub repository: Option<String>,
}

endpoint!(CheckSkills: POST "/v2/skills/check" (), Admin => () {
    const MEANS: Means = Means::Begun;

    fn before_v2(&self) -> Option<BeforeV2> {
        told("/v1/skills/check", self)
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSkills {
    pub repository: String,
    pub to: String,
}

endpoint!(UpdateSkills: POST "/v2/skills/update" (), Admin => () {
    fn before_v2(&self) -> Option<BeforeV2> {
        told("/v1/skills/update", self)
    }
});

fn asked_before_v2(of: Whose, wait: bool) -> Option<BeforeV2> {
    told("/v1/skills", &WantSkills { of, wait })
}

fn told(path: &str, body: &impl Serialize) -> Option<BeforeV2> {
    Some(BeforeV2 {
        path: path.to_owned(),
        body: serde_json::to_value(body).ok(),
    })
}

const ANYWHERE: &str = "anywhere";
const DEVICE: &str = "device:";
const TAG: &str = "tag:";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct On(pub Where);

impl From<On> for String {
    fn from(On(on): On) -> Self {
        match on {
            Where::Anywhere => ANYWHERE.to_owned(),
            Where::Tag { tag } => format!("{TAG}{tag}"),
            Where::Computer { id } => format!("{DEVICE}{id}"),
        }
    }
}

impl TryFrom<String> for On {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let odd = "on is anywhere, device: with its ID, or tag: with its name";
        if text == ANYWHERE {
            return Ok(Self(Where::Anywhere));
        }
        if let Some(tag) = text.strip_prefix(TAG).filter(|tag| !tag.is_empty()) {
            let tag = tag.to_owned();
            return Ok(Self(Where::Tag { tag }));
        }
        let id = text.strip_prefix(DEVICE).and_then(|id| id.parse().ok());
        id.map(|id| Self(Where::Computer { id })).ok_or(odd)
    }
}

impl Index {
    pub fn look_at_skills_of(&self, repository: &str) -> Doing {
        let key = Key::new(Kind::Skills, repository);
        self.work.get(&key).cloned().unwrap_or_else(|| {
            let known = self.skills.get(repository);
            known.map_or_else(Doing::default, |known| Doing {
                last_ms: Some(known.checked_ms).filter(|at| *at > 0),
                trouble: known.trouble.clone(),
                ..Doing::default()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{KnownSkills, endpoint};
    use meh_proto::id::DeviceId;
    use serde_json::json;

    #[test]
    fn where_a_thread_would_run_is_one_text() {
        let id = DeviceId::made_at(1);
        let tag = "gpu: big & fast".to_owned();
        for on in [Where::Anywhere, Where::Tag { tag }, Where::Computer { id }] {
            let text = String::from(On(on.clone()));
            assert_eq!(On::try_from(text), Ok(On(on)));
        }
        for odd in ["", "tag:", "device:", "device:x", "Anywhere", "gpu"] {
            assert!(On::try_from(odd.to_owned()).is_err(), "{odd}");
        }
    }

    #[test]
    fn what_a_new_thread_would_have_is_asked_in_the_query() {
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(2));
        let tag = "a b".to_owned();
        let asked = GetProjectSkills {
            project,
            profile,
            on: On(Where::Tag { tag }),
            wait: true,
        };
        let path = endpoint::write(&asked).unwrap().path;
        let (path, query) = path.split_once('?').unwrap();
        assert_eq!(path, format!("/v2/projects/{project}/skills"));
        let in_path = [("project".to_owned(), project.to_string())];
        let read: GetProjectSkills = endpoint::read(&in_path, query, b"").unwrap();
        assert_eq!(read, asked);
        let few = format!("profile={profile}&on=anywhere");
        let read: GetProjectSkills = endpoint::read(&in_path, &few, b"").unwrap();
        assert!(!read.wait);
    }

    #[test]
    fn a_gateway_before_v2_is_asked_as_it_knows_it() {
        let thread = ThreadId::made_at(1);
        let asked = GetThreadSkills { thread, wait: true };
        let BeforeV2 { path, body } = endpoint::Endpoint::before_v2(&asked).unwrap();
        let its = json!({"whose": "thread", "thread": thread, "wait": true});
        assert_eq!((path.as_str(), body), ("/v1/skills", Some(its)));
        let update = UpdateSkills {
            repository: "acme/skills".into(),
            to: "1".into(),
        };
        let BeforeV2 { path, body } = endpoint::Endpoint::before_v2(&update).unwrap();
        let its = json!({"repository": "acme/skills", "to": "1"});
        assert_eq!((path.as_str(), body), ("/v1/skills/update", Some(its)));
    }

    #[test]
    fn a_gateway_before_v2_says_how_a_look_went_with_the_skills() {
        let mut index = Index::default();
        let known = KnownSkills {
            trouble: Some("no skills".into()),
            checked_ms: 5,
            ..KnownSkills::default()
        };
        index.skills.insert("acme/skills".into(), known);
        let look = index.look_at_skills_of("acme/skills");
        assert_eq!(
            (look.last_ms, look.trouble.as_deref()),
            (Some(5), Some("no skills"))
        );
        let key = Key::new(Kind::Skills, "acme/skills");
        index.work.insert(key, Doing::default());
        assert_eq!(index.look_at_skills_of("acme/skills"), Doing::default());
        assert_eq!(index.look_at_skills_of("acme/other"), Doing::default());
    }
}
