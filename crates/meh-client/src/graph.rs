mod layout;
mod moments;
mod nodes;
mod words;

pub use layout::{Placed, Size, arrange};
pub use moments::{Bar, Moments, moments};
pub use nodes::{Seen, nodes, wants};

use crate::pull_request::Drawn;
use meh_proto::{
    event::{FileChange, PlanItem},
    id::{QuestionId, ThreadId},
    thread::{Did, Trail},
};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Opens = BTreeMap<String, bool>;
pub type Trails = BTreeMap<ThreadId, Trail>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plain,
    Thread,
    Asked,
    Reads,
    Edits,
    Runs,
    Uses,
    Helper,
    Done,
    Earlier,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tick {
    pub thread: ThreadId,
    pub title: String,
    pub is: Is,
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
    pub is: Is,
    pub is_folded: Option<bool>,
    pub hides: Is,
    pub leads: Leads,
    pub pr: Option<Drawn>,
    pub plan: Vec<PlanItem>,
    pub asks: Option<Asks>,
    pub files: Vec<FileChange>,
    pub steps: Vec<Did>,
    pub earlier: u32,
    pub ticks: Vec<Tick>,
    pub from_ms: u64,
    pub to_ms: Option<u64>,
}

impl Node {
    pub fn has_details(&self) -> bool {
        !matches!(self.kind, Kind::Plain | Kind::Done | Kind::Earlier)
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

pub fn goes_to(nodes: &[Node]) -> [Vec<usize>; 4] {
    let open = nodes.iter().enumerate();
    let open = open.filter(|(_, node)| node.is.is_open() || node.hides.is_open());
    let open: Vec<_> = open.map(|(at, _)| at).collect();
    let open = with_whats_above(nodes, &open);
    let newest = newest(nodes);
    let below = nodes.iter().enumerate();
    let below = below.filter(|(_, node)| node.above.is_some_and(|at| newest.contains(&at)));
    let mut with_below: Vec<_> = below.map(|(at, _)| at).chain(newest.clone()).collect();
    with_below.sort_unstable();
    with_below.dedup();
    [(0..nodes.len()).collect(), open, with_below, newest]
}

fn newest(nodes: &[Node]) -> Vec<usize> {
    let those = |is: Is| {
        let all = nodes.iter().enumerate();
        let its = all.filter(|(_, node)| node.is == is || node.hides == is);
        its.map(|(at, _)| at).collect::<Vec<_>>()
    };
    let asking = those(Is::Asks);
    if !asking.is_empty() {
        return with_whats_above(nodes, &asking[..1]);
    }
    let going = those(Is::Going);
    let has_going_below = |at: &usize| going.iter().any(|it| nodes[*it].above == Some(*at));
    let last: Vec<_> = going
        .iter()
        .copied()
        .filter(|at| !has_going_below(at))
        .collect();
    let Some(newest) = last.iter().max_by_key(|at| nodes[**at].from_ms) else {
        return nodes.len().checked_sub(1).into_iter().collect();
    };
    let above = |at: usize| nodes[at].above.and_then(|at| nodes[at].above);
    let family = above(*newest);
    let near = last.iter().copied().filter(|at| above(*at) == family);
    with_whats_above(nodes, &near.collect::<Vec<_>>())
}

fn with_whats_above(nodes: &[Node], those: &[usize]) -> Vec<usize> {
    let above = those.iter().filter_map(|at| nodes[*at].above);
    let mut all: Vec<_> = those.iter().copied().chain(above).collect();
    all.sort_unstable();
    all.dedup();
    all
}
