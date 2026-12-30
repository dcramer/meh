use super::{
    super::{html_page::read_thread_details, render::reads_a_panel},
    trying::FOLDER,
    *,
};
use crate::{Keep, While, components::threads::keeps_trail};
use meh_link::api::{
    thread_activity::{ThreadActivities, ThreadDetails},
    views::{ClickInPanel, HtmlPage, Inside, PageScope, ReadThreadDetails},
};
use meh_proto::{
    extension::{self, CODE, MANIFEST, VIEW, VIEW_CODE},
    id::ClickId,
    thread::{ActivityLog, PromptEntry, WorkSegment},
};
use std::slice::from_ref;

const DRAWS: &str = "async render(thread, at) {
        const below = (await thread.subthreads()).map(({ id }) => ({ thread: id, parent: thread.id }));
        const others = (at ?? []).map((id) => ({ thread: id }));
        return ui.html({ data: { at: at ?? null }, threads: [{ thread: thread.id }, ...below, ...others], text: \"One thread\" });
    },
    actions: { goes() {} }";

fn drawn(change: impl FnOnce(&mut Value), draws: &str) -> Package {
    let mut its =
        json!({"api": 17, "scopes": {"threads": true, "html": true, "thread_activity": true}});
    change(&mut its);
    let html = Some("<p id=\"a\"></p>".into());
    let code = Some("const its: string = \"a\";\ndocument.title = its;".into());
    Package {
        view: extension::PageSource::of(html, code).unwrap(),
        ..toy(&its, draws)
    }
}

fn trail(seq: u64, what: &str) -> ActivityLog {
    let part = WorkSegment {
        what: what.to_owned(),
        to_ms: Some(1),
        ..WorkSegment::default()
    };
    let ask = PromptEntry {
        text: "Make it work".to_owned(),
        parts: vec![part],
        ..PromptEntry::default()
    };
    ActivityLog {
        seq,
        made_by: ActivityLog::MADE_BY,
        asks: vec![ask],
        ..ActivityLog::default()
    }
}

fn activities(page: &HtmlPage) -> ThreadActivities {
    serde_json::from_value(page.threads.clone().unwrap()).unwrap()
}

fn titles(activities: &ThreadActivities) -> Vec<Option<&str>> {
    let groups = activities.items.iter().flat_map(|its| &its.groups);
    groups.map(|its| its.title.as_deref()).collect()
}

impl Desk {
    fn works(self) -> Self {
        tokio::spawn(self.gateway.clone().works());
        self
    }

    fn project(&self) -> ProjectId {
        self.gateway.index().threads[&self.thread]
            .target
            .project()
            .unwrap()
    }

    fn has_another(&self, at: u64, project: ProjectId, parent: Option<ThreadId>) -> ThreadId {
        let thread = ThreadId::made_at(at);
        let mut summary = self.gateway.index().threads[&self.thread].summary.clone();
        summary.title = format!("Thread {at}");
        summary.parent = parent;
        let listed = Report::Thread {
            thread,
            target: project.into(),
            summary: Box::new(summary),
        };
        let (id, link) = self.worker;
        self.gateway.report(id, link, vec![listed]).unwrap();
        thread
    }

    fn saves(&self, thread: ThreadId, trail: &ActivityLog) {
        let mut core = self.gateway.core();
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            keeps_trail(step, thread, trail)
        })
        .unwrap();
    }

    fn did(&self, thread: ThreadId, trail: ActivityLog) {
        self.there.lock().unwrap().trails.insert(thread, trail);
    }

    async fn draws(&self, at: Value, page_hash: Option<String>) -> Looked {
        let asked = LookAtPanel {
            thread: self.thread,
            panel: TOY.to_owned(),
            at: Some(at),
            page_hash,
            supports_prompt: false,
            supports_copy: false,
        };
        let looks = look_at_panel(self.gateway.clone(), self.on_the_phone(), asked);
        meh_testing::soon(looks).await.unwrap()
    }

    async fn page(&self) -> Box<HtmlPage> {
        self.draws(Value::Null, None).await.page.unwrap()
    }

    async fn draws_with(
        &self,
        is_it: impl Fn(&ThreadActivities) -> bool,
    ) -> (Looked, ThreadActivities) {
        let looks = async || {
            let looked = self.draws(Value::Null, None).await;
            let threads = activities(looked.page.as_deref().unwrap());
            (looked, threads)
        };
        meh_testing::until(looks, |(_, its)| is_it(its)).await
    }

    async fn details(&self, thread: ThreadId, scope: PageScope) -> Result<ThreadDetails> {
        let state = self.gateway.index().state;
        let asked = ReadThreadDetails {
            extension: TOY.to_owned(),
            page: None,
            thread,
            scope,
            from: state.who_answers(TOY, Inside::Thread, None).unwrap(),
        };
        let looks = read_thread_details(self.gateway.clone(), self.on_the_phone(), asked);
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
    let its = activities(&page);
    let there: Vec<_> = its
        .items
        .iter()
        .map(|its| (its.thread, its.parent))
        .collect();
    assert_eq!(there, [(desk.thread, None), (below, Some(desk.thread))]);
    assert_eq!(its.omitted, 0, "nor does it say that they were left out");

    desk.did(below, trail(1, "Write it"));
    let scope = PageScope::Thread {
        thread: desk.thread,
    };
    desk.draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let details = desk.details(below, scope).await.unwrap();
    assert_eq!(details.prompt.as_deref(), Some("Make it work"));
    for other in [beside, elsewhere, nowhere] {
        assert!(desk.details(other, scope).await.is_err());
    }
    let project = PageScope::Project {
        project: desk.project(),
    };
    let why = desk.details(beside, project).await.unwrap_err();
    assert!(why.to_string().contains("shows nothing here"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_needs_the_scope_for_html_and_no_data() {
    let draws = "render() { return ui.html({ text: \"One\" }); }";
    let desk = Desk::with(toy(&json!({"api": 17}), draws));
    let said = desk.says().await;
    assert!(said.contains("ui.html needs \"html\": true"), "{said}");
    let desk = Desk::with(drawn(|_| {}, draws));
    let page = desk.draws(Value::Null, None).await.page.unwrap();
    assert_eq!((page.data, page.threads), (Value::Null, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_needs_the_scope_for_what_threads_did() {
    let draws = "render(thread) { return ui.html({ data: 1, threads: [{ thread: thread.id }], text: \"One\" }); }";
    let desk = Desk::with(drawn(
        |its| its["scopes"] = json!({"threads": true, "html": true}),
        draws,
    ));
    let said = desk.says().await;
    assert!(said.contains("\"thread_activity\": true"), "{said}");
    let scope = PageScope::Thread {
        thread: desk.thread,
    };
    let why = desk.details(desk.thread, scope).await.unwrap_err();
    assert!(why.to_string().contains("scopes.thread_activity"), "{why}");
}

#[tokio::test]
async fn a_newer_trail_draws_it_again_and_an_older_one_that_comes_late_never_does() {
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
    desk.saves(desk.thread, &trail(seq(&desk) + 2, "Test it"));
    let waited = meh_testing::quickly(waited).await.unwrap();
    assert_eq!(waited.unwrap(), [0]);

    let is_tested = |its: &ThreadActivities| titles(its) == [Some("Test it")];
    let (looked, _) = desk.draws_with(is_tested).await;
    desk.saves(desk.thread, &trail(seq(&desk) + 1, "Plan it"));
    let toy = desk.panel(TOY, &looked);
    assert!(desk.still_waits(phone(), &[toy]).await);
    assert!(is_tested(&activities(&*desk.page().await)));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_shows_what_is_known_of_a_device_that_is_off() {
    let desk = Desk::with(drawn(|_| {}, DRAWS)).works();
    desk.goes_on([EventKind::TurnStarted]);
    let seq = desk.gateway.index().threads[&desk.thread].summary.seq;
    desk.did(desk.thread, trail(seq, "Write it"));
    desk.draws_with(|its| titles(its) == [Some("Write it")])
        .await;
    let on_the_page = |its: ThreadActivities| {
        let groups = its.items[0].groups.len();
        (groups, its.items[0].offline)
    };
    assert_eq!(on_the_page(activities(&*desk.page().await)), (1, false));
    let scope = PageScope::Thread {
        thread: desk.thread,
    };
    desk.gateway.unlink(desk.worker.0, desk.worker.1);
    assert_eq!(on_the_page(activities(&*desk.page().await)), (1, true));
    assert!(desk.details(desk.thread, scope).await.is_ok());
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
        page_hash: None,
        supports_prompt: false,
        supports_copy: false,
    };
    let read = reads_a_panel(desk.gateway.clone(), desk.as_its_worker(), asked);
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
    let its = activities(page.page.as_deref().expect("it's the one that is tried"));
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
        page_hash: Some(looked.page.unwrap().hash),
        user_activation: true,
        supports_prompt: false,
        supports_copy: false,
    };
    let by = desk.gateway.lets_in(desk.phone, &[Scope::Operate]).unwrap();
    let clicks = super::super::actions::click_in_panel(desk.gateway.clone(), by, asked);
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
            its["scopes"] = json!({"html": true});
            its["page"] = json!({"name": "Things", "icon": "box", "of": "account"});
        });
        let files = [Some("<p></p>".into()), Some("export {};".into())];
        let [html, view] = files;
        let view = extension::PageSource::of(html, view).unwrap();
        acme.keeps(Package { view, ..package });
        acme.signs_in().await;
        let extension = acme.id.as_str().to_owned();
        let (of, at, page_hash) = (PageOf::Account, None, None);
        let asked = LookAtPage {
            extension,
            page: None,
            of,
            at,
            page_hash,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        };
        let looked = look_at_page(acme.gateway.clone(), acme.caller(), asked);
        let looked = meh_testing::soon(looked).await.unwrap();
        match said {
            Some(why) => assert!(says(looked).contains(why)),
            None => assert_eq!(looked.page.unwrap().data, json!({"all": [1]})),
        }
        let (extension, at) = (acme.id, None);
        let asked = LookAtSettings {
            extension,
            at,
            supports_copy: false,
        };
        let looked = look_at_settings(acme.gateway.clone(), acme.caller(), asked);
        let said = says(meh_testing::soon(looked).await.unwrap());
        assert!(said.contains("not for settings"), "{said}");
    }
}
