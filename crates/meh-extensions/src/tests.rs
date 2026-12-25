use super::*;
use meh_proto::{
    extension::CODE,
    ui::{Point, Row, Share},
};
use serde_json::json;
use std::{cell::RefCell, fs, path::Path, time::Instant};
use tokio::sync::Notify;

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
        "api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
    }}});
    Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
}

fn toy(panel: &str) -> Extension {
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nlet draws = 0;\nexport default extension({{ panel: {{ async render(thread, at) {{\n{panel}\n}} }} }});"
    );
    made(&json!({"read": true}), &code)
}

async fn nothing(_: Ask) -> Result<Value, String> {
    Err("there's nothing here".into())
}

async fn draw(it: &Extension) -> Result<View, String> {
    it.panel(&thread(), Value::Null, nothing)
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
    let waits = it.panel(&stuck, Value::Null, |_| std::future::pending());
    tokio::select! {
        biased;
        _ = waits => panic!("nobody answered it"),
        drawn = draw(&it) => assert_eq!(drawn, Ok(text("Fine"))),
    }
}

#[tokio::test]
async fn what_a_new_one_starts_from_works() {
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
        "api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": {"changes": true, "say": true},
    }}});
    let code = include_str!("../starter/tools.meh/main.ts");
    let it = Extension::own(&Package::new(manifest.to_string(), code)).unwrap();
    assert_eq!(it.id, "own:toy");
    let host = async |ask| match ask {
        Ask::Look(Look::Changes) => Ok(json!([{"path": "a.rs", "added": 1, "removed": 0}])),
        Ask::Say(Say::Send { .. }) => Ok(Value::Null),
        other => Err(format!("{other:?}")),
    };
    let glance = it.glance(&thread(), host).await.unwrap().unwrap();
    assert_eq!(glance.more, "1 file changed");
    let explains = ("explain".into(), Value::Null);
    it.click(&thread(), explains, host).await.unwrap();
    let drawn = it.panel(&thread(), Value::Null, host).await.unwrap();
    assert!(matches!(drawn.view, View::Column { children } if children.len() == 3));
}

#[test]
fn a_name_that_cannot_be_a_folder_is_refused() {
    let named = |name: &str| {
        let manifest = json!({"name": name, "description": "", "extensions": {"tools.meh": {
            "api": 11, "panel": {"name": "Toy", "icon": "box"},
        }}});
        Extension::own(&Package::new(manifest.to_string(), "export default {};")).map(|it| it.id)
    };
    assert_eq!(named("test-2"), Ok("own:test-2".to_owned()));
    for bad in ["", "Test", "../a", "a/b", "own:a"] {
        assert!(named(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_part_that_only_the_manifest_has_is_found_without_drawing() {
    let with = |code: &str| {
        let its = json!({
            "api": 11,
            "account": an_account(),
            "panel": {"name": "Toy", "icon": "box"},
            "page": {"name": "All", "icon": "box"},
            "settings": {},
        });
        let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": its}});
        let code = format!(
            "import {{ extension }} from \"meh\";
            const its = {{ render() {{ throw new Error(\"it was drawn\"); }} }};
            export default extension({{ {code} }});"
        );
        let it = Extension::read(&Package::new(manifest.to_string(), code)).unwrap();
        it.has_each_part()
    };
    let missing = |what: &str, part: &str| {
        let why = format!("plugin.json has {what}, and main.ts has no {part}.render");
        Err(why)
    };
    let why =
        |code: &str| with(code).map_err(|why| why.split(" (main.ts").next().unwrap().to_owned());
    let (panel, page, settings) = ("panel: its", "page: its", "settings: its");
    let of = |parts: &[&str]| why(&parts.join(", "));
    assert_eq!(of(&[panel, page, settings]), Ok(()));
    assert_eq!(of(&[page, settings]), missing("a panel", "panel"));
    assert_eq!(of(&[panel, settings]), missing("a page", "page"));
    assert_eq!(of(&[panel, page]), missing("settings", "settings"));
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
    assert_eq!(
        why,
        "toy didn't say in plugin.json that it does that: scopes.changes"
    );
}

#[tokio::test]
async fn drawing_says_nothing_to_agents() {
    let code = "import { extension, ui } from \"meh\";
export default extension({ panel: {
  render: async (thread) => ui.text(`${await thread.send(\"Hi\")}`),
  actions: { greet: (thread) => thread.send(\"Hi\") },
} });";
    let it = made(&json!({"say": true}), code);
    let fine = |_: Ask| async { Ok(Value::Null) };
    let why = it.panel(&thread(), Value::Null, fine).await.unwrap_err();
    assert!(why.starts_with("only a click can do that"), "{why}");
    let greets = ("greet".into(), Value::Null);
    assert_eq!(it.click(&thread(), greets, fine).await, Ok(()));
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
    assert_eq!(
        draw(&it).await,
        Err("It took too long, so meh stopped it.".into())
    );
    let at = json!({"fine": true});
    let again = it.panel(&thread(), at, nothing).await;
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
export default extension({ panel: {
  render: async () => ui.text(\"sent\"),
  actions: { greet: async (thread) => { for (;;) await thread.send(\"Hi\"); } },
} });";
    let it = made(&json!({"say": true}), code);
    let sent = RefCell::new(0);
    let host = |_: Ask| {
        *sent.borrow_mut() += 1;
        async { Ok(Value::Null) }
    };
    let greets = || ("greet".into(), Value::Null);
    let why = it.click(&thread(), greets(), host).await.unwrap_err();
    assert!(why.starts_with("a click can send one message"), "{why}");
    assert_eq!(*sent.borrow(), 1);
    assert!(it.click(&thread(), greets(), host).await.is_err());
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

fn that_shows(read: &Value) -> Extension {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": 11, "panel": named, "page": named, "scopes": {"read": read}});
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": ours}});
    let code = "const its = { render: (_, at) => at }; export default { panel: its, page: its };";
    Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
}

#[tokio::test]
async fn it_shows_only_files_that_it_may_read_and_only_beside_a_thread() {
    let saves = |path: &str| json!({"view": "code", "path": path, "text": "", "saves": true});
    let file = |path: &str| json!({"view": "file", "path": path});
    let within = |view: Value| json!({"view": "column", "children": [view]});
    let some = json!(["docs"]);
    for (read, at, why) in [
        (&json!(true), file("a.png"), None),
        (&some, saves("docs/a.md"), None),
        (&some, file("src/a.png"), Some("scopes")),
        (&some, within(saves("src/a.rs")), Some("scopes")),
        (&some, file("docs/../.env"), Some("scopes")),
        (&json!(false), file("a.png"), Some("scopes")),
    ] {
        let it = that_shows(read);
        let drawn = it.panel(&thread(), at.clone(), nothing).await;
        match why {
            None => assert!(drawn.is_ok(), "{at}: {drawn:?}"),
            Some(why) => assert!(drawn.unwrap_err().contains(why), "{at}"),
        }
        let on_a_page = it.page(&project(), at.clone(), nothing).await;
        assert!(on_a_page.unwrap_err().contains("only a panel"), "{at}");
    }
}

#[tokio::test]
async fn a_search_is_for_a_panel_that_knows_its_api() {
    let with = |api: u32, view: &str| {
        let named = json!({"name": "Toy", "icon": "box"});
        let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": {
            "api": api, "panel": named, "page": named,
        }}});
        let draws = match api {
            11 => format!("panel: {{ render: () => {view} }}, page: {{ render: () => {view} }}"),
            _ => format!("panel: () => {view}"),
        };
        let code = format!(
            "import {{ extension, ui }} from \"meh\";\nexport default extension({{ {draws} }});"
        );
        Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
    };
    let search = "ui.search({ label: \"Find\", open: { a: 1 } }, ui.text(\"Hi\"))";
    let trail = "ui.under(null, ui.text(\"Hi\"), { trail: [{ label: \"Hi\" }] })";
    for view in [search, trail] {
        assert_eq!(draw(&with(11, view)).await, Ok(text("Hi")));
        let older = draw(&with(10, view)).await.unwrap_err();
        assert!(older.contains("need \"api\": 11"), "{older}");
        let project = Project {
            id: ProjectId::made_at(1),
            name: "calc".into(),
        };
        let page = with(11, view);
        let page = page.page(&project, Value::Null, nothing).await;
        assert!(page.unwrap_err().contains("only a panel"));
    }
    let odd = "ui.search({ label: \"Find\", open: \"src\" }, ui.text(\"Hi\"))";
    assert!(
        draw(&with(11, odd))
            .await
            .unwrap_err()
            .contains("an object")
    );
}

fn project() -> Project {
    Project {
        id: ProjectId::made_at(1),
        name: "calc".into(),
    }
}

fn with_a_page(scopes: &Value, code: &str) -> Extension {
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
        "api": 11, "page": {"name": "Toy", "icon": "box"}, "scopes": scopes,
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
    let name = "page: { render: (project, at) => ui.text(`${project.name}, ${at}`) }";
    assert_eq!(draw(json!({}), name).await, Ok(text("calc, b")));
    let lists =
        "page: { render: async (project) => ui.text(`${(await project.threads()).length}`) }";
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
    let acts =
        draw("page: { render: () => ui.column(ui.buttons(ui.button(\"Go\", \"go\"))) }").await;
    assert!(acts.contains("only a panel can"), "{acts}");
    let missing = draw("panel: { render: () => ui.text(\"\") }").await;
    assert!(
        missing.contains("has a page, and main.ts has no page.render"),
        "{missing}"
    );
}

#[tokio::test]
async fn a_glance_lists_no_threads() {
    let code = "import { extension, ui } from \"meh\";
export default extension({ panel: {
  glance: async (thread) => ({ more: `${(await thread.subthreads()).length}` }),
  render: () => ui.text(\"\"),
} });";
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

#[tokio::test]
async fn it_knows_its_repository_and_only_its_own_notes() {
    let code = "import { extension, ui } from \"meh\";\nexport default extension({ panel: { render: (thread) => \
                ui.text(JSON.stringify([thread.github ?? null, thread.saved ?? null, thread.saved_for_project ?? null])) } });";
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
    let it = made(&json!({}), code);
    let drawn = it.panel(&its, Value::Null, nothing).await.unwrap();
    assert_eq!(
        drawn.view,
        text("[{\"repository\":\"acme/api\"},12,{\"a\":1}]")
    );
}

#[tokio::test]
async fn only_a_click_starts_a_thread_or_keeps_a_note() {
    let code = "import { extension, ui } from \"meh\";\nconst both = async (thread) => { await thread.save({ n: 1 }); \
                await thread.start({ title: \"T\", text: \"Go\", save: 2 }); };\nexport default extension({ panel: { \
                render: async (thread, at) => { if (at) await both(thread); return ui.text(JSON.stringify(thread.saved ?? null)); }, \
                actions: { both } } });";
    let it = made(&json!({"say": true}), code);
    let said = RefCell::new(vec![]);
    let host = async |ask| {
        said.borrow_mut().push(ask);
        Ok(Value::Null)
    };
    let drawn = it.panel(&thread(), json!(1), host).await;
    assert_eq!(
        drawn.unwrap_err().lines().next(),
        Some("only a click can do that")
    );
    assert!(said.borrow().is_empty());
    let both = ("both".into(), Value::Null);
    it.click(&thread(), both, host).await.unwrap();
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
        let at = json!(markdown);
        match it.panel(&thread(), at, nothing).await.unwrap().view {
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
            "api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
        }}});
        Extension::own(&Package::new(manifest.to_string(), "export default {};")).map(drop)
    };
    assert_eq!(own(json!({"say": true})), Ok(()));
    let why = own(json!({"ask": ["api.github.com"]})).unwrap_err();
    assert!(why.contains("unknown field `ask`"), "{why}");
}

const SPEC: &str = include_str!("../../../web/site/src/content/docs/docs/extensions/building.mdx");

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

#[test]
fn the_example_in_the_spec_works() {
    let test = "import { assert, test, tries } from \"meh/test\";
const thread = { changes: [{ path: \"a.ts\", added: 900, removed: 2 }, { path: \"b.ts\", added: 3, removed: 0 }], diffs: { \"a.ts\": \"+ a\" } };
test(\"it works\", async () => {
  assert.equal((await tries.glance({ thread }))?.more, \"1 over 200 lines\");
  const panel = await tries.panel({ thread });
  assert.deepEqual((await panel.open(\"a.ts\")).data, { view: \"diff\", path: \"a.ts\", text: \"+ a\" });
  const { effects } = await panel.click(\"Split them up\");
  assert.deepEqual(effects.sent, [\"Split these into smaller files:\\n\\na.ts\"]);
});";
    let it = Package::new(first_in_spec("json"), first_in_spec("ts"));
    let all = Kit::of(&it, test).unwrap().tests().unwrap();
    assert_eq!(all[0].failed, None);
}

#[test]
fn the_spec_has_all_that_an_extension_can_use() {
    let types = include_str!("../meh.d.ts");
    let of = [
        "export interface Thread {\n",
        "export interface PanelThread extends Thread {\n",
        "export interface ClickedThread extends PanelThread {\n",
    ];
    let thread = of.map(|of| members(types, of)).concat();
    let ui = members(types, "export const ui: {\n");
    assert!(thread.len() > 10 && ui.len() > 12, "{thread:?} {ui:?}");
    let project = members(types, "export interface Project {\n");
    assert_eq!(project, ["id", "name", "threads"]);
    let project = project.iter().map(|name| format!("`project.{name}"));
    let thread = thread.iter().map(|name| format!("`thread.{name}"));
    let of = [
        "interface AccountKnows {\n",
        "export interface Account extends AccountKnows {\n",
        "export interface ClickedAccount extends AccountKnows {\n",
    ];
    let settings = of.map(|of| members(types, of)).concat();
    assert_eq!(
        settings,
        ["account", "sends_to", "get", "post", "send_threads_to"]
    );
    let settings = settings.iter().map(|name| format!("`its.{name}"));
    let thread = thread.chain(project).chain(settings);
    let ui = ui.iter().map(|name| format!("`ui.{name}("));
    let missing: Vec<_> = thread.chain(ui).filter(|it| !SPEC.contains(it)).collect();
    assert!(missing.is_empty(), "{missing:?}");
    let row = members(types, "export type Row<At = Plain> = {\n");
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
    let mut only_screens = with(json!({"api": 11, "server": {"screens": named}}));
    assert!(why(&only_screens).contains("mcp.json"));
    assert!(
        why(&with(json!({"api": 11}))).contains("a panel, a page, settings, screens or a server")
    );

    let servers = r#"{"mcpServers": {"toy": {"command": "toy"}}}"#;
    only_screens
        .files
        .insert("mcp.json".to_owned(), servers.into());
    let it = Extension::own(&only_screens).unwrap();
    assert_eq!(it.is.shown_as().name, "Toy");
    assert_eq!(it.glance(&thread(), nothing).await, Ok(None));
    let drawn = it.panel(&thread(), Value::Null, nothing).await.unwrap();
    assert!(matches!(drawn.view, View::Nothing { .. }));
}

#[test]
fn the_specs_server_is_the_one_our_browser_brings() {
    let its = SPEC.split("```json\n").skip(1);
    let its = its.filter_map(|rest| rest.split("```").next());
    let its: Vec<_> = its.filter(|it| it.contains("mcpServers")).collect();
    let [shown] = its[..] else { panic!("{its:?}") };
    let browser = meh_bundle::package("browser").server();
    assert_eq!(extension::Server::read(shown).map(Some), browser);
}

#[test]
fn all_that_meh_ships_and_every_example_can_be_kept() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let examples = fs::read_dir(examples).unwrap().map(|folder| {
        let folder = folder.unwrap().path();
        let read = |file| fs::read_to_string(folder.join(file)).unwrap();
        let mut package = Package::new(read(extension::MANIFEST), read(CODE));
        if folder.join(extension::SERVERS).exists() {
            let servers = read(extension::SERVERS);
            let its = extension::Server::read(&servers).unwrap();
            let program = its.program();
            let files = program.iter().flat_map(|its| its.files());
            let files = files.map(|file| (file.to_owned(), read(file).into()));
            package.files = files.collect();
            let servers = (extension::SERVERS.to_owned(), servers.into());
            package.files.extend([servers]);
        }
        package
    });
    let all = meh_bundle::names().map(meh_bundle::package).chain(examples);
    let kept = all.map(|package| Extension::own(&package).unwrap().id);
    let mut kept: Vec<_> = kept.collect();
    kept.sort();
    assert_eq!(
        kept,
        [
            "own:android-emulator",
            "own:antigravity",
            "own:blender",
            "own:browser",
            "own:changes",
            "own:claude",
            "own:codex",
            "own:coverage",
            "own:files",
            "own:github",
            "own:graph",
            "own:ios-simulator",
            "own:leftovers",
            "own:opencode-go",
            "own:openrouter",
            "own:pi",
            "own:sentry",
            "own:vercel",
        ]
    );
}

fn with_settings(exports: bool, code: &str) -> Extension {
    let settings = match exports {
        true => json!({"exports": "sentry"}),
        false => json!({}),
    };
    settings_that(json!({"settings": settings}), code)
}

fn an_account() -> Value {
    json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}})
}

fn settings_that(also: Value, code: &str) -> Extension {
    let mut its = json!({
        "api": 11, "name": "Toy", "icon": "box", "account": an_account(), "settings": {},
        "panel": {}, "scopes": {"say": true, "threads": true},
    });
    let also = also.as_object().unwrap().clone();
    its.as_object_mut().unwrap().extend(also);
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": its}});
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nlet seen = \"nothing\";\nexport default extension({{ {code} }});"
    );
    Extension::own(&Package::new(manifest.to_string(), code)).unwrap()
}

fn signed_in() -> InAccount {
    InAccount {
        sign_in: "dana".into(),
        account: Account {
            signed_in: true,
            user_id: None,
        },
        sends_to: None,
    }
}

fn answers(status: u16, json: Value) -> Result<Value, String> {
    Ok(json!({"status": status, "json": json, "requests": 1}))
}

#[tokio::test]
async fn settings_read_the_account_and_say_what_it_answered() {
    let it = with_settings(
        false,
        "settings: { render: async ({ account, sends_to, get }, at) => {
            const { name } = await get(\"https://acme.dev/me\");
            return ui.text([account.signed_in, sends_to?.label, at, name].join());
        } }",
    );
    let settings = InAccount {
        sends_to: Some(SendsTo {
            label: "website".into(),
            value: json!(1),
        }),
        ..signed_in()
    };
    let asked = RefCell::new(vec![]);
    let draw = async |status: u16| {
        let host = |ask| {
            asked.borrow_mut().push(ask);
            async move { answers(status, json!({"name": "Dana"})) }
        };
        it.settings(&settings, Some(json!("a")), host).await
    };
    assert_eq!(draw(200).await, Ok(text("true,website,a,Dana")));
    assert_eq!(draw(403).await, Err("acme.dev answered 403".to_owned()));
    let asked = asked.into_inner();
    assert_eq!(asked.len(), 2);
    for ask in asked {
        let Ask::Account(OfAccount::Get {
            url,
            most_requests,
            within_ms,
        }) = ask
        else {
            panic!("{ask:?}")
        };
        assert_eq!((&*url, most_requests), ("https://acme.dev/me", 20));
        assert!((1..=30_000).contains(&within_ms), "{within_ms}");
    }
}

#[tokio::test]
async fn a_drawing_asks_an_account_twenty_times_and_pages_count() {
    let it = with_settings(
        false,
        "settings: { render: async ({ get }) => {
            for (let at = 0; ; at += 1) await get(`https://acme.dev/${at}`);
        } }",
    );
    let left = RefCell::new(vec![]);
    let host = |ask| {
        let Ask::Account(OfAccount::Get { most_requests, .. }) = ask else {
            panic!("{ask:?}")
        };
        left.borrow_mut().push(most_requests);
        async { Ok(json!({"status": 200, "json": [], "requests": 7})) }
    };
    let why = it.settings(&signed_in(), None, host).await;
    assert!(why.unwrap_err().contains("20 times"));
    assert_eq!(left.into_inner(), [20, 13, 6]);
}

#[tokio::test]
async fn what_fails_counts_too_and_all_of_a_drawing_shares_its_seconds() {
    let it = with_settings(
        false,
        "settings: { render: async ({ get }) => {
            const all = [];
            for (let at = 0; at < 4; at += 1) await get(\"https://acme.dev\").catch(({ message }) => all.push(message.split(\"\\n\")[0]));
            return ui.text(all.join());
        } }",
    );
    let left = RefCell::new(vec![]);
    let host = |ask| {
        let Ask::Account(OfAccount::Get {
            most_requests,
            within_ms,
            ..
        }) = ask
        else {
            panic!("{ask:?}")
        };
        let mut left = left.borrow_mut();
        left.push((most_requests, within_ms));
        let is_first = left.len() == 1;
        async move {
            match is_first {
                true => Err("couldn't reach it".to_owned()),
                false => {
                    Ok(json!({"status": 0, "json": null, "requests": 12, "failed": "too slow"}))
                }
            }
        }
    };
    let drawn = it.settings(&signed_in(), None, host).await;
    let most = "it can ask 20 times for each drawing";
    let expected = format!("couldn't reach it,too slow,too slow,{most}");
    assert_eq!(drawn, Ok(text(&expected)));
    let (most, within): (Vec<_>, Vec<_>) = left.into_inner().into_iter().unzip();
    assert_eq!(most, [20, 19, 7]);
    assert!(within.is_sorted_by(|one, next| one >= next), "{within:?}");

    let mut half_over = SoFar {
        has_read_for: READS_WITHIN / 2,
        ..SoFar::default()
    };
    assert_eq!(half_over.may_still_read(0, 1), Ok((20, 15_000)));
    let mut over = SoFar {
        has_read_for: READS_WITHIN,
        ..SoFar::default()
    };
    assert!(
        over.may_still_read(0, 1)
            .unwrap_err()
            .contains("30 seconds")
    );
}

#[tokio::test]
async fn what_is_read_at_once_goes_out_at_once_and_shares_the_requests() {
    let asks_for = async |count: usize| {
        let it = with_settings(
            false,
            &format!(
                "settings: {{ render: async ({{ get }}) => {{
                    const all = Array.from({{ length: {count} }}, (_, at) => get(`https://acme.dev/${{at}}`).then(String, () => \"no\"));
                    return ui.text((await Promise.all(all)).join());
                }} }}"
            ),
        );
        let left = RefCell::new(vec![]);
        let going = tokio::sync::Barrier::new(count.min(20));
        let host = |ask| {
            let Ask::Account(OfAccount::Get {
                url, most_requests, ..
            }) = ask
            else {
                panic!("{ask:?}")
            };
            left.borrow_mut().push(most_requests);
            let going = &going;
            async move {
                going.wait().await;
                answers(200, json!(url.replace("https://acme.dev/", "")))
            }
        };
        let drawn = it.settings(&signed_in(), None, host).await;
        (drawn, left.into_inner())
    };
    assert_eq!(asks_for(3).await, (Ok(text("0,1,2")), vec![6; 3]));
    let (drawn, left) = asks_for(21).await;
    assert_eq!(left, [1; 20]);
    let mut all: Vec<_> = (0..20).map(|at| at.to_string()).collect();
    all.push("no".to_owned());
    assert_eq!(drawn, Ok(text(&all.join(","))));
}

#[tokio::test]
async fn only_ui_buttons_can_ask_for_text() {
    let ask = "ui.button(\"Create\", \"create\", { ask: { label: \"Name\", initial: \"\" } })";
    let draws = async |view: &str| {
        let it = with_settings(false, &format!("settings: {{ render: () => {view} }}"));
        it.settings(&signed_in(), None, nothing).await
    };
    let row = format!("ui.column(ui.rows([{{ title: \"a\", buttons: [{ask}] }}]))");
    let why = "a button can only ask for text in ui.buttons";
    assert_eq!(draws(&row).await, Err(why.to_owned()));
    let nothing_yet = format!("({{ ...ui.nothing(\"a\", \"b\"), button: {ask} }})");
    assert_eq!(draws(&nothing_yet).await, Err(why.to_owned()));
    assert!(draws(&format!("ui.buttons({ask})")).await.is_ok());
}

#[tokio::test]
async fn nothing_to_show_needs_no_reason_and_an_older_app_can_still_read_it() {
    let it = with_settings(
        false,
        "settings: { render: () => ui.nothing(\"None yet\") }",
    );
    let drawn = it.settings(&signed_in(), None, nothing).await.unwrap();
    let sent = json!({"view": "nothing", "title": "None yet", "text": ""});
    assert_eq!(serde_json::to_value(drawn).unwrap(), sent);
}

#[tokio::test]
async fn null_is_a_value_in_settings_and_none_isnt() {
    let it = with_settings(
        false,
        "settings: { render: (_, at) => ui.text(String(at)),
         actions: { says: ({ account, sends_to }, about) => {
             throw new Error([account.signed_in, sends_to?.label, about].map(String).join());
         } } }",
    );
    let settings = InAccount {
        sends_to: Some(SendsTo {
            label: "website".into(),
            value: json!(1),
        }),
        ..signed_in()
    };
    for (value, said) in [(None, "undefined"), (Some(Value::Null), "null")] {
        let drawn = it.settings(&settings, value.clone(), nothing).await;
        assert_eq!(drawn, Ok(text(said)));
        let does = "says".to_owned();
        let clicked = it.click_in_settings(&settings, does, value, nothing).await;
        let why = clicked.unwrap_err();
        assert!(why.starts_with(&format!("true,website,{said}")), "{why}");
    }
}

#[tokio::test]
async fn settings_have_no_way_up() {
    let it = with_settings(
        false,
        "settings: { render: () => ui.under(null, ui.text(\"\")) }",
    );
    let why = it.settings(&signed_in(), None, nothing).await.unwrap_err();
    assert!(why.contains("not in settings"), "{why}");
}

#[tokio::test]
async fn only_a_click_in_settings_says_where_threads_go_and_only_if_it_may() {
    let code =
        "settings: { render: ({ get }, at) => at ? get(\"https://acme.dev\") : ui.text(\"\"),
        actions: {
            send: ({ send_threads_to }, about) => send_threads_to(about),
            read: (its) => ui.text(typeof its.get),
        } }";
    let to = json!({"url": "https://acme.dev/keys", "pointer": "/0/dsn", "label": "a", "value": 1});
    let asked = RefCell::new(vec![]);
    let clicks = async |it: &Extension, about: Option<Value>| {
        let host = |ask| {
            asked.borrow_mut().push(ask);
            async { Ok(Value::Null) }
        };
        let does = "send".to_owned();
        it.click_in_settings(&signed_in(), does, about, host).await
    };
    let may = with_settings(true, code);
    clicks(&may, Some(to.clone())).await.unwrap();
    clicks(&may, None).await.unwrap();
    let to = Some(serde_json::from_value(to).unwrap());
    let sends = |to| Ask::Account(OfAccount::SendThreadsTo { to });
    assert_eq!(asked.take(), [sends(to), sends(None)]);

    let may_not = with_settings(false, code);
    let why = clicks(&may_not, None).await.unwrap_err();
    assert!(why.contains("didn't say in plugin.json"), "{why}");
    assert!(asked.take().is_empty());
}

#[tokio::test]
async fn a_click_posts_once_and_hears_what_the_service_says() {
    let code = "settings: { render: () => ui.text(\"\"),
        actions: {
            async once({ post, send_threads_to }, { text, about }) {
                const { id } = await post(\"https://acme.dev/things\", { name: text, in: about });
                await send_threads_to({ url: \"https://acme.dev/keys\", pointer: \"/0\", label: text, value: id });
            },
            async says({ post }) {
                await post(\"https://acme.dev/things\", {}).catch(({ status, json, message }) => {
                    throw new Error([status, json.detail, message].join());
                });
            },
            async twice({ post }) {
                await post(\"https://acme.dev/things\", {});
                await post(\"https://acme.dev/things\", {});
            },
            breaks: () => undefined.at,
            reads: ({ get }) => { if (get) throw new Error(\"it can read\"); },
        } }";
    let asked = RefCell::new(vec![]);
    let clicks = async |it: &Extension, does: &str, status: u16| {
        let host = |ask| {
            asked.borrow_mut().push(ask);
            async move { answers(status, json!({"id": "7", "detail": "No"})) }
        };
        let about = json!({"text": "mine", "about": "a"});
        it.click_in_settings(&signed_in(), does.to_owned(), Some(about), host)
            .await
    };
    let may = settings_that(
        json!({"settings": {"writes": true, "exports": "sentry"}}),
        code,
    );
    clicks(&may, "once", 201).await.unwrap();
    let post = |body| {
        let url = "https://acme.dev/things".to_owned();
        Ask::Account(OfAccount::Post { url, body })
    };
    let to = Destination {
        url: "https://acme.dev/keys".into(),
        pointer: "/0".into(),
        label: "mine".into(),
        value: json!("7"),
    };
    let sends = Ask::Account(OfAccount::SendThreadsTo { to: Some(to) });
    assert_eq!(
        asked.take(),
        [post(json!({"name": "mine", "in": "a"})), sends]
    );
    let no = clicks(&may, "says", 409).await;
    assert_eq!(no, Err("409,No,acme.dev answered 409".to_owned()));
    asked.take();
    let twice = clicks(&may, "twice", 201).await.unwrap_err();
    assert!(twice.contains("once"), "{twice}");
    assert_eq!(asked.take(), [post(json!({}))]);
    clicks(&may, "reads", 200).await.unwrap();
    let broke = clicks(&may, "breaks", 200).await.unwrap_err();
    assert!(broke.contains("(main.ts:"), "its author's to fix: {broke}");

    let may_not = settings_that(json!({}), code);
    let why = clicks(&may_not, "once", 201).await.unwrap_err();
    assert!(why.contains("didn't say in plugin.json"), "{why}");
    assert!(asked.take().is_empty());
}

#[tokio::test]
async fn settings_and_its_other_views_know_nothing_of_each_other() {
    let it = with_settings(
        true,
        "panel: { render(thread) { const was = seen; seen = thread.title; return ui.text(`${was}, ${typeof thread.get}`); } },
         settings: { render(its, at) { const was = seen; seen = \"an account\"; return ui.text(`${was}, ${Object.keys(its)}`); } }",
    );
    for was in ["nothing", "Fix the parser"] {
        let expected = text(&format!("{was}, undefined"));
        assert_eq!(draw(&it).await, Ok(expected));
    }
    for was in ["nothing", "an account"] {
        let drawn = it.settings(&signed_in(), None, nothing).await;
        let expected = text(&format!("{was}, account,sends_to,get"));
        assert_eq!(drawn, Ok(expected));
    }
    let is_refused = |ask: &Ask| {
        let settings = Call::Settings { at: None };
        let (does, about) = (String::new(), None);
        let click = Call::ClickInSettings { does, about };
        let page = Call::PageOfAccount { at: Value::Null };
        ![settings, click, page].iter().any(|call| ask.is_for(call))
    };
    for ask in [
        Ask::Look(Look::Changes),
        Ask::List(List::Threads),
        Ask::List(List::Subthreads),
        Ask::Say(Say::Send { text: "".into() }),
        Ask::Say(Say::Keep { keep: Value::Null }),
    ] {
        assert!(is_refused(&ask), "{ask:?}");
    }
    let url = "https://acme.dev".to_owned();
    let get = Ask::Account(OfAccount::Get {
        url,
        most_requests: 0,
        within_ms: 0,
    });
    let sends = Ask::Account(OfAccount::SendThreadsTo { to: None });
    let posts = Ask::Account(OfAccount::Post {
        url: "https://acme.dev".to_owned(),
        body: Value::Null,
    });
    let at = Value::Null;
    for other in [
        Call::Glance,
        Call::Panel { at: at.clone() },
        Call::Page { at },
    ] {
        assert!(!get.is_for(&other) && !sends.is_for(&other), "{other:?}");
        assert!(!posts.is_for(&other), "{other:?}");
    }
    let page = Call::PageOfAccount { at: Value::Null };
    for view in [Call::Settings { at: None }, page] {
        assert!(get.is_for(&view));
        assert!(!posts.is_for(&view) && !sends.is_for(&view), "only a click");
    }
}

#[tokio::test]
async fn one_thats_only_being_tried_has_no_settings() {
    let it = with_settings(true, "settings: { render: () => ui.text(\"\") }");
    let it = Extension {
        is_tried: true,
        ..it
    };
    let drawn = it.settings(&signed_in(), None, nothing).await;
    assert_eq!(drawn, Err("it has no settings".to_owned()));
}

fn with_a_page_of_its_account(code: &str) -> Extension {
    let page = json!({"name": "Over time", "of": "account"});
    let its = json!({"page": page, "settings": null, "panel": null});
    settings_that(its, code)
}

#[tokio::test]
async fn a_page_of_an_account_reads_it_and_knows_no_project() {
    let it = with_a_page_of_its_account(
        "page: { render: async (its, at) => {
            const { name } = await its.get(\"https://acme.dev/me\");
            return ui.under(1, ui.text([Object.keys(its), its.account.user_id, at, name].join()));
        } }",
    );
    let who = InAccount {
        sign_in: String::new(),
        account: Account {
            signed_in: true,
            user_id: Some("7".to_owned()),
        },
        sends_to: None,
    };
    let host = |_| async { answers(200, json!({"name": "Dana"})) };
    let drawn = it.page_of_account(&who, json!("a"), host).await.unwrap();
    assert_eq!(drawn.view, text("account,sends_to,get,7,a,Dana"));
    assert_eq!(drawn.around.up, Some(json!(1)));
    let why = it.page(&project(), Value::Null, host).await.unwrap_err();
    assert!(why.contains("no page of a project"), "{why}");
    let of_a_project = with_a_page(&json!({}), "page: { render: () => ui.text(\"\") }");
    let why = of_a_project.page_of_account(&who, Value::Null, host).await;
    assert!(why.unwrap_err().contains("no page of an account"));
}

#[tokio::test]
async fn a_page_of_an_account_has_an_engine_of_its_own_and_only_shows() {
    let page = json!({"name": "Over time", "of": "account"});
    let it = settings_that(
        json!({"page": page}),
        "settings: { render() { seen = \"its settings\"; return ui.text(seen); } },
         page: { render: (_, at) => at === 1
            ? ui.buttons(ui.button(\"Ask\", \"ask\"))
            : at ?? ui.text(seen) }",
    );
    let who = signed_in();
    it.settings(&who, None, nothing).await.unwrap();
    let draw = async |at: Value| {
        let drawn = it.page_of_account(&who, at, nothing).await;
        drawn.map(|drawn| drawn.view)
    };
    assert_eq!(draw(Value::Null).await, Ok(text("nothing")));
    let why = draw(json!(1)).await.unwrap_err();
    assert!(why.contains("only a panel can"), "{why}");
    let graph = json!({"view": "graph", "boxes": [{"id": "a", "title": "A"}]});
    let why = draw(json!({"view": "column", "children": [graph]})).await;
    assert!(why.unwrap_err().contains("can't have a graph"));

    let tried = Extension {
        is_tried: true,
        ..it
    };
    let drawn = tried.page_of_account(&who, Value::Null, nothing).await;
    assert!(drawn.is_err(), "nobody agreed to it");
}

#[tokio::test]
async fn nothing_it_remembers_of_an_account_reaches_another() {
    let it = settings_that(
        json!({"page": {"name": "Over time", "of": "account"}}),
        "settings: { render() { const was = seen; seen = \"theirs\"; return ui.text(was); } },
         page: { render: async (its, at) => {
            const was = seen;
            seen = \"theirs\";
            if (at) await its.get(\"https://acme.dev/slow\");
            return ui.text(was);
        } }",
    );
    let dana = signed_in();
    let theirs = |sign_in: &str| InAccount {
        sign_in: sign_in.into(),
        ..signed_in()
    };
    let elsewhere = InAccount {
        sends_to: Some(SendsTo {
            label: "website".into(),
            value: json!(1),
        }),
        ..signed_in()
    };
    let page = async |who: &InAccount| {
        let drawn = it.page_of_account(who, Value::Null, nothing).await;
        drawn.unwrap().view
    };
    assert_eq!(page(&dana).await, text("nothing"));
    assert_eq!(page(&dana).await, text("theirs"), "it's the same one");
    for other in [theirs("robin"), InAccount::default(), elsewhere] {
        assert_eq!(page(&other).await, text("nothing"), "{other:?}");
    }
    let settings = async |who: &InAccount| it.settings(who, None, nothing).await.unwrap();
    assert_eq!(settings(&dana).await, text("nothing"));
    assert_eq!(settings(&theirs("robin")).await, text("nothing"));

    let asked = Notify::new();
    let answer = Notify::new();
    let host = |_| async {
        asked.notify_one();
        answer.notified().await;
        answers(200, Value::Null)
    };
    let late = it.page_of_account(&dana, json!(1), host);
    let meanwhile = async {
        asked.notified().await;
        assert_eq!(page(&theirs("robin")).await, text("nothing"));
        answer.notify_one();
    };
    let (late, ()) = tokio::join!(late, meanwhile);
    late.unwrap();
    let after = page(&theirs("robin")).await;
    assert_eq!(after, text("nothing"), "the late one is put back last");
}

#[tokio::test]
async fn a_view_can_show_numbers_and_threads() {
    let it = with_a_page_of_its_account(
        "page: { render: (_, at) => at ?? ui.column(
            ui.rows([{ title: \"Fix it\", thread: \"t_1\", trend: [{ value: 1.5, says: \"1.5 s\" }, { value: null, says: \"\" }] }]),
            ui.shares([{ label: \"Commands\", value: 3, says: \"3 h\" }]),
            ui.table([\"Model\", \"Turns\"], [[\"opus\", \"37\"]]),
        ) }",
    );
    let draw = async |at: Value| {
        let drawn = it.page_of_account(&signed_in(), at, nothing).await;
        drawn.map(|drawn| drawn.view)
    };
    let point = |value, says: &str| Point {
        value,
        says: says.into(),
    };
    let row = Row {
        title: "Fix it".into(),
        thread: Some("t_1".into()),
        trend: vec![point(Some(1.5), "1.5 s"), point(None, "")],
        ..Row::default()
    };
    let share = Share {
        label: "Commands".into(),
        value: 3.,
        says: "3 h".into(),
    };
    let children = vec![
        View::rows(vec![row]),
        View::Shares {
            shares: vec![share],
        },
        View::Table {
            head: vec!["Model".into(), "Turns".into()],
            rows: vec![vec!["opus".into(), "37".into()]],
        },
    ];
    assert_eq!(draw(Value::Null).await, Ok(View::Column { children }));

    let both = json!({"view": "rows", "rows": [{"title": "", "thread": "t_1", "open": 1}]});
    let why = draw(both).await.unwrap_err();
    assert!(why.contains("not both"), "it would say if it's here: {why}");
    let uneven = json!({"view": "table", "head": ["a", "b"], "rows": [["1"]]});
    let why = draw(uneven).await.unwrap_err();
    assert!(why.contains("2 to 5 columns"), "{why}");
}
