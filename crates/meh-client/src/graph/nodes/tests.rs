use super::super::{moments, newest};
use super::*;
use crate::sidebar::tests::Bench;
use meh_proto::{
    event::{FileChange, PlanItem, PlanStatus},
    id::QuestionId,
    thread::{Did, Span, Started, Summary},
};
use meh_testing::Pretend as _;

const MINUTE: u64 = 60_000;

struct Canvas {
    bench: Bench,
    boxes: Vec<GraphBox>,
    trails: Trails,
    folds: Opens,
    only_what_runs: bool,
    at_ms: Option<u64>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            bench: Bench::new(),
            boxes: vec![],
            trails: Trails::new(),
            folds: Opens::new(),
            only_what_runs: false,
            at_ms: None,
        }
    }

    fn has(
        &mut self,
        title: &str,
        below: Option<ThreadId>,
        is: impl FnOnce(&mut Summary),
    ) -> ThreadId {
        let thread = self.bench.thread(title, is);
        self.boxes.push(GraphBox {
            thread: Some(thread),
            below: below.map(|below| below.to_string()),
            ..GraphBox::default()
        });
        thread
    }

    fn seen<T>(&self, look: impl FnOnce(&Seen) -> T) -> T {
        look(&Seen {
            index: &self.bench.index,
            showing: &Showing::default(),
            answers: &Answers::memory(),
            trails: &self.trails,
            folds: &self.folds,
            only_what_runs: self.only_what_runs,
            at_ms: self.at_ms,
            now_ms: 60 * MINUTE,
        })
    }

    fn nodes(&self) -> Vec<Node> {
        self.seen(|seen| nodes(seen, &self.boxes))
    }

    fn lines(&self) -> Vec<String> {
        let nodes = self.nodes();
        let depth = |at: usize| {
            let up = std::iter::successors(nodes[at].above, |it| nodes[*it].above);
            up.count()
        };
        let line = |(at, node): (usize, &Node)| {
            let folded = if node.is_folded == Some(true) {
                " +"
            } else {
                ""
            };
            format!("{}{}{folded}", "  ".repeat(depth(at)), node.title)
        };
        nodes.iter().enumerate().map(line).collect()
    }
}

fn runs(summary: &mut Summary) {
    summary.pretend("running", true);
}

fn fails(summary: &mut Summary) {
    summary.pretend("failed", true);
    summary.said = Some("Overloaded".into());
}

fn asks_you(summary: &mut Summary) {
    summary.question = Some(QuestionId::made_at(1));
    summary.said = Some("Which one?".into());
    summary.asked = "Which one?".into();
    summary.choices = vec!["This".into(), "That".into()];
}

fn did(what: &str, kind: StepKind, is_going: bool) -> Did {
    Did {
        id: what.into(),
        kind,
        what: what.into(),
        about: None,
        from_ms: 1,
        to_ms: (!is_going).then_some(2),
        failed: false,
        result: None,
    }
}

fn part(id: u64, what: &str, is_going: bool) -> Part {
    Part {
        id,
        what: what.into(),
        from_ms: id * MINUTE,
        to_ms: (!is_going).then_some((id + 1) * MINUTE),
        steps: vec![did("src/cart.rs", StepKind::Read, is_going)],
        ..Part::default()
    }
}

fn ask(id: u64, text: &str, parts: Vec<Part>) -> Ask {
    let ends = parts.iter().map(|part| part.to_ms);
    let to_ms = ends.collect::<Option<Vec<_>>>();
    Ask {
        id,
        text: text.into(),
        from_ms: id * MINUTE,
        to_ms: to_ms.map(|ends| ends.into_iter().max().unwrap_or(id * MINUTE)),
        parts,
        ..Ask::default()
    }
}

fn asked(asks: Vec<Ask>) -> Trail {
    Trail {
        seq: 1,
        asks,
        ..Trail::default()
    }
}

#[test]
fn it_goes_from_the_thread_to_what_you_asked_to_steps_to_the_threads_they_started() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    let api = canvas.has("Cart API", Some(top), runs);
    let stray = canvas.has("Stray", Some(top), runs);
    let mut trail = asked(vec![
        ask(1, "Look at it", vec![part(1, "Read it", false)]),
        ask(
            3,
            "Build it",
            vec![part(3, "Plan", false), part(4, "Split it up", true)],
        ),
    ]);
    trail.started.push(Started {
        thread: api,
        ask: 3,
        part: 4,
        at_ms: 4 * MINUTE,
    });
    canvas.trails.insert(top, trail);
    let its = vec![part(5, "Prices", true)];
    let trail = asked(vec![ask(5, "A long prompt from the agent", its)]);
    canvas.trails.insert(api, trail);
    assert_eq!(
        canvas.lines(),
        [
            "Checkout",
            "  Look at it +",
            "  Build it",
            "    Plan",
            "    Split it up",
            "      Cart API",
            "        Prices",
            "  Stray",
        ]
    );
    let nodes = canvas.nodes();
    assert_eq!(nodes[4].detail, "Reading cart.rs");
    assert_eq!(nodes[3].detail, "Read 1 file");
    assert!(nodes[1].leads == Leads::Nowhere && nodes[2].leads == Leads::ToWork);
    assert_eq!(nodes[7].thread, Some(stray));
    canvas.folds.insert(nodes[1].id.clone(), false);
    canvas.folds.insert(nodes[2].id.clone(), true);
    let folded = canvas.nodes();
    assert_eq!(folded[3].hides, Is::Going);
    assert_eq!(canvas.lines()[2], "    Read it");
}

#[test]
fn many_finished_threads_are_ticks_and_whats_left_is_in_front() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Gateway", None, runs);
    let done: Vec<_> = (0..32)
        .map(|at| canvas.has(&format!("Step {at}"), Some(top), |_| {}))
        .collect();
    let last = canvas.has("The rest", Some(top), runs);
    let started = |thread: &ThreadId| Started {
        thread: *thread,
        ask: 1,
        part: 1,
        at_ms: MINUTE,
    };
    let mut trail = asked(vec![ask(1, "Build it", vec![part(1, "Start them", true)])]);
    trail.started = done.iter().chain([&last]).map(started).collect();
    canvas.trails.insert(top, trail);
    let nodes = canvas.nodes();
    let titles: Vec<_> = nodes.iter().map(|node| node.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Gateway", "Build it", "Start them", "The rest", "Done"]
    );
    assert_eq!(nodes[4].ticks.len(), 32);
    assert_eq!(nodes[4].above, Some(1));
    let wants = canvas.seen(|seen| wants(seen, &canvas.boxes, Some(done[3])));
    assert_eq!(wants, [done[3], last], "none of the finished ones");
}

#[test]
fn a_question_comes_with_its_answers_and_leads_all_the_way_to_it() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    canvas.has("Works", Some(top), runs);
    let cart = canvas.has("Cart page", Some(top), asks_you);
    canvas.has("Webhooks", Some(top), fails);
    let nodes = canvas.nodes();
    let of = |title: &str| nodes.iter().find(|node| node.title == title).unwrap();
    let asks = of("Cart page").asks.as_ref().unwrap();
    assert_eq!(asks.choices, ["This", "That"]);
    assert_eq!(of("Cart page").aloud(), "Cart page, needs you, Which one?");
    assert_eq!(of("Checkout").leads, Leads::ToYou);
    assert_eq!(of("Webhooks").detail, "Overloaded");
    let shown = newest(&nodes).into_iter().map(|at| nodes[at].thread);
    assert_eq!(shown.collect::<Vec<_>>(), [Some(top), Some(cart)]);
}

#[test]
fn it_begins_at_whats_running_and_can_show_only_that() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    canvas.has("Failed", Some(top), fails);
    let its = vec![part(1, "Old", false), part(2, "New", true)];
    canvas
        .trails
        .insert(top, asked(vec![ask(1, "Build it", its)]));
    let nodes = canvas.nodes();
    let shown = newest(&nodes).into_iter().map(|at| &nodes[at].title);
    assert_eq!(shown.collect::<Vec<_>>(), ["Build it", "New"]);
    canvas.only_what_runs = true;
    assert_eq!(canvas.lines(), ["Checkout", "  Build it", "    New"]);
}

#[test]
fn older_steps_are_one_card_until_somebody_opens_it() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    let parts = (1..=7).map(|at| part(at, &format!("Step {at}"), at == 7));
    let trail = asked(vec![ask(1, "Build it", parts.collect())]);
    canvas.trails.insert(top, trail);
    let lines = canvas.lines();
    assert_eq!(
        lines[2..],
        [
            "    Earlier steps",
            "    Step 5",
            "    Step 6",
            "    Step 7"
        ]
    );
    let id = canvas.nodes()[2].id.clone();
    canvas.folds.insert(id, false);
    assert_eq!(canvas.lines().len(), 9);
}

#[test]
fn a_step_shows_what_it_changed_and_how_it_went() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    let mut its = part(1, "", false);
    its.files.push(FileChange {
        path: "src/cart.rs".into(),
        added: 4,
        removed: 1,
    });
    its.steps.push(Did {
        result: Some("41 passed".into()),
        ..did("cargo test", StepKind::Run, false)
    });
    its.helpers.push(Helper {
        id: "h".into(),
        what: "Find it".into(),
        to_ms: Some(MINUTE),
        found: Some("11 calls.".into()),
        ..Helper::default()
    });
    let mut trail = asked(vec![ask(1, "Build it", vec![its])]);
    let step = |text: &str, status| PlanItem {
        text: text.into(),
        status,
    };
    trail.plan = vec![step("One", PlanStatus::Doing)];
    canvas.trails.insert(top, trail);
    let nodes = canvas.nodes();
    let edit = &nodes[2];
    assert_eq!(edit.kind, Kind::Edits);
    assert_eq!(edit.title, "Changed cart.rs");
    assert_eq!(edit.body, "41 passed");
    assert_eq!(nodes[0].plan.len(), 1);
    assert_eq!(edit.is_folded, Some(true), "its helper is done");
    canvas.folds.insert(edit.id.clone(), false);
    let helper = &canvas.nodes()[3];
    assert_eq!((helper.kind, helper.is), (Kind::Helper, Is::Done));
    assert_eq!(helper.body, "11 calls.");
}

#[test]
fn it_can_show_how_things_were_earlier() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, |_| {});
    let mut trail = asked(vec![
        ask(2, "Build it", vec![part(2, "Plan", false)]),
        ask(20, "Ship it", vec![part(20, "Push", false)]),
    ]);
    let span = |is, from: u64, to: u64| Span {
        is,
        from_ms: from * MINUTE,
        to_ms: Some(to * MINUTE),
    };
    trail.spans = vec![
        span(Spent::Working, 2, 3),
        span(Spent::Asking, 3, 20),
        span(Spent::Working, 20, 21),
    ];
    canvas.trails.insert(top, trail);
    let mut then = |minutes: f64| {
        canvas.at_ms = Some((minutes * MINUTE as f64) as u64);
        let nodes = canvas.nodes();
        let its = nodes.iter().map(|node| (node.title.clone(), node.is));
        its.collect::<Vec<_>>()
    };
    let is = |title: &str, is| (title.to_owned(), is);
    assert_eq!(
        then(2.5),
        [
            is("Checkout", Is::Going),
            is("Build it", Is::Plain),
            is("Plan", Is::Going)
        ]
    );
    assert_eq!(then(10.)[0], is("Checkout", Is::Asks));
    assert_eq!(then(10.).len(), 3);
    assert_eq!(then(30.)[0], is("Checkout", Is::Done));
    let bars = canvas.seen(|seen| moments(seen, &canvas.boxes));
    assert_eq!(bars.bars.len(), 3);
    assert!(bars.bars[1].asks && bars.bars.iter().all(|bar| bar.lane == 0));
    assert_eq!(bars.at(1.), None, "the end is now");
    let half = bars.at(0.5).unwrap();
    assert!((bars.part(half) - 0.5).abs() < 0.001);
}

#[test]
fn an_extensions_own_box_is_as_it_says_and_a_circle_is_at_the_top() {
    let mut canvas = Canvas::new();
    let own = |id: &str, below: Option<&str>| GraphBox {
        id: Some(id.into()),
        below: below.map(str::to_owned),
        title: id.to_uppercase(),
        detail: "Next week".into(),
        ..GraphBox::default()
    };
    let gone = GraphBox {
        thread: Some(ThreadId::made_at(99)),
        ..GraphBox::default()
    };
    canvas.boxes = vec![
        own("a", Some("b")),
        own("b", Some("a")),
        own("c", Some("a")),
        own("c", None),
        own("d", Some("gone")),
        gone,
    ];
    assert_eq!(canvas.lines(), ["A", "  C", "B", "D"]);
    let nodes = canvas.nodes();
    assert_eq!((nodes[0].kind, nodes[0].is), (Kind::Plain, Is::Plain));
    assert_eq!(nodes[1].detail, "Next week");
}
