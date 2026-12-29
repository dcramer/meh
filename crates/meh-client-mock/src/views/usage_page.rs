use super::ThreadLog;
use meh_link::{
    api::{
        Endpoint, Index,
        views::{LookAtPage, Looked, Saw},
    },
    shared::SignedIn,
};
use meh_proto::{
    id::ThreadId,
    ui::{Around, Choice, Point, Row, Share, View},
};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

const PROJECTS: [(&str, &str, &str); 9] = [
    ("calc", "446 turns, 57 h", "$103"),
    ("website", "276 turns, 20 h", "$63"),
    ("invoices", "181 turns, 12 h", "$41"),
    ("billing-api", "96 turns, 8 h", "$22"),
    ("warehouse", "74 turns, 6 h", "$17"),
    ("design-tokens", "51 turns, 3 h", "$9"),
    ("mobile", "38 turns, 2 h", "$7"),
    ("infra", "22 turns, 74 min", "$4"),
    ("docs", "9 turns, 31 min", "$1.20"),
];
const TAKES_LONG: &str = "infra";
const FAILS_ONCE: &str = "mobile";
const SIGNS_IN_ELSEWHERE: &str = "docs";
const TIMES: [(&str, &str); 2] = [("month", "Last 30 days"), ("sample", "Last 3 months")];
const SPENT: [(&str, f64, &str); 8] = [
    ("cargo fmt", 34., "34 h"),
    ("cargo test", 16., "16 h"),
    ("cargo clippy", 16., "16 h"),
    ("Model responses", 5., "5 h"),
    ("npm test", 4., "4 h"),
    ("Searching", 0.43, "26 min"),
    ("The web", 0.35, "21 min"),
    ("Everything else", 0.32, "19 min"),
];
const CLIPPY: [f64; 29] = [
    62., 61., 60., 61., 62., 60., 63., 62., 61., 64., 0., 65., 63., 64., 62., 61., 63., 62., 60.,
    66., 88., 122., 109., 98., 96., 99., 101., 108., 106.,
];
const OPUS: [f64; 29] = [
    3.6, 3.9, 3.7, 3.6, 3.9, 3.8, 3.7, 3.8, 3.7, 3.7, 3.6, 3.7, 3.7, 3.8, 3.6, 3.7, 3.9, 5.3, 5.2,
    5.0, 5.1, 5.2, 5.1, 4.9, 5.0, 5.2, 5.1, 5.3, 5.2,
];
const CHANGES: [(&str, &str, &[f64], usize); 2] = [
    (
        "cargo clippy takes longer",
        "62 s to 106 s in calc, since about December 15",
        &CLIPPY,
        0,
    ),
    (
        "opus-5-5 got slower",
        "3.7 s to 5.2 s a response, at high effort, since about December 12",
        &OPUS,
        1,
    ),
];
const COST: [&str; 5] = ["$21", "$21", "$18", "$17", "$12"];
const SLOW: [&str; 5] = [
    "2 min, 27 runs",
    "2 min, 23 runs",
    "120 s, 26 runs",
    "118 s, 32 runs",
    "109 s, 30 runs",
];
const LISTED: [&str; 4] = [
    "Clean up CLI help text",
    "Speed up invoice export queries",
    "Fix the session timeout banner",
    "Add unit conversions to calc",
];
const NOT_LISTED: (&str, &str) = ("Clean up the build", "0000000001YERSQN9J25A00JE5");

fn heading(text: &str) -> View {
    View::Heading {
        text: text.to_owned(),
    }
}

fn quiet(text: &str) -> View {
    View::Quiet {
        text: text.to_owned(),
    }
}

fn table(head: &[&str], rows: &[&[&str]]) -> View {
    let cells = |its: &[&str]| its.iter().map(|&cell| cell.to_owned()).collect();
    View::Table {
        head: cells(head),
        rows: rows.iter().map(|its| cells(its)).collect(),
    }
}

fn at(time: &str, project: Option<&str>) -> Value {
    let mut at = json!({"range": time});
    if let Some(project) = project {
        at["project"] = json!(project);
    }
    at
}

fn pick(label: &str, choices: Vec<Choice>, chosen: Value) -> View {
    View::Pick {
        label: label.to_owned(),
        choices,
        chosen: Some(chosen),
        does: None,
        none: None,
        create: None,
        detail: None,
    }
}

fn choice(label: &str, value: Value) -> Choice {
    Choice {
        label: label.to_owned(),
        value,
    }
}

fn day(n: usize) -> String {
    match n {
        0..5 => format!("November {}", n + 26),
        _ => format!("December {}", n - 4),
    }
}

fn trend(values: &[f64], digits: usize) -> Vec<Point> {
    let points = values.iter().enumerate().map(|(n, &value)| Point {
        value: (value > 0.).then_some(value),
        says: match value > 0. {
            true => format!("{value:.digits$} s on {}", day(n)),
            false => format!("Too little on {}", day(n)),
        },
    });
    points.collect()
}

fn in_threads(
    index: &Index,
    threads: &HashMap<ThreadId, ThreadLog>,
    row: impl Fn(&str, usize) -> Row,
) -> View {
    let known = LISTED.iter().filter_map(|title| {
        let mut all = index.threads.iter();
        let (id, _) = all.find(|(_, its)| its.summary.title == *title)?;
        Some(Row {
            title: (*title).to_owned(),
            thread: Some(id.to_string()),
            ..Row::default()
        })
    });
    let (title, id) = NOT_LISTED;
    let gone = Row {
        title: title.to_owned(),
        thread: Some(id.to_owned()),
        ..Row::default()
    };
    let known: Vec<_> = known.collect();
    let rows = known.into_iter().chain([gone]).enumerate().map(|(n, its)| {
        let project = its.thread.as_ref().and_then(|id| id.parse().ok());
        let project = project.and_then(|id| threads.get(&id));
        let project = project.map(|log| meh_client::project_name(index, log.target));
        Row {
            title: its.title,
            thread: its.thread,
            ..row(&project.unwrap_or_else(|| "calc".to_owned()), n)
        }
    });
    View::rows(rows.collect())
}

fn change(index: &Index, threads: &HashMap<ThreadId, ThreadLog>, at: &Value) -> Option<View> {
    let title = at["change"].as_str()?;
    let (title, detail, values, digits) = CHANGES.into_iter().find(|its| its.0 == title)?;
    let its = Row {
        title: title.to_owned(),
        detail: detail.to_owned(),
        trend: trend(values, digits),
        ..Row::default()
    };
    let slowest = in_threads(index, threads, |_, n| Row {
        detail: SLOW[n].to_owned(),
        ..Row::default()
    });
    let children = vec![View::rows(vec![its]), heading("Slowest in"), slowest];
    Some(View::Column { children })
}

fn start(index: &Index, threads: &HashMap<ThreadId, ThreadLog>, looked: &Value) -> View {
    let time = looked["range"].as_str().unwrap_or(TIMES[0].0);
    let project = looked["project"].as_str();
    let every = [choice("All projects", at(time, None))].into_iter();
    let projects = PROJECTS.map(|(name, ..)| choice(name, at(time, Some(name))));
    let times = TIMES.map(|(id, name)| choice(name, at(id, project)));
    let mut children = vec![
        pick(
            "Project",
            every.chain(projects).collect(),
            at(time, project),
        ),
        pick("Time", times.into(), at(time, project)),
    ];
    if time == TIMES[0].0 {
        let changes = CHANGES.map(|(title, detail, values, digits)| Row {
            title: title.to_owned(),
            detail: detail.to_owned(),
            trend: trend(values, digits),
            open: Some(json!({"change": title, "from": at(time, project)})),
            ..Row::default()
        });
        children.extend([heading("What changed"), View::rows(changes.into())]);
    } else {
        let text = "From a sample that Sentry keeps, so these are estimates.";
        children.push(quiet(text));
    }
    if project.is_none() {
        let projects = PROJECTS.map(|(name, detail, says)| Row {
            title: name.to_owned(),
            detail: detail.to_owned(),
            says: says.to_owned(),
            open: Some(at(time, Some(name))),
            ..Row::default()
        });
        children.extend([heading("Projects"), View::rows(projects[..3].to_vec())]);
    }
    let shares = SPENT.map(|(label, value, says)| Share {
        label: label.to_owned(),
        value,
        says: says.to_owned(),
    });
    let fails = [
        ("npm test", "website", "153 of 713 runs"),
        ("cargo test", "calc", "85 of 588 runs"),
    ];
    let fails = fails.map(|(title, detail, says)| Row {
        title: title.to_owned(),
        detail: detail.to_owned(),
        says: says.to_owned(),
        ..Row::default()
    });
    let cost = in_threads(index, threads, |project, n| Row {
        detail: project.to_owned(),
        says: COST[n].to_owned(),
        ..Row::default()
    });
    let models: [&[&str]; 3] = [
        &["opus-5-5", "404", "4.3 s", "$163"],
        &["gpt-6.3-astra", "202", "6.9 s", "–"],
        &["haiku-5-5", "116", "1.9 s", "$2.34"],
    ];
    children.extend([
        heading("Where the time goes"),
        View::Shares {
            shares: shares.into(),
        },
        quiet(
            "What ran at once counts for each. Several commands in one call count for the first.",
        ),
        heading("Commands that fail most"),
        View::rows(fails.into()),
        heading("Threads that cost most"),
        cost,
        heading("Models on your work"),
        table(&["Model", "Turns", "Typical response", "Cost"], &models),
    ]);
    View::Column { children }
}

fn is_of(at: Option<&Value>, project: &str) -> bool {
    at.is_some_and(|at| at["project"] == project)
}

pub fn takes(name: &str, asked: &Value) -> Option<Duration> {
    let is_long = name == LookAtPage::NAME && is_of(asked.get("at"), TAKES_LONG);
    is_long.then_some(Duration::from_secs(8))
}

pub fn fails_once(at: Option<&Value>) -> bool {
    is_of(at, FAILS_ONCE)
}

pub fn fails(index: &Index) -> Looked {
    Looked {
        is: Saw::Failed("Sentry had too many questions at once. Wait a minute".to_owned()),
        around: Around::default(),
        from: super::from(index, super::OVER_TIME),
        as_of: String::new(),
        page: None,
    }
}

pub fn signs_in_elsewhere(at: Option<&Value>) -> bool {
    is_of(at, SIGNS_IN_ELSEWHERE)
}

pub fn signs_in(index: &mut Index, now_ms: u64) {
    signs_in_to(index, super::OVER_TIME, now_ms);
}

pub(super) fn signs_in_to(index: &mut Index, extension: &str, now_ms: u64) {
    let id = extension.parse().expect("an extension's ID");
    let its = SignedIn {
        since_ms: now_ms,
        ..SignedIn::default()
    };
    index.state.accounts.insert(id, its);
    super::follows(index);
}

pub fn look(index: &Index, threads: &HashMap<ThreadId, ThreadLog>, at: Option<&Value>) -> Looked {
    let at = at.cloned().unwrap_or_default();
    let change = change(index, threads, &at);
    let up = change.is_some().then(|| at["from"].clone());
    let view = change.unwrap_or_else(|| start(index, threads, &at));
    super::looked(
        view,
        Around {
            up,
            ..Around::default()
        },
        super::from(index, super::OVER_TIME),
    )
}

pub fn slow_requests(at: &Value) -> View {
    let here = json!({"env": at["env"].as_str().unwrap_or("production")});
    let choices = [("Production", "production"), ("Staging", "staging")];
    let choices = choices.map(|(name, id)| choice(name, json!({"env": id})));
    let ask = json!({"view": "buttons", "buttons": [
        {"label": "Measure", "action": {"does": "measure"}, "ask": {"label": "Route"}},
    ]});
    let head = [
        "Slowest routes of the last 30 days",
        "Calls",
        "Typical",
        "Slowest",
        "Errors",
    ];
    let routes: [&[&str]; 5] = [
        &[
            "/customers/:id/invoices/export",
            "1,204",
            "412 ms",
            "3.9 s",
            "2.1%",
        ],
        &["/invoices", "18,411", "38 ms", "120 ms", "0.0%"],
        &["/invoices/:id/payments", "9,730", "22 ms", "74 ms", "0.1%"],
        &["/customers", "7,118", "31 ms", "96 ms", "0.0%"],
        &["/reports/monthly", "316", "880 ms", "2.4 s", "0.6%"],
    ];
    View::Column {
        children: vec![
            pick("Environment", choices.into(), here),
            serde_json::from_value(ask).expect("a view"),
            table(&head, &routes),
        ],
    }
}
