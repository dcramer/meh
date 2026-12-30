use super::{Local, STEPS, Step, inbox::Body};
use meh_link::{api::usage::TurnUsed, shared::Profile};
use meh_proto::{
    event::{
        Awaited, CutOff, Event, EventKind, PermissionEnd, ReplyPart, ReplyTarget, StepMcpSource,
        SuggestionEnd, TurnEnd,
    },
    pr::{Dropped, PrDetail},
    thread::{Summary, WaitsForYou},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    any::TypeId,
    collections::{BTreeMap, BTreeSet, HashSet},
};
use ts_rs::{Config, TS, TypeVisitor};

const AT_FIRST: &str = include_str!("schema_compat_tests/at_first.txt");

type Kinds = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
struct Saved {
    seen: HashSet<TypeId>,
    reads_any: HashSet<TypeId>,
    kinds: Kinds,
}

impl Saved {
    fn reads_any<T: TS + DeserializeOwned + 'static>(mut self, later: Value) -> Self {
        let read = serde_json::from_value::<T>(later);
        assert!(
            read.is_ok(),
            "{} has no catch-all",
            T::ident(&Config::new())
        );
        self.reads_any.insert(TypeId::of::<T>());
        self
    }

    fn with<T: TS + 'static>(mut self) -> Self {
        self.visit::<T>();
        self
    }
}

impl TypeVisitor for Saved {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if !self.seen.insert(TypeId::of::<T>()) {
            return;
        }
        let is_read = self.reads_any.contains(&TypeId::of::<T>());
        if T::output_path().is_some() && T::IS_ENUM && !is_read {
            let config = Config::new();
            let kinds = kinds_in(&T::inline(&config));
            self.kinds
                .entry(T::ident(&config))
                .or_default()
                .extend(kinds);
        }
        T::visit_dependencies(self);
        T::visit_generics(self);
    }
}

fn kinds_in(body: &str) -> Vec<String> {
    let (mut kinds, mut depth, mut from) = (vec![], 0_usize, 0);
    let ends = body.char_indices().filter(|(_, c)| {
        match c {
            '{' | '(' | '<' | '[' => depth += 1,
            '}' | ')' | '>' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        *c == '|' && depth == 0
    });
    let ends: Vec<_> = ends.map(|(at, _)| at).chain([body.len()]).collect();
    for end in ends {
        kinds.push(kind_of(&body[from..end]));
        from = end + 1;
    }
    kinds
}

fn kind_of(one: &str) -> String {
    let mut words = one.split('"').skip(1).step_by(2);
    let first = words.next().unwrap_or(one.trim());
    let is_a_tag = one.contains(&format!("\"{first}\": \""));
    let kind = words.next().filter(|_| is_a_tag);
    kind.unwrap_or(first).to_owned()
}

fn new_ones(kinds: &Kinds, steps: &[Step]) -> Vec<String> {
    let since = steps.iter().filter_map(|step| match step {
        Step::Saves(kinds) => Some(kinds.iter().copied()),
        _ => None,
    });
    let known: BTreeSet<_> = AT_FIRST.lines().chain(since.flatten()).collect();
    let all = kinds.iter().flat_map(|(name, its)| {
        let its = its.iter();
        its.map(move |kind| format!("{name}: {kind}"))
    });
    all.filter(|kind| !known.contains(kind.as_str())).collect()
}

#[test]
fn a_new_kind_is_only_saved_after_a_step_so_going_back_restores_what_the_older_one_can_read() {
    let later = || json!("a_kind_from_later");
    let now = Saved::default()
        .reads_any::<Awaited>(json!({"what": later()}))
        .reads_any::<CutOff>(later())
        .reads_any::<Dropped>(later())
        .reads_any::<PermissionEnd>(later())
        .reads_any::<WaitsForYou>(later())
        .reads_any::<EventKind>(json!({"kind": later()}))
        .reads_any::<ReplyTarget>(json!({"is": later()}))
        .reads_any::<ReplyPart>(json!({"is": later()}))
        .reads_any::<StepMcpSource>(json!({"kind": later()}))
        .reads_any::<SuggestionEnd>(json!({"end": later()}))
        .with::<Event>()
        .with::<EventKind>()
        .with::<TurnEnd>()
        .with::<Profile>()
        .with::<Summary>()
        .with::<Local>()
        .with::<Body>()
        .with::<PrDetail>()
        .with::<TurnUsed>()
        .kinds;
    let new = new_ones(&now, &STEPS);
    assert!(
        new.is_empty(),
        "an older mehd can't read these. Add Step::Saves(&{new:?}) to the end of STEPS"
    );
}

#[test]
fn the_kinds_of_each_sort_of_type_are_found() {
    assert_eq!(kinds_in(r#""a" | "b""#), ["a", "b"]);
    let tagged = r#"{ "kind": "one", of: "x" | "y", } | { "kind": "two" }"#;
    assert_eq!(kinds_in(tagged), ["one", "two"]);
    assert_eq!(
        kinds_in(r#""host" | { "sandbox": Lodging }"#),
        ["host", "sandbox"]
    );
}

#[test]
fn a_kind_is_new_until_a_step_names_it() {
    let kinds = Kinds::from([("LivesIn".into(), ["host", "later"].map(Into::into).into())]);
    assert_eq!(new_ones(&kinds, &[]), ["LivesIn: later"]);
    assert_eq!(
        new_ones(&kinds, &[Step::Saves(&["LivesIn: later"])]),
        [""; 0]
    );
}
