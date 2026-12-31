use meh_proto::id::ThreadId;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) const CACHE_WRITTEN: &str = "gen_ai.usage.cache_creation.input_tokens";

pub(super) const COST: &str = "meh.cost_usd";
pub(super) const USAGE_OF: &str = "meh.usage.of";

pub(super) type Trace = [u8; 16];
pub(super) type SpanId = [u8; 8];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Internal,
    Client,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Said {
    Text(String),
    Count(u64),
    Amount(f64),
    Is(bool),
    Whole(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Failed {
    pub(super) is: &'static str,
    pub(super) why: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) trace: Trace,
    pub(super) span: SpanId,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Span {
    pub(super) trace: Trace,
    pub(super) id: SpanId,
    pub(super) parent: Option<SpanId>,
    pub(super) name: String,
    pub(super) kind: Kind,
    pub(super) start_ms: u64,
    pub(super) end_ms: u64,
    pub(super) about: Vec<(&'static str, Said)>,
    pub(super) failed: Option<Failed>,
    pub(super) links: Vec<Link>,
}

impl Span {
    pub(super) fn says(&mut self, name: &'static str, said: impl Into<Said>) {
        self.about.push((name, said.into()));
    }

    pub(super) fn says_if(&mut self, name: &'static str, said: Option<impl Into<Said>>) {
        if let Some(said) = said {
            self.says(name, said);
        }
    }

    pub(super) fn said(&self, name: &str) -> Option<&Said> {
        let its = self.about.iter().find(|(its, _)| *its == name);
        its.map(|(_, said)| said)
    }

    pub(super) fn fails(&mut self, is: &'static str, why: Option<String>) {
        self.says("error.type", is);
        self.failed = Some(Failed { is, why });
    }
}

impl From<&str> for Said {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Said {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<u64> for Said {
    fn from(count: u64) -> Self {
        Self::Count(count)
    }
}

impl From<f64> for Said {
    fn from(amount: f64) -> Self {
        Self::Amount(amount)
    }
}

impl From<Value> for Said {
    fn from(value: Value) -> Self {
        Self::Whole(value)
    }
}

fn first<const N: usize>(parts: &[&[u8]]) -> [u8; N] {
    let mut sum = Sha256::new();
    parts.iter().for_each(|part| sum.update(part));
    let sum = sum.finalize();
    std::array::from_fn(|at| sum[at])
}

pub(super) fn trace_of(thread: ThreadId, first_seq: u64) -> Trace {
    let thread = thread.as_u128().to_be_bytes();
    first(&[&thread, &first_seq.to_be_bytes()])
}

pub(super) fn span_of(trace: &Trace, key: &str) -> SpanId {
    first(&[trace, key.as_bytes()])
}

pub(super) const ROOT: &str = "turn";

pub(super) fn first_turn_of(thread: ThreadId) -> Link {
    let trace = trace_of(thread, 1);
    let span = span_of(&trace, ROOT);
    Link { trace, span }
}
