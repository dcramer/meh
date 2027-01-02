use super::page_cache::CachedPage;
use crate::{
    actions::{Act, Didnt, Goes, Repeats},
    client_state::Problem,
    drafts::Posted,
    link::BoxFuture,
    now_ms,
    query::{Queries, Query, Who},
};
use meh_link::{
    api::{
        Index,
        views::{
            ClickInArtifact, ClickInPanel, ClickInSettings, Clicked, Did, GetArtifactGlances,
            LookAtArtifact, LookAtPanel, LookAtSettings, Looked, SettingsIn,
        },
    },
    client::ClientError,
    copy::sentence,
};
use meh_proto::id::{ClickId, ThreadId};
use serde_json::Value;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

const GOES_FOR: Duration = Duration::from_secs(10 * 60);
const CHANGED: &str = "it changed in the meantime. Review it and try again";
const IN_PART: &str = "Some changes failed";

impl Repeats for ClickInPanel {}
impl Repeats for ClickInArtifact {}
impl Repeats for ClickInSettings {}

pub trait ClickIn: Repeats<Answer = Clicked> {
    type Look: Query<Answer = Looked>;

    fn looks_at(&self) -> Self::Look;

    fn from(&self) -> &str;

    fn thread(&self) -> Option<ThreadId> {
        None
    }

    fn makes_old(&self, _: &Queries) {}
}

impl ClickIn for ClickInPanel {
    type Look = LookAtPanel;

    fn looks_at(&self) -> LookAtPanel {
        LookAtPanel {
            thread: self.thread,
            panel: self.panel.clone(),
            at: self.at.clone(),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        }
    }

    fn from(&self) -> &str {
        &self.from
    }

    fn thread(&self) -> Option<ThreadId> {
        Some(self.thread)
    }
}

impl ClickIn for ClickInArtifact {
    type Look = LookAtArtifact;

    fn looks_at(&self) -> LookAtArtifact {
        LookAtArtifact {
            artifact: self.artifact,
            extension: self.extension.clone(),
            at: self.at.clone(),
        }
    }

    fn from(&self) -> &str {
        &self.from
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<GetArtifactGlances>();
    }
}

impl ClickIn for ClickInSettings {
    type Look = LookAtSettings;

    fn looks_at(&self) -> LookAtSettings {
        LookAtSettings {
            extension: self.extension,
            at: self.at.clone(),
            supports_copy: false,
        }
    }

    fn from(&self) -> &str {
        &self.from
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<LookAtSettings>();
    }
}

pub type SharedDid = Arc<OnceLock<Did>>;

#[derive(Clone)]
pub struct Clicks<C> {
    pub asked: C,
    pub said: Option<Posted>,
    told: SharedDid,
    page: CachedPage,
}

impl<C> Clicks<C> {
    pub(crate) fn new(asked: C) -> Self {
        Self {
            asked,
            said: None,
            told: SharedDid::default(),
            page: CachedPage::default(),
        }
    }

    pub fn told(&self) -> SharedDid {
        self.told.clone()
    }
}

impl Clicks<ClickInPanel> {
    pub fn in_panel(seen: LookAtPanel, from: String, action: Value) -> Self {
        let LookAtPanel {
            thread, panel, at, ..
        } = seen;
        let page = CachedPage::from(&from);
        let asked = ClickInPanel {
            thread,
            panel,
            click: ClickId::made_at(now_ms()),
            page_hash: page.hash(),
            from,
            action,
            at,
            user_activation: true,
            supports_prompt: true,
            supports_copy: true,
        };
        Self {
            page,
            ..Self::new(asked)
        }
    }

    #[must_use]
    pub fn activated(mut self, user_activation: bool) -> Self {
        self.asked.user_activation = user_activation;
        self
    }

    #[must_use]
    pub fn saying(self, said: Option<Posted>) -> Self {
        Self { said, ..self }
    }
}

impl Clicks<ClickInArtifact> {
    pub fn in_artifact(seen: LookAtArtifact, from: String, action: Value) -> Self {
        let LookAtArtifact {
            artifact,
            extension,
            at,
        } = seen;
        Self::new(ClickInArtifact {
            artifact,
            extension,
            click: ClickId::made_at(now_ms()),
            from,
            action,
            at,
            user_activation: true,
        })
    }
}

impl Clicks<ClickInSettings> {
    pub fn in_settings(
        seen: LookAtSettings,
        inside: SettingsIn,
        from: String,
        action: Value,
    ) -> Self {
        let LookAtSettings { extension, at, .. } = seen;
        Self::new(ClickInSettings {
            extension,
            inside,
            click: ClickId::made_at(now_ms()),
            from,
            action,
            at,
            supports_copy: true,
        })
    }
}

impl<C: ClickIn> Act for Clicks<C> {
    type Answer = Clicked;

    const NAME: &'static str = C::NAME;

    fn to(&self, _: &Index) -> String {
        "do that".to_owned()
    }

    fn goes_with(&self) -> Option<ThreadId> {
        self.asked.thread()
    }

    fn said(&self) -> Option<&Posted> {
        self.said.as_ref()
    }

    fn makes_old(&self, queries: &Queries) {
        self.asked.makes_old(queries);
    }

    fn shows(&self, answer: &Clicked, index: &Index, queries: &Queries) {
        let _ = self.told.set(answer.did.clone());
        if let Some(now) = &answer.now {
            let was = Who::Is(self.asked.from().to_owned());
            let mut now = now.clone();
            self.page.clone().restore_files(&mut now);
            queries.shows_now(&self.asked.looks_at(), now, was, index);
        }
    }

    fn didnt(&self, answer: &Clicked) -> Option<Didnt> {
        let (why, may_have_worked) = match &answer.did {
            Did::Done { .. } => return None,
            Did::Refused { why } => (why.clone(), false),
            Did::Changed => (CHANGED.to_owned(), false),
            Did::MayHaveWorked { why } => (why.clone(), true),
        };
        Some(Didnt {
            why,
            may_have_worked,
        })
    }

    fn but(&self, answer: &Clicked, _: &Index) -> Vec<Problem> {
        let Did::Done { but: Some(but), .. } = &answer.did else {
            return vec![];
        };
        vec![Problem::once(IN_PART, sentence(but))]
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Clicked, ClientError>> {
        let asked = self.asked.clone();
        Box::pin(async move { goes.tell_again(asked, GOES_FOR).await })
    }
}
