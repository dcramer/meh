mod layout;
mod moments;
mod nodes;
mod words;

pub use layout::{Arranged, Line, Placed, Size, arrange};
pub use moments::{Bar, Moments, moments};
pub use nodes::{Seen, nodes, wants};

use crate::{
    board::Board,
    known::{Slot, Version},
    pull_request::Together,
};
use meh_link::api::threads::ReadTrail;
use meh_proto::{
    event::{FileChange, PlanItem},
    id::{QuestionId, ThreadId},
    thread::{Did, Trail},
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

pub type Trails = BTreeMap<ThreadId, Arc<Trail>>;

impl Board {
    pub fn wants_trail(&mut self, thread: ThreadId) {
        let listed = self.index.threads.get(&thread);
        let now = listed.map(|it| (it.summary.seq, it.status.is_away));
        if let Some(version) = now.map(Version::exactly) {
            self.wants(ReadTrail { thread }, version);
        }
    }

    pub fn trail(&self, thread: ThreadId) -> Option<Arc<Trail>> {
        self.seen(&Slot::of(&ReadTrail { thread })).answer
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plain,
    Thread,
    Reads,
    Edits,
    Runs,
    Uses,
    Helper,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Is {
    #[default]
    Plain,
    Going,
    Asks,
    Failed,
    Waits,
    News,
    Done,
    Stopped,
}

impl Is {
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Going | Self::Asks)
    }

    fn is_open(self) -> bool {
        self.is_busy() || matches!(self, Self::Waits | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Leads {
    #[default]
    Nowhere,
    ToWork,
    ToAFailure,
    ToYou,
}

pub const FILES_SHOWN: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asks {
    pub thread: ThreadId,
    pub question: QuestionId,
    pub whole: String,
    pub choices: Vec<String>,
    pub answered: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub id: String,
    pub above: Option<usize>,
    pub kind: Kind,
    pub thread: Option<ThreadId>,
    pub open: Option<Value>,
    pub title: String,
    pub detail: String,
    pub body: String,
    pub asked: String,
    pub is: Is,
    pub leads: Leads,
    pub pr: Option<Together>,
    pub plan: Vec<PlanItem>,
    pub asks: Option<Asks>,
    pub files: Vec<FileChange>,
    pub steps: Vec<Did>,
    pub earlier: u32,
    pub from_ms: u64,
    pub to_ms: Option<u64>,
}

impl Node {
    pub fn is_quiet(&self) -> bool {
        matches!(self.is, Is::Done | Is::Stopped | Is::News)
    }

    pub fn line(&self) -> &str {
        match self.is_quiet() && !self.body.is_empty() {
            true => &self.body,
            false => &self.detail,
        }
    }

    pub fn has_details(&self) -> bool {
        self.kind != Kind::Plain
    }

    pub fn question(&self) -> &str {
        let whole = self.asks.as_ref().map(|asks| asks.whole.as_str());
        whole.filter(|it| !it.is_empty()).unwrap_or(&self.detail)
    }

    pub fn took(&self, now_ms: u64) -> String {
        words::took(self, now_ms)
    }

    pub fn aloud(&self) -> String {
        let says = match self.is {
            Is::Going => "running",
            Is::Asks => "needs you",
            Is::Failed => "failed",
            Is::Waits => "waiting",
            Is::News => "unread",
            Is::Done => "done",
            Is::Stopped => "stopped",
            Is::Plain => "",
        };
        let detail = match self.is {
            Is::Asks => self.question(),
            _ => &self.detail,
        };
        let parts = [self.title.as_str(), says, detail].into_iter();
        let parts = parts.filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(", ")
    }
}

pub fn goes_to(nodes: &[Node]) -> Vec<Vec<usize>> {
    let those = |is_it: &dyn Fn(usize, &Node) -> bool| -> Vec<usize> {
        let all = nodes.iter().enumerate();
        let its = all.filter(|(at, node)| is_it(*at, node));
        its.map(|(at, _)| at).collect()
    };
    let is_open = |node: &Node| node.is.is_open();
    let Some(newest) = newest(nodes) else {
        return vec![those(&|_, _| true)];
    };
    let agent = match nodes[newest].kind {
        Kind::Thread => newest,
        _ => nodes[newest].above.unwrap_or(newest),
    };
    let its = |at: usize, node: &Node| at == agent || node.above == Some(agent);
    vec![
        those(&|_, _| true),
        those(&|_, node| node.above.is_none() || is_open(node)),
        those(&|_, node| node.above.is_some() && is_open(node)),
        those(&its),
        those(&|at, node| its(at, node) && is_open(node)),
        vec![newest],
    ]
}

fn newest(nodes: &[Node]) -> Option<usize> {
    let is = |is: Is| move |at: &usize| nodes[*at].is == is;
    let has_going_below = |above: usize| {
        let mut all = nodes.iter();
        all.any(|node| node.above == Some(above) && node.is == Is::Going)
    };
    let all = || 0..nodes.len();
    let going = all()
        .filter(is(Is::Going))
        .filter(|at| !has_going_below(*at));
    all()
        .find(is(Is::Asks))
        .or_else(|| going.max_by_key(|at| nodes[*at].from_ms))
        .or_else(|| nodes.len().checked_sub(1))
}
