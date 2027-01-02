use crate::link::{Asked, Link};
use meh_link::{
    api::{
        Index, SpaceSummary,
        spaces::{SpaceChange, UpdateSpace},
    },
    client::ClientError,
    shared::setting::CantSet,
};
use meh_proto::id::SpaceId;
use serde::{Deserialize, Serialize};
use std::mem::discriminant;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceCommand {
    pub space: SpaceId,
    pub does: SpaceChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<SpaceChange>,
}

impl SpaceCommand {
    pub fn new(space: SpaceId, does: SpaceChange) -> Self {
        let was = None;
        Self { space, does, was }
    }

    pub fn renames(space: SpaceId, name: String) -> Self {
        Self::new(space, SpaceChange::Name { name })
    }

    pub fn seen_in(mut self, index: &Index) -> Self {
        let now = index.spaces.get(&self.space);
        self.was = now.map(|now| self.does.value_in(now));
        self
    }

    pub fn whatever_it_was(mut self) -> Self {
        self.was = None;
        self
    }

    pub fn is_same_kind_as(&self, other: &Self) -> bool {
        self.space == other.space && discriminant(&self.does) == discriminant(&other.does)
    }

    pub fn depends_on_settings(&self) -> bool {
        match self.does {
            SpaceChange::Group { .. } | SpaceChange::LinkedProjects { .. } => true,
            SpaceChange::Name { .. } | SpaceChange::Icon { .. } => false,
        }
    }

    pub fn applied(&self, index: &Index, before: &SpaceSummary) -> Result<SpaceSummary, CantSet> {
        let mut after = before.clone();
        self.does.clone().apply(&index.state, &mut after)?;
        after.fit_links(&index.state, before)?;
        Ok(after)
    }

    pub fn changes(&self, index: &Index) -> bool {
        let before = index.spaces.get(&self.space);
        before.is_some_and(|before| self.applied(index, before).as_ref() != Ok(before))
    }

    pub fn didnt_happen(&self, index: &Index) -> String {
        let its = index.spaces.get(&self.space);
        let it = its.map_or_else(|| "the Space".into(), |its| format!("“{}”", its.name));
        match self.does {
            SpaceChange::Name { .. } => format!("Couldn't rename {it}"),
            SpaceChange::Icon { .. } => format!("Couldn't change the icon of {it}"),
            SpaceChange::LinkedProjects { .. } => {
                format!("Couldn't change the linked projects of {it}")
            }
            SpaceChange::Group { .. } => format!("Couldn't change the group of {it}"),
        }
    }

    pub fn can_work_again(&self, index: &Index, error: &ClientError) -> bool {
        let is_certain = matches!(error, ClientError::Refused { code, .. } if code.is_certain());
        !is_certain && self.changes(index)
    }

    #[expect(clippy::disallowed_methods, reason = "it's shown already")]
    pub fn send(self, link: &Link) -> Asked<()> {
        link.set(UpdateSpace {
            space: self.space,
            changes: vec![self.does],
            was: self.was.into_iter().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        client_state::{ClientState, Happened, Notice, Problem, Stores},
        link::stub_gateway::Says,
        sidebar::tests::Bench,
    };
    use meh_link::{
        api::{Endpoint, ErrorCode, News},
        icons::IconOverride,
    };
    use meh_proto::id::ThreadId;
    use meh_testing::comes_to_rest;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::sync::mpsc::UnboundedReceiver;

    struct Studio {
        says: Arc<Says>,
        board: ClientState,
        happened: UnboundedReceiver<Happened>,
        space: SpaceId,
        thread: ThreadId,
    }

    impl Studio {
        fn new() -> Self {
            let mut bench = Bench::new();
            let (space, thread) = bench.space("Home");
            let says = Arc::<Says>::default();
            says.holds(UpdateSpace::NAME);
            let (mut board, happened) = ClientState::new(Stores::memory());
            board.connects(says.link());
            board.hears(News::All {
                index: Box::new(bench.index),
            });
            says.asked();
            Self {
                says,
                board,
                happened,
                space,
                thread,
            }
        }

        fn renames(&mut self, name: &str) {
            let rename = SpaceCommand::renames(self.space, name.into());
            self.board.change_space(rename);
        }

        fn shows(&self) -> [&str; 3] {
            let index = &self.board.index;
            [
                &index.spaces[&self.space].name,
                &index.threads[&self.thread].summary.title,
                &index.state.spaces[&self.space].name,
            ]
        }

        fn hears_name(&mut self, name: &str) {
            let its = self.summary(name);
            self.board.hears(News::Space {
                space: self.space,
                summary: Some(Box::new(its)),
            });
        }

        fn summary(&self, name: &str) -> SpaceSummary {
            SpaceSummary {
                name: name.into(),
                ..self.board.index.spaces[&self.space].clone()
            }
        }

        fn sent(&self) -> Vec<Value> {
            let asked = self.says.asked_for().into_iter();
            asked
                .filter(|(name, _)| *name == UpdateSpace::NAME)
                .map(|(_, body)| body)
                .collect()
        }

        fn is_answered(&self) {
            let answer = serde_json::to_value(self.summary("")).unwrap();
            self.says.will_say_to(UpdateSpace::NAME, Ok(answer));
        }

        fn is_refused(&self, code: ErrorCode) {
            let message = "no".into();
            let refused = ClientError::Refused { code, message };
            self.says.will_say_to(UpdateSpace::NAME, Err(refused));
        }

        async fn problem(&mut self) -> Problem {
            loop {
                let it = self.happened.recv().await.unwrap();
                let notices = self.board.happened(it);
                let problem = notices.iter().find_map(|notice| match notice {
                    Notice::Problem(problem) => Some(problem.clone()),
                    _ => None,
                });
                if let Some(problem) = problem {
                    assert!(notices.contains(&Notice::SpacesChanged), "{notices:?}");
                    return problem;
                }
            }
        }

        async fn sends_one(&mut self) -> Value {
            comes_to_rest().await;
            while let Ok(it) = self.happened.try_recv() {
                self.board.happened(it);
            }
            comes_to_rest().await;
            let mut sent = self.sent();
            assert_eq!(sent.len(), 1, "{sent:?}");
            sent.remove(0)
        }
    }

    fn name(name: &str) -> Value {
        json!({"type": "name", "name": name})
    }

    #[tokio::test]
    async fn a_new_name_shows_everywhere_at_once_and_goes_back_if_its_refused() {
        let mut its = Studio::new();
        its.renames("  Home ");
        its.renames(" Lab ");
        assert_eq!(its.shows(), ["Lab"; 3]);
        let sent = its.sends_one().await;
        assert_eq!(sent["changes"], json!([name(" Lab ")]), "only that one");

        let thread = its.thread;
        let mut listed = its.board.index.threads[&thread].clone();
        listed.summary.title = "Home".into();
        let listed = Box::new(listed);
        its.board.hears(News::Thread { thread, listed });
        assert_eq!(its.shows(), ["Lab"; 3], "its device doesn't know yet");

        its.is_refused(ErrorCode::Refused);
        let problem = its.problem().await;
        assert_eq!(problem.what, "Couldn't rename “Home”");
        assert_eq!((&*problem.why, problem.again), ("no", None));
        assert_eq!(its.shows(), ["Home"; 3]);

        its.renames("Lab");
        its.hears_name("Lab");
        its.hears_name("Studio");
        assert_eq!(its.shows(), ["Studio"; 3], "someone renamed it since");
    }

    #[tokio::test]
    async fn a_rename_waits_for_the_gateway_and_says_what_it_replaces() {
        let mut its = Studio::new();
        let link = its.says.link();
        its.board.connects(link);
        its.renames("Lab");
        its.renames("Studio");
        assert_eq!(its.shows(), ["Studio"; 3]);
        comes_to_rest().await;
        assert_eq!(its.sent(), [] as [Value; 0]);

        its.board.reaches();
        let first = its.sends_one().await;
        assert_eq!(first["changes"], json!([name("Lab")]));
        assert_eq!(first["was"], json!([name("Home")]));
        its.is_answered();
        let second = its.sends_one().await;
        assert_eq!(second["changes"], json!([name("Studio")]));
        assert_eq!(second["was"], Value::Null, "it follows the first");
    }

    #[tokio::test]
    async fn a_rename_that_came_too_late_takes_only_the_next_rename_along() {
        let mut its = Studio::new();
        let icon = Some(IconOverride {
            tint: Some(2),
            ..IconOverride::default()
        });
        its.renames("Lab");
        its.renames("Studio");
        let space = its.space;
        its.board.change_space(SpaceCommand::new(
            space,
            SpaceChange::Icon { icon: icon.clone() },
        ));
        assert!(its.board.is_changing_icon(space));
        its.sends_one().await;
        its.is_refused(ErrorCode::MovedOn);
        assert_eq!(its.problem().await.what, "Couldn't rename “Home”");
        assert_eq!(its.shows(), ["Home"; 3]);
        assert_eq!(its.board.index.spaces[&space].icon, icon);
        let next = its.sends_one().await;
        assert_eq!(next["changes"][0]["type"], "icon");
    }

    #[tokio::test]
    async fn only_what_the_gateway_would_accept_shows_but_it_decides() {
        let mut its = Studio::new();
        its.renames(&"a".repeat(200));
        assert_eq!(its.shows(), ["Home"; 3]);
        its.sends_one().await;
        its.is_refused(ErrorCode::Refused);
        assert_eq!(its.problem().await.what, "Couldn't rename “Home”");
    }
}
