use super::space::{SpaceReader, SpaceView, shown_space};
use meh_client::{
    client_state::ClientState,
    query::{Fresh, LiveQuery, Shows},
    views,
};
use meh_link::api::{
    Index,
    views::{Inside, LookAtArtifact, LookAtPage, LookAtPanel, Looked, PageOf, Place, Saw},
};
use meh_proto::{
    extension::PageId,
    id::{ArtifactId, ProjectId, ThreadId},
    ui::View,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Where {
    Space {
        thread: ThreadId,
        panel: SpaceView,
    },
    Panel {
        thread: ThreadId,
        panel: String,
    },
    Artifact {
        artifact: ArtifactId,
        extension: String,
    },
    Page {
        page: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        named: Option<PageId>,
        #[serde(default)]
        project: Option<ProjectId>,
    },
}

impl Where {
    pub fn thread(&self) -> Option<ThreadId> {
        match self {
            Self::Space { thread, .. } | Self::Panel { thread, .. } => Some(*thread),
            Self::Artifact { .. } | Self::Page { .. } => None,
        }
    }

    pub fn is_of_a_space(&self) -> bool {
        matches!(self, Self::Space { .. })
    }

    pub fn is_there(&self, index: &Index) -> bool {
        match self {
            Self::Space { thread, panel } => {
                shown_space(index, *thread).is_some_and(|(space, _)| {
                    *panel != SpaceView::Automations
                        || meh_client::automations::is_shown_for_owner(
                            index,
                            meh_proto::thread::ThreadTarget::Space(space),
                        )
                })
            }
            Self::Panel { thread, panel } => {
                self.place(index).is_some()
                    && (views::is_being_tried(index, *thread, panel)
                        || views::is_in_thread(index, *thread, panel))
            }
            Self::Artifact { .. } | Self::Page { .. } => self.place(index).is_some(),
        }
    }

    pub fn is_a_page(&self) -> bool {
        matches!(self, Self::Page { .. })
    }

    pub fn place<'a>(&self, index: &'a Index) -> Option<&'a Place> {
        match self {
            Self::Space { .. } => None,
            Self::Panel { panel, .. } => views::place(index, panel, None, Inside::Thread),
            Self::Artifact { extension, .. } => {
                views::place(index, extension, None, Inside::Artifact)
            }
            Self::Page {
                page,
                named,
                project: None,
            } => views::place(index, page, *named, Inside::Account),
            Self::Page {
                page,
                named,
                project: Some(project),
            } => {
                let is_there = index.state.projects.contains_key(project);
                views::place(index, page, *named, Inside::Project).filter(|_| is_there)
            }
        }
    }
}

enum Look {
    Space(SpaceReader),
    Panel(LiveQuery<LookAtPanel>),
    Artifact(LiveQuery<LookAtArtifact>),
    Page(LiveQuery<LookAtPage>),
}

impl Look {
    fn at(&self) -> Option<&Value> {
        match self {
            Self::Space(look) => look.at(),
            Self::Panel(look) => look.of().at.as_ref(),
            Self::Artifact(look) => look.of().at.as_ref(),
            Self::Page(look) => look.of().at.as_ref(),
        }
    }

    fn new(board: &ClientState, on: &Where, at: Option<Value>) -> Option<Self> {
        Some(match on.clone() {
            Where::Space { thread, panel } => {
                Self::Space(SpaceReader::new(board, thread, panel, at)?)
            }
            Where::Panel { thread, panel } => Self::Panel(board.shows(LookAtPanel {
                thread,
                panel,
                at,
                page_hash: None,
                supports_prompt: false,
                supports_copy: false,
            })),
            Where::Artifact {
                artifact,
                extension,
            } => Self::Artifact(board.shows(LookAtArtifact {
                artifact,
                extension,
                at,
            })),
            Where::Page {
                page,
                named,
                project,
            } => Self::Page(board.shows(LookAtPage {
                extension: page,
                page: named,
                of: project.map_or(PageOf::Account, |project| PageOf::Project { project }),
                at,
                page_hash: None,
                supports_prompt: false,
                supports_destination: false,
                supports_copy: false,
                reload: false,
            })),
        })
    }

    fn turns_to(&mut self, at: Option<Value>) {
        match self {
            Self::Space(look) => look.turns_to(at),
            Self::Panel(look) => look.turns_to(LookAtPanel {
                at,
                ..look.of().clone()
            }),
            Self::Artifact(look) => look.turns_to(LookAtArtifact {
                at,
                ..look.of().clone()
            }),
            Self::Page(look) => look.turns_to(LookAtPage {
                at,
                ..look.of().clone()
            }),
        }
    }

    fn now(&self, board: &ClientState) -> Shows<Looked> {
        match self {
            Self::Space(look) => look.now(&board.index, board.as_of()),
            Self::Panel(look) => look.now(),
            Self::Artifact(look) => look.now(),
            Self::Page(look) => look.now(),
        }
    }

    fn without_drawing(&self) -> Shows<Looked> {
        match self {
            Self::Space(_) => Shows::NotYet { is_slow: false },
            Self::Panel(look) => look.without_drawing(),
            Self::Artifact(look) => look.without_drawing(),
            Self::Page(look) => look.without_drawing(),
        }
    }

    fn asks_again(&self) {
        match self {
            Self::Space(look) => look.asks_again(),
            Self::Panel(look) => look.asks_again(),
            Self::Artifact(look) => look.asks_again(),
            Self::Page(look) => look.asks_again(),
        }
    }

    fn reload(&self) {
        match self {
            Self::Space(look) => look.asks_again(),
            Self::Panel(look) => look.asks_again(),
            Self::Artifact(look) => look.asks_again(),
            Self::Page(look) => look.reload(),
        }
    }

    fn is_reloading(&self) -> bool {
        match self {
            Self::Space(_) | Self::Panel(_) | Self::Artifact(_) => false,
            Self::Page(look) => look.is_reloading(),
        }
    }
}

struct Good {
    at: Option<Value>,
    looked: Arc<Looked>,
}

#[derive(Default)]
pub struct Step {
    look: Option<Look>,
    good: Option<Good>,
}

pub enum Now {
    Here(Arc<Looked>),
    Picked {
        before: Arc<Looked>,
        at: Value,
        is_slow: bool,
    },
    NotYet {
        is_slow: bool,
    },
    Failed {
        before: Option<Arc<Looked>>,
        why: String,
    },
}

pub fn view_of(looked: &Looked) -> Option<&View> {
    match &looked.is {
        Saw::View(view) => Some(view),
        Saw::Failed(_) => None,
    }
}

impl Step {
    pub fn looks(&mut self, board: &ClientState, on: &Where, at: Option<Value>) {
        match &mut self.look {
            Some(look) if look.at() == at.as_ref() => {}
            Some(look) => look.turns_to(at),
            look => *look = Look::new(board, on, at),
        }
    }

    pub fn looks_away(&mut self) {
        self.look = None;
    }

    pub fn forgets(&mut self) {
        self.good = None;
    }

    pub fn looked(&self) -> Option<&Arc<Looked>> {
        self.good.as_ref().map(|good| &good.looked)
    }

    pub fn asks_again(&self) {
        self.look.iter().for_each(Look::asks_again);
    }

    pub fn reload(&self) {
        self.look.iter().for_each(Look::reload);
    }

    pub fn is_reloading(&self) -> bool {
        self.look.as_ref().is_some_and(Look::is_reloading)
    }

    pub fn here(&self) -> Option<Arc<Looked>> {
        self.look.as_ref()?.without_drawing().here().cloned()
    }

    pub fn is_fresh(&self) -> bool {
        self.look
            .as_ref()
            .is_some_and(|look| matches!(look.without_drawing().is(), Fresh::Now))
    }

    pub fn why_failed(&self) -> Option<String> {
        let now = self.look.as_ref()?.without_drawing();
        match now {
            Shows::Not { why } => Some(why),
            Shows::Here { answer, is } => match &answer.is {
                Saw::Failed(why) if is != Fresh::Coming => Some(why.clone()),
                _ => match is {
                    Fresh::Failed(why) => Some(why),
                    _ => None,
                },
            },
            Shows::Before { .. } | Shows::NotYet { .. } => None,
        }
    }

    pub fn picture_in_space(&self, path: &str) -> Option<Vec<u8>> {
        match self.look.as_ref()? {
            Look::Space(look) => look.picture(path),
            Look::Panel(_) | Look::Artifact(_) | Look::Page(_) => None,
        }
    }

    pub fn now(&mut self, board: &ClientState) -> Now {
        let Some(look) = &self.look else {
            return Now::NotYet { is_slow: false };
        };
        let (at, now) = (look.at().cloned(), look.now(board));
        let (is_slow, was_failed) = match now {
            Shows::Here { answer, is } => match &answer.is {
                Saw::View(_) => {
                    let looked = answer.clone();
                    self.good = Some(Good { at, looked });
                    return Now::Here(answer);
                }
                Saw::Failed(_) if is == Fresh::Coming => (true, true),
                Saw::Failed(why) => return self.failed(why.clone()),
            },
            Shows::Not { why } => return self.failed(why),
            Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => (is_slow, false),
        };
        match &self.good {
            None => Now::NotYet { is_slow },
            Some(good) if good.at == at && !was_failed => Now::Here(good.looked.clone()),
            Some(good) => Now::Picked {
                before: good.looked.clone(),
                at: at.unwrap_or_default(),
                is_slow,
            },
        }
    }

    fn failed(&self, why: String) -> Now {
        let before = self.good.as_ref().map(|good| good.looked.clone());
        Now::Failed { before, why }
    }
}
