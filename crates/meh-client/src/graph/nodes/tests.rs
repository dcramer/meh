use super::super::{goes_to, moments};
use super::*;
use crate::sidebar::tests::Bench;
use meh_proto::{
    event::{FileChange, PlanItem, PlanStatus},
    id::QuestionId,
    thread::{Ask, Did, Span, Summary},
};
use meh_testing::Pretend as _;

const MINUTE: u64 = 60_000;

struct Canvas {
    bench: Bench,
    boxes: Vec<GraphBox>,
    trails: Trails,
    only_what_runs: bool,
    at_ms: Option<u64>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            bench: Bench::new(),
            boxes: vec![],
            trails: Trails::new(),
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
        let line = |(at, node): (usize, &Node)| format!("{}{}", "  ".repeat(depth(at)), node.title);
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

fn titles(nodes: &[Node], those: &[usize]) -> Vec<String> {
    those.iter().map(|at| nodes[*at].title.clone()).collect()
}

#[test]
fn each_step_and_subthread_is_beside_its_thread_in_the_order_they_began() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    let api = canvas.has("Cart API", Some(top), runs);
    let done = canvas.has("Footer", Some(top), |_| {});
    let began = |thread: ThreadId| thread.created_ms();
    let from = |from_ms: u64, it: Part| Part { from_ms, ..it };
    let trail = asked(vec![
        ask(1, "Look at it", vec![from(1, part(1, "Read it", false))]),
        ask(
            3,
            "Build it",
            vec![
                from(began(api), part(3, "Split it up", false)),
                from(began(done) + 1, part(4, "Wait", true)),
            ],
        ),
    ]);
    canvas.trails.insert(top, trail.into());
    let its = vec![part(5, "Prices", true)];
    let trail = asked(vec![ask(5, "A long prompt from the agent", its)]);
    canvas.trails.insert(api, trail.into());
    assert_eq!(
        canvas.lines(),
        [
            "Checkout",
            "  Read it",
            "  Split it up",
            "  Cart API",
            "    Prices",
            "  Footer",
            "  Wait",
        ]
    );
    let nodes = canvas.nodes();
    assert_eq!(nodes[1].asked, "Look at it");
    assert_eq!(nodes[6].detail, "Reading cart.rs");
    assert_eq!(nodes[1].detail, "Read 1 file");
    assert!(nodes[1].leads == Leads::Nowhere && nodes[6].leads == Leads::ToWork);
}

#[test]
fn nothing_is_left_out_and_what_runs_is_read_first() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Gateway", None, runs);
    for at in 0..32 {
        canvas.has(&format!("Thread {at}"), Some(top), |_| {});
    }
    let last = canvas.has("The rest", Some(top), runs);
    let parts = (1..=60).map(|at| part(at, &format!("Step {at}"), at == 60));
    let trail = asked(vec![ask(1, "Build it", parts.collect())]);
    canvas.trails.insert(top, trail.into());
    assert_eq!(canvas.nodes().len(), 1 + 32 + 1 + 60);
    let wants = canvas.seen(|seen| wants(seen, &canvas.boxes, None));
    assert_eq!((wants.len(), wants[0]), (33, last));
}

#[test]
fn a_step_that_goes_on_after_a_message_stays_one_card() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    let trail = asked(vec![
        ask(1, "Build it", vec![part(1, "Land it", false)]),
        ask(
            2,
            "In blue",
            vec![part(2, "Land it", false), part(3, "Look", true)],
        ),
        ask(4, "Again", vec![part(4, "Land it", true)]),
    ]);
    canvas.trails.insert(top, trail.into());
    assert_eq!(
        canvas.lines(),
        ["Checkout", "  Land it", "  Look", "  Land it"]
    );
    let nodes = canvas.nodes();
    assert_eq!(
        (nodes[1].asked.as_str(), nodes[1].steps.len()),
        ("Build it", 2)
    );
    assert_eq!(nodes[1].to_ms, Some(3 * MINUTE));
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
    let ways = goes_to(&nodes);
    assert_eq!(nodes[ways[5][0]].thread, Some(cart));
    assert_eq!(
        titles(&nodes, &ways[1]),
        ["Checkout", "Works", "Cart page", "Webhooks"]
    );
}

#[test]
fn it_begins_at_whats_running_and_can_show_only_that() {
    let mut canvas = Canvas::new();
    let top = canvas.has("Checkout", None, runs);
    canvas.has("Failed", Some(top), fails);
    let its = vec![part(1, "Old", false), part(2, "New", true)];
    canvas
        .trails
        .insert(top, asked(vec![ask(1, "Build it", its)]).into());
    let nodes = canvas.nodes();
    let ways = goes_to(&nodes);
    assert_eq!(titles(&nodes, &ways[4]), ["Checkout", "Failed", "New"]);
    assert_eq!(titles(&nodes, &ways[5]), ["New"]);
    canvas.only_what_runs = true;
    assert_eq!(canvas.lines(), ["Checkout", "  New"]);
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
        from_ms: MINUTE,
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
    canvas.trails.insert(top, trail.into());
    let nodes = canvas.nodes();
    let edit = &nodes[1];
    assert_eq!(edit.kind, Kind::Edits);
    assert_eq!(edit.title, "Changed cart.rs");
    assert_eq!(edit.body, "41 passed");
    assert_eq!(nodes[0].plan.len(), 1);
    assert_eq!(edit.line(), "41 passed");
    let helper = nodes.iter().find(|node| node.title == "Find it").unwrap();
    assert_eq!(helper.above, Some(0));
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
    canvas.trails.insert(top, trail.into());
    let mut then = |minutes: f64| {
        canvas.at_ms = Some((minutes * MINUTE as f64) as u64);
        let nodes = canvas.nodes();
        let its = nodes.iter().map(|node| (node.title.clone(), node.is));
        its.collect::<Vec<_>>()
    };
    let is = |title: &str, is| (title.to_owned(), is);
    assert_eq!(
        then(2.5),
        [is("Checkout", Is::Going), is("Plan", Is::Going)]
    );
    assert_eq!(then(10.)[0], is("Checkout", Is::Asks));
    assert_eq!(then(10.).len(), 2);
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
