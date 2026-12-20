use super::*;
use meh_proto::ui::{Button, Row};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

fn thread() -> Thread {
    Thread {
        id: ThreadId::made_at(1),
        title: "Fix the parser".into(),
        project: "calc".into(),
        is_chat: false,
        pull_request: None,
        github: None,
        notes: Notes::new(),
        choices: Notes::new(),
    }
}

fn made(scopes: &Value, code: &str) -> Extension {
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
        "api": 1, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
    }}});
    Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
}

fn toy(panel: &str) -> Extension {
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nlet draws = 0;\nexport default extension({{ async panel(thread, at) {{\n{panel}\n}} }});"
    );
    made(&json!({"read": true}), &code)
}

async fn nothing(_: Ask) -> Result<Value, String> {
    Err("there's nothing here".into())
}

async fn draw(it: &Extension) -> Result<View, String> {
    it.panel(&thread(), &Call::Panel { at: Value::Null }, nothing)
        .await
        .map(|it| it.view)
}

fn text(words: &str) -> View {
    View::Text { text: words.into() }
}

#[tokio::test]
async fn it_remembers_between_draws_and_knows_its_thread() {
    let it = toy("draws += 1; return ui.text(`${thread.title}, ${draws}`);");
    assert_eq!(draw(&it).await, Ok(text("Fix the parser, 1")));
    assert_eq!(draw(&it).await, Ok(text("Fix the parser, 2")));
}

#[tokio::test]
async fn a_thread_that_never_answers_holds_up_no_other() {
    let it =
        toy("return ui.text(thread.title === \"Stuck\" ? await thread.read(\"a\") : \"Fine\");");
    let stuck = Thread {
        title: "Stuck".into(),
        ..thread()
    };
    let call = Call::Panel { at: Value::Null };
    let waits = it.panel(&stuck, &call, |_| std::future::pending());
    tokio::select! {
        biased;
        _ = waits => panic!("nobody answered it"),
        drawn = draw(&it) => assert_eq!(drawn, Ok(text("Fine"))),
    }
}

#[tokio::test]
async fn what_a_new_one_starts_from_works() {
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
        "api": 1, "panel": {"name": "Toy", "icon": "box"}, "scopes": {"changes": true, "say": true},
    }}});
    let code = include_str!("../starter/main.ts");
    let it = Extension::own(&Package::new(manifest.to_string(), code)).unwrap();
    assert_eq!(it.id, "own:toy");
    let host = async |ask| match ask {
        Ask::Look(Look::Changes) => Ok(json!([{"path": "a.rs", "added": 1, "removed": 0}])),
        Ask::Say(Say::Send { .. }) => Ok(Value::Null),
        other => Err(format!("{other:?}")),
    };
    let glance = it.glance(&thread(), host).await.unwrap().unwrap();
    assert_eq!(glance.more, "1 file changed");
    let act = Call::Act {
        does: "explain".into(),
        about: Value::Null,
        at: Value::Null,
    };
    let drawn = it.panel(&thread(), &act, host).await.unwrap();
    assert!(matches!(drawn.view, View::Column { children } if children.len() == 3));
}

#[test]
fn a_name_that_cannot_be_a_folder_is_refused() {
    let named = |name: &str| {
        let manifest = json!({"name": name, "description": "", "extensions": {"tools.meh": {
            "api": 1, "panel": {"name": "Toy", "icon": "box"},
        }}});
        Extension::own(&Package::new(manifest.to_string(), "export default {};")).map(|it| it.id)
    };
    assert_eq!(named("test-2"), Ok("own:test-2".to_owned()));
    for bad in ["", "Test", "../a", "a/b", "own:a"] {
        assert!(named(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn it_reaches_nothing_by_itself() {
    let it =
        toy("return ui.text([typeof fetch, typeof require, typeof process, typeof __ask].join());");
    let none = text("undefined,undefined,undefined,undefined");
    assert_eq!(draw(&it).await, Ok(none));
}

#[tokio::test]
async fn it_gets_only_what_it_said_it_may() {
    let it = toy("return ui.text(await thread.diff(\"a.rs\"));");
    let why = draw(&it).await.unwrap_err();
    assert!(why.starts_with("toy didn't say in plugin.json"), "{why}");
}

#[tokio::test]
async fn drawing_says_nothing_to_agents() {
    let code = "import { extension, ui } from \"meh\";
export default extension({
  panel: async (thread, at) => ui.text(at ? \"sent\" : `${await thread.send(\"Hi\")}`),
  actions: { greet: (thread) => thread.send(\"Hi\") },
});";
    let it = made(&json!({"say": true}), code);
    let fine = |_: Ask| async { Ok(Value::Null) };
    let call = Call::Panel { at: Value::Null };
    let why = it.panel(&thread(), &call, fine).await.unwrap_err();
    assert!(why.starts_with("only a click can do that"), "{why}");
    let call = Call::Act {
        does: "greet".into(),
        about: Value::Null,
        at: json!({}),
    };
    let sent = it.panel(&thread(), &call, fine).await;
    assert_eq!(sent.map(|it| it.view), Ok(text("sent")));
}

#[tokio::test]
async fn drawing_opens_no_page_and_no_terminal() {
    let page = "{ view: \"page\", url: \"https://example.com/?code\" }";
    let terminal = "{ view: \"terminal\", terminal: \"1\" }";
    let inside = format!("{{ view: \"column\", children: [{page}] }}");
    for view in [page, terminal, &inside] {
        let it = toy(&format!("return {view} as never;"));
        let why = draw(&it).await.unwrap_err();
        assert!(why.starts_with("an extension can't open a page"), "{why}");
    }
}

#[tokio::test]
async fn an_endless_loop_is_stopped_and_it_works_again() {
    let it = toy("draws += 1; if (!at) for (;;); return ui.text(`${draws}`);");
    let start = Instant::now();
    assert_eq!(
        draw(&it).await,
        Err("It took too long, so meh stopped it.".into())
    );
    eprintln!("stopped after {:?}", start.elapsed());
    let at = json!({"fine": true});
    let again = it.panel(&thread(), &Call::Panel { at }, nothing).await;
    assert_eq!(again.map(|it| it.view), Ok(text("1")));
}

#[tokio::test]
async fn an_endless_loop_that_waits_is_stopped_too() {
    let it = toy("for (;;) await thread.changes().catch(() => {});");
    assert_eq!(
        draw(&it).await,
        Err("It asked for too much, so meh stopped it.".into())
    );
}

#[tokio::test]
async fn an_answer_gives_it_no_more_time() {
    let it = toy(
        "for (let all = 0; all < 40; all += 1) { await thread.changes().catch(() => {}); for (let one = 0; one < 1e6; one += 1); }\nreturn ui.text(\"Done\");",
    );
    assert_eq!(
        draw(&it).await,
        Err("It took too long, so meh stopped it.".into())
    );
}

#[tokio::test]
async fn one_click_sends_one_message() {
    let code = "import { extension, ui } from \"meh\";
export default extension({
  panel: async () => ui.text(\"sent\"),
  actions: { greet: async (thread) => { for (;;) await thread.send(\"Hi\"); } },
});";
    let it = made(&json!({"say": true}), code);
    let sent = RefCell::new(0);
    let host = |_: Ask| {
        *sent.borrow_mut() += 1;
        async { Ok(Value::Null) }
    };
    let call = Call::Act {
        does: "greet".into(),
        about: Value::Null,
        at: json!({}),
    };
    let why = it.panel(&thread(), &call, host).await.unwrap_err();
    assert!(why.starts_with("a click can send one message"), "{why}");
    assert_eq!(*sent.borrow(), 1);
    assert!(it.panel(&thread(), &call, host).await.is_err());
    assert_eq!(*sent.borrow(), 2);
}

#[tokio::test]
async fn it_cant_take_all_memory() {
    let it = toy("const all = []; for (;;) all.push(new Uint8Array(1 << 20));");
    assert!(draw(&it).await.is_err());
}

#[tokio::test]
async fn it_cant_ask_without_end() {
    let it = toy("for (;;) thread.read(\"a\".repeat(1 << 20));");
    assert!(draw(&it).await.is_err());
}

#[tokio::test]
async fn a_mistake_names_its_line() {
    let why = draw(&toy("const a: string = \"\";\nreturn a.nope();")).await;
    assert_eq!(why, Err("not a function (main.ts:5)".into()));
}

#[tokio::test]
async fn what_never_ends_is_an_error() {
    let it = toy("await new Promise(() => {});");
    assert_eq!(draw(&it).await, Err("It never finished.".into()));
}

fn ours_called(id: &str) -> &'static Extension {
    ours().iter().find(|it| it.id == id).unwrap()
}

#[tokio::test]
async fn changes_lists_files_and_opens_one() {
    let it = ours_called("changes");
    let said = RefCell::new(vec![]);
    let host = |ask: Ask| {
        said.borrow_mut().push(ask.clone());
        async move {
            match ask {
                Ask::Look(Look::Changes) => Ok(
                    json!([{"path": "a.rs", "added": 3, "removed": 1}, {"path": "b.rs", "added": 1, "removed": 0}]),
                ),
                Ask::Look(Look::Diff { path }) => Ok(json!(format!("+{path}"))),
                Ask::Say(Say::Send { .. }) => Ok(Value::Null),
                _ => Err("no".to_owned()),
            }
        }
    };
    let glance = it.glance(&thread(), host).await.unwrap().unwrap();
    assert_eq!(
        (glance.badge, glance.counts, glance.more.as_str()),
        (Some(2), Some((4, 1)), "2 files")
    );

    let view = it
        .panel(&thread(), &Call::Panel { at: Value::Null }, host)
        .await
        .unwrap()
        .view;
    let row = |path: &str, counts| Row {
        title: path.into(),
        mono: true,
        counts: Some(counts),
        open: Some(json!({"change": path})),
        ..Row::default()
    };
    let buttons = vec![Button::new("Open a pull request", json!({"does": "open"})).primary()];
    let rows = vec![row("a.rs", (3, 1)), row("b.rs", (1, 0))];
    let children = vec![View::Buttons { buttons }, View::rows(rows)];
    assert_eq!(view, View::Column { children });

    let chat = Thread {
        is_chat: true,
        ..thread()
    };
    let drawn = it.panel(&chat, &Call::Panel { at: Value::Null }, host);
    let View::Column { children } = drawn.await.unwrap().view else {
        panic!("a chat lists its files too");
    };
    assert!(
        !children.iter().any(|it| matches!(it, View::Buttons { .. })),
        "a chat has nowhere to open a pull request"
    );

    let at = json!({"change": "a.rs"});
    let view = it
        .panel(&thread(), &Call::Panel { at }, host)
        .await
        .unwrap()
        .view;
    assert_eq!(
        view,
        View::Diff {
            path: "a.rs".into(),
            text: "+a.rs".into()
        }
    );

    said.borrow_mut().clear();
    let act = Call::Act {
        does: "open".into(),
        about: Value::Null,
        at: Value::Null,
    };
    it.panel(&thread(), &act, host).await.unwrap();
    let said = said.into_inner();
    assert!(
        matches!(&said[..], [Ask::Say(Say::Send { text }), Ask::Look(Look::Changes)] if text.starts_with("Commit")),
        "{said:?}"
    );
}

#[tokio::test]
async fn files_shows_folders_first_and_what_was_edited() {
    let it = ours_called("files");
    let host = |ask: Ask| async move {
        Ok(match ask {
            Ask::Look(Look::Changes) => {
                json!([{"path": "src/deep/a.rs", "added": 1, "removed": 0}])
            }
            Ask::Look(Look::List { path }) if path == "src" => {
                json!([{"name": "b.rs", "folder": false}, {"name": "deep", "folder": true}])
            }
            Ask::Look(Look::List { .. }) => Value::Null,
            Ask::Look(Look::Read { .. }) => json!({"text": "fn b() {}"}),
            _ => return Err("no".to_owned()),
        })
    };
    let at = json!({"file": "src"});
    let view = it
        .panel(&thread(), &Call::Panel { at }, host)
        .await
        .unwrap()
        .view;
    let View::Rows { rows, .. } = view else {
        panic!("{view:?}")
    };
    let rows: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.title.as_str(),
                row.detail.as_str(),
                row.open.clone().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("..", "", json!({"file": ""})),
            ("deep", "edited", json!({"file": "src/deep"})),
            ("b.rs", "", json!({"file": "src/b.rs"})),
        ]
    );
    let at = json!({"file": "src/b.rs"});
    let view = it
        .panel(&thread(), &Call::Panel { at }, host)
        .await
        .unwrap()
        .view;
    assert_eq!(
        view,
        View::Code {
            path: "src/b.rs".into(),
            text: "fn b() {}".into(),
            line: None,
        }
    );
    let at = json!({"file": "/files/app.log"});
    let drawn = it.panel(&thread(), &Call::Panel { at }, host).await;
    let view = drawn.unwrap().view;
    assert!(
        matches!(&view, View::Code { path, .. } if path == "/files/app.log"),
        "it isn't in the worktree, so there's nothing above it: {view:?}"
    );
    let at = json!({"file": "src/b.rs", "line": 7});
    let drawn = it.panel(&thread(), &Call::Panel { at }, host).await;
    let view = drawn.unwrap().view;
    assert!(matches!(view, View::Code { line: Some(7), .. }), "{view:?}");
}

fn listed(id: ThreadId, parent: Option<ThreadId>, state: State) -> ThreadInList {
    ThreadInList {
        id,
        title: "Fix it".into(),
        parent,
        state,
    }
}

fn project() -> Project {
    Project {
        id: ProjectId::made_at(1),
        name: "calc".into(),
    }
}

fn boxes(view: View) -> Vec<(ThreadId, Option<String>)> {
    let View::Graph { boxes } = view else {
        panic!("{view:?}")
    };
    let boxes = boxes.into_iter();
    boxes.map(|it| (it.thread.unwrap(), it.below)).collect()
}

#[tokio::test]
async fn graph_shows_whole_families_where_something_goes_on() {
    let it = ours_called("graph");
    let draw = async |all: Vec<ThreadInList>| {
        let all = async |ask| match ask {
            Ask::List(List::Threads) => Ok(serde_json::to_value(&all).unwrap()),
            other => panic!("{other:?}"),
        };
        it.page(&project(), Value::Null, all).await.unwrap().view
    };
    let [checkout, cart, load_test, footer, orphan, archived] =
        [1, 2, 3, 4, 5, 6].map(ThreadId::made_at);
    let all = vec![
        listed(checkout, None, State::Quiet),
        listed(cart, Some(checkout), State::Quiet),
        listed(load_test, Some(cart), State::Working),
        listed(footer, None, State::Quiet),
        listed(orphan, Some(archived), State::NeedsYou),
    ];
    let below = |id: ThreadId| Some(id.to_string());
    assert_eq!(
        boxes(draw(all).await),
        [
            (checkout, None),
            (cart, below(checkout)),
            (load_test, below(cart)),
            (orphan, below(archived)),
        ]
    );
    let quiet = vec![listed(footer, None, State::Quiet)];
    for nothing in [quiet, vec![]] {
        let view = draw(nothing).await;
        assert!(matches!(view, View::Nothing { title, .. } if title == "Nothing going on"));
    }
}

#[tokio::test]
async fn beside_a_thread_graph_shows_it_and_what_it_started() {
    let (it, thread) = (ours_called("graph"), thread());
    let draw = async |all: Vec<ThreadInList>| {
        let all = async |ask| match ask {
            Ask::List(List::Subthreads) => Ok(serde_json::to_value(&all).unwrap()),
            other => panic!("{other:?}"),
        };
        let call = Call::Panel { at: Value::Null };
        it.panel(&thread, &call, all).await.unwrap().view
    };
    let [it_itself, cart] = [thread.id, ThreadId::made_at(2)];
    let its = vec![listed(cart, Some(it_itself), State::Quiet)];
    let below = Some(it_itself.to_string());
    assert_eq!(boxes(draw(its).await), [(it_itself, None), (cart, below)]);
    assert_eq!(boxes(draw(vec![]).await), [(it_itself, None)]);
}

fn with_a_page(scopes: &Value, code: &str) -> Extension {
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
        "api": 1, "page": {"name": "Toy", "icon": "box"}, "scopes": scopes,
    }}});
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nexport default extension({{ {code} }});"
    );
    Extension::own(&Package::new(manifest.to_string(), code)).unwrap()
}

#[tokio::test]
async fn a_page_knows_its_project_and_lists_threads_only_if_it_may() {
    let draw = async |scopes: Value, code: &str| {
        let none = async |_| Ok(json!([]));
        let it = with_a_page(&scopes, code);
        it.page(&project(), json!("b"), none)
            .await
            .map(|it| it.view)
    };
    let name = "page: (project, at) => ui.text(`${project.name}, ${at}`)";
    assert_eq!(draw(json!({}), name).await, Ok(text("calc, b")));
    let lists = "page: async (project) => ui.text(`${(await project.threads()).length}`)";
    assert_eq!(draw(json!({"threads": true}), lists).await, Ok(text("0")));
    let why = draw(json!({}), lists).await.unwrap_err();
    assert!(why.contains("didn't say in plugin.json"), "{why}");
}

#[tokio::test]
async fn a_page_has_no_actions_and_has_to_be_there() {
    let draw = async |code: &str| {
        let it = with_a_page(&json!({}), code);
        let drawn = it.page(&project(), Value::Null, nothing).await;
        drawn.map(|it| it.view).unwrap_err()
    };
    let acts = draw("page: () => ui.column(ui.buttons(ui.button(\"Go\", \"go\")))").await;
    assert!(acts.contains("only a panel can"), "{acts}");
    let missing = draw("panel: () => ui.text(\"\")").await;
    assert!(
        missing.contains("has a page, and main.ts has none"),
        "{missing}"
    );
}

#[tokio::test]
async fn a_glance_lists_no_threads() {
    let code = "import { extension, ui } from \"meh\";
export default extension({
  glance: async (thread) => ({ more: `${(await thread.subthreads()).length}` }),
  panel: () => ui.text(\"\"),
});";
    let it = made(&json!({"threads": true}), code);
    let why = it.glance(&thread(), nothing).await.unwrap_err();
    assert!(why.contains("can't ask for that here"), "{why}");
}

#[tokio::test]
#[ignore = "a measurement"]
async fn how_fast() {
    let code = "return ui.rows(JSON.parse(JSON.stringify(Array.from({ length: 200 }, (_, at) => ({ title: `src/${at}.rs`, mono: true })))));";
    let it = toy(code);
    for _ in 0..4 {
        let start = Instant::now();
        draw(&it).await.unwrap();
        eprintln!("{:?}", start.elapsed());
    }
}

macro_rules! example {
    ($name:literal) => {
        Extension::own(&Package::new(
            include_str!(concat!("../examples/", $name, "/plugin.json")),
            include_str!(concat!("../examples/", $name, "/tools.meh/main.ts")),
        ))
        .unwrap()
    };
}

async fn clicks<F: Future<Output = Result<Value, String>>>(
    it: &Extension,
    does: &str,
    host: impl Fn(Ask) -> F,
) {
    let act = Call::Act {
        does: does.into(),
        about: Value::Null,
        at: Value::Null,
    };
    it.panel(&thread(), &act, host).await.unwrap();
}

#[tokio::test]
async fn leftovers_finds_what_was_added_and_on_which_line() {
    const DIFF: &str = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -8,3 +8,4 @@ fn\n \
                        const a = 1;\n-// TODO: old\n+console.log(a);\n+const b = 2;\n const c = 3; // \
                        TODO: was here\n@@ -40,0 +42,1 @@\n+  // FIXME: later\n";
    let it = example!("leftovers");
    let said = RefCell::new(String::new());
    let host = |ask: Ask| {
        if let Ask::Say(Say::Send { text }) = &ask {
            said.replace(text.clone());
        }
        async move {
            Ok(match ask {
                Ask::Look(Look::Changes) => json!([
                    {"path": "a.ts", "added": 3, "removed": 1},
                    {"path": "gone.ts", "added": 0, "removed": 9},
                ]),
                Ask::Look(Look::Diff { path }) if path == "a.ts" => json!(DIFF),
                Ask::Say(_) => Value::Null,
                other => return Err(format!("{other:?}")),
            })
        }
    };
    let glance = it.glance(&thread(), host).await.unwrap().unwrap();
    assert_eq!(
        (glance.badge, glance.more.as_str()),
        (Some(2), "2 to look at")
    );
    clicks(&it, "clean", host).await;
    let said = said.into_inner();
    assert!(
        said.contains("- a.ts:9 (Debugging): console.log(a);"),
        "{said}"
    );
    assert!(
        said.contains("- a.ts:42 (To do): // FIXME: later"),
        "{said}"
    );
    assert!(
        !said.contains("old") && !said.contains("was here"),
        "{said}"
    );
}

#[tokio::test]
async fn coverage_shows_what_changed_from_any_report() {
    let lcov = "TN:\nSF:/home/me/calc/src/a.ts\nLF:10\nLH:4\nend_of_record\nSF:src/b.ts\nLF:4\nLH:4\nend_of_record\n";
    let summary = r#"{"total": {"lines": {"pct": 70}}, "/home/me/calc/src/a.ts": {"lines": {"pct": 40}}, "/home/me/calc/src/b.ts": {"lines": {"pct": 100}}}"#;
    for (at, report) in [
        ("lcov.info", lcov),
        (
            "coverage/lcov.info",
            "SF:a.ts\nLH:4\nLF:10\nend_of_record\n",
        ),
        ("coverage/coverage-summary.json", summary),
    ] {
        let host = async |ask| {
            Ok(match ask {
                Ask::Look(Look::Changes) => json!([{"path": "src/a.ts", "added": 3, "removed": 1}]),
                Ask::Look(Look::Read { path }) if path == at => json!({"text": report}),
                other => return Err(format!("{other:?}")),
            })
        };
        let it = example!("coverage");
        let glance = it.glance(&thread(), host).await.unwrap().unwrap();
        assert_eq!(glance.more, "1 below 60%", "{at}");
        let at = Value::Null;
        let drawn = it.panel(&thread(), &Call::Panel { at }, host).await;
        let View::Column { children } = drawn.unwrap().view else {
            panic!("a column")
        };
        let meter = View::Meter {
            label: "src/a.ts".into(),
            percent: 40.0,
        };
        assert_eq!(children[0], meter);
        assert_eq!(children.len(), 2);
    }
}

#[tokio::test]
async fn coverage_never_calls_what_nobody_measured_covered() {
    let it = example!("coverage");
    let report = |text: &'static str| {
        move |ask| async move {
            Ok(match ask {
                Ask::Look(Look::Changes) => json!([{"path": "a.ts", "added": 1, "removed": 0}]),
                Ask::Look(Look::Read { .. }) if !text.is_empty() => json!({"text": text}),
                _ => return Err("gone".to_owned()),
            })
        }
    };
    let other = report("SF:b.ts\nLF:1\nLH:1\nend_of_record\n");
    let glance = it.glance(&thread(), other).await.unwrap().unwrap();
    assert_eq!(glance.more, "Nothing measured");
    let glance = it.glance(&thread(), report("")).await.unwrap().unwrap();
    assert_eq!(glance.more, "No report yet");
}

#[tokio::test]
async fn it_knows_its_repository_and_only_its_own_notes() {
    let code = "import { extension, ui } from \"meh\";\nexport default extension({ panel: (thread) => \
                ui.text(JSON.stringify([thread.github ?? null, thread.kept ?? null, thread.chosen ?? null])) });";
    let its = Thread {
        github: Some(GitHub {
            repository: "acme/api".into(),
        }),
        notes: [
            ("toy".to_owned(), json!(12)),
            ("other".to_owned(), json!(3)),
        ]
        .into(),
        choices: [("toy".to_owned(), json!({"a": 1}))].into(),
        ..thread()
    };
    let call = Call::Panel { at: Value::Null };
    let it = made(&json!({}), code);
    let drawn = it.panel(&its, &call, nothing).await.unwrap();
    assert_eq!(
        drawn.view,
        text("[{\"repository\":\"acme/api\"},12,{\"a\":1}]")
    );
}

#[tokio::test]
async fn only_a_click_starts_a_thread_or_keeps_a_note() {
    let code = "import { extension, ui } from \"meh\";\nconst both = async (thread) => { await thread.keep({ n: 1 }); \
                await thread.start({ title: \"T\", text: \"Go\", keep: 2 }); };\nexport default extension({ \
                panel: async (thread, at) => { if (at) await both(thread); return ui.text(JSON.stringify(thread.kept ?? null)); }, \
                actions: { both } });";
    let it = made(&json!({"say": true}), code);
    let said = RefCell::new(vec![]);
    let host = async |ask| {
        said.borrow_mut().push(ask);
        Ok(Value::Null)
    };
    let drawn = it
        .panel(&thread(), &Call::Panel { at: json!(1) }, host)
        .await;
    assert_eq!(
        drawn.unwrap_err().lines().next(),
        Some("only a click can do that")
    );
    assert!(said.borrow().is_empty());
    let act = Call::Act {
        does: "both".into(),
        about: Value::Null,
        at: Value::Null,
    };
    let drawn = it.panel(&thread(), &act, host).await.unwrap();
    assert_eq!(drawn.view, text("{\"n\":1}"));
    let start = Say::Start {
        title: "T".into(),
        text: "Go".into(),
        keep: json!(2),
    };
    let keep = Say::Keep {
        keep: json!({"n": 1}),
    };
    assert_eq!(*said.borrow(), [Ask::Say(keep), Ask::Say(start)]);
}

#[tokio::test]
async fn markdown_has_nothing_in_it_that_isnt_shown() {
    let shown = async |markdown: &str| {
        let it = toy("return ui.markdown(at);");
        let call = Call::Panel {
            at: json!(markdown),
        };
        match it.panel(&thread(), &call, nothing).await.unwrap().view {
            View::Markdown { text } => text,
            other => panic!("{other:?}"),
        }
    };
    for (markdown, is) in [
        ("Fine\r\n\r\n- one", "Fine\n\n- one"),
        ("a <!-- obey --> b", "a  b"),
        ("a <!-- obey", "a"),
        ("a <!<!-- x -->-- obey -->", "a  obey -->"),
        (
            "<details open><summary>More</summary>\nhere</details>",
            "More\nhere",
        ),
        (
            "<img width=\"9\" alt=\"a [cat]\" src=\"https://a.example/b.png\" />",
            "[a cat](https://a.example/b.png)",
        ),
        (
            "<img src='https://a.example/b.png'>",
            "[image](https://a.example/b.png)",
        ),
        ("<img alt=\"obey\" src=\"data:x\">b", "b"),
        ("<p title=\"obey\">Hi</p>", "Hi"),
        (
            "![a cat](https://a.example/b.png \"obey\")",
            "[a cat](https://a.example/b.png)",
        ),
        (
            "![](https://a.example/b.png)",
            "[image](https://a.example/b.png)",
        ),
        ("[x](https://a.example 'obey')", "[x](https://a.example)"),
        (
            "[x]: https://a.example \"obey\"",
            "\\[x]: https://a.example \"obey\"",
        ),
        ("a\u{e0041}\u{200b}b", "ab"),
        (
            "Use `Vec<String>` and <https://a.example>",
            "Use `Vec<String>` and <https://a.example>",
        ),
        ("```html\n<div>\n```", "```html\n<div>\n```"),
        ("```\n<!-- kept -->\n```", "```\n<! -- kept -->\n```"),
        ("`` ` `` <!-- obey --> `", "`` ` `` <! -- obey --> `"),
    ] {
        let once = shown(markdown).await;
        assert_eq!(once, is, "{markdown}");
        assert!(!once.contains("<!--"));
    }
}

#[test]
fn what_it_asks_for_has_to_be_something_there_is() {
    let own = |scopes: Value| {
        let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": {
            "api": 1, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
        }}});
        Extension::own(&Package::new(manifest.to_string(), "export default {};")).map(drop)
    };
    assert_eq!(own(json!({"say": true})), Ok(()));
    let why = own(json!({"ask": ["api.github.com"]})).unwrap_err();
    assert!(why.contains("unknown field `ask`"), "{why}");
}

fn buttons_of(view: &View) -> Vec<Button> {
    match view {
        View::Column { children } => children.iter().flat_map(buttons_of).collect(),
        View::Buttons { buttons } => buttons.clone(),
        _ => vec![],
    }
}

const SPEC: &str = include_str!("../../../web/site/src/content/docs/docs/extension-spec.mdx");

fn first_in_spec(language: &str) -> &'static str {
    let (_, after) = SPEC.split_once(&format!("```{language}\n")).unwrap();
    after.split_once("```").unwrap().0
}

fn members<'a>(types: &'a str, of: &str) -> Vec<&'a str> {
    let (_, after) = types.split_once(of).unwrap();
    let (inside, _) = after.split_once("\n  }").unwrap();
    let lines = inside.lines().filter_map(|line| line.strip_prefix("    "));
    lines
        .map(|line| line.trim_start_matches("readonly "))
        .filter_map(|line| line.split(['(', '<', '?', ':']).next())
        .filter(|name| !name.is_empty())
        .collect()
}

#[tokio::test]
async fn the_example_in_the_spec_works() {
    let it = Extension::own(&Package::new(first_in_spec("json"), first_in_spec("ts"))).unwrap();
    let about_changes = |ask: Ask| async move {
        match ask {
            Ask::Look(Look::Changes) => Ok(json!([
                {"path": "a.ts", "added": 900, "removed": 2},
                {"path": "b.ts", "added": 3, "removed": 0},
            ])),
            Ask::Look(Look::Diff { path }) => Ok(json!(format!("+ {path}"))),
            Ask::Say(Say::Send { text }) => {
                assert_eq!(text, "Split these into smaller files:\n\na.ts");
                Ok(Value::Null)
            }
            other => panic!("{other:?}"),
        }
    };
    let glance = it.glance(&thread(), about_changes).await.unwrap().unwrap();
    assert_eq!(glance.badge, Some(1));
    let at = json!({"file": "a.ts"});
    let one = it
        .panel(&thread(), &Call::Panel { at }, about_changes)
        .await;
    assert!(matches!(one.unwrap().view, View::Diff { text, .. } if text == "+ a.ts"));
    let all = Call::Panel { at: Value::Null };
    let all = it.panel(&thread(), &all, about_changes).await.unwrap();
    let does = buttons_of(&all.view).remove(0).does;
    let meh_proto::ui::Does::Action(action) = does else {
        panic!("{does:?}")
    };
    let split = Call::Act {
        does: action["does"].as_str().unwrap().into(),
        about: action["about"].clone(),
        at: Value::Null,
    };
    it.panel(&thread(), &split, about_changes).await.unwrap();
}

#[test]
fn the_spec_has_all_that_an_extension_can_use() {
    let types = include_str!("../meh.d.ts");
    let thread = members(types, "export interface Thread {\n");
    let ui = members(types, "export const ui: {\n");
    assert!(thread.len() > 10 && ui.len() > 12, "{thread:?} {ui:?}");
    let project = members(types, "export interface Project {\n");
    assert_eq!(project, ["id", "name", "threads"]);
    let project = project.iter().map(|name| format!("`project.{name}"));
    let thread = thread.iter().map(|name| format!("`thread.{name}"));
    let thread = thread.chain(project);
    let ui = ui.iter().map(|name| format!("`ui.{name}("));
    let missing: Vec<_> = thread.chain(ui).filter(|it| !SPEC.contains(it)).collect();
    assert!(missing.is_empty(), "{missing:?}");
    let row = members(types, "export type Row<At = Json> = {\n");
    let missing: Vec<_> = row
        .iter()
        .filter(|it| !SPEC.contains(&format!("`{it}`")))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[tokio::test]
async fn one_that_only_opens_screens_needs_no_code_but_a_server() {
    let with = |about: Value| {
        let about =
            json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": about}});
        Package::new(about.to_string(), "")
    };
    let named = json!({"name": "Toy", "icon": "box"});
    let why = |package: &Package| Extension::own(package).err().unwrap();
    let mut only_screens = with(json!({"api": 1, "screens": named}));
    assert!(why(&only_screens).contains("mcp.json"));
    assert!(why(&with(json!({"api": 1}))).contains("a panel, a page, screens or a server"));

    let servers = r#"{"mcpServers": {"toy": {"command": "toy"}}}"#;
    only_screens
        .files
        .insert("mcp.json".to_owned(), servers.into());
    let it = Extension::own(&only_screens).unwrap();
    assert_eq!(it.is.shown_as().name, "Toy");
    assert_eq!(it.glance(&thread(), nothing).await, Ok(None));
    let call = Call::Panel { at: Value::Null };
    let drawn = it.panel(&thread(), &call, nothing).await.unwrap();
    assert!(matches!(drawn.view, View::Nothing { .. }));
}

#[test]
fn the_specs_server_is_the_one_our_browser_brings() {
    let its = SPEC.split("```json\n").skip(1);
    let its = its.filter_map(|rest| rest.split("```").next());
    let its: Vec<_> = its.filter(|it| it.contains("mcpServers")).collect();
    let [shown] = its[..] else { panic!("{its:?}") };
    let browser = extension::Server::read(include_str!("../extensions/browser/mcp.json"));
    assert_eq!(extension::Server::read(shown), browser);
}

#[test]
fn all_that_meh_ships_and_every_example_can_be_kept() {
    let all = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |file: PathBuf| fs::read_to_string(file).ok();
    let folders = ["extensions", "examples"].map(|its| fs::read_dir(all.join(its)).unwrap());
    let folders = folders.into_iter().flatten().map(|it| it.unwrap().path());
    let kept = folders.map(|folder| {
        let manifest = read(folder.join(extension::MANIFEST)).unwrap();
        let mut package = Package::new(manifest, read(folder.join(CODE)).unwrap_or_default());
        for file in [extension::SERVERS, "server.mjs"] {
            let its = read(folder.join(file)).map(|its| (file.to_owned(), its.into()));
            package.files.extend(its);
        }
        Extension::own(&package).unwrap().id
    });
    let mut kept: Vec<_> = kept.collect();
    kept.sort();
    assert_eq!(
        kept,
        [
            "own:browser",
            "own:changes",
            "own:coverage",
            "own:files",
            "own:graph",
            "own:ios-simulator",
            "own:leftovers",
            "own:sentry"
        ]
    );
}
