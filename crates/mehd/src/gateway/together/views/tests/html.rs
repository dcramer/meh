use super::{
    super::{html::look_at_thread, looking::reads_a_panel},
    trying::FOLDER,
    *,
};
use meh_link::api::{
    views::{ClickInPanel, InHtml, Inside, LookAtThread, PageWithThreads},
    worked::{Details, Worked},
};
use meh_proto::{
    extension::{self, CODE, MANIFEST, VIEW, VIEW_CODE},
    id::ClickId,
    thread::{Ask, Part, Trail},
};
use std::slice::from_ref;

const DRAWS: &str = "async render(thread, at) {
        const below = (await thread.subthreads()).map(({ id }) => ({ thread: id, below: thread.id }));
        const others = (at ?? []).map((id) => ({ thread: id }));
        return ui.html({ data: { at: at ?? null }, threads: [{ thread: thread.id }, ...below, ...others], text: \"One thread\" });
    },
    actions: { goes() {} }";

fn drawn(change: impl FnOnce(&mut Value), draws: &str) -> Package {
    let mut its = json!({"api": 17, "scopes": {"threads": true, "work": true}});
    change(&mut its);
    let html = Some("<p id=\"a\"></p>".into());
    let code = Some("const its: string = \"a\";\ndocument.title = its;".into());
    Package {
        view: extension::InHtml::of(html, code).unwrap(),
        ..toy(&its, draws)
    }
}

fn trail(seq: u64, what: &str) -> Trail {
    let part = Part {
        what: what.to_owned(),
        to_ms: Some(1),
        ..Part::default()
    };
    let ask = Ask {
        text: "Make it work".to_owned(),
        parts: vec![part],
        ..Ask::default()
    };
    Trail {
        seq,
        made_by: Trail::MADE_BY,
        asks: vec![ask],
        ..Trail::default()
    }
}

fn worked(page: &InHtml) -> Worked {
    serde_json::from_value(page.threads.clone().unwrap()).unwrap()
}

fn titles(worked: &Worked) -> Vec<Option<&str>> {
    let parts = worked.items.iter().flat_map(|its| &its.parts);
    parts.map(|its| its.title.as_deref()).collect()
}

impl Desk {
    fn works(self) -> Self {
        tokio::spawn(self.gateway.clone().works());
        self
    }

    fn project(&self) -> ProjectId {
        self.gateway.index().threads[&self.thread].project
    }

    fn has_another(&self, at: u64, project: ProjectId, parent: Option<ThreadId>) -> ThreadId {
        let thread = ThreadId::made_at(at);
        let mut summary = self.gateway.index().threads[&self.thread].summary.clone();
        summary.title = format!("Thread {at}");
        summary.parent = parent;
        let listed = Report::Thread {
            thread,
            project,
            summary: Box::new(summary),
        };
        let (id, link) = self.worker;
        self.gateway.report(id, link, vec![listed]).unwrap();
        thread
    }

    fn did(&self, thread: ThreadId, trail: Trail) {
        self.there.lock().unwrap().trails.insert(thread, trail);
    }

    async fn draws(&self, at: Value, has: Option<String>) -> Looked {
        let asked = LookAtPanel {
            thread: self.thread,
            panel: TOY.to_owned(),
            at: Some(at),
            has,
        };
        let looks = look_at_panel(self.gateway.clone(), self.on_the_phone(), asked);
        meh_testing::soon(looks).await.unwrap()
    }

    async fn page(&self) -> Box<InHtml> {
        self.draws(Value::Null, None).await.page.unwrap()
    }

    async fn draws_with(&self, is_it: impl Fn(&Worked) -> bool) -> (Looked, Worked) {
        let looks = async || {
            let looked = self.draws(Value::Null, None).await;
            let threads = worked(looked.page.as_deref().unwrap());
            (looked, threads)
        };
        meh_testing::until(looks, |(_, its)| is_it(its)).await
    }

    async fn details(&self, thread: ThreadId, on: PageWithThreads) -> Result<Details> {
        let state = self.gateway.index().state;
        let asked = LookAtThread {
            extension: TOY.to_owned(),
            thread,
            on,
            from: state.who_answers(TOY, Inside::Thread).unwrap(),
        };
        let looks = look_at_thread(self.gateway.clone(), self.on_the_phone(), asked);
        let its = meh_testing::soon(looks).await?;
        Ok(serde_json::from_value(its).unwrap())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_gets_the_files_once_and_an_older_one_is_told_to_update() {
    let desk = Desk::with(drawn(|_| {}, DRAWS));
    let looked = desk.draws(Value::Null, None).await;
    assert_eq!(says(looked.clone()), "Update meh to see this.");
    let page = looked.page.unwrap();
    let files = page.files.unwrap();
    assert!(files.html.contains("id=\"a\"") && !files.code.contains(": string"));
    assert_eq!((page.api, page.data), (17, json!({"at": null})));
    let again = desk.draws(json!([]), Some(page.hash.clone())).await;
    let page_again = again.page.unwrap();
    assert_eq!((page_again.files, &page_again.hash), (None, &page.hash));
    assert_eq!(page_again.data, json!({"at": []}));
    let older = desk.draws(Value::Null, Some("older".to_owned())).await;
    assert!(older.page.unwrap().files.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn it_shows_its_thread_and_those_below_and_no_other_that_it_names() {
    let desk = Desk::with(drawn(|_| {}, DRAWS)).works();
    let below = desk.has_another(2, desk.project(), Some(desk.thread));
    let beside = desk.has_another(3, desk.project(), None);
    let elsewhere = desk.has_another(4, ProjectId::made_at(2), Some(desk.thread));
    let nowhere = ThreadId::made_at(9);
    let names = json!([beside, elsewhere, nowhere, "nonsense", below]);
    let page = desk.draws(names, None).await.page.unwrap();
    let its = worked(&page);
    let there: Vec<_> = its
        .items
        .iter()
        .map(|its| (its.thread, its.below))
        .collect();
    assert_eq!(there, [(desk.thread, None), (below, Some(desk.thread))]);
    assert_eq!(its.omitted, 0, "nor does it say that they were left out");

    desk.did(below, trail(1, "Write it"));
    let on = PageWithThreads::Thread {
        thread: desk.thread,
    };
    desk.draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let details = desk.details(below, on).await.unwrap();
    assert_eq!(details.asked.as_deref(), Some("Make it work"));
    for other in [beside, elsewhere, nowhere] {
        assert!(desk.details(other, on).await.is_err());
    }
    let project = PageWithThreads::Project {
        project: desk.project(),
    };
    let why = desk.details(beside, project).await.unwrap_err();
    assert!(why.to_string().contains("shows nothing here"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_needs_the_scope_for_what_threads_did() {
    let draws = "render(thread) { return ui.html({ data: 1, threads: [{ thread: thread.id }], text: \"One\" }); }";
    let desk = Desk::with(drawn(|its| its["scopes"] = json!({"threads": true}), draws));
    let said = desk.says().await;
    assert!(said.contains("\"work\": true"), "{said}");
    let on = PageWithThreads::Thread {
        thread: desk.thread,
    };
    let why = desk.details(desk.thread, on).await.unwrap_err();
    assert!(why.to_string().contains("scopes.work"), "{why}");
}

#[tokio::test]
async fn more_steps_draw_it_again_and_a_newer_trail_takes_the_place_of_the_older() {
    let desk = Desk::with(drawn(|_| {}, DRAWS)).works();
    let seq = |desk: &Desk| desk.gateway.index().threads[&desk.thread].summary.seq;
    desk.did(desk.thread, trail(seq(&desk), "Write it"));
    let (looked, _) = desk
        .draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let toy = desk.panel(TOY, &looked);
    let phone = || desk.on_the_phone();
    assert!(desk.still_waits(phone(), from_ref(&toy)).await);
    let waited = desk.begins(phone(), &[toy]);
    meh_testing::comes_to_rest().await;
    desk.did(desk.thread, trail(seq(&desk) + 1, "Test it"));
    desk.goes_on([EventKind::TurnStarted]);
    let waited = meh_testing::quickly(waited).await.unwrap();
    assert_eq!(waited.unwrap(), [0]);
    desk.draws_with(|its| titles(its) == [Some("Test it")])
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_shows_what_is_known_of_a_device_that_is_off() {
    let desk = Desk::with(drawn(|_| {}, DRAWS)).works();
    desk.did(desk.thread, trail(1, "Write it"));
    desk.draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let on_the_page = |its: Worked| {
        let parts = its.items[0].parts.len();
        (parts, its.items[0].away)
    };
    assert_eq!(on_the_page(worked(&*desk.page().await)), (1, false));
    let on = PageWithThreads::Thread {
        thread: desk.thread,
    };
    desk.gateway.unlink(desk.worker.0, desk.worker.1);
    assert!(desk.details(desk.thread, on).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_only_reads_its_text() {
    let desk = Desk::with(drawn(|_| {}, DRAWS)).works();
    desk.did(desk.thread, trail(1, "Write it"));
    desk.draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let asked = LookAtPanel {
        thread: desk.thread,
        panel: TOY.to_owned(),
        at: None,
        has: None,
    };
    let read = reads_a_panel(desk.gateway.clone(), desk.on_the_laptop(), asked);
    let read = meh_testing::soon(read).await.unwrap();
    assert!(read.page.is_none());
    assert_eq!(says(read), "One thread");
}

#[tokio::test(flavor = "multi_thread")]
async fn while_its_tried_it_gets_nothing_that_threads_did() {
    let package = drawn(|_| {}, DRAWS);
    let desk = Desk::with(toy(&json!({}), "render() { return ui.text(\"Kept\"); }"));
    desk.did(desk.thread, trail(1, "Write it"));
    let view = package.view.clone().unwrap();
    for (file, text) in [
        (MANIFEST, &*package.manifest),
        (CODE, &*package.code),
        (VIEW, &*view.html),
        (VIEW_CODE, &*view.code),
    ] {
        desk.has(&format!("{FOLDER}/{file}"), text);
    }
    let (folder, agreed) = (Some(FOLDER.to_owned()), None);
    desk.goes_on([EventKind::Trying { folder, agreed }]);
    let by = desk.on_the_laptop();
    let page = desk.looks_by(by, TOY, Value::Null).await.unwrap();
    let its = worked(page.page.as_deref().expect("it's the one that is tried"));
    assert_eq!((its.items, its.omitted), (vec![], 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_in_it_answers_with_the_page_as_it_is_then() {
    let desk = Desk::with(drawn(|_| {}, DRAWS));
    let looked = desk.draws(Value::Null, None).await;
    let asked = ClickInPanel {
        thread: desk.thread,
        panel: TOY.to_owned(),
        click: ClickId::made_at(1),
        from: looked.from,
        action: json!({"does": "goes"}),
        at: None,
        has: Some(looked.page.unwrap().hash),
    };
    let by = desk.gateway.lets_in(desk.phone, &[Scope::Operate]).unwrap();
    let clicks = super::super::clicking::click_in_panel(desk.gateway.clone(), by, asked);
    let clicked = meh_testing::soon(clicks).await.unwrap();
    let page = clicked.now.unwrap().page.unwrap();
    assert!(page.files.is_none() && page.threads.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_an_account_has_no_threads_and_settings_have_no_page() {
    for (code, said) in [
        ("data: { all: [1] }", None),
        ("data: 1, threads: []", Some("can't have threads")),
    ] {
        let (acme, _bench) = Acme::opens().await;
        let render = format!("{{ render: () => ui.html({{ {code} }}) }}");
        let code = format!(
            "import {{ extension, ui }} from \"meh\";\nexport default extension({{ settings: {render}, page: {render} }});"
        );
        let package = acting(&code, |its| {
            its["api"] = json!(17);
            its["page"] = json!({"name": "Things", "icon": "box", "of": "account"});
        });
        let files = [Some("<p></p>".into()), Some("export {};".into())];
        let [html, view] = files;
        let view = extension::InHtml::of(html, view).unwrap();
        acme.keeps(Package { view, ..package });
        acme.signs_in().await;
        let extension = acme.id.as_str().to_owned();
        let (of, at, has) = (PageOf::Account, None, None);
        let asked = LookAtPage {
            extension,
            of,
            at,
            has,
        };
        let looked = look_at_page(acme.gateway.clone(), acme.caller(), asked);
        let looked = meh_testing::soon(looked).await.unwrap();
        match said {
            Some(why) => assert!(says(looked).contains(why)),
            None => assert_eq!(looked.page.unwrap().data, json!({"all": [1]})),
        }
        let (extension, at) = (acme.id, None);
        let asked = LookAtSettings { extension, at };
        let looked = look_at_settings(acme.gateway.clone(), acme.caller(), asked);
        let said = says(meh_testing::soon(looked).await.unwrap());
        assert!(said.contains("not for settings"), "{said}");
    }
}
