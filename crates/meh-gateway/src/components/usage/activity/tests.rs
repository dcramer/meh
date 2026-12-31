use crate::{
    components::usage::{Book, Knows},
    store::Store,
};
use meh_link::api::{
    activity::{Activity, GetActivity},
    usage::{Did, Ended, Made, Periods, TurnUsed},
};
use meh_proto::{
    event::{ModelChoice, Usage},
    id::{ProjectId, SpaceId},
    thread::TurnPause,
    usage_totals::UsageTotals,
};
use meh_testing::TestDir;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Debug,
    str::FromStr,
};

const HOUR: u64 = 60 * 60 * 1000;

fn id<T: FromStr<Err: Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn asks(starts: &[u64]) -> GetActivity {
    GetActivity {
        chat: None,
        knows_chats: true,
        since: Periods::starting(starts.to_vec()).unwrap(),
        until_ms: None,
        focus_from_ms: None,
        focus_until_ms: None,
        project: None,
        profile: None,
        model: None,
        device: None,
    }
}

fn used(output: u64) -> Usage {
    Usage {
        output,
        ..Usage::default()
    }
}

fn turn(number: u64, thread: u64, ended_ms: u64, usage: impl Into<UsageTotals>) -> TurnUsed {
    TurnUsed {
        number,
        thread: id(thread),
        parent: None,
        seq: number,
        target: id::<ProjectId>(1).into(),
        profile: id(1),
        choice: ModelChoice {
            model: "chosen".into(),
            effort: None,
        },
        began_ms: ended_ms - 1000,
        ended_ms,
        end: Ended::Finished,
        usage: usage.into(),
        by_itself: false,
        rests: vec![],
        pull_request: None,
        did: Some(Did {
            messages: 1,
            steps: 4,
            ..Did::default()
        }),
        made: None,
    }
}

fn book(folder: &TestDir) -> Book {
    let path = folder.join("gateway.db");
    drop(Store::open(&path).unwrap());
    Book::open(&path).unwrap()
}

fn knows_nothing() -> Knows {
    Knows {
        parents: HashMap::new(),
        same_key: HashMap::new(),
    }
}

fn look(book: &Book, asked: &GetActivity) -> Activity {
    book.activity(asked, &knows_nothing()).unwrap()
}

#[test]
fn a_turn_of_two_models_counts_its_work_once_and_each_models_tokens() {
    let folder = TestDir::new();
    let book = book(&folder);
    let by_model = [("big".to_owned(), used(30)), ("small".to_owned(), used(5))];
    let two = UsageTotals {
        all: used(35),
        by_model: by_model.into(),
    };
    let rested = TurnUsed {
        rests: vec![TurnPause {
            from_ms: HOUR - 900,
            to_ms: Some(HOUR - 500),
            for_you: true,
        }],
        ..turn(1, 1, HOUR, two)
    };
    let turns = [rested, turn(2, 2, 3 * HOUR, used(7))];
    book.take(id(1), "a", &turns).unwrap();
    let found = look(&book, &asks(&[0, 2 * HOUR]));
    assert_eq!((found.all.work_ms, found.all.tokens), (1600, 42));
    assert_eq!((found.all.messages, found.all.threads), (2, 2));
    assert_eq!((found.details.turns, found.details.steps), (2, 8));
    let tokens: Vec<_> = found.periods.iter().map(|its| its.tokens).collect();
    assert_eq!(tokens, [35, 7]);
    let models = found.models.iter();
    let models: Vec<_> = models
        .map(|its| (its.id.as_str(), its.amounts.tokens, its.amounts.messages))
        .collect();
    assert_eq!(models, [("big", 30, 1), ("chosen", 7, 1), ("small", 5, 0)]);
    let only = GetActivity {
        model: Some("chosen".into()),
        ..asks(&[0])
    };
    assert_eq!(look(&book, &only).all.tokens, 7);
}

#[test]
fn an_older_copy_of_a_turn_doesnt_take_away_what_is_known_of_it() {
    let folder = TestDir::new();
    let book = book(&folder);
    let made = Made {
        commits: 2,
        added: 9,
        removed: 1,
    };
    let whole = TurnUsed {
        made: Some(made),
        pull_request: Some(12),
        ..turn(1, 1, HOUR, used(3))
    };
    let older = TurnUsed {
        did: None,
        ..turn(1, 1, HOUR, used(3))
    };
    let one = id(1);
    book.take(one, "a", &[whole]).unwrap();
    book.take(one, "b", &[older]).unwrap();
    let found = look(&book, &asks(&[0]));
    assert_eq!((found.all.commits, found.details.steps), (2, 4));
    assert_eq!((found.details.added, found.details.removed), (9, 1));
    assert_eq!(found.details.turns, 1);
}

#[test]
fn whether_a_turn_was_blocked_is_known_only_of_those_that_said_so() {
    let folder = TestDir::new();
    let book = book(&folder);
    let said = |number, was_blocked| TurnUsed {
        did: Some(Did {
            steps: 4,
            was_blocked,
            ..Did::default()
        }),
        ..turn(number, number, HOUR, used(3))
    };
    let turns = [said(1, Some(true)), said(2, Some(false)), said(3, None)];
    let known = || {
        let its = look(&book, &asks(&[0])).details;
        (
            its.turns,
            its.turns_blocked,
            its.turns_with_blocks_counted,
            its.steps,
        )
    };
    book.take(id(1), "a", &turns).unwrap();
    assert_eq!(known(), (3, 1, 2, 12));
    book.take(id(1), "b", &[said(1, None)]).unwrap();
    assert_eq!(known(), (3, 1, 2, 12), "an older copy takes nothing away");
    book.take(id(1), "c", &[said(3, Some(true))]).unwrap();
    assert_eq!(known(), (3, 2, 3, 12), "a newer copy teaches it");
}

#[test]
fn another_turn_in_the_place_of_one_doesnt_get_what_that_one_did() {
    let folder = TestDir::new();
    let book = book(&folder);
    let other = TurnUsed {
        did: None,
        ..turn(1, 1, 2 * HOUR, used(3))
    };
    book.take(id(1), "a", &[turn(1, 1, HOUR, used(3))]).unwrap();
    book.take(id(1), "b", &[other]).unwrap();
    let details = look(&book, &asks(&[0])).details;
    assert_eq!((details.turns, details.turns_counted), (1, 0));
}

#[test]
fn what_was_never_counted_isnt_counted_as_nothing() {
    let folder = TestDir::new();
    let book = book(&folder);
    let old = TurnUsed {
        did: None,
        ..turn(1, 1, HOUR, used(3))
    };
    let turns = [old, turn(2, 1, HOUR, used(3))];
    book.take(id(1), "a", &turns).unwrap();
    let details = look(&book, &asks(&[0])).details;
    assert_eq!((details.turns, details.turns_counted), (2, 1));
    assert_eq!(details.turns_with_commits_counted, 0);
}

#[test]
fn a_family_counts_under_the_thread_on_top_and_a_circle_ends() {
    let folder = TestDir::new();
    let book = book(&folder);
    let below = |number, thread, parent| TurnUsed {
        parent: Some(id(parent)),
        ..turn(number, thread, HOUR, used(1))
    };
    let turns = [turn(1, 1, HOUR, used(1)), below(2, 3, 2), below(3, 8, 9)];
    let circle = below(4, 9, 8);
    book.take(id(1), "a", &turns).unwrap();
    book.take(id(1), "a", &[circle]).unwrap();
    let not_ended = Knows {
        parents: HashMap::from([(id(2), Some(id(1)))]),
        ..knows_nothing()
    };
    let found = book.activity(&asks(&[0]), &not_ended).unwrap();
    let top = found.threads.iter().find(|it| it.id == id(1));
    assert_eq!(top.unwrap().amounts.threads, 2);
    assert_eq!(found.details.subthreads, 3);
}

#[test]
fn a_threads_work_counts_under_whoever_is_above_it_now() {
    let folder = TestDir::new();
    let book = book(&folder);
    let below = |number, thread, parent| TurnUsed {
        parent: Some(id(parent)),
        ..turn(number, thread, HOUR, used(1))
    };
    let turns = [
        turn(1, 1, HOUR, used(1)),
        turn(2, 2, HOUR, used(1)),
        below(3, 3, 1),
        below(4, 3, 2),
        turn(5, 4, HOUR, used(1)),
    ];
    book.take(id(1), "a", &turns).unwrap();
    let tokens = |now: &[(u64, Option<u64>)]| {
        let now = now.iter();
        let parents = now.map(|(thread, parent)| (id(*thread), parent.map(id)));
        let knows = Knows {
            parents: parents.collect(),
            ..knows_nothing()
        };
        let found = book.activity(&asks(&[0]), &knows).unwrap();
        let threads = found.threads.iter();
        let threads: BTreeMap<_, _> = threads.map(|it| (it.id, it.amounts.tokens)).collect();
        (threads, found.details.subthreads)
    };
    let of = |all: &[(u64, u64)]| all.iter().map(|(it, sum)| (id(*it), *sum)).collect();
    let back_below_the_first = [(3, Some(1)), (4, Some(3))];
    assert_eq!(tokens(&back_below_the_first), (of(&[(1, 4), (2, 1)]), 2));
    let top_level = [(3, None), (4, Some(3))];
    assert_eq!(tokens(&top_level), (of(&[(1, 1), (2, 1), (3, 3)]), 1));
    assert_eq!(tokens(&[]), (of(&[(1, 1), (2, 3), (4, 1)]), 1));
}

#[test]
fn a_clock_that_was_wrong_cant_add_years_of_work() {
    let folder = TestDir::new();
    let book = book(&folder);
    let odd = TurnUsed {
        began_ms: 0,
        ..turn(1, 1, 1_800_000_000_000, used(1))
    };
    book.take(id(1), "a", &[odd]).unwrap();
    assert_eq!(look(&book, &asks(&[0])).all.work_ms, 24 * HOUR);
}

#[test]
fn profiles_with_one_key_are_one() {
    let folder = TestDir::new();
    let book = book(&folder);
    let with = |number, profile| TurnUsed {
        profile: id(profile),
        ..turn(number, number, HOUR, used(1))
    };
    let turns = [with(1, 1), with(2, 2), with(3, 3)];
    book.take(id(1), "a", &turns).unwrap();
    let same = BTreeSet::from([id(1), id(2)]);
    let knows = Knows {
        same_key: HashMap::from([(id(1), same.clone()), (id(2), same)]),
        ..knows_nothing()
    };
    let all = book.activity(&asks(&[0]), &knows).unwrap();
    let profiles = all.profiles.iter();
    let profiles: Vec<_> = profiles.map(|its| (its.id, its.amounts.tokens)).collect();
    assert_eq!(profiles, [(id(1), 2), (id(3), 1)]);
    let second = GetActivity {
        profile: Some(id(2)),
        ..asks(&[0])
    };
    let second = book.activity(&second, &knows).unwrap();
    assert_eq!((second.all.tokens, second.starts), (2, vec![0]));
}

#[test]
fn until_and_focus_scope_totals_without_changing_periods() {
    let folder = TestDir::new();
    let book = book(&folder);
    let priced = Usage {
        output: 40,
        cost_micros: Some(500),
        ..Usage::default()
    };
    let turns = [
        turn(1, 1, HOUR, priced),
        turn(2, 2, 2 * HOUR, used(20)),
        turn(3, 3, 4 * HOUR, used(10)),
    ];
    book.take(id(1), "a", &turns).unwrap();
    let bounded = GetActivity {
        until_ms: Some(3 * HOUR),
        ..asks(&[0, HOUR, 2 * HOUR])
    };
    let found = look(&book, &bounded);
    let period_tokens: Vec<_> = found.periods.iter().map(|it| it.tokens).collect();
    assert_eq!(period_tokens, [0, 40, 20]);
    assert_eq!(found.all.tokens, 60);
    assert_eq!(found.details.priced_tokens, 40);
    assert_eq!(found.details.cost_micros, Some(500));

    let focused = GetActivity {
        until_ms: Some(3 * HOUR),
        focus_from_ms: Some(2 * HOUR),
        focus_until_ms: Some(3 * HOUR),
        ..asks(&[0, HOUR, 2 * HOUR])
    };
    let found = look(&book, &focused);
    let period_tokens: Vec<_> = found.periods.iter().map(|it| it.tokens).collect();
    assert_eq!(period_tokens, [0, 40, 20]);
    assert_eq!(found.all.tokens, 20);
    assert_eq!(found.details.turns, 1);
    assert_eq!(found.details.priced_tokens, 0);
}

#[test]
fn a_turn_in_a_space_is_in_the_total_but_in_no_project() {
    let folder = TestDir::new();
    let book = book(&folder);
    let in_a_space = TurnUsed {
        target: SpaceId::made_at(1).into(),
        ..turn(2, 2, HOUR, used(7))
    };
    let turns = [turn(1, 1, HOUR, used(5)), in_a_space];
    book.take(id(1), "a", &turns).unwrap();
    let found = look(&book, &asks(&[0]));
    assert_eq!((found.all.tokens, found.all.threads), (12, 2));
    let projects = found.projects.iter();
    let projects: Vec<_> = projects.map(|its| its.amounts.tokens).collect();
    assert_eq!((projects, found.part_counts.projects), (vec![5], 1));
    let targets = found.projects_and_chats_total.unwrap();
    assert_eq!((targets.tokens, targets.threads), (5, 1));
}

#[test]
fn space_tokens_are_not_in_the_projects_and_chats_total() {
    let folder = TestDir::new();
    let book = book(&folder);
    let tokens = [20, 15, 15, 15, 10, 10, 10];
    let projects = tokens.into_iter().enumerate().map(|(at, tokens)| TurnUsed {
        target: id::<ProjectId>(at as u64 + 1).into(),
        ..turn(at as u64 + 1, at as u64 + 1, HOUR, used(tokens))
    });
    let in_a_space = TurnUsed {
        target: SpaceId::made_at(1).into(),
        ..turn(8, 8, HOUR, used(7))
    };
    let turns: Vec<_> = projects.chain([in_a_space]).collect();
    book.take(id(1), "a", &turns).unwrap();
    let found = look(&book, &asks(&[0]));
    assert_eq!(found.all.tokens, 102);
    let targets = found.projects_and_chats_total.unwrap();
    assert_eq!(targets.tokens, 95);
    assert_eq!(targets.threads, 7);
}
