use super::{
    super::{
        actions::click_in_panel,
        trials::{keep_tried, tries_extension},
    },
    *,
};
use meh_link::api::{
    extensions::view_model::{Another, Button, ExtensionAction},
    settings::Grouped,
    views::{BeingTried, ClickInPanel, Did, Inside, KeepTried, Panels},
};
use meh_link::rpc::RpcErrorKind;
use meh_proto::{
    extension::{self, CODE, MANIFEST, Reported, TEST},
    id::ClickId,
};

use std::slice::from_ref;

pub(super) const FOLDER: &str = "panels/toy";

impl Desk {
    fn writes(&self, package: &Package) {
        self.has(&format!("{FOLDER}/{MANIFEST}"), &package.manifest);
        self.has(&format!("{FOLDER}/{CODE}"), &package.code);
    }

    pub(super) fn tries(&self, package: &Package) {
        self.writes(package);
        let folder = Some(FOLDER.to_owned());
        let agreed = None;
        self.goes_on([EventKind::Trying { folder, agreed }]);
    }

    async fn panels(&self) -> Panels {
        let (thread, only) = (self.thread, None);
        let asked = GetPanels { thread, only };
        let panels = get_panels(self.gateway.clone(), self.on_the_laptop(), asked);
        meh_testing::soon(panels).await.unwrap()
    }

    async fn is_tried(&self) -> BeingTried {
        self.panels().await.tried.unwrap()
    }

    async fn clicks_as(&self, device: DeviceId, seen: &Looked) -> Did {
        let asked = ClickInPanel {
            thread: self.thread,
            panel: TOY.to_owned(),
            click: ClickId::made_at(1),
            from: seen.from.clone(),
            action: json!({"does": "keeps"}),
            at: None,
            page_hash: None,
            user_activation: true,
            supports_prompt: false,
            supports_copy: false,
        };
        let by = self.gateway.lets_in(device, &[Scope::Operate]).unwrap();
        let clicked = click_in_panel(self.gateway.clone(), by, asked);
        meh_testing::soon(clicked).await.unwrap().did
    }

    async fn keeps_it(&self, mark: String) -> Result<()> {
        let thread = self.thread;
        let asked = KeepTried {
            thread,
            mark,
            agrees_to: None,
        };
        let keeps = keep_tried(self.gateway.clone(), self.on_the_laptop(), asked);
        meh_testing::soon(keeps).await.map(drop)
    }

    fn stops(&self) {
        self.goes_on([EventKind::Trying {
            folder: None,
            agreed: None,
        }]);
    }

    async fn presses(&self, keep: &Button) -> Result<Option<Another>> {
        let ExtensionAction::Keeps(asked) = keep.does.clone() else {
            panic!("{keep:?}")
        };
        let keeps = keep_tried(self.gateway.clone(), self.on_the_laptop(), asked);
        meh_testing::soon(keeps).await
    }
}

fn shows(text: &str) -> Package {
    toy(
        &json!({"scopes": {"say": true}}),
        &format!(
            "render() {{ return ui.text(\"{text}\"); }},
            actions: {{ async keeps(thread) {{ await thread.save(\"{text}\"); }} }}"
        ),
    )
}

fn broken() -> Package {
    toy(&json!({}), "render() { throw new Error(\"No luck\"); }")
}

#[tokio::test]
async fn what_is_tried_takes_the_place_of_the_kept_one_and_follows_its_files() {
    let desk = Desk::with(shows("Kept"));
    assert!(desk.panels().await.tried.is_none());
    desk.tries(&shows("One"));
    let looked = desk.looks().await.unwrap();
    assert_eq!(says(looked.clone()), "One");
    let panels = desk.panels().await;
    let toys = panels.tabs.iter().filter(|tab| tab.id == TOY);
    assert_eq!(toys.count(), 1);
    let is = panels.tried.unwrap();
    assert_eq!((is.extension.as_str(), is.problem), (TOY, None));
    assert_eq!(is.is.unwrap().mark, shows("One").mark());

    let by = || desk.on_the_laptop();
    let tabs = desk.the_tabs(by(), None).await;
    let on_screen = [desk.panel(TOY, &looked), tabs];
    let waits = on_screen
        .each_ref()
        .map(|its| desk.begins(by(), from_ref(its)));
    meh_testing::comes_to_rest().await;
    desk.writes(&shows("Two"));
    for waited in waits {
        assert_eq!(meh_testing::soon(waited).await.unwrap().unwrap(), [0]);
    }
    assert_eq!(desk.says().await, "Two");

    desk.stops();
    assert_eq!(desk.says().await, "Kept");
    assert!(desk.panels().await.tried.is_none());
}

#[tokio::test]
async fn the_last_one_that_worked_stays_while_a_newer_one_fails() {
    let desk = Desk::with(shows("Kept"));
    let nothing = Package::new("{", "");
    desk.tries(&nothing);
    let failed = desk.is_tried().await;
    assert!(failed.is.is_none() && failed.problem.is_some());
    assert_eq!(failed.extension, TOY, "named after its folder");

    desk.writes(&shows("One"));
    assert_eq!(desk.is_tried().await.problem, None);
    for worse in [broken(), nothing] {
        desk.writes(&worse);
        let is = desk.is_tried().await;
        assert!(is.problem.is_some());
        assert_eq!(is.is.unwrap().mark, shows("One").mark());
        let looked = desk.looks().await.unwrap();
        assert_eq!(says(looked.clone()), "One");
        let on_screen = desk.panel(TOY, &looked);
        assert!(
            desk.still_waits(desk.on_the_laptop(), from_ref(&on_screen))
                .await
        );
        assert_eq!(desk.clicks_as(desk.laptop.id, &looked).await, Did::DONE);
    }
}

#[tokio::test]
async fn a_newer_one_that_works_ends_the_buttons_of_the_one_before() {
    let desk = Desk::with(shows("Kept"));
    desk.tries(&shows("One"));
    assert_eq!(desk.is_tried().await.problem, None);
    let one = desk.looks().await.unwrap();
    desk.writes(&shows("Two"));
    assert_eq!(desk.clicks_as(desk.laptop.id, &one).await, Did::Changed);
    assert_eq!(desk.says().await, "Two");
    assert_eq!(desk.clicks_as(desk.laptop.id, &one).await, Did::Changed);
    desk.writes(&broken());
    assert_eq!(desk.says().await, "Two", "it worked when somebody looked");
    assert_eq!(desk.clicks_as(desk.laptop.id, &one).await, Did::Changed);
    let summary = &desk.gateway.index().threads[&desk.thread].summary;
    assert!(summary.notes.is_empty());
}

#[tokio::test]
async fn one_that_breaks_stays_what_it_was_whatever_its_folder_or_kind() {
    let desk = Desk::with(shows("Kept"));
    let folder = "panels/different";
    let writes = |package: &Package| {
        desk.has(&format!("{folder}/{MANIFEST}"), &package.manifest);
        desk.has(&format!("{folder}/{CODE}"), &package.code);
    };
    writes(&shows("One"));
    desk.goes_on([EventKind::Trying {
        folder: Some(folder.to_owned()),
        agreed: None,
    }]);
    assert_eq!(desk.is_tried().await.problem, None);
    let mut only_a_page = broken();
    let its = json!({"api": 11, "page": {"name": "All", "icon": "box"}});
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": its}});
    only_a_page.manifest = manifest.to_string().into();
    for worse in [Package::new("{", ""), only_a_page] {
        writes(&worse);
        let is = desk.is_tried().await;
        assert!(is.problem.is_some());
        assert_eq!(is.extension, TOY);
        let looked = desk.looks().await.unwrap();
        assert_eq!(says(looked.clone()), "One");
        let on_screen = desk.panel(TOY, &looked);
        assert!(desk.still_waits(desk.on_the_laptop(), &[on_screen]).await);
    }
}

#[tokio::test]
async fn a_phone_sees_and_does_nothing_with_one_that_is_tried() {
    let desk = Desk::with(shows("Kept"));
    let phone = || desk.on_the_phone();
    let kept = desk.looks_by(phone(), TOY, Value::Null).await.unwrap();
    let tabs = desk.the_tabs(phone(), None).await;
    desk.tries(&shows("One"));
    let tried = desk.looks().await.unwrap();
    assert_eq!(says(tried.clone()), "One");
    let (thread, only) = (desk.thread, None);
    let panels = get_panels(desk.gateway.clone(), phone(), GetPanels { thread, only });
    let panels = meh_testing::soon(panels).await.unwrap();
    assert!(panels.tried.is_none());
    assert!(panels.tabs.iter().any(|tab| tab.id == TOY));
    let now = desk.looks_by(phone(), TOY, Value::Null).await.unwrap();
    assert_eq!(now, kept);
    let on_screen = [desk.panel(TOY, &kept), tabs];
    assert!(desk.still_waits(phone(), &on_screen).await);
    assert_eq!(desk.clicks_as(desk.phone, &tried).await, Did::Changed);
    assert_eq!(desk.clicks_as(desk.phone, &kept).await, Did::DONE);
    let notes = &desk.gateway.index().threads[&desk.thread].summary.notes;
    assert_eq!(notes.get(TOY), Some(&json!("Kept")));
}

#[tokio::test]
async fn an_agent_hears_what_it_drew_or_what_is_wrong_with_no_app_open() {
    let desk = Desk::with(shows("Kept"));
    desk.writes(&shows("One"));
    let gateway = &desk.gateway;
    let (thread, folder) = (desk.thread, FOLDER.to_owned());
    let tries = async || {
        let by = gateway.admits_worker(desk.worker.0).unwrap();
        let tried = tries_extension(gateway.clone(), by, thread, folder.clone());
        meh_testing::soon(tried).await.unwrap()
    };
    let tried = tries().await;
    assert!(tried.drew.unwrap().contains("One"));
    assert_eq!(desk.says().await, "Kept", "nobody said that it's tried");
    desk.writes(&broken());
    assert!(tries().await.problem.unwrap().contains("No luck"));
    let only_draws = "import { extension, ui } from \"meh\";
        export default extension({ panel: { render: () => ui.text(\"One\") } });";
    let with_settings = acting(only_draws, |its| {
        its["panel"] = json!({"name": "Toy", "icon": "box"});
    });
    desk.writes(&with_settings);
    let missing = tries().await.problem.unwrap();
    assert!(
        missing.contains("main.ts has no settings.render"),
        "{missing}"
    );

    let its = json!({"api": 11, "page": {"name": "All", "icon": "box"}});
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": its}});
    let code = "import { extension, ui } from \"meh\";
        export default extension({ page: { render: (project) => ui.text(project.name) } });";
    desk.tries(&Package::new(manifest.to_string(), code));
    assert!(tries().await.drew.unwrap().contains("api"));
    assert_eq!(desk.says().await, "api", "its page is what there is to see");

    let elses = Worker::joins(gateway, 3);
    let asks = || {
        let (folder, panel) = (FOLDER.to_owned(), TOY.to_owned());
        [
            worker_rpc::TryExtension { thread, folder }.into(),
            worker_rpc::ReadPanel { thread, panel }.into(),
        ]
    };
    for asked in asks() {
        let answer =
            for_agents::answers(&AgentGateway::new(gateway.clone(), elses.id), asked).await;
        assert!(answer.unwrap_err().words.contains("its own threads"));
    }
    let project = gateway.index().threads[&thread].target.project().unwrap();
    for (of, group) in [
        (Grouped::Project(project), "work"),
        (Grouped::Device(desk.worker.0), "home"),
    ] {
        let group = Some(group.to_owned());
        gateway.set(Change::Group { of, group }).unwrap();
    }
    for asked in asks() {
        let answer =
            for_agents::answers(&AgentGateway::new(gateway.clone(), desk.worker.0), asked).await;
        assert_eq!(answer.unwrap_err().kind, RpcErrorKind::NoThread);
    }
}

#[tokio::test]
async fn keeping_one_keeps_exactly_what_was_seen_and_ends_the_trial() {
    let desk = Desk::with(shows("Kept"));
    assert!(desk.keeps_it(shows("One").mark()).await.is_err());
    desk.tries(&shows("One"));
    let seen = desk.is_tried().await.is.unwrap().mark;
    desk.writes(&shows("Two"));
    let why = desk.keeps_it(seen).await.unwrap_err().to_string();
    assert!(why.contains("has changed"), "{why}");
    let had = desk.gateway.index().state.extensions[TOY].mark.clone();
    assert_eq!(had, shows("Kept").mark());
    desk.keeps_it(shows("Two").mark()).await.unwrap();
    let has = desk.gateway.index().state.extensions[TOY].mark.clone();
    assert_eq!(has, shows("Two").mark());
    assert!(desk.there.lock().unwrap().has_stopped);
    let state = desk.gateway.index().state;
    assert!(state.who_answers(TOY, Inside::Thread, None).is_some());
}

#[tokio::test]
async fn whats_yours_changed_meanwhile_is_asked_about_again_and_a_second_yes_keeps_it_once() {
    let desk = Desk::with(shows("Kept"));
    desk.tries(&shows("One"));
    let first = desk.is_tried().await.keep.unwrap();
    assert_eq!(first.asks.as_ref().unwrap().title, "Replace Toy?");
    let kept = || desk.gateway.index().state.extensions[TOY].mark.clone();
    desk.gateway.keeps(TOY, shows("Another app's"));
    let another = desk.presses(&first).await.unwrap().unwrap();
    assert_eq!(another.why, "it has changed. Review it again");
    assert_eq!(kept(), shows("Another app's").mark());
    assert_eq!(desk.presses(&another.now).await.unwrap(), None);
    assert_eq!(kept(), shows("One").mark());
    let again = desk.presses(&another.now).await.unwrap();
    assert_eq!(again, None, "its answer was lost");
    desk.stops();
    let again = desk.presses(&another.now).await.unwrap();
    assert_eq!(again, None, "its trial is over");
}

#[tokio::test]
async fn files_that_changed_meanwhile_have_to_be_drawn_before_you_can_keep_them() {
    let desk = Desk::with(shows("Kept"));
    desk.tries(&shows("One"));
    let first = desk.is_tried().await.keep.unwrap();
    for newer in [shows("Two"), broken()] {
        desk.writes(&newer);
        let why = desk.presses(&first).await.unwrap_err().to_string();
        assert!(why.contains("has changed"), "{why}");
    }
    let kept = desk.gateway.index().state.extensions[TOY].mark.clone();
    assert_eq!(kept, shows("Kept").mark());
    assert!(desk.is_tried().await.keep.is_none(), "it's broken");
}

#[tokio::test]
async fn keeping_one_again_leaves_the_trial_thats_there_now_alone() {
    let desk = Desk::with(shows("Kept"));
    desk.tries(&shows("One"));
    let keep = desk.is_tried().await.keep.unwrap();
    assert_eq!(desk.presses(&keep).await.unwrap(), None);
    let has_stopped = || std::mem::take(&mut desk.there.lock().unwrap().has_stopped);
    assert!(has_stopped());
    desk.stops();
    for another in [shows("Two"), Package::new("{", "")] {
        desk.tries(&another);
        assert_eq!(desk.presses(&keep).await.unwrap(), None);
        assert!(!has_stopped());
    }
    desk.writes(&shows("One"));
    assert_eq!(desk.presses(&keep).await.unwrap(), None);
    assert!(has_stopped(), "its answer was lost before it could stop");
}

#[tokio::test]
async fn only_an_admin_is_offered_to_let_a_program_run() {
    let desk = Desk::with(shows("Kept"));
    let mut package = shows("One");
    desk.tries(&package);
    let tried = desk.is_tried().await;
    assert!(tried.lets_run.is_none(), "it has no program");
    let trying = desk.gateway.index().threads[&desk.thread]
        .summary
        .trying
        .clone();
    assert_eq!(Some(tried.since), trying.map(|its| its.since));
    assert!(tried.keep.is_some());
    let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
    desk.has(&format!("{FOLDER}/mcp.json"), &servers.to_string());
    let servers = servers.to_string().into();
    package.files.insert("mcp.json".to_owned(), servers);
    desk.tries(&package);
    let tried = desk.is_tried().await;
    let question = tried.lets_run.unwrap().asks.unwrap();
    assert_eq!(question.title, "Allow Toy to run its program?");
    assert_eq!(question.extensions[0].runs.as_deref(), Some("node a.mjs"));
    assert!(tried.keep.is_some());

    let script = joins(&desk.gateway, 7, "script", DeviceKind::Script);
    let by = desk.gateway.lets_in(script, &[Scope::Read]).unwrap();
    let thread = desk.thread;
    let panels = get_panels(desk.gateway.clone(), by, GetPanels { thread, only: None });
    let tried = meh_testing::soon(panels).await.unwrap().tried.unwrap();
    assert!(tried.lets_run.is_some() && tried.keep.is_some());

    let phone = joins(&desk.gateway, 8, "phone", DeviceKind::Phone);
    let by = desk.gateway.lets_in(phone, &[Scope::Read]).unwrap();
    let panels = get_panels(desk.gateway.clone(), by, GetPanels { thread, only: None });
    assert!(meh_testing::soon(panels).await.unwrap().tried.is_none());

    desk.writes(&broken());
    let tried = desk.is_tried().await;
    assert!(tried.is.is_some_and(|its| its.runs_a_program()));
    assert!(tried.lets_run.is_none() && tried.keep.is_none(), "it broke");
}

#[tokio::test]
async fn an_agent_hears_of_each_part_and_only_then_its_tests_run() {
    let desk = Desk::with(shows("Kept"));
    let ours = json!({
        "page": {"name": "All", "icon": "box"},
        "scopes": {"say": true, "changes": true},
    });
    let with_a_page = |render: &str| {
        let its = toy(&ours, render);
        let code = its.code.replacen(
            "extension({",
            "extension({ page: { render: (project) => ui.text(project.name) },",
            1,
        );
        Package::new(&*its.manifest, code)
    };
    let sends = "render: () => ui.buttons(ui.button(\"Go\", \"goes\")),
        actions: { goes: (thread) => thread.send(\"Go on\") }";
    let test = "import { assert, render, test } from \"meh/test\";
        test(\"it sends\", async () => {
          const { effects } = await (await render.panel({ thread: {} })).click(\"Go\");
          assert.equal(effects.sent[0], \"Stop\");
        });";
    desk.has(&format!("{FOLDER}/{TEST}"), test);
    desk.tries(&with_a_page(sends));
    let gateway = &desk.gateway;
    let tries = async || {
        let by = gateway.admits_worker(desk.worker.0).unwrap();
        let tried = tries_extension(gateway.clone(), by, desk.thread, FOLDER.to_owned());
        meh_testing::soon(tried).await.unwrap()
    };
    let found = |report: &[Reported]| -> Vec<_> {
        let all = report.iter();
        all.map(|its| (its.what.clone(), its.is_fine)).collect()
    };
    let named = |what: &str, is_fine: bool| (what.to_owned(), is_fine);
    let (panel, page) = ("Its panel, in this thread", "Its page, for this project");
    let (odd, its_tests) = ("Odd situations", "Its tests");

    let is = desk.is_tried().await;
    assert!(is.problem.is_none() && is.keep.is_some());
    let has_read = |file: &str| {
        let path = format!("{FOLDER}/{file}");
        let looked = &desk.there.lock().unwrap().looked;
        looked.contains(&Look::Read { path })
    };
    assert!(has_read(CODE) && !has_read(TEST), "listing runs no test");

    let tried = tries().await;
    assert!(has_read(TEST) && tried.problem.is_none());
    let all = [
        named(panel, true),
        named(page, true),
        named(odd, true),
        named(its_tests, false),
    ];
    assert_eq!(found(&tried.report), all);
    let says = &tried.report[3].says;
    assert!(
        says.contains("got \"Go on\", not \"Stop\" (test/main.ts:4)"),
        "{says}"
    );
    assert!(
        desk.there.lock().unwrap().acted.is_empty(),
        "it only pretends"
    );
    let is = desk.is_tried().await;
    assert!(
        is.problem.is_none() && is.keep.is_some(),
        "a test decides nothing"
    );
    let watches = |look: &Look| matches!(look, Look::Read { path } if path.ends_with(TEST));
    assert!(!tried.read.iter().any(|its| watches(&its.look)));

    let listed = gateway.index().threads[&desk.thread].clone();
    let profile = listed.summary.profile;
    let chat = gateway.index().state.chat_of(profile).unwrap();
    let moves_to = |target| {
        let summary = Box::new(listed.summary.clone());
        let (worker, link) = desk.worker;
        let thread = desk.thread;
        let report = Report::Thread {
            thread,
            target,
            summary,
        };
        gateway.report(worker, link, vec![report]).unwrap();
    };
    moves_to(chat.into());
    assert_eq!(found(&tries().await.report), all, "also from a chat");
    moves_to(listed.target);

    desk.writes(&with_a_page("render() { throw new Error(\"No luck\"); }"));
    let tried = tries().await;
    assert!(tried.problem.unwrap().contains("No luck"));
    let all = [
        named(panel, false),
        named(page, true),
        named(odd, false),
        named(its_tests, false),
    ];
    assert_eq!(found(&tried.report), all);
    desk.writes(&Package::new("{", ""));
    let tried = tries().await;
    assert_eq!(
        found(&tried.report),
        [named("Couldn't run the extension", false)]
    );
}

#[test]
fn a_report_is_read_by_and_from_a_device_or_gateway_without_one() {
    #[derive(serde::Deserialize)]
    struct Older {
        read: Vec<Watched>,
        #[serde(default)]
        problem: Option<String>,
        #[serde(default)]
        drew: Option<String>,
    }
    let older = json!({"read": [], "drew": "{}"});
    let its: extension::Tried = serde_json::from_value(older).unwrap();
    assert!(its.report.is_empty() && !its.has_checks);

    let newer = extension::Tried {
        report: vec![Reported::found(
            "Its tests",
            Err("1 of 2 failed".to_owned()),
        )],
        has_checks: true,
        ..its
    };
    let read: Older = serde_json::from_value(json!(newer)).unwrap();
    assert_eq!((read.read, read.problem), (newer.read, None));
    assert_eq!(read.drew, newer.drew);
}

#[tokio::test]
async fn a_trial_of_somebody_elses_name_keeps_its_notes_to_itself() {
    let shows_its_note = |text: &str| {
        toy(
            &json!({}),
            &format!(
                "render(thread) {{ return ui.text(\"{text} \" + JSON.stringify(thread.saved)); }},
                actions: {{ async keeps(thread) {{ await thread.save(\"{text}\"); }} }}"
            ),
        )
    };
    let mut from_meh = shows_its_note("Meh's");
    from_meh.release = Some("0.0.1".to_owned());
    let desk = Desk::with(from_meh);
    let clicks = async || {
        let looked = desk.looks().await.unwrap();
        assert_eq!(desk.clicks_as(desk.laptop.id, &looked).await, Did::DONE);
    };
    let note = || {
        let index = desk.gateway.index();
        index.threads[&desk.thread].summary.notes.get(TOY).cloned()
    };
    clicks().await;
    assert_eq!(desk.says().await, "Meh's \"Meh's\"");

    desk.tries(&shows_its_note("One"));
    assert!(!desk.says().await.contains("Meh's"));
    clicks().await;
    assert_eq!(desk.says().await, "One \"One\"");
    desk.writes(&shows_its_note("Two"));
    assert_eq!(desk.says().await, "Two \"One\"", "it's the same trial");
    assert_eq!(note(), Some(json!("Meh's")));
    let keep = desk.is_tried().await.keep.unwrap();
    assert_eq!(keep.asks.unwrap().title, "Replace Toy?");

    desk.stops();
    assert_eq!(desk.says().await, "Meh's \"Meh's\"");
    desk.tries(&shows_its_note("Two"));
    assert!(!desk.says().await.contains("One"), "it's another trial");
}
