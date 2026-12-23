use crate::{
    acts::{Act, Didnt, Goes, Repeats},
    board::Problem,
    drafts::Posted,
    link::BoxFuture,
    query::{Queries, Query, Who},
};
use meh_link::{
    api::{
        Index,
        views::{ClickInPanel, ClickInSettings, Clicked, Did, LookAtPanel, LookAtSettings, Looked},
    },
    client::ClientError,
    words::sentence,
};
use meh_proto::id::ThreadId;
use std::time::Duration;

const GOES_FOR: Duration = Duration::from_secs(10 * 60);
const CHANGED: &str = "it changed meanwhile. Look at it again";
const IN_PART: &str = "Not all of that worked";

impl Repeats for ClickInPanel {}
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
        }
    }

    fn from(&self) -> &str {
        &self.from
    }

    fn thread(&self) -> Option<ThreadId> {
        Some(self.thread)
    }
}

impl ClickIn for ClickInSettings {
    type Look = LookAtSettings;

    fn looks_at(&self) -> LookAtSettings {
        LookAtSettings {
            extension: self.extension,
            at: self.at.clone(),
        }
    }

    fn from(&self) -> &str {
        &self.from
    }

    fn makes_old(&self, queries: &Queries) {
        queries.are_old::<LookAtSettings>();
    }
}

#[derive(Clone)]
pub struct Clicks<C> {
    pub asked: C,
    pub said: Option<Posted>,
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

    fn shows(&self, answer: &Clicked, queries: &Queries) {
        if let Some(now) = &answer.now {
            let was = Who::Is(self.asked.from().to_owned());
            queries.shows_now(&self.asked.looks_at(), now.clone(), was);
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
