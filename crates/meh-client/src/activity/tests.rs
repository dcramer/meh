use super::*;
use meh_link::api::activity::Details;
use std::{fmt::Debug, str::FromStr};

const NOW: u64 = 1_797_976_000_000;

fn fixed<T: FromStr<Err: Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn amounts(tokens: u64, commits: u64) -> Amounts {
    Amounts {
        tokens,
        commits,
        ..Amounts::default()
    }
}

#[test]
fn each_range_can_be_asked_for_and_starts_when_a_quarter_hour_does() {
    for range in Range::ALL {
        let asked = Asked {
            range,
            ..Asked::default()
        };
        let since = asked.request(NOW).since;
        assert!(since.starts().iter().all(|at| at % (15 * 60 * 1000) == 0));
        assert!(*since.starts().last().unwrap() <= NOW, "{range:?}");
    }
    assert_eq!(Range::Month.starts(NOW).len(), 30);
    assert_eq!(Range::Year.starts(NOW).len(), 52);
}

#[test]
fn rows_go_by_whats_measured_and_leave_out_nothings() {
    let part = |id, name: Option<&str>, amounts| Part {
        id: fixed(id),
        name: name.map(str::to_owned),
        amounts,
    };
    let found = Activity {
        projects: vec![
            part(1, Some("api"), amounts(100, 0)),
            part(2, None, amounts(50, 8)),
        ],
        ..Activity::default()
    };
    let asked = Asked::default();
    let named = |measure| {
        let rows = rows(&found, &asked, By::Project, measure).into_iter();
        rows.map(|row| (row.name, row.share)).collect::<Vec<_>>()
    };
    let tokens = [("api".to_owned(), 1.), ("Removed".to_owned(), 0.5)];
    assert_eq!(named(Measure::Tokens), tokens);
    assert_eq!(named(Measure::Commits), [("Removed".to_owned(), 1.)]);
    let first = rows(&found, &asked, By::Project, Measure::Tokens).remove(0);
    let only = Asked {
        project: Some(fixed(1)),
        ..asked
    };
    assert_eq!(first.opens, Opens::Only(Box::new(only)));
}

#[test]
fn all_begins_with_the_first_month_that_has_something() {
    let mut periods = vec![Amounts::default(); MONTHS];
    periods[117] = amounts(5, 0);
    periods[119] = amounts(10, 0);
    let found = Activity {
        starts: Range::All.starts(NOW),
        periods,
        ..Activity::default()
    };
    assert_eq!(
        bars(&found, Measure::Commits).len(),
        12,
        "when all are empty"
    );
    let bars = bars(&found, Measure::Tokens);
    let shares: Vec<_> = bars.iter().map(|bar| bar.share).collect();
    assert_eq!(shares, [0.5, 0., 1.]);
    assert!(bars.iter().all(|bar| bar.mark.is_some()));
}

#[test]
fn an_old_answer_keeps_its_own_dates() {
    for range in Range::ALL {
        let starts = range.starts(NOW);
        assert_eq!(Range::of(&starts), range);
        let mut periods = vec![Amounts::default(); starts.len()];
        *periods.last_mut().unwrap() = amounts(5, 0);
        let last = *starts.last().unwrap();
        let found = Activity {
            starts,
            periods,
            ..Activity::default()
        };
        let says = bars(&found, Measure::Tokens).pop().unwrap().says;
        assert!(says.ends_with(&range.says(last)), "{says}");
    }
}

#[test]
fn it_says_whats_not_known_and_shows_no_zeros_for_it() {
    let details = Details {
        turns: 4,
        turns_counted: 0,
        ..Details::default()
    };
    let mut found = Activity {
        details,
        ..Activity::default()
    };
    assert_eq!(agent_facts(&found).len(), 2);
    let says = [
        "Steps and messages aren't known for 100% of turns",
        "Commits aren't known for 100% of turns",
    ];
    assert_eq!(whats_missing(&found), says);
    for measure in [Measure::Messages, Measure::Commits] {
        assert_eq!(headline(&found, measure), "–");
        assert_eq!(beside(&found, measure), "not counted yet");
    }
    found.details.turns_counted = 4;
    found.details.turns_with_commits_counted = 1;
    assert_eq!(headline(&found, Measure::Commits), "0");
    assert_eq!(beside(&found, Measure::Commits), "+0 −0");
    assert_eq!(agent_facts(&found).len(), 6);
    let says = "Commits aren't known for 75% of turns";
    assert_eq!(whats_missing(&found), [says]);
}

#[test]
fn it_says_how_many_turns_were_blocked_of_those_its_known_for() {
    let blocked = |turns_blocked, turns_with_blocks_counted| {
        let details = Details {
            turns: 4000,
            turns_counted: 4000,
            turns_with_commits_counted: 4000,
            turns_blocked,
            turns_with_blocks_counted,
            ..Details::default()
        };
        let found = Activity {
            details,
            ..Activity::default()
        };
        let mut facts = agent_facts(&found).into_iter();
        let fact = facts.find(|(name, _)| *name == "Turns blocked by safeguards");
        (fact.map(|(_, says)| says), whats_missing(&found))
    };
    let says = |says: &str| Some(says.to_owned());
    assert_eq!(blocked(0, 0), (None, vec![]));
    assert_eq!(blocked(0, 4000), (says("0%"), vec![]));
    assert_eq!(blocked(1, 4000), (says("under 0.1%"), vec![]));
    assert_eq!(blocked(12, 4000), (says("0.3%"), vec![]));
    let unknown = "Blocks by safeguards aren't known for 75% of turns".to_owned();
    assert_eq!(blocked(3, 1000), (says("0.3%"), vec![unknown]));
    let unknown = "Blocks by safeguards aren't known for over 99% of turns".to_owned();
    assert_eq!(blocked(1, 1), (says("100%"), vec![unknown]));
}

#[test]
fn an_answer_is_old_once_a_thread_moved() {
    let mut bench = crate::sidebar::tests::Bench::new();
    let [one, other] = ["One", "Other"].map(|title| bench.thread(title, |_| ()));
    let child = bench.thread("Child", |its| its.parent = Some(one));
    let mut version = |parent| {
        bench.index.threads.get_mut(&child).unwrap().summary.parent = parent;
        Asked::default().version(&bench.index)
    };
    let [below_one, below_other, top_level] = [Some(one), Some(other), None].map(&mut version);
    assert_ne!(below_one, below_other);
    assert_ne!(below_one, top_level);
}
