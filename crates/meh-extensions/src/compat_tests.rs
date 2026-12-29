use super::{
    tests::{project, signed_in},
    *,
};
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

fn as_sent_to_0_2_0(package: &Package) -> Package {
    let kept = extension::InstalledExtension::without_files(package).with_files_of(package);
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
        let sandbox = WasmSandbox::of_0_2_0(&it.code).unwrap();
        Mutex::new(Some(Kept { of, sandbox }))
    };
    let (sandbox, settings, page) = (
        behind(None),
        behind(Some(signed_in())),
        behind(Some(signed_in())),
    );
    Extension {
        sandbox,
        settings_sandbox: settings,
        page_of_account_sandbox: page,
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
    let Kept { of, mut sandbox } = it.sandbox.lock().unwrap().take().unwrap();
    let mut said = vec![];
    let mut outcome = sandbox.call(asked).unwrap();
    let ended = loop {
        match outcome {
            CallOutcome::Said(words) => break Ok(serde_json::from_str(&words).unwrap()),
            CallOutcome::Failed(why) => break Err(why),
            CallOutcome::Asks(asks) => {
                let [ask] = &asks[..] else { panic!("{asks:?}") };
                said.push(serde_json::from_str(&ask.words).unwrap());
                outcome = sandbox.answer(ask.id, Ok(Value::Null)).unwrap();
            }
        }
    };
    *it.sandbox.lock().unwrap() = Some(Kept { of, sandbox });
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
    let drawn = it
        .page(&project(), None, Value::Null, false, fine)
        .await
        .unwrap();
    assert_eq!(text(drawn.view), "Hi calc");
    let at = Some(json!("a"));
    let drawn = it.settings(&signed_in(), at, fine).await.unwrap();
    assert_eq!(text(drawn), "Hi a");
    let account = signed_in();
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
        let drawn = it
            .page(&project(), None, json!("b"), false, fine)
            .await
            .unwrap();
        assert_eq!(text(drawn.view), "Hey calc b");
        for (at, says) in [
            (None, "Yo true undefined"),
            (Some(Value::Null), "Yo true null"),
        ] {
            let drawn = it.settings(&signed_in(), at, fine).await.unwrap();
            assert_eq!(text(drawn), says);
        }
        let account = signed_in();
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
    crate::test_runner::bundled_tests::passes("an older one", &moved, test);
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
    let (its, thread, project) = (signed_in(), thread(), project());
    let mut drawn = 0;
    for name in meh_bundle::names() {
        let package = meh_bundle::package(name);
        if package.code.is_empty()
            || package.view.is_some()
            || extension::InstalledExtension::without_files(&package)
                .with_files_of(&package)
                .as_known_to(KNOWN_TO_0_2_0)
                .is_none()
        {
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
                let page = it
                    .page(&project, None, Value::Null, false, empty)
                    .await
                    .unwrap();
                all.push(format!("{page:?}"));
            }
            if is.page_of_its_account().is_some() {
                let page = it
                    .page_of_account(&its, None, Value::Null, false, empty)
                    .await
                    .unwrap();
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
    assert_eq!(drawn, 2);
}

#[tokio::test]
async fn bundled_sentry_downgrades_cleanly_to_api_8_17_18_and_19() {
    let empty = async |ask| {
        Ok(match ask {
            Ask::Account(OfAccount::Get { .. }) => {
                json!({"status": 200, "json": [], "requests": 1})
            }
            _ => json!([]),
        })
    };
    let its = signed_in();
    let package = meh_bundle::package("sentry");
    let kept = extension::InstalledExtension::without_files(&package).with_files_of(&package);
    let current = Extension::read(&package).unwrap();

    let shown = async |it: &Extension| {
        let page = it
            .page_of_account(&its, None, Value::Null, false, empty)
            .await
            .unwrap();
        let settings = it.settings(&its, None, empty).await.unwrap();
        (format!("{page:?}"), format!("{settings:?}"))
    };
    let expected = shown(&current).await;

    let files_size: usize = package
        .files
        .iter()
        .map(|(path, text)| path.len() + text.len())
        .sum();
    let base_size = package.manifest.len() + package.code.len() + files_size;
    assert!(
        base_size > Package::LARGEST_SENT_WHOLE,
        "sentry package size ({base_size}) should exceed LARGEST_SENT_WHOLE"
    );

    for api in [KNOWN_TO_0_2_0, 17] {
        assert_eq!(kept.as_known_to(api), None, "api {api}");
        assert_eq!(kept.package_known_to(api), None, "api {api}");
    }

    for api in [18, 19] {
        let projected = kept.as_known_to(api).unwrap();
        assert!(projected.is_known_to(api), "api {api}");
        let ours = extension::ours_in(&projected.manifest).unwrap();
        assert!(ours.widgets.is_empty(), "api {api}");
        assert!(ours.page_of_its_account().is_some(), "api {api}");
        assert!(ours.settings.is_some(), "api {api}");
        assert!(projected.service.is_some(), "api {api}");
        assert!(!ours.commands.is_empty(), "api {api}");
        let downgraded = kept.package_known_to(api).unwrap();
        if api == 19 {
            assert!(!ours.pages.is_empty(), "api 19");
            assert!(ours.scopes.database, "api 19");
            assert!(!downgraded.migrations.is_empty(), "api 19");
        } else {
            assert!(ours.pages.is_empty(), "api 18");
            assert!(!ours.scopes.database, "api 18");
            assert!(downgraded.migrations.is_empty(), "api 18");
        }

        let ext = Extension::read(&downgraded).unwrap();
        assert_eq!(shown(&ext).await, expected, "api {api}");
    }
}

#[tokio::test]
async fn an_account_page_draws_the_same_in_an_older_engine() {
    let empty = async |ask| {
        Ok(match ask {
            Ask::Account(OfAccount::Get { .. }) => {
                json!({"status": 200, "json": [], "requests": 1})
            }
            _ => json!([]),
        })
    };
    let ours = json!({
        "api": 14,
        "name": "Toy",
        "account": account(),
        "page": {"name": "Usage", "icon": "chart-line", "of": "account"},
        "settings": {},
    });
    let new = package(
        ours,
        "page: {
            async render({ account, get }, at) {
                const items = await get(\"https://acme.dev/items\");
                return ui.text(`${account.signed_in} ${items.length} ${at}`);
            },
        },
        settings: {
            render({ account }, at) {
                return ui.text(`${account.signed_in} ${at}`);
            },
        }",
    );
    let its = signed_in();
    let shown = async |it: &Extension| {
        let page = it
            .page_of_account(&its, None, json!("a"), false, empty)
            .await
            .unwrap();
        let settings = it.settings(&its, Some(json!("b")), empty).await.unwrap();
        (format!("{page:?}"), format!("{settings:?}"))
    };
    let [current, others @ ..] = everywhere(&new);
    let expected = shown(&current).await;
    for other in others {
        assert_eq!(shown(&other).await, expected);
    }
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

#[tokio::test]
async fn sentry_traces_handles_budget_exhaustion_and_retry_reuses_cached_metadata() {
    use meh_extension_db::{ExtensionDb, MigrationStep, RenderBudget};
    use meh_proto::extension::PageId;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    fn find_nothing(v: &Value) -> Option<&Value> {
        if v["view"] == "nothing" {
            return Some(v);
        }
        if let Some(body) = v.get("body")
            && let Some(found) = find_nothing(body)
        {
            return Some(found);
        }
        v["children"].as_array()?.iter().find_map(find_nothing)
    }

    fn find_row<'a>(v: &'a Value, title: &str) -> Option<&'a Value> {
        if v["view"] == "rows"
            && let Some(row) = v["rows"]
                .as_array()?
                .iter()
                .find(|r| r["title"].as_str() == Some(title))
        {
            return Some(row);
        }
        if let Some(body) = v.get("body")
            && let Some(found) = find_row(body, title)
        {
            return Some(found);
        }
        v["children"]
            .as_array()?
            .iter()
            .find_map(|c| find_row(c, title))
    }

    let package = meh_bundle::package("sentry");
    let ext = Extension::read(&package).unwrap();
    let its = signed_in();
    let traces: PageId = "traces".parse().unwrap();

    let steps: Vec<_> = package
        .migrations
        .iter()
        .map(|m| MigrationStep {
            name: &m.name,
            sql: &m.sql,
        })
        .collect();
    let db = Arc::new(Mutex::new(ExtensionDb::open_memory(&steps).unwrap()));
    let run_db = |db: Arc<Mutex<ExtensionDb>>, db_ask: DbAsk| {
        let mut db = db.lock().unwrap();
        let mut b = RenderBudget::default();
        match db_ask {
            DbAsk::DbQuery { sql, params } => {
                db.query(&sql, &params, &mut b, None).map(|r| json!(r))
            }
            DbAsk::DbExec { sql, params } => db.exec(&sql, &params, &mut b, None).map(|w| json!(w)),
            DbAsk::DbBatch { statements } => db.batch(&statements, &mut b, None).map(|r| json!(r)),
        }
        .map_err(|e| e.to_string())
    };

    let first_budget = Arc::new(AtomicUsize::new(0));
    let render1 = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let db = Arc::clone(&db);
            let used = Arc::clone(&first_budget);
            async move {
                match ask {
                    Ask::Db(db_ask) => run_db(db, db_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") {
                            used.fetch_add(1, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"slug": "acme", "links": {"regionUrl": "https://us.sentry.io"}}],
                                "requests": 1,
                            }))
                        } else if url.contains("/projects/?") {
                            used.fetch_add(10, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"id": "101", "slug": "api", "name": "API"}],
                                "requests": 10,
                            }))
                        } else if url.contains("/environments/") {
                            used.fetch_add(8, Ordering::SeqCst);
                            Ok(json!({"status": 200, "json": [{"name": "prod"}], "requests": 8}))
                        } else {
                            let n = used.fetch_add(1, Ordering::SeqCst) + 1;
                            if n > 20 {
                                Err("it can ask 20 times for each drawing".to_owned())
                            } else {
                                Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                            }
                        }
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();

    let view1 = serde_json::to_value(&render1.view).unwrap();
    assert_eq!(
        find_nothing(&view1).unwrap()["title"],
        "Too many pages at once"
    );
    let mut retry_at = find_row(&view1, "Retry").unwrap()["open"].clone();
    assert!(retry_at.is_object());
    retry_at["retry"] = json!(1);

    let retry_reqs = Arc::new(AtomicUsize::new(0));
    let meta_hits = Arc::new(AtomicUsize::new(0));
    let render2 = ext
        .page_of_account(&its, Some(traces), retry_at, false, |ask| {
            let db = Arc::clone(&db);
            let reqs = Arc::clone(&retry_reqs);
            let meta = Arc::clone(&meta_hits);
            async move {
                match ask {
                    Ask::Db(db_ask) => run_db(db, db_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        reqs.fetch_add(1, Ordering::SeqCst);
                        if url.ends_with("/organizations/")
                            || url.contains("/projects/?")
                            || url.contains("/environments/")
                        {
                            meta.fetch_add(1, Ordering::SeqCst);
                            return Err("retry must reuse cached metadata".to_owned());
                        }
                        if url.contains("/events-timeseries/") {
                            return Ok(
                                json!({"status": 200, "json": {"timeSeries": []}, "requests": 1}),
                            );
                        }
                        if url.contains("is_transaction%3A1")
                            && !url.contains("pageload%2Cnavigation%5D")
                            && !url.contains("!span.status%3A")
                            && !url.contains("has%3Arelease")
                        {
                            return Ok(json!({
                                "status": 200,
                                "json": {"data": [{
                                    "transaction": "GET /health",
                                    "span.op": "http.server",
                                    "count()": 100,
                                    "p50(span.duration)": 20,
                                    "p75(span.duration)": 30,
                                    "p95(span.duration)": 50,
                                    "sum(span.duration)": 2500
                                }]},
                                "requests": 1,
                            }));
                        }
                        Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();

    let view2 = serde_json::to_value(&render2.view).unwrap();
    assert!(find_row(&view2, "GET /health").is_some());
    assert_eq!(
        meta_hits.load(Ordering::SeqCst),
        0,
        "Retry must reuse cached metadata"
    );
    assert!(
        retry_reqs.load(Ordering::SeqCst) <= 10,
        "Retry should only fetch spans"
    );

    let db_meta_fail = Arc::new(Mutex::new(ExtensionDb::open_memory(&steps).unwrap()));
    let meta_fail = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let db = Arc::clone(&db_meta_fail);
            async move {
                match ask {
                    Ask::Db(db_ask) => run_db(db, db_ask),
                    Ask::Account(OfAccount::Get { .. }) => {
                        Err("us.sentry.io has more than meh reads at once".to_owned())
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let meta_view = serde_json::to_value(&meta_fail.view).unwrap();
    assert_eq!(
        find_nothing(&meta_view).unwrap()["title"],
        "Too many pages in Sentry"
    );
    assert!(find_row(&meta_view, "Retry").is_none());

    let db_cum = Arc::new(Mutex::new(ExtensionDb::open_memory(&steps).unwrap()));
    let cum_reqs = Arc::new(AtomicUsize::new(0));
    let cum1 = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let db = Arc::clone(&db_cum);
            let used = Arc::clone(&cum_reqs);
            async move {
                match ask {
                    Ask::Db(db_ask) => run_db(db, db_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") {
                            used.fetch_add(1, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"slug": "acme", "links": {"regionUrl": "https://us.sentry.io"}}],
                                "requests": 1,
                            }))
                        } else if url.contains("/projects/?") {
                            used.fetch_add(12, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"id": "101", "slug": "api", "name": "API"}],
                                "requests": 12,
                            }))
                        } else {
                            Err("it can ask 20 times for each drawing".to_owned())
                        }
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let cum1_view = serde_json::to_value(&cum1.view).unwrap();
    assert_eq!(
        find_nothing(&cum1_view).unwrap()["title"],
        "Too many pages at once"
    );
    let mut cum_retry = find_row(&cum1_view, "Retry").unwrap()["open"].clone();
    assert!(
        cum_retry.is_object(),
        "cumulative metadata exhaustion must offer Retry"
    );
    cum_retry["retry"] = json!(1);

    let cum_org_proj_hits = Arc::new(AtomicUsize::new(0));
    let cum2 = ext
        .page_of_account(&its, Some(traces), cum_retry, false, |ask| {
            let db = Arc::clone(&db_cum);
            let hits = Arc::clone(&cum_org_proj_hits);
            async move {
                match ask {
                    Ask::Db(db_ask) => run_db(db, db_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") || url.contains("/projects/?") {
                            hits.fetch_add(1, Ordering::SeqCst);
                            return Err("retry must reuse cached orgs and projects".to_owned());
                        }
                        if url.contains("/environments/") {
                            return Ok(
                                json!({"status": 200, "json": [{"name": "prod"}], "requests": 8}),
                            );
                        }
                        if url.contains("/events-timeseries/") {
                            return Ok(
                                json!({"status": 200, "json": {"timeSeries": []}, "requests": 1}),
                            );
                        }
                        if url.contains("is_transaction%3A1")
                            && !url.contains("pageload%2Cnavigation%5D")
                            && !url.contains("!span.status%3A")
                            && !url.contains("has%3Arelease")
                        {
                            return Ok(json!({
                                "status": 200,
                                "json": {"data": [{
                                    "transaction": "GET /ok",
                                    "span.op": "http.server",
                                    "count()": 10,
                                    "p50(span.duration)": 15,
                                    "p75(span.duration)": 20,
                                    "p95(span.duration)": 30,
                                    "sum(span.duration)": 180
                                }]},
                                "requests": 1,
                            }));
                        }
                        Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let cum2_view = serde_json::to_value(&cum2.view).unwrap();
    assert!(find_row(&cum2_view, "GET /ok").is_some());
    assert_eq!(cum_org_proj_hits.load(Ordering::SeqCst), 0);
}
