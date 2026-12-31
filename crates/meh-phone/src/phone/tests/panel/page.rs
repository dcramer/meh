use super::*;
use meh_extensions::{Part, TestRunner};
use meh_link::{api::ErrorCode, shared::Project};
use meh_proto::ui::{Choice, Point};
use std::{fs, path::Path};

const LOOK_AT_PAGE: &str = "LookAtPage";
const SENTRY: &str = "sentry";

fn page_of(extension: &str, inside: Inside, from: &str) -> Place {
    Place {
        inside,
        name: "Over time".to_owned(),
        icon: "chart-line".to_owned(),
        from: from.to_owned(),
        ..place(extension, &[])
    }
}

fn page() -> Shown {
    let mut its = shown();
    its.says.holds(LOOK_AT_PAGE);
    its.has(Some(vec![page_of(SENTRY, Inside::Account, "a")]));
    its.heard.clear();
    its
}

fn choice(label: &str, value: Value) -> Choice {
    let label = label.to_owned();
    Choice { label, value }
}

fn at(range: &str, project: &str) -> Value {
    json!({"range": range, "project": project})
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

fn numbers(range: &str, project: &str) -> Looked {
    let projects = ["all", "calc"].map(|its| choice(its, at(range, its)));
    let times = ["month", "sample"].map(|its| choice(its, at(its, project)));
    let row = |title: &str, open: Value| Row {
        title: title.to_owned(),
        open: Some(open),
        ..Row::default()
    };
    let rows = vec![
        row("calc", at(range, "calc")),
        row("slower", json!({"change": "slower"})),
    ];
    let text = format!("{range} of {project}");
    let children = vec![
        pick("Project", projects.into(), at(range, project)),
        pick("Time", times.into(), at(range, project)),
        View::Text { text },
        View::rows(rows),
    ];
    looked(View::Column { children })
}

#[test]
fn a_projects_page_says_which_project_it_is_of() {
    let mut its = page();
    let project = ProjectId::made_at(1);
    let known = Project {
        name: "calc".to_owned(),
        ..Project::default()
    };
    let mut index = Box::new((*its.bench.actor.board.index).clone());
    index.state.projects.insert(project, known);
    index.views = Some(vec![page_of(SENTRY, Inside::Project, "a")]);
    its.bench.actor.told(Told::News(News::All { index }));
    its.page_answers(&text("Nothing yet"));
    its.looks_in_page(1, json!({"project": project}));
    let now = its.until(is_look);
    assert_eq!(
        (&now["title"], &now["subtitle"]),
        (&json!("Over time"), &json!("calc"))
    );
}

fn failed(why: &str) -> Looked {
    Looked {
        is: Saw::Failed(why.to_owned()),
        ..text("")
    }
}

fn is_look(said: &Value) -> bool {
    said["heard"] == "look"
}

fn first_text(said: &Value) -> &Value {
    &said["view"]["children"][0]["text"]
}

fn picked(said: &Value) -> [String; 2] {
    [0, 1].map(|its| said["picks"][its]["says"].as_str().unwrap_or("").to_owned())
}

fn opens(said: &Value, pick: usize, line: usize) -> Value {
    said["picks"][pick]["lines"][line]["opens"].clone()
}

impl Shown {
    fn looks_in_page(&mut self, step: u32, more: Value) {
        let mut look = json!({"ask": "look", "page": SENTRY, "step": step});
        let more = more.as_object().expect("more").clone();
        look.as_object_mut().expect("a look").extend(more);
        self.ask(look);
    }

    fn page_answers(&self, looked: &Looked) {
        self.says.will_say_to(LOOK_AT_PAGE, Ok(json!(looked)));
    }

    fn numbers(&mut self, words: &str) -> Value {
        self.until(|said| is_look(said) && first_text(said) == words && said["waits"] == false)
    }
}

fn sentrys(states: &[(&'static str, Value, Value)]) -> BTreeMap<&'static str, Value> {
    let test = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../extensions/sentry/test/main.ts");
    let test = fs::read_to_string(test).expect("its test has the samples");
    let package = meh_bundle::package(SENTRY);
    states
        .iter()
        .map(|(name, but, steps)| {
            let runner = TestRunner::of(&package, &test).expect("it can be drawn");
            let drawn = runner.sample(Part::Page, None, but, steps);
            (*name, drawn.expect(name).data)
        })
        .collect()
}

fn render_sentry_states(states: &[(&'static str, Value, Value)]) -> BTreeMap<&'static str, Value> {
    let all = sentrys(states);
    let mut said = BTreeMap::new();
    for (name, drawn) in &all {
        let mut its = page();
        let mut looked = json!({"from": "a", "as_of": "", "view": drawn});
        for around in ["up", "trail", "search", "updated_ms"] {
            if let Some(there) = drawn.get(around) {
                looked[around] = there.clone();
            }
        }
        its.says.will_say_to(LOOK_AT_PAGE, Ok(looked));
        its.looks_in_page(1, json!({}));
        let now = its.until(|said| is_look(said) && !said["view"].is_null());
        assert_eq!(its.asked(LOOK_AT_PAGE).len(), 1, "{name}");
        assert_eq!(
            (&now["title"], &now["subtitle"]),
            (&json!("Over time"), &json!("sentry"))
        );
        assert!(!now.to_string().contains("\"unknown\""), "{name}: {now}");
        said.insert(*name, now);
    }
    said
}

fn parts<'a>(said: &'a Value, kind: &str) -> Vec<&'a Value> {
    let children = said["view"]["children"].as_array().expect("parts").iter();
    children.filter(|part| part["view"] == kind).collect()
}

fn rows(said: &Value) -> Vec<&Value> {
    let all = parts(said, "rows").into_iter();
    all.flat_map(|part| part["rows"].as_array().expect("rows"))
        .collect()
}

#[test]
fn sentrys_page_is_there_with_all_it_says() {
    let said = render_sentry_states(&[
        ("all", json!({}), json!([])),
        (
            "conversations",
            json!({}),
            json!([["pick", "View", "Conversations"]]),
        ),
        ("project", json!({}), json!([["pick", "Project", "calc"]])),
        (
            "sample",
            json!({}),
            json!([["pick", "Time", "Last 3 months"]]),
        ),
        (
            "change",
            json!({}),
            json!([["open", "claude-opus-5-5 replies slower"]]),
        ),
    ]);

    let picked_all = |view: &Value| -> Vec<String> {
        view["picks"]
            .as_array()
            .expect("picks")
            .iter()
            .map(|it| it["says"].as_str().unwrap_or("").to_owned())
            .collect()
    };

    let all = &said["all"];
    assert_eq!(
        picked_all(all),
        ["Team", "All people", "All projects", "Last 30d"]
    );
    let opened_sample: Value =
        serde_json::from_str(opens(all, 3, 1).as_str().expect("sample json")).expect("valid json");
    assert_eq!(opened_sample, json!({"range": "sample", "view": "team"}));
    let slower = rows(all)
        .into_iter()
        .find(|row| row["title"] == "claude-opus-5-5 replies slower")
        .expect("a change");
    let points = slower["trend"].as_array().expect("points");
    assert_eq!((points.len(), &slower["last"]), (29, &json!(28)));
    let most = points.iter().filter_map(|it| it["share"].as_f64());
    assert_eq!(most.fold(0., f64::max), 1.);
    assert!(slower["open"].is_string() && slower["is_a_pick"] == false);
    let maya = rows(all)
        .into_iter()
        .find(|row| row["title"] == "Maya Chen")
        .expect("a person");
    assert!(maya["open"].is_string());
    assert!(maya["says"].as_str().expect("person stats").contains('$'));
    let shares = parts(all, "shares")[0]["shares"].as_array().expect("bars");
    assert_eq!((shares.len(), &shares[0]["share"]), (2, &json!(1.)));

    let convs = &said["conversations"];
    assert_eq!(
        picked_all(convs),
        ["Conversations", "All people", "All projects", "Last 30d"]
    );
    assert_eq!(
        parts(convs, "stats")[0]["stats"]
            .as_array()
            .expect("stats")
            .len(),
        4
    );
    assert!(!rows(convs).is_empty());

    let project = &said["project"];
    assert_eq!(
        picked_all(project),
        ["Team", "All people", "calc", "Last 30d"]
    );
    assert!(parts(project, "shares").is_empty());
    let sample = &said["sample"];
    assert_eq!(
        picked_all(sample),
        ["Team", "All people", "All projects", "Last 3 months"]
    );
    let detail = "From a sample that Sentry keeps, so these are estimates.";
    assert_eq!(first_text(sample), detail);

    let change = &said["change"];
    assert_eq!(change["picks"], json!([]));
    assert!(!rows(change).is_empty());
}

#[test]
fn sentrys_page_shows_its_empty_states() {
    let said = render_sentry_states(&[
        ("nowhere", json!({"sends_to": null}), json!([])),
        ("signed_out", json!({"signed_in": false}), json!([])),
        ("nobody", json!({"user_id": null}), json!([])),
    ]);

    assert!(rows(&said["nobody"]).iter().all(|row| row["title"] != "Me"));
    for (name, title) in [
        ("nowhere", "Your threads don't go to Sentry"),
        ("signed_out", "Not signed in"),
    ] {
        assert_eq!(said[name]["view"]["title"], title);
    }
}

#[test]
fn a_pick_is_seen_at_once_and_the_page_stays_until_the_next_one_is_there() {
    let mut its = page();
    its.page_answers(&numbers("month", "all"));
    its.looks_in_page(1, json!({}));
    let first = its.numbers("month of all");
    let rows = |said: &Value| said["view"]["children"][1]["rows"].clone();
    let is_a_pick = |row: usize| rows(&first)[row]["is_a_pick"].clone();
    assert_eq!([is_a_pick(0), is_a_pick(1)], [json!(true), json!(false)]);

    let calc = opens(&first, 0, 1);
    assert_eq!(rows(&first)[0]["open"], calc);
    its.looks_in_page(1, json!({"at": calc, "since": first["since"]}));
    let said = its.until(is_look);
    assert_eq!((&said["at"], &said["waits"]), (&calc, &json!(true)));
    assert_eq!(said["is_old"], false, "it isn't slow yet");
    assert_eq!(picked(&said), ["calc", "month"]);
    assert_eq!(first_text(&said), "month of all", "it's still there");
    let said = its.until(|said| is_look(said) && said["is_old"] == true);
    assert_eq!((&said["at"], &said["waits"]), (&calc, &json!(true)));
    assert_eq!(first_text(&said), "month of all", "only dimmed");
    its.page_answers(&numbers("month", "calc"));
    let said = its.numbers("month of calc");
    assert_eq!((&said["step"], &said["is_old"]), (&json!(1), &json!(false)));
}

#[test]
fn a_pick_that_failed_leaves_the_pickers_as_they_were_and_can_be_tried_again() {
    let refused = |its: &Shown| {
        let refused = ClientError::Refused {
            code: ErrorCode::Gone,
            message: "sentry had too many questions".to_owned(),
        };
        its.says.will_say_to(LOOK_AT_PAGE, Err(refused));
    };
    let answers = |its: &Shown| its.page_answers(&failed("sentry had too many questions"));
    for fails in [refused as fn(&Shown), answers] {
        let mut its = page();
        its.page_answers(&numbers("month", "all"));
        its.looks_in_page(1, json!({}));
        let first = its.numbers("month of all");
        let calc = opens(&first, 0, 1);
        fails(&its);
        its.looks_in_page(1, json!({"at": calc}));
        let is_failed = |said: &Value| is_look(said) && !said["trouble"].is_null();
        let said = its.until(is_failed);
        assert_eq!(said["trouble"], "Sentry had too many questions.");
        assert_eq!(picked(&said), ["all", "month"], "what they were");
        assert_eq!(
            (&said["view"], &said["waits"]),
            (&Value::Null, &json!(false))
        );
        let sample = opens(&said, 1, 1);
        assert_eq!(sample, at("sample", "all").to_string(), "not what failed");

        its.asked(LOOK_AT_PAGE);
        its.looks_in_page(1, json!({"at": calc, "again": true}));
        let said = its.until(is_look);
        assert_eq!(picked(&said), ["calc", "month"]);
        assert_eq!(
            (&said["trouble"], &said["waits"]),
            (&Value::Null, &json!(true))
        );
        let asked = its.asks(LOOK_AT_PAGE, 1);
        assert_eq!(asked[0]["at"], at("month", "calc"), "the one that failed");
        fails(&its);
        its.until(is_failed);

        its.page_answers(&numbers("sample", "all"));
        its.looks_in_page(1, json!({"at": sample}));
        let said = its.numbers("sample of all");
        assert_eq!(picked(&said), ["all", "sample"]);
    }
}

#[test]
fn another_step_shows_nothing_of_the_one_before() {
    let mut its = page();
    its.page_answers(&numbers("month", "all"));
    its.looks_in_page(1, json!({}));
    let first = its.numbers("month of all");
    let slower = first["view"]["children"][1]["rows"][1]["open"].clone();
    its.looks_in_page(2, json!({"at": slower}));
    let said = its.until(is_look);
    assert_eq!((&said["step"], &said["at"]), (&json!(2), &slower));
    let nothing = |said: &Value| {
        assert_eq!(
            (&said["view"], &said["picks"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(
            (&said["title"], &said["waits"]),
            (&json!("Over time"), &json!(false))
        );
    };
    nothing(&said);
    its.page_answers(&failed("no luck"));
    let said = its.until(|said| is_look(said) && !said["trouble"].is_null());
    nothing(&said);

    its.looks_in_page(1, json!({}));
    assert_eq!(its.numbers("month of all")["step"], 1);
}

#[test]
fn signed_into_another_account_the_page_starts_over_and_without_it_you_leave() {
    let other = || Some(vec![page_of(SENTRY, Inside::Account, "b")]);
    let old = |is_gone: bool| json!({"heard": "looks_are_old", "page": SENTRY, "project": null, "is_gone": is_gone});
    for is_in_a_thread in [false, true] {
        let mut its = page();
        its.page_answers(&numbers("month", "all"));
        its.looks_in_page(1, json!({}));
        let first = its.numbers("month of all");
        let slower = first["view"]["children"][1]["rows"][1]["open"].clone();
        let step = json!({"at": slower, "since": first["since"]});
        its.page_answers(&text("Theirs"));
        its.looks_in_page(2, step.clone());
        its.sees("Theirs");
        if is_in_a_thread {
            its.ask(json!({"ask": "look_away"}));
        }
        its.asked(LOOK_AT_PAGE);
        its.has(other());
        if is_in_a_thread {
            its.looks_in_page(2, step);
        }
        assert_eq!(its.hears("looks_are_old"), old(false));
        its.has(other());
        its.hears_no_more("look");
        its.hears_no_more("looks_are_old");
        its.asked(LOOK_AT_PAGE);

        its.looks_in_page(3, json!({}));
        let asked = its.asks(LOOK_AT_PAGE, 1);
        assert_eq!(asked[0].get("at"), None, "it's the start");
        its.page_answers(&Looked {
            from: "b".to_owned(),
            ..text("Yours")
        });
        assert_eq!(its.sees("Yours")["since"], "b");

        if is_in_a_thread {
            its.ask(json!({"ask": "look_away"}));
        }
        its.has(Some(vec![]));
        if is_in_a_thread {
            its.looks_in_page(3, json!({"since": "b"}));
        }
        assert_eq!(its.hears("looks_are_old"), old(true));
    }
}

#[test]
fn an_answer_from_another_account_starts_the_page_over_before_the_index_says_so() {
    let theirs = |view: &str| Looked {
        from: "b".to_owned(),
        ..text(view)
    };
    for is_in_a_thread in [false, true] {
        let mut its = page();
        its.page_answers(&numbers("month", "all"));
        its.looks_in_page(1, json!({}));
        let first = its.numbers("month of all");
        let slower = first["view"]["children"][1]["rows"][1]["open"].clone();
        let step = json!({"at": slower, "since": first["since"]});
        if is_in_a_thread {
            its.page_answers(&text("Yours"));
            its.looks_in_page(2, step.clone());
            its.sees("Yours");
            its.ask(json!({"ask": "look_away"}));
        }
        its.page_answers(&theirs("Theirs"));
        its.looks_in_page(2, step);
        let is_theirs = |said: &Value| said["from"] == "b" || said["view"]["text"] == "Theirs";
        let said = its.until(|said| is_theirs(said) || said["heard"] == "looks_are_old");
        assert_eq!(
            (&said["heard"], &said["is_gone"]),
            (&json!("looks_are_old"), &json!(false))
        );
        its.hears_no_more("look");
        its.hears_no_more("looks_are_old");

        its.page_answers(&theirs("Their start"));
        its.looks_in_page(3, json!({}));
        its.sees("Their start");
        its.hears_no_more("looks_are_old");
    }
}

#[test]
fn a_pick_that_draws_the_same_is_there_too() {
    let mut its = page();
    let same = || looked(View::Column { children: vec![] });
    its.page_answers(&same());
    its.looks_in_page(1, json!({"at": "1"}));
    its.until(|said| is_look(said) && !said["view"].is_null());
    its.page_answers(&same());
    its.looks_in_page(1, json!({"at": "2"}));
    its.until(|said| is_look(said) && said["at"] == "2" && said["waits"] == false);
    its.looks_in_page(1, json!({"at": "1"}));
    let said = its.until(is_look);
    assert_eq!((&said["at"], &said["waits"]), (&json!("1"), &json!(false)));
}

#[test]
fn a_page_has_rows_and_no_files_that_unfold() {
    let mut its = page();
    let its_changes = changes(&["a.rs"]);
    its.page_answers(&its_changes);
    its.looks_in_page(1, json!({}));
    let said = its.until(|said| is_look(said) && !said["view"].is_null());
    let row = &said["view"]["rows"][0];
    assert_eq!(
        (&said["view"]["view"], &said["sum"]),
        (&json!("rows"), &Value::Null)
    );
    assert_eq!(
        (&row["counts"], &row["open"]),
        (&json!([1, 1]), &json!("{\"at\":\"a.rs\"}"))
    );
}

#[test]
fn every_picker_that_opens_something_stays_when_a_pick_failed() {
    let with_none = |none: Option<&str>, does: Option<&str>| View::Pick {
        label: "Project".to_owned(),
        choices: vec![choice("calc", json!("calc"))],
        chosen: None,
        does: does.map(str::to_owned),
        none: none.map(str::to_owned),
        create: None,
        detail: None,
    };
    let below = |its: View| {
        let text = "Projects".to_owned();
        View::Column {
            children: vec![View::Heading { text }, its],
        }
    };
    for (view, stays) in [
        (with_none(Some("All"), None), true),
        (below(with_none(None, None)), true),
        (with_none(None, None), true),
        (below(with_none(Some("All"), Some("send"))), false),
    ] {
        let mut its = page();
        its.page_answers(&looked(view));
        its.looks_in_page(1, json!({}));
        its.until(|said| is_look(said) && !said["view"].is_null());
        its.page_answers(&failed("no luck"));
        its.looks_in_page(1, json!({"at": "\"calc\""}));
        let said = its.until(|said| is_look(said) && !said["trouble"].is_null());
        assert_eq!(said["picks"], json!([]));
        let kept = said["view"]["children"].as_array();
        let labels = kept.map(|all| all.iter().map(|it| it["label"].clone()).collect());
        assert_eq!(labels, stays.then(|| vec![json!("Project")]));
    }
}

#[test]
fn a_threads_row_changes_as_the_thread_does() {
    let mut its = page();
    let thread = its.thread;
    let row = |thread: &str| Row {
        title: "Told then".to_owned(),
        thread: Some(thread.to_owned()),
        trend: vec![Point {
            value: None,
            says: "Nothing".to_owned(),
        }],
        ..Row::default()
    };
    let old = ThreadId::made_at(3).to_string();
    let all = [thread.to_string(), old.clone(), "elsewhere".to_owned()];
    let all = all.iter().map(|its| row(its)).collect();
    its.page_answers(&looked(View::rows(all)));
    its.looks_in_page(1, json!({}));
    let said = its.until(|said| is_look(said) && !said["view"].is_null());
    let rows = &said["view"]["rows"];
    assert_eq!(
        (&rows[0]["title"], &rows[0]["thread"], &rows[0]["state"]),
        (&json!("Fix the login"), &json!(thread), &json!("quiet"))
    );
    assert_eq!(
        (&rows[1]["title"], &rows[1]["thread"], &rows[1]["state"]),
        (&json!("Told then"), &json!(old), &Value::Null)
    );
    assert_eq!(rows[2]["thread"], Value::Null, "it leads nowhere");
    assert_eq!(
        rows[0]["trend"],
        json!([{"share": null, "says": "Nothing"}])
    );

    let index = &mut its.bench.actor.board.index;
    index.beneath(|index| {
        let listed = index.threads.get_mut(&thread).expect("it's listed");
        listed.summary.title = "Fix the sign-in".to_owned();
    });
    its.draws();
    let said = its.until(is_look);
    assert_eq!(said["view"]["rows"][0]["title"], "Fix the sign-in");
}

#[test]
fn a_search_finds_every_page_by_either_name() {
    let its = shown();
    let project = ProjectId::made_at(1);
    let graph = Place {
        name: "Graph".to_owned(),
        ..page_of("graph", Inside::Project, "a")
    };
    let toys = Place {
        name: "Toys".to_owned(),
        ..page_of(TOY, Inside::Project, "a")
    };
    let places = vec![page_of(SENTRY, Inside::Account, "a"), graph, toys];
    let mut index = (*its.bench.actor.board.index).clone();
    let known = Project {
        name: "calc".to_owned(),
        ..Project::default()
    };
    index.state.projects.insert(project, known);
    index.views = Some(places);
    let found = |typed: &str| {
        let looking = meh_client::search::Looking::default();
        let groups = crate::view::found(&index, typed, &looking, 0, true, true);
        let groups = groups.as_array().expect("groups").clone().into_iter();
        let all = groups.flat_map(|group| group["found"].as_array().expect("rows").clone());
        let pages = all.filter(|it| it["place"].get("page").is_some());
        pages.collect::<Vec<_>>()
    };
    for typed in ["over time", "sentry"] {
        let page = json!({
            "place": {"page": SENTRY}, "title": "Over time", "icon": "chart-line", "detail": "sentry",
        });
        assert_eq!(found(typed), [page], "{typed}");
    }
    assert_eq!(found(""), [] as [Value; 0], "as it was");
    for (typed, page) in [("toys", TOY), ("graph", "graph")] {
        let its = &found(typed)[0];
        assert_eq!(its["place"], json!({"page": page, "project": project}));
        assert_eq!(its["detail"], "calc");
    }
}

#[test]
fn a_picker_in_a_panel_stays_in_it_and_can_act_or_open_the_start() {
    let mut its = shown();
    let acts = View::Pick {
        label: "Send to".to_owned(),
        choices: vec![choice("calc", json!(1))],
        chosen: None,
        does: Some("send".to_owned()),
        none: Some("Nowhere".to_owned()),
        create: Some(choice("New project", json!("new"))),
        detail: None,
    };
    let projects = ["all", "calc"].map(|its| choice(its, at("month", its)));
    let looks = pick("Project", projects.into(), at("month", "all"));
    let children = vec![looks, acts];
    its.answers(&looked(View::Column { children }));
    its.looks(json!({"step": 1}));
    let first = its.until(|said| is_look(said) && !said["view"].is_null());
    assert_eq!(first["picks"], Value::Null);
    let parts = &first["view"]["children"];
    assert_eq!(
        (&parts[0]["view"], &parts[0]["label"]),
        (&json!("pick"), &json!("Project"))
    );
    let lines = &parts[1]["lines"];
    let line = |label: &str, icon: Value, on: bool, opens: Value, does: Value| json!({"name": label, "mark": {"icon": icon}, "is_chosen": on, "opens": opens, "does": does});
    let sends = json!({"does": "send", "about": {"label": "calc", "value": 1}}).to_string();
    let none = json!({"does": "send"}).to_string();
    let expected = [
        line(
            "New project",
            json!("plus"),
            false,
            json!("\"new\""),
            Value::Null,
        ),
        line("Nowhere", Value::Null, true, Value::Null, json!(none)),
        line("calc", Value::Null, false, Value::Null, json!(sends)),
    ];
    assert_eq!(lines, &json!(expected));

    let calc = parts[0]["lines"][1]["opens"].clone();
    its.answers(&failed("no luck"));
    its.looks(json!({"step": 1, "at": calc}));
    let said = its.until(is_look);
    let says = &said["view"]["children"][0]["says"];
    assert_eq!((says, &said["waits"]), (&json!("calc"), &json!(true)));
    let said = its.until(|said| is_look(said) && !said["trouble"].is_null());
    let picks = said["view"]["children"].as_array().expect("picks");
    assert_eq!((picks.len(), &picks[0]["says"]), (2, &json!("all")));
    let lines = picks[1]["lines"].as_array().expect("lines");
    assert_eq!((lines.len(), &lines[0]["name"]), (1, &json!("New project")));
}

#[test]
fn named_pages_appear_in_search_with_named_key_and_open_distinct_views() {
    let mut its = page();
    let project = ProjectId::made_at(2);
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    let board: meh_proto::extension::PageId = "board".parse().unwrap();
    let mut traces_place = page_of(SENTRY, Inside::Account, "from-traces");
    traces_place.page = Some(traces);
    traces_place.name = "Traces".to_owned();
    let mut project_named = page_of(TOY, Inside::Project, "from-board");
    project_named.page = Some(board);
    project_named.name = "Board".to_owned();
    let places = vec![
        page_of(SENTRY, Inside::Account, "from-default"),
        traces_place,
        project_named,
    ];
    let mut index = Box::new((*its.bench.actor.board.index).clone());
    index.views = Some(places);
    index.state.projects.insert(
        project,
        Project {
            name: "calc".to_owned(),
            ..Project::default()
        },
    );
    its.bench.actor.told(Told::News(News::All { index }));
    its.heard.clear();

    let looking = meh_client::search::Looking::default();
    let groups = crate::view::found(
        &its.bench.actor.board.index,
        "traces",
        &looking,
        0,
        true,
        true,
    );
    let rows: Vec<_> = groups
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["found"].as_array().unwrap())
        .filter(|it| it["place"].get("page").is_some())
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["place"], json!({"page": SENTRY, "named": "traces"}));

    let groups = crate::view::found(
        &its.bench.actor.board.index,
        "board",
        &looking,
        0,
        true,
        true,
    );
    let rows: Vec<_> = groups
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["found"].as_array().unwrap())
        .filter(|it| it["place"].get("page").is_some())
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0]["place"],
        json!({"page": TOY, "named": "board", "project": project})
    );

    let text_from = |says: &str, from: &str| Looked {
        from: from.to_owned(),
        ..text(says)
    };

    its.asked(LOOK_AT_PAGE);
    its.page_answers(&text_from("Default view", "from-default"));
    its.looks_in_page(1, json!({}));
    let default_root = its.until(|said| is_look(said) && !said["view"].is_null());
    assert_eq!(
        (&default_root["title"], &default_root["view"]["text"]),
        (&json!("Over time"), &json!("Default view"))
    );
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("page"), None);

    let issue = json!({"issue": 1}).to_string();
    its.page_answers(&text_from("Issue #1", "from-default"));
    its.looks_in_page(2, json!({"at": issue, "since": default_root["since"]}));
    let default_detail =
        its.until(|said| is_look(said) && said["step"] == 2 && !said["view"].is_null());
    assert_eq!(default_detail["view"]["text"], "Issue #1");
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("page"), None);

    its.page_answers(&text_from("Traces list", "from-traces"));
    its.looks_in_page(1, json!({"named": "traces"}));
    let traces_root =
        its.until(|said| is_look(said) && said["title"] == "Traces" && !said["view"].is_null());
    assert_eq!(
        (&traces_root["step"], &traces_root["view"]["text"]),
        (&json!(1), &json!("Traces list"))
    );
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["page"], "traces");

    let trace = json!({"trace": "t1"}).to_string();
    its.page_answers(&text_from("Trace t1", "from-traces"));
    its.looks_in_page(
        2,
        json!({"named": "traces", "at": trace, "since": traces_root["since"]}),
    );
    let traces_detail =
        its.until(|said| is_look(said) && said["step"] == 2 && !said["view"].is_null());
    assert_eq!(
        (&traces_detail["title"], &traces_detail["view"]["text"]),
        (&json!("Traces"), &json!("Trace t1"))
    );
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["page"], "traces");

    its.looks_in_page(1, json!({"named": "traces"}));
    let traces_back =
        its.until(|said| is_look(said) && said["step"] == 1 && !said["view"].is_null());
    assert_eq!(
        (&traces_back["title"], &traces_back["view"]["text"]),
        (&json!("Traces"), &json!("Traces list"))
    );

    its.looks_in_page(1, json!({}));
    let default_back =
        its.until(|said| is_look(said) && said["title"] == "Over time" && !said["view"].is_null());
    assert_eq!(default_back["view"]["text"], "Default view");

    its.asked(LOOK_AT_PAGE);
    its.page_answers(&text_from("Project board", "from-board"));
    its.ask(json!({
        "ask": "look",
        "page": TOY,
        "named": "board",
        "project": project,
        "step": 1,
    }));
    let board_view =
        its.until(|said| is_look(said) && said["title"] == "Board" && !said["view"].is_null());
    assert_eq!(
        (&board_view["subtitle"], &board_view["view"]["text"]),
        (&json!("calc"), &json!("Project board"))
    );
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["page"], "board");
}

#[test]
fn native_panel_prompt_confirmation_survives_sync_html_and_handles_cancel_and_approve() {
    let mut its = shown();
    let thread = its.thread;
    let project = its.bench.actor.board.index.threads[&thread]
        .target
        .project()
        .unwrap();
    its.says.will_say_to(
        LOOK,
        Ok(json!({
            "view": {"view": "buttons", "buttons": [{"label": "Investigate", "prompt": {"text": "Fix CALC-4"}}]},
            "from": "from-native",
            "as_of": "1",
        })),
    );
    its.looks(json!({}));
    its.until(|said| is_look(said) && !said["view"].is_null());

    its.bench
        .actor
        .board
        .types(&meh_client::drafts::Of::New, "Existing unsent draft");
    its.heard.clear();

    its.ask(json!({
        "ask": "open_prompt",
        "text": "Fix CALC-4",
        "attaching_new": false,
    }));
    let confirms: Vec<_> = its
        .heard
        .iter()
        .filter(|said| said["heard"] == "confirm_html_action")
        .cloned()
        .collect();
    assert_eq!(confirms.len(), 1, "{confirms:?}");
    assert_eq!(confirms[0]["question"], "Replace your draft in New thread?");
    assert_eq!(confirms[0]["button"], "Replace");
    let number = confirms[0]["number"].clone();
    its.hears_no_more("open_prompt_from_html");

    its.ask(json!({
        "ask": "answer_html_confirmation",
        "number": number,
        "yes": false,
    }));
    its.hears_no_more("open_prompt_from_html");
    assert_eq!(
        its.bench
            .actor
            .board
            .drafts()
            .text(&meh_client::drafts::Of::New),
        "Existing unsent draft"
    );

    its.heard.clear();
    its.ask(json!({
        "ask": "open_prompt",
        "text": "Fix CALC-4",
        "attaching_new": false,
    }));
    let confirms: Vec<_> = its
        .heard
        .iter()
        .filter(|said| said["heard"] == "confirm_html_action")
        .cloned()
        .collect();
    assert_eq!(confirms.len(), 1, "{confirms:?}");
    let number = confirms[0]["number"].clone();

    its.ask(json!({
        "ask": "answer_html_confirmation",
        "number": number,
        "yes": true,
    }));
    let opened = its.hears("open_prompt_from_html");
    assert_eq!(opened["project"], json!(project));
    assert_eq!(opened["needs_project"], false);
    assert_eq!(
        its.bench
            .actor
            .board
            .drafts()
            .text(&meh_client::drafts::Of::New),
        "Fix CALC-4"
    );
}

#[test]
fn page_trail_is_sent_to_mobile_clients() {
    let mut its = page();
    its.says.will_say_to(
        LOOK_AT_PAGE,
        Ok(json!({
            "from": "a",
            "as_of": "1",
            "view": {"view": "text", "text": "CALC-4"},
            "trail": [
                {"label": "UI Kit", "open": {"range": "24h"}},
                {"label": "CALC-4"}
            ]
        })),
    );
    its.looks_in_page(1, json!({}));
    let now = its.until(|said| is_look(said) && !said["view"].is_null());
    assert_eq!(
        now["trail"],
        json!([
            {"label": "UI Kit", "open": "{\"range\":\"24h\"}"},
            {"label": "CALC-4", "open": null}
        ])
    );
}

#[test]
fn page_updated_ms_and_one_shot_reload_work_for_mobile_clients() {
    let mut its = page();
    let updated_ms = meh_client::now_ms().saturating_sub(120_000);
    its.says.will_say_to(
        LOOK_AT_PAGE,
        Ok(json!({
            "from": "a",
            "as_of": "1",
            "updated_ms": updated_ms,
            "view": {"view": "text", "text": "Initial"}
        })),
    );
    its.looks_in_page(1, json!({}));
    let initial = its.until(|said| is_look(said) && !said["view"].is_null());
    assert_eq!(initial["updated_ms"], json!(updated_ms));
    assert_eq!(initial["updated"], json!("Updated 2m ago"));
    assert_eq!(initial["is_reloading"], json!(false));
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("supports_destination"), Some(&json!(true)));
    assert_eq!(asked[0].get("reload"), None);

    let fresher_ms = meh_client::now_ms();
    its.says.will_say_to(
        LOOK_AT_PAGE,
        Ok(json!({
            "from": "a",
            "as_of": "2",
            "updated_ms": fresher_ms,
            "view": {"view": "text", "text": "Fresh"}
        })),
    );
    its.looks_in_page(1, json!({"reload": true}));
    let fresh = its.until(|said| {
        is_look(said) && said["view"]["text"] == "Fresh" && said["is_reloading"] == false
    });
    assert_eq!(fresh["updated_ms"], json!(fresher_ms));
    assert_eq!(fresh["updated"], json!("Updated just now"));
    let asked = its.asked(LOOK_AT_PAGE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("reload"), Some(&json!(true)));
}
