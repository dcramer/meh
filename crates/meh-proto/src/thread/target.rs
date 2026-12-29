use crate::id::{ChatId, ProjectId, SpaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case", try_from = "TargetFields")]
pub enum ThreadTarget {
    Project(ProjectId),
    Space(SpaceId),
    Chat(ChatId),
}

#[derive(Deserialize)]
struct TargetFields {
    project: Option<ProjectId>,
    space: Option<SpaceId>,
    chat: Option<ChatId>,
}

impl TryFrom<TargetFields> for ThreadTarget {
    type Error = &'static str;

    fn try_from(fields: TargetFields) -> Result<Self, Self::Error> {
        match (fields.project, fields.space, fields.chat) {
            (Some(id), None, None) => Ok(Self::Project(id)),
            (None, Some(id), None) => Ok(Self::Space(id)),
            (None, None, Some(id)) => Ok(Self::Chat(id)),
            _ => Err("a thread is in exactly one project, space or chat"),
        }
    }
}

impl ThreadTarget {
    pub fn project(&self) -> Option<ProjectId> {
        match self {
            Self::Project(id) => Some(*id),
            Self::Space(_) | Self::Chat(_) => None,
        }
    }

    pub fn space(&self) -> Option<SpaceId> {
        match self {
            Self::Space(id) => Some(*id),
            Self::Project(_) | Self::Chat(_) => None,
        }
    }

    pub fn chat(&self) -> Option<ChatId> {
        match self {
            Self::Chat(id) => Some(*id),
            Self::Project(_) | Self::Space(_) => None,
        }
    }

    pub fn is_chat(&self) -> bool {
        self.chat().is_some()
    }

    pub fn is_shown_if(&self, knows_spaces: bool) -> bool {
        knows_spaces || self.space().is_none()
    }

    pub fn as_project_or<E>(&self, error: E) -> Result<ProjectId, E> {
        self.project().ok_or(error)
    }

    pub fn is_in(&self, project: ProjectId) -> bool {
        self.project() == Some(project)
    }
}

impl From<ProjectId> for ThreadTarget {
    fn from(id: ProjectId) -> Self {
        Self::Project(id)
    }
}

impl From<SpaceId> for ThreadTarget {
    fn from(id: SpaceId) -> Self {
        Self::Space(id)
    }
}

impl From<ChatId> for ThreadTarget {
    fn from(id: ChatId) -> Self {
        Self::Chat(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "00000000050000000000000000";

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Holder {
        before: u8,
        #[serde(flatten)]
        target: ThreadTarget,
        after: u8,
    }

    #[test]
    fn a_target_is_a_plain_field_of_what_holds_it() {
        let project = ThreadTarget::Project(ID.parse().unwrap());
        let space = ThreadTarget::Space(ID.parse().unwrap());
        let chat = ThreadTarget::Chat(ID.parse().unwrap());
        for (target, name) in [(project, "project"), (space, "space"), (chat, "chat")] {
            let text = format!(r#"{{"before":1,"{name}":"{ID}","after":2}}"#);
            let holder = Holder {
                before: 1,
                target,
                after: 2,
            };
            assert_eq!(serde_json::to_string(&holder).unwrap(), text);
            assert_eq!(serde_json::from_str::<Holder>(&text).unwrap(), holder);
        }
        for bad in [
            json!({}),
            json!({"project": null}),
            json!({"space": "x"}),
            json!({"project": ID, "chat": ID}),
            json!({"space": ID, "chat": ID}),
            json!({"project": ID, "space": ID, "chat": ID}),
        ] {
            let mut its = json!({"before": 1, "after": 2});
            its.as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(serde_json::from_value::<Holder>(its).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_target_is_one_of_a_project_a_space_and_a_chat() {
        let (project, space) = (ProjectId::made_at(1), SpaceId::made_at(1));
        let of_project = ThreadTarget::from(project);
        assert_eq!(
            (of_project.project(), of_project.space()),
            (Some(project), None)
        );
        assert_eq!(of_project.as_project_or("a space"), Ok(project));
        assert!(of_project.is_in(project) && !of_project.is_in(ProjectId::made_at(2)));
        let of_space = ThreadTarget::from(space);
        assert_eq!((of_space.project(), of_space.space()), (None, Some(space)));
        assert_eq!(of_space.as_project_or("a space"), Err("a space"));
        assert!(!of_space.is_in(project) && !of_space.is_chat());
        let chat = ChatId::from_project(project);
        let of_chat = ThreadTarget::from(chat);
        assert_eq!(
            (of_chat.project(), of_chat.space(), of_chat.chat()),
            (None, None, Some(chat))
        );
        assert!(of_chat.is_chat() && !of_chat.is_in(project));
        assert_ne!(of_chat, of_project);
        assert!(of_chat.is_shown_if(false));
    }
}
