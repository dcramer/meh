use super::{Line, Named, short, state_of};
use crate::formatting;
use meh_link::api::{
    Index,
    flags::{Evidence, Flag, FlagEntry, Icon},
};
use meh_proto::id::ThreadId;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Added,
    Removed,
    Same,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Text {
    pub mark: Mark,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Proof {
    pub name: String,
    pub word: String,
    pub is_a_place: bool,
    pub text: Vec<Text>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Security {
    pub of: Option<String>,
    pub on: Option<String>,
    pub thread: Option<ThreadId>,
    pub did: Option<String>,
    pub can_open: bool,
    pub proof: Vec<Proof>,
    pub has_more: bool,
}

impl Security {
    pub fn is_open(&self) -> bool {
        !self.proof.is_empty()
    }

    pub fn in_short(&self) -> Option<String> {
        let said = [&self.on, &self.did].into_iter().flatten();
        let said: Vec<_> = said.map(String::as_str).collect();
        (!said.is_empty()).then(|| said.join(" · "))
    }
}

fn text(line: &str) -> Text {
    let mark = match line.chars().next() {
        Some('+') => Mark::Added,
        Some('-') => Mark::Removed,
        _ => Mark::Same,
    };
    Text {
        mark,
        text: line.to_owned(),
    }
}

pub(super) fn proof(all: &[Evidence], now: u64) -> Vec<Proof> {
    let each = all.iter().map(|its| Proof {
        name: its.name.clone(),
        word: match its.at_ms.map(|at_ms| short(at_ms, now)) {
            Some(when) if when == "now" => format!("{} just now", its.word),
            Some(when) => format!("{} {when} ago", its.word),
            None => its.word.clone(),
        },
        is_a_place: its.at_ms.is_some(),
        text: its.text.iter().map(|line| text(line)).collect(),
    });
    each.collect()
}

fn did(flag: &Flag, times: u32) -> Option<String> {
    let several = (times > 1).then(|| formatting::count(times.into(), "time"));
    let said: Vec<_> = flag.did.clone().into_iter().chain(several).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

pub(super) fn line(index: &Index, named: Named, is: &FlagEntry, when: String, now: u64) -> Line {
    let flag = &is.flag;
    let on = match flag.icon {
        Icon::Key => None,
        Icon::Files | Icon::Unknown => {
            let its = index.state.devices.get(&flag.on);
            its.map(|its| its.name.clone())
        }
    };
    let did = did(flag, is.times);
    let thread = flag.thread.filter(|thread| named.get(*thread).is_some());
    let its = thread.and_then(|thread| named.get(thread));
    let state = state_of(is);
    Line {
        id: is.id.clone(),
        thread: None,
        title: flag.title.clone(),
        version: None,
        within: its.map(|its| its.summary.title.clone()),
        what: "Security".into(),
        words: did.clone(),
        detail: on.clone().unwrap_or_default(),
        icon: match flag.icon {
            Icon::Files => "file-diff",
            Icon::Key => crate::icons::KEY,
            Icon::Unknown => crate::icons::WARNING,
        },
        logo: None,
        tone: None,
        when,
        state,
        can_read: is.read_ms.is_none(),
        can_put_back: false,
        can_restore: false,
        security: Some(Security {
            of: flag.of.clone(),
            on,
            thread,
            did,
            can_open: !flag.evidence.is_empty(),
            proof: proof(&flag.evidence, now),
            has_more: flag.has_more,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NONE, sidebar::tests::Bench};
    use meh_proto::{id::DeviceId, thread::State};

    const NOW: u64 = 1_790_000_000_000;

    fn changed(times: u32) -> FlagEntry {
        FlagEntry {
            id: "a".into(),
            at_ms: NOW,
            read_ms: None,
            times,
            flag: Flag {
                title: "The skill triage was changed".into(),
                of: Some("acme/skills".into()),
                did: Some("Restored".into()),
                icon: Icon::Files,
                on: DeviceId::made_at(77),
                thread: None,
                evidence: vec![Evidence {
                    name: "a.md".into(),
                    word: "Changed".into(),
                    at_ms: None,
                    text: ["- one", "+ two", "  three"].map(str::to_owned).into(),
                }],
                has_more: false,
            },
        }
    }

    #[test]
    fn it_says_what_was_done_and_how_often_and_marks_each_line() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the banner", |_| {});
        let line = |is: &FlagEntry| {
            let named = Named::new(&bench.index, &NONE);
            line(&bench.index, named, is, "2m".into(), NOW)
        };
        let mut is = changed(3);
        is.flag.thread = Some(thread);
        let its = line(&is);
        assert_eq!(its.words.as_deref(), Some("Restored 3 times"));
        assert_eq!(its.within.as_deref(), Some("Fix the banner"));
        assert_eq!((its.state, its.can_read), (State::Unread, true));
        assert_eq!(
            its.aloud(),
            "The skill triage was changed, unread, Restored 3 times, in Fix the banner, 2m"
        );
        let proof = its.security.unwrap().proof;
        let marks: Vec<_> = proof[0].text.iter().map(|its| its.mark).collect();
        assert_eq!(marks, [Mark::Removed, Mark::Added, Mark::Same]);
        assert_eq!(line(&changed(1)).words.as_deref(), Some("Restored"));
        let mut copy = changed(2);
        copy.flag.did = None;
        assert_eq!(line(&copy).words.as_deref(), Some("2 times"));
    }

    #[test]
    fn where_a_key_was_used_says_how_long_ago() {
        let at = |at_ms| Evidence {
            name: "192.0.2.7".into(),
            word: "Signed in".into(),
            at_ms: Some(at_ms),
            text: vec![],
        };
        let all = [at(NOW - 120_000), at(NOW)];
        let words = proof(&all, NOW).into_iter().map(|its| its.word);
        let words: Vec<_> = words.collect();
        assert_eq!(words, ["Signed in 2m ago", "Signed in just now"]);
    }
}
