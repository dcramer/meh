use super::*;
use crate::gateway::bench::summary;
use meh_link::api::worked::WorkedPart;
use meh_proto::{
    event::{Awaited, Checks, FileChange, PrState, PrStatus, PullRequest, Wait},
    id::{DeviceId, ProfileId, ProjectId, WaitId},
    thread::{Ask, Spent, Status},
};

fn id(at: usize) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn listed(at: usize, is: State) -> Listed {
    let summary = summary(ProfileId::made_at(1));
    let mut its = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
    its.summary.title = format!("Thread {at}");
    its.summary.last_active_ms = at as u64;
    its.status = Status {
        is,
        ..Status::default()
    };
    its
}

fn index(all: impl IntoIterator<Item = (usize, Listed)>) -> Index {
    let threads = all.into_iter().map(|(at, listed)| (id(at), listed));
    Index {
        threads: threads.collect(),
        ..Index::default()
    }
}

fn below(thread: usize, above: impl Into<Option<usize>>) -> Shows {
    Shows {
        thread: id(thread),
        below: above.into().map(id),
    }
}

fn step(name: usize, kind: StepKind, what: &str, to_ms: Option<u64>) -> Did {
    Did {
        id: name.to_string(),
        kind,
        what: what.to_owned(),
        about: None,
        from_ms: name as u64,
        to_ms,
        failed: false,
        result: None,
    }
}

fn part(at: u64, what: &str) -> Part {
    Part {
        id: at,
        what: what.to_owned(),
        from_ms: at,
        to_ms: Some(at + 1),
        ..Part::default()
    }
}

fn trail(parts: Vec<Part>) -> Trail {
    let ask = Ask {
        text: "Make it work".to_owned(),
        parts,
        ..Ask::default()
    };
    Trail {
        asks: vec![ask],
        ..Trail::default()
    }
}

fn draws(index: &Index, shows: &[Shows], trails: Vec<(usize, Trail)>) -> Worked {
    let trails = trails.into_iter();
    let trails = trails
        .map(|(at, trail)| (id(at), Arc::new(trail)))
        .collect();
    overview(Heads::of(index, shows), &trails)
}

fn one(listed: Listed, trail: Trail) -> Work {
    let index = index([(1, listed)]);
    let mut worked = draws(&index, &[below(1, None)], vec![(1, trail)]);
    worked.items.remove(0)
}

fn words(long: usize, at: usize) -> String {
    let all = format!("{at} Look into why the checkout takes longer than it did ");
    let all = all.repeat(long / all.len() + 1);
    all.chars().take(long).collect()
}

fn full(at: usize, (asks, parts, steps): (usize, usize, usize), long: usize) -> Trail {
    let base = 1_766_600_000_000 + at as u64 * 1000;
    let did = |name: usize| Did {
        about: Some(words(long / 2, name)),
        from_ms: base + name as u64 * 1000,
        result: Some(words(long / 2, name)),
        ..step(
            name,
            KINDS[name % KINDS.len()],
            &words(long, name),
            Some(base + name as u64 * 1000 + 900),
        )
    };
    let file = |file: usize| FileChange {
        path: format!("src/{}/{file}.rs", words(long / 3, file)),
        added: 120,
        removed: 40,
    };
    let part = |name: usize| Part {
        from_ms: base + name as u64 * 1000,
        to_ms: Some(base + name as u64 * 1000 + 900),
        earlier: 3,
        steps: (name..steps).step_by(parts).map(did).collect(),
        files: (0..6).map(file).collect(),
        ..part(name as u64 * 7, &words(long, name))
    };
    let ask = |ask: usize| Ask {
        id: ask as u64,
        text: words(long, ask),
        parts: (ask..parts).step_by(asks).map(part).collect(),
        ..Ask::default()
    };
    let span = |span: u64| Span {
        is: Spent::Working,
        from_ms: base + span * 60_000,
        to_ms: Some(base + span * 60_000 + 20_000),
    };
    Trail {
        asks: (0..asks).map(ask).collect(),
        spans: (0..48).map(span).collect(),
        answer: Some(words(long, at)),
        ..Trail::default()
    }
}

#[test]
fn what_goes_on_stays_with_whats_above_it_and_then_the_newest() {
    let is = |at: usize| match at {
        5 => State::Working,
        _ => State::Quiet,
    };
    let index = index((1..=150).map(|at| (at, listed(at, is(at)))));
    let shows: Vec<_> = (1..=150)
        .map(|at| below(at, (at == 5).then_some(3)))
        .collect();
    let worked = draws(&index, &shows, vec![]);
    assert_eq!((worked.items.len(), worked.omitted), (100, 50));
    let there: Vec<_> = worked.items.iter().map(|its| its.thread).collect();
    let expected: Vec<_> = [3, 5].into_iter().chain(53..=150).map(id).collect();
    assert_eq!(there, expected, "in the order that main.ts gave");
}

#[test]
fn whats_below_one_that_isnt_there_or_below_itself_is_below_none() {
    let index = index((1..=5).map(|at| (at, listed(at, State::Quiet))));
    let shows = [
        below(1, 2),
        below(2, 1),
        below(3, 1),
        below(4, 9),
        below(5, 5),
        below(9, None),
        below(3, 4),
    ];
    let worked = draws(&index, &shows, vec![]);
    let above: Vec<_> = worked
        .items
        .iter()
        .map(|its| (its.thread, its.below))
        .collect();
    let none = |at| (id(at), None);
    let expected = [none(1), none(2), (id(3), Some(id(1))), none(4), none(5)];
    assert_eq!((above.as_slice(), worked.omitted), (&expected[..], 0));
}

#[test]
fn an_overview_is_never_larger_than_its_limits() {
    for long in [40, 160, 1000] {
        let index = index((1..=100).map(|at| (at, listed(at, State::Quiet))));
        let shows: Vec<_> = (1..=100)
            .map(|at| below(at, (at > 1).then_some(1)))
            .collect();
        let trails = (1..=100).map(|at| (at, full(at, (20, 40, 80), long)));
        let worked = draws(&index, &shows, trails.collect());
        let bytes = serde_json::to_vec(&worked).unwrap().len();
        assert!(bytes <= Worked::LARGEST, "{long}: {bytes}");
        assert_eq!(worked.items.len() + worked.omitted as usize, 100);
        let of = |count: fn(&Work) -> usize| worked.items.iter().map(count).sum::<usize>();
        let many = of(|its| its.parts.len());
        assert!(many > 0 && many <= Worked::PARTS);
        assert!(of(|its| its.spans.len()) <= Worked::SPANS);
        let all = worked.items.iter();
        assert!(
            all.clone()
                .all(|its| its.parts.len() as u32 + its.omitted_parts == 40)
        );
        assert_eq!(worked.items[0].thread, id(1), "all others are below it");
    }
}

#[test]
fn what_runs_is_there_before_whats_newer_and_over() {
    let mut old = part(1, "Write the parser");
    old.steps = vec![step(1, StepKind::Edit, "src/parser.rs", None)];
    old.to_ms = None;
    let long = "a".repeat(2000);
    let newer = (2..400).map(|at| part(at, &format!("{at} {long}")));
    let all = [old].into_iter().chain(newer).collect();
    let its = one(listed(1, State::Working), trail(all));
    assert_eq!(its.parts[0].title.as_deref(), Some("Write the parser"));
    assert_eq!(its.parts[0].state, PartIs::Going);
    assert_eq!(its.parts[0].now.as_ref().unwrap().what, "src/parser.rs");
    assert!(
        its.parts
            .last()
            .unwrap()
            .title
            .as_deref()
            .unwrap()
            .starts_with("399 ")
    );
    assert_eq!(its.omitted_parts as usize, 399 - its.parts.len());
}

#[test]
fn a_part_says_what_was_done_in_it_and_how_much_isnt_there() {
    let steps = [
        (StepKind::Read, "a.rs"),
        (StepKind::Run, "cargo check"),
        (StepKind::Read, "a.rs"),
        (StepKind::Read, "b.rs"),
    ];
    let steps = steps.into_iter().enumerate();
    let steps: Vec<_> = steps
        .map(|(at, (kind, what))| step(at, kind, what, Some(9)))
        .collect();
    let file = |at| FileChange {
        path: format!("{at}.rs"),
        added: 1,
        removed: 0,
    };
    let whole = Part {
        earlier: 7,
        steps,
        files: (0..5).map(file).collect(),
        ..part(1, "")
    };
    let its = one(
        listed(1, State::Quiet),
        trail(vec![whole.clone(), part(3, "")]),
    );
    let [its] = &its.parts[..] else {
        panic!("one that says nothing is left out: {:?}", its.parts);
    };
    let did: Vec<_> = its.did.iter().map(|it| (it.kind, it.many)).collect();
    assert_eq!(did, [(StepKind::Read, 2), (StepKind::Run, 1)]);
    assert_eq!(its.did[0].last.as_ref().unwrap().what, "b.rs");
    assert_eq!((its.omitted_steps, its.omitted_files), (7, 2));
    let last = its.files.iter().map(|its| &*its.path);
    assert_eq!(last.collect::<Vec<_>>(), ["2.rs", "3.rs", "4.rs"]);
    assert_eq!(its.files.len(), WorkedPart::FILES);

    let listed = listed(1, State::Quiet);
    let all = details(&listed, id(1), Some(&trail(vec![whole])));
    assert_eq!(all.asked.as_deref(), Some("Make it work"));
    assert_eq!((all.parts[0].files.len(), all.parts[0].steps.len()), (5, 4));
    assert_eq!(all.parts[0].omitted_steps, 7);
}

#[test]
fn details_have_what_runs_and_the_newest_within_their_limit() {
    let listed = listed(1, State::Quiet);
    let mut trail = full(1, (50, 200, 150), 600);
    trail.earlier = 11;
    let its = details(&listed, id(1), Some(&trail));
    assert!(serde_json::to_vec(&its).unwrap().len() <= Details::LARGEST);
    assert_eq!(its.parts.len() as u32 + its.omitted_parts, 211);
    let newest = its.parts.iter().map(|its| its.from_ms).max();
    let of_all = trail.asks.iter().flat_map(|ask| &ask.parts);
    assert_eq!(newest, of_all.map(|its| its.from_ms).max());
    let nothing = details(&listed, id(1), None);
    assert_eq!((nothing.parts.len(), nothing.omitted_parts), (0, 0));
}

#[test]
fn spans_that_are_joined_still_say_what_it_does_now() {
    let span = |at: u64, is, to_ms| Span {
        is,
        from_ms: at * 100,
        to_ms,
    };
    let mut all: Vec<_> = (0..9)
        .map(|at| span(at, Spent::Working, Some(at * 100 + 50)))
        .collect();
    all.push(span(9, Spent::Asking, None));
    let few = joined(&all, 3);
    assert_eq!(few.len(), 3);
    assert_eq!(
        (few[0].from_ms, few[2].to_ms, few[2].is),
        (0, None, Spent::Asking)
    );
    assert_eq!(joined(&all, 100), all);
}

#[test]
fn it_says_what_a_thread_waits_for_also_when_that_isnt_on_the_page() {
    let wait = |what, text: &str| Wait {
        id: WaitId::made_at(1),
        what,
        text: text.to_owned(),
        until_ms: 60_000,
    };
    let threads = |all: &[usize]| Awaited::Threads {
        threads: all.iter().map(|at| id(*at)).collect(),
    };
    let works = |at| {
        let mut its = listed(at, State::Working);
        its.status.does = Does::Turn;
        its
    };
    let mut its = listed(1, State::Later);
    its.summary.waits = vec![
        wait(threads(&[2, 3, 4]), ""),
        wait(threads(&[3]), ""),
        wait(threads(&[4]), ""),
        wait(Awaited::Checks { pr: None }, ""),
        wait(Awaited::Time, "the bakery"),
    ];
    its.status.does = Does::Paused;
    its.status.goes_on_ms = Some(9);
    let there = [(1, its), (2, works(2)), (3, works(3))];
    let mut index = index(there);
    index.threads.insert(id(4), listed(4, State::Quiet));
    let worked = draws(&index, &[below(1, None), below(2, 1)], vec![]);
    let expected = [
        WaitsFor::Limit,
        WaitsFor::Threads {
            threads: vec![id(2)],
        },
        WaitsFor::Threads { threads: vec![] },
        WaitsFor::Checks,
        WaitsFor::Other {
            text: "the bakery".to_owned(),
        },
    ];
    assert_eq!(worked.items[0].waits, expected);
    assert_eq!(worked.items[0].until_ms, Some(9));
}

#[test]
fn the_most_urgent_pull_requests_come_first_and_the_rest_are_counted() {
    let pr = |number, state, checks| PullRequest {
        node: String::new(),
        title: String::new(),
        number,
        url: format!("https://git.acme.dev/api/pull/{number}"),
        state,
        checks,
        changes_requested: false,
        status: PrStatus::of(state, checks, false),
    };
    let mut its = listed(1, State::Quiet);
    its.summary.pr = Some(pr(9, PrState::Merged, Checks::Passing));
    let open = (1..=6).map(|number| pr(number, PrState::Open, Checks::Passing));
    let fails = pr(7, PrState::Open, Checks::Failing);
    its.summary.other_prs = open.chain([fails]).collect();
    let work = one(its, Trail::default());
    let numbers: Vec<_> = work.pull_requests.iter().map(|pr| pr.number).collect();
    assert_eq!(numbers, [7, 6, 5, 4, 3]);
    assert_eq!(work.pull_requests[0].status, PrStatus::ChecksFail);
    assert_eq!(work.omitted_pull_requests, 3);
}

#[test]
fn an_answer_a_problem_and_a_question_are_each_a_fact_of_their_own() {
    let mut trail = trail(vec![]);
    trail.answer = Some("It works".to_owned());
    let works = one(listed(1, State::Working), trail.clone());
    assert_eq!((works.answer, works.to_ms), (None, None));
    let mut failed = listed(1, State::Failed);
    failed.status.went = Went::Failed;
    failed.summary.said = Some("The disk is full".to_owned());
    let its = one(failed, trail);
    assert_eq!(its.answer.as_deref(), Some("It works"));
    assert_eq!(its.problem.as_deref(), Some("The disk is full"));
    assert!(its.failed && its.question.is_none() && its.sign_in_to.is_none());
}

#[test]
fn a_revision_is_another_once_anything_that_shows_is_different() {
    let mut index = index((1..=2).map(|at| (at, listed(at, State::Quiet))));
    let of = |index: &Index, seq| revision(index, |_| Some(seq), &[id(1)]);
    let before = of(&index, 1);
    assert_ne!(of(&index, 2), before, "its trail");
    let changes: [fn(&mut Listed); 3] = [
        |its| its.summary.title.push('!'),
        |its| its.status.is_away = true,
        |its| its.summary.seq += 1,
    ];
    for change in changes {
        let mut other = index.clone();
        change(other.threads.get_mut(&id(1)).unwrap());
        assert_ne!(of(&other, 1), before);
    }
    index.threads.get_mut(&id(2)).unwrap().summary.seq += 1;
    assert_eq!(of(&index, 1), before, "it isn't on the page");
}
