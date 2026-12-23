use super::{
    Index, SkillsThere,
    connector_skills::{SkillFile, SkillToReview, Standing},
    endpoint::{Means, endpoint},
    work::{Doing, Key, Kind},
};
use crate::shared::{AskedSkill, SkillsFrom, Where, Whose};
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetThreadSkills {
    pub thread: ThreadId,
    #[serde(default)]
    pub wait: bool,
}

endpoint!(GetThreadSkills: GET "/v2/threads/{thread}/skills" (thread), Read => SkillsThere);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProjectSkills {
    pub project: ProjectId,
    pub profile: ProfileId,
    pub on: On,
    #[serde(default)]
    pub wait: bool,
}

endpoint!(GetProjectSkills: GET "/v2/projects/{project}/skills" (project), Read => SkillsThere);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSkills {
    #[serde(default)]
    pub repository: Option<String>,
}

endpoint!(CheckSkills: POST "/v2/skills/check" (), Admin => () {
    const MEANS: Means = Means::Begun;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSkills {
    pub repository: String,
    pub to: String,
}

endpoint!(UpdateSkills: POST "/v2/skills/update" (), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSkill {
    pub repository: String,
    pub skill: String,
}

endpoint!(GetSkill: GET "/v2/skills/skill" (), Operate => SkillToReview);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetSkillFile {
    pub repository: String,
    pub skill: String,
    pub sum: String,
    pub path: String,
}

endpoint!(GetSkillFile: GET "/v2/skills/skill/file" (), Operate => SkillFile);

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum SkillIs {
    On,
    Off {
        name: String,
        was_asked: bool,
    },
    Changed {
        name: String,
    },
    CantBeUsed {
        name: String,
    },
    OneOf {
        names: Vec<String>,
    },
    WithoutItsSource {
        sources: Vec<String>,
    },
    AskedTooOften {
        name: String,
    },
    LookThere {
        connector: String,
        leads: String,
        uri: String,
    },
    OutOfReach {
        why: String,
    },
    SignedOut {
        connector: String,
    },
    #[serde(other)]
    NotThere,
}

impl Index {
    pub fn wanted_skills_that_are_off(
        &self,
    ) -> impl Iterator<Item = (&SkillsFrom, &str, &AskedSkill)> {
        let wanted = self.state.wanted_skills();
        wanted.filter(|(from, which, _)| self.has_that_skill_off(from, which))
    }

    fn has_that_skill_off(&self, from: &SkillsFrom, which: &str) -> bool {
        let connector = match from {
            SkillsFrom::Repository(repository) => {
                let its = self.skills.get(repository).into_iter();
                let mut skills = its.flat_map(|its| &its.skills);
                return skills.any(|skill| skill.name == which);
            }
            SkillsFrom::Connector(Whose::Connector(id)) => self.connectors.get(id),
            SkillsFrom::Connector(Whose::Extension(id)) => {
                let its = self.services.get(id.as_str());
                its.filter(|_| self.state.has_on(id.as_str()))
            }
        };
        let mut skills = connector.into_iter().flat_map(|its| &its.skills);
        skills.any(|skill| skill.uri == which && skill.standing == Standing::Off)
    }

    pub fn look_at_skills_of(&self, repository: &str) -> Doing {
        let key = Key::new(Kind::Skills, repository);
        self.work.get(&key).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::endpoint;
    use meh_proto::id::DeviceId;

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
}
