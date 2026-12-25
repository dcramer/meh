use super::*;
use meh_proto::extension;
use std::cell::RefCell;

const KNOWN_TO_0_2_0: u32 = 8;

fn account() -> Value {
    json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t", "client": "1",
        "hosts": {"acme.dev": "Bearer"}})
}

fn package(ours: Value, code: &str) -> Package {
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": ours}});
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nexport default extension({{ {code} }});"
    );
    Package::new(manifest.to_string(), code)
}

fn older(code: &str) -> Extension {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": 3, "panel": named, "page": named, "settings": true, "sends_threads": true,
        "account": account(), "scopes": {"say": true, "threads": true, "read": true}});
    Extension::read(&package(ours, code)).unwrap()
}

fn thread() -> Thread {
    let pull_request = json!({"number": 7, "url": "https://github.com/acme/shop/pull/7",
        "state": "open", "checks": "none", "changes_requested": false});
    Thread {
        id: ThreadId::made_at(1),
        title: "Fix the parser".into(),
        project: "calc".into(),
        is_chat: false,
        pull_request: serde_json::from_value(pull_request).unwrap(),
        github: None,
        notes: [("toy".to_owned(), json!("before"))].into(),
        choices: [("toy".to_owned(), json!("chosen"))].into(),
    }
}

fn project() -> Project {
    Project {
        id: ProjectId::made_at(1),
        name: "calc".into(),
    }
}

fn in_account() -> InAccount {
    let account = Account {
        signed_in: true,
        user_id: None,
    };
    InAccount {
        sign_in: "dana".into(),
        account,
        sends_to: None,
    }
}

fn as_sent_to_0_2_0(package: &Package) -> Package {
    let kept = extension::Kept::without_files(package).with_files_of(package);
    let older = kept.as_known_to(KNOWN_TO_0_2_0).unwrap();
    assert!(
        extension::ours_in(&older.manifest)
            .unwrap()
            .is_in_the_old_shape()
    );
    older.package().unwrap()
}

fn in_the_engine_of_0_2_0(package: &Package) -> Extension {
    let it = Extension::read(package).unwrap();
    let behind = |of| {
        let wall = Wall::of_0_2_0(&it.code).unwrap();
        Mutex::new(Some(Kept { of, wall }))
    };
    let (wall, settings, page) = (
        behind(None),
        behind(Some(in_account())),
        behind(Some(in_account())),
    );
    Extension {
        wall,
        settings_wall: settings,
        page_of_account_wall: page,
        ..it
    }
}

fn everywhere(package: &Package) -> [Extension; 3] {
    let sent = as_sent_to_0_2_0(package);
    [
        Extension::read(package).unwrap(),
        in_the_engine_of_0_2_0(&sent),
        Extension::read(&sent).unwrap(),
    ]
}

async fn fine(_: Ask) -> Result<Value, String> {
    Ok(json!([]))
}

fn text(view: View) -> String {
    match view {
        View::Text { text } => text,
        other => panic!("{other:?}"),
    }
}

async fn panel(it: &Extension, at: Value) -> Result<String, String> {
    let drawn = it.panel(&thread(), at, fine).await;
    drawn.map(|it| text(it.view))
}

async fn clicks(it: &Extension, does: &str, about: Value) -> (Vec<Say>, Result<(), String>) {
    let said = RefCell::new(vec![]);
    let host = async |ask| {
        if let Ask::Say(say) = ask {
            said.borrow_mut().push(say);
        }
        Ok(Value::Null)
    };
    let clicked = it.click(&thread(), (does.to_owned(), about), host).await;
    (said.into_inner(), clicked)
}

fn runs_as_in_0_2_0(it: &Extension, asked: &Value) -> (Vec<Say>, Result<Value, String>) {
    let Kept { of, mut wall } = it.wall.lock().unwrap().take().unwrap();
    let mut said = vec![];
    let mut now = wall.call(asked).unwrap();
    let ended = loop {
        match now {
            Now::Said(words) => break Ok(serde_json::from_str(&words).unwrap()),
            Now::Failed(why) => break Err(why),
            Now::Asks(asks) => {
                let [ask] = &asks[..] else { panic!("{asks:?}") };
                said.push(serde_json::from_str(&ask.words).unwrap());
                now = wall.answer(ask.id, Ok(Value::Null)).unwrap();
            }
        }
    };
    *it.wall.lock().unwrap() = Some(Kept { of, wall });
    (said, ended)
}

fn clicks_as_0_2_0_does(
    it: &Extension,
    does: &str,
    about: Value,
) -> (Vec<Say>, Result<(), String>) {
    let (thread, does) = (thread(), does.to_owned());
    let (call, of) = (Call::Click { does, about }, Of::Thread(it.its(&thread)));
    let mut asked = serde_json::to_value(Asked { call: &call, of }).unwrap();
    asked["call"] = json!("act");
    let (said, ended) = runs_as_in_0_2_0(it, &asked);
    (said, ended.map(drop))
}

#[tokio::test]
async fn code_in_the_old_shape_works_as_it_did() {
    let it = older(
        "greeting: \"Hi\",
        glance(thread) { return { more: `${this.greeting} ${thread.kept}` }; },
        panel(thread, at) { return ui.text([this.greeting, thread.kept, thread.chosen, thread.pull_request.state, typeof thread.save, at].join()); },
        actions: {
            async both(thread, about) {
                await thread.keep(about);
                if (thread.kept !== about) throw new Error(\"stale\");
                await thread.choose({ n: 2 });
                if (thread.chosen.n !== 2) throw new Error(\"stale\");
                await thread.start({ title: \"T\", text: \"Go\", keep: 3 });
            },
        },
        page(project) { return ui.text(`${this.greeting} ${project.name}`); },
        settings(its, at) { return ui.text(`${this.greeting} ${at}`); },
        settings_actions: { off: (its) => its.send_threads_to() }",
    );
    assert_eq!(it.has_each_part(), Ok(()));
    let glance = it.glance(&thread(), fine).await.unwrap().unwrap();
    assert_eq!(glance.more, "Hi before");
    let drawn = panel(&it, json!(1)).await;
    assert_eq!(drawn.unwrap(), "Hi,before,chosen,open,undefined,1");
    let (said, clicked) = clicks(&it, "both", json!("after")).await;
    assert_eq!(clicked, Ok(()));
    assert_eq!(said, what_both_says());
    let drawn = it.page(&project(), Value::Null, fine).await.unwrap();
    assert_eq!(text(drawn.view), "Hi calc");
    let at = Some(json!("a"));
    let drawn = it.settings(&in_account(), at, fine).await.unwrap();
    assert_eq!(text(drawn), "Hi a");
    let account = in_account();
    let off = it.click_in_settings(&account, "off".into(), None, fine);
    assert_eq!(off.await, Ok(()));
}

fn what_both_says() -> [Say; 3] {
    let (title, text) = ("T".to_owned(), "Go".to_owned());
    let keep = json!(3);
    [
        Say::Keep {
            keep: json!("after"),
        },
        Say::Choose {
            choice: json!({"n": 2}),
        },
        Say::Start { title, text, keep },
    ]
}

#[tokio::test]
async fn code_in_the_old_shape_hears_the_old_words() {
    let it = older("page: () => ui.text(\"\"), settings: () => ui.text(\"\")");
    let why = it.has_each_part().unwrap_err();
    assert!(
        why.starts_with("plugin.json has a panel, and main.ts has none"),
        "{why}"
    );
    let it = older("panel: { render: () => ui.text(\"\") }");
    let why = it.has_each_part().unwrap_err();
    assert!(why.contains("extension({ panel })"), "{why}");
    let it = older("panel: () => ({ view: \"file\", path: \"a.png\" })");
    let why = it.panel(&thread(), Value::Null, fine).await.unwrap_err();
    assert!(why.contains(r#""api": 10"#), "{why}");
}

#[tokio::test]
async fn code_in_the_new_shape_works_in_an_older_engine_too() {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": 11, "panel": named, "page": named, "settings": {"exports": "sentry"},
        "account": account(), "scopes": {"say": true, "threads": true}});
    let new = package(
        ours,
        "panel: {
            greeting: \"Hi\",
            glance(thread) { return { more: `${this.greeting} ${thread.saved}` }; },
            render(thread, at) {
                return ui.text([this.greeting, thread.saved, thread.saved_for_project, JSON.stringify(thread.pull_request), at].join());
            },
            actions: {
                async both(thread, about) {
                    await thread.save(about);
                    if (thread.saved !== about) throw new Error(\"stale\");
                    await thread.save_for_project({ n: 2 });
                    if (thread.saved_for_project.n !== 2) throw new Error(\"stale\");
                    await thread.start({ title: \"T\", text: \"Go\", save: 3 });
                },
            },
        },
        page: { greeting: \"Hey\", render(project, at) { return ui.text(`${this.greeting} ${project.name} ${at}`); } },
        settings: {
            greeting: \"Yo\",
            render(its, at) { return ui.text(`${this.greeting} ${its.account.signed_in} ${at}`); },
            actions: { off: (its) => its.send_threads_to() },
        }",
    );
    for (at, it) in everywhere(&new).into_iter().enumerate() {
        let clicks = async |does: &str, about: Value| match at {
            1 => clicks_as_0_2_0_does(&it, does, about),
            _ => clicks(&it, does, about).await,
        };
        let pull_request =
            r#"{"number":7,"url":"https://github.com/acme/shop/pull/7","state":"open"}"#;
        let shows = format!("Hi,before,chosen,{pull_request},1");
        for _ in 0..2 {
            assert_eq!(panel(&it, json!(1)).await.unwrap(), shows);
            let (said, clicked) = clicks("both", json!("after")).await;
            assert_eq!(clicked, Ok(()));
            assert_eq!(said, what_both_says());
            let glance = it.glance(&thread(), fine).await.unwrap().unwrap();
            assert_eq!(glance.more, "Hi before");
        }
        let (_, clicked) = clicks("gone", Value::Null).await;
        assert!(clicked.unwrap_err().contains("no action called gone"));
        let drawn = it.page(&project(), json!("b"), fine).await.unwrap();
        assert_eq!(text(drawn.view), "Hey calc b");
        for (at, says) in [
            (None, "Yo true undefined"),
            (Some(Value::Null), "Yo true null"),
        ] {
            let drawn = it.settings(&in_account(), at, fine).await.unwrap();
            assert_eq!(text(drawn), says);
        }
        let account = in_account();
        let off = it.click_in_settings(&account, "off".into(), None, fine);
        assert_eq!(off.await, Ok(()));
    }
}

#[tokio::test]
async fn a_start_from_an_older_device_can_move_to_the_new_shape() {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": 11, "panel": named});
    let new = package(
        ours,
        "panel: { render: (thread) => ui.text(`${thread.saved}`) }",
    );
    let sent = as_sent_to_0_2_0(&new);
    assert_ne!(sent.code, new.code);
    let moved = Package {
        manifest: new.manifest.clone(),
        ..sent
    };
    let it = Extension::read(&moved).unwrap();
    assert_eq!(panel(&it, Value::Null).await.unwrap(), "before");
    let test = "import { assert, test, render } from \"meh/test\";
import its from \"../tools.meh/main.ts\";
test(\"it's imported\", async () => {
  assert.ok(its);
  assert.equal((await render.panel({ thread: { saved: \"now\" } })).text, \"now\");
});";
    crate::kit::ours::passes("an older one", &moved, test);
}

#[tokio::test]
async fn ours_draw_the_same_in_an_older_engine() {
    let empty = async |ask| {
        Ok(match ask {
            Ask::Look(Look::Changes) => json!([{"path": "a.rs", "added": 3, "removed": 1}]),
            Ask::Look(Look::List { .. }) => json!([{"name": "src", "folder": true}]),
            Ask::List(_) => json!([]),
            _ => json!({"status": 200, "json": [], "requests": 1}),
        })
    };
    let (its, thread, project) = (in_account(), thread(), project());
    let mut drawn = 0;
    for name in meh_bundle::names() {
        let package = meh_bundle::package(name);
        if package.code.is_empty() || package.view.is_some() {
            continue;
        }
        let shown = async |it: &Extension| {
            let is = &it.is;
            let mut all = vec![];
            if is.panel.is_some() {
                let glance = it.glance(&thread, empty).await.unwrap();
                all.push(format!("{glance:?}"));
                let panel = it.panel(&thread, Value::Null, empty).await.unwrap();
                all.push(format!("{:?} {:?}", panel.view, panel.around.up));
            }
            if is.page_of_a_project().is_some() {
                let page = it.page(&project, Value::Null, empty).await.unwrap();
                all.push(format!("{page:?}"));
            }
            if is.page_of_its_account().is_some() {
                let page = it.page_of_account(&its, Value::Null, empty).await.unwrap();
                all.push(format!("{page:?}"));
            }
            if is.settings.is_some() {
                let settings = it.settings(&its, None, empty).await.unwrap();
                all.push(format!("{settings:?}"));
            }
            all
        };
        let [new, others @ ..] = everywhere(&package);
        let expected = shown(&new).await;
        assert!(!expected.is_empty(), "{name}");
        for other in others {
            assert_eq!(shown(&other).await, expected, "{name}");
        }
        drawn += 1;
    }
    assert_eq!(drawn, 3);
}

#[tokio::test]
async fn a_copy_of_a_thread_has_all_of_it_in_an_older_engine_too() {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": 11, "panel": named, "scopes": {"say": true}});
    let new = package(
        ours,
        "panel: {
            render(thread) {
                const copy = { ...thread };
                return ui.text([copy.saved, copy.saved_for_project, typeof copy.save, typeof copy.save_for_project].join());
            },
        }",
    );
    for it in everywhere(&new) {
        let shows = panel(&it, Value::Null).await.unwrap();
        assert_eq!(shows, "before,chosen,function,function");
    }
}

#[test]
fn a_file_is_said_to_an_app_that_cant_show_it_and_text_that_saves_is_shown() {
    let ours =
        json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}, "scopes": {"read": true}});
    let new = package(
        ours,
        "panel: {
            render() {
                const { file } = ui;
                return ui.column(file(\"a.png\"), ui.code(\"a.md\", \"# Hi\", { line: 2, saves: true }));
            },
        }",
    );
    let it = in_the_engine_of_0_2_0(&as_sent_to_0_2_0(&new));
    let thread = thread();
    let (call, of) = (Call::Panel { at: Value::Null }, Of::Thread(it.its(&thread)));
    let asked = serde_json::to_value(Asked { call: &call, of }).unwrap();
    let (_, drawn) = runs_as_in_0_2_0(&it, &asked);
    let is = json!({"view": "column", "children": [
        {"view": "file", "path": "a.png"},
        {"view": "code", "path": "a.md", "text": "# Hi", "line": 2},
    ]});
    assert_eq!(drawn.unwrap(), is);
}
