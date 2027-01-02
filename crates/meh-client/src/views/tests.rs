use super::*;
use crate::{
    client_state::{ClientState, Happened, Notice, Problem, Stores},
    drafts::Of,
    link::stub_gateway::Says,
    local::LocalStore,
    query::{Fresh, LiveQuery, Query as _, Shows, Who},
    sidebar::tests::Bench as Threads,
};
use meh_link::{
    api::{
        News,
        views::{
            BeingTried, ClickInPanel, ClickInSettings, Clicked, Did, GetPanels, LookAtPage,
            LookAtPanel, LookAtSettings, Looked, PageOf, Panels, Saw, SettingsIn, WaitForViews,
        },
    },
    client::ClientError,
};
use meh_proto::{
    extension::{InstalledExtension, Package},
    id::{ClickId, ProjectId},
    thread::Trying,
    ui::{Around, Tab, View},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};
use tokio::sync::mpsc::UnboundedReceiver;

const LOOK: &str = "LookAtPanel";
const WAIT: &str = "WaitForViews";

struct Bench {
    board: ClientState,
    happened: UnboundedReceiver<Happened>,
    says: Arc<Says>,
    index: Index,
    thread: ThreadId,
    project: ProjectId,
}

fn place_of(extension: &str, inside: Inside, from: &str) -> Place {
    Place {
        extension: extension.to_owned(),
        page: None,
        inside,
        name: extension.to_owned(),
        icon: "box".into(),
        picture: None,
        from: from.to_owned(),
        opens: vec![],
    }
}

fn looked(title: &str, from: &str) -> Looked {
    Looked {
        is: Saw::View(Box::new(View::nothing(title))),
        around: Around::default(),
        from: from.to_owned(),
        as_of: format!("{title} by {from}"),
        page: None,
    }
}

fn title(shown: Shows<Looked>) -> Option<(String, Fresh)> {
    let is = shown.is();
    let answer = shown.here()?.clone();
    let title = answer.as_of.split(" by ").next()?.to_owned();
    Some((title, is))
}

#[tokio::test]
async fn a_panel_of_a_server_is_only_asked_for_in_threads_that_have_it() {
    let mut bench = Bench::new();
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t", "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let toy = |resources: Value| {
        let ours = json!({"api": 21, "name": "Toy", "account": account, "panel": {}, "resources": resources});
        let manifest = json!({"name": "toy", "extensions": {"tools.meh": ours}});
        InstalledExtension::without_files(&Package::new(manifest.to_string(), ""))
    };
    let asked = LookAtPanel {
        thread: bench.thread,
        panel: "own:toy".to_owned(),
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_copy: false,
    };
    for (resources, answers) in [
        (json!({}), Who::Is("a".to_owned())),
        (json!({"board": "acme://{repository}"}), Who::Nobody),
    ] {
        let kept = toy(resources);
        bench
            .index
            .state
            .extensions
            .insert("own:toy".to_owned(), kept);
        assert_eq!(asked.who_answers(&bench.index), answers);
    }
}

#[tokio::test]
async fn space_threads_answer_for_resource_panels_of_linked_projects_and_skip_changes() {
    use meh_link::{
        api::{Listed, SpaceSummary},
        shared::{ProjectScope, SignedIn},
    };
    use meh_proto::{extension::ExtensionId, id::SpaceId, thread::ThreadTarget};

    let mut bench = Bench::new();
    let project = bench.project;
    bench.index.state.projects.get_mut(&project).unwrap().remote =
        Some("github.com/acme/api".into());
    let space = SpaceId::made_at(99);
    let space_thread = ThreadId::made_at(100);
    let worker = bench.index.threads[&bench.thread].worker;
    let summary = bench.index.threads[&bench.thread].summary.clone();
    bench.index.threads.insert(
        space_thread,
        Listed::new(worker, ThreadTarget::Space(space), summary),
    );
    bench.index.spaces.insert(
        space,
        SpaceSummary {
            thread_id: space_thread,
            owner_device_id: worker,
            name: "Launch".into(),
            group: None,
            icon: None,
            linked_projects: [project].into(),
            inputs_rev: 1,
            has_begun: true,
            unavailable: false,
            deleting: false,
            memory_hash: None,
            files_rev: 0,
        },
    );
    bench.index.state.spaces = meh_link::api::spaces::refs(&bench.index.spaces);

    let account = json!({
        "authorize": "https://acme.dev/a",
        "token": "https://acme.dev/t",
        "client": "1",
        "hosts": {"acme.dev": "Bearer"}
    });
    let dibs_manifest = json!({
        "name": "toy",
        "extensions": {
            "tools.meh": {
                "api": 21,
                "name": "Toy",
                "opt_in": true,
                "account": account,
                "panel": {},
                "resources": {"board": "acme://{repository}"}
            }
        }
    });
    let changes_manifest = json!({
        "name": "changes",
        "extensions": {
            "tools.meh": {
                "api": 11,
                "scopes": {"changes": true},
                "panel": {"name": "Changes", "icon": "diff"}
            }
        }
    });
    bench.index.state.extensions.insert(
        "own:toy".to_owned(),
        InstalledExtension::without_files(&Package::new(dibs_manifest.to_string(), "")),
    );
    bench.index.state.extensions.insert(
        "changes".to_owned(),
        InstalledExtension::without_files(&Package::new(changes_manifest.to_string(), "")),
    );
    bench
        .index
        .views
        .as_mut()
        .unwrap()
        .push(place_of("changes", Inside::Thread, "a"));
    let toy_id: ExtensionId = "own:toy".parse().unwrap();
    bench.index.state.accounts.insert(
        toy_id,
        SignedIn {
            installation: None,
            since_ms: 1,
            is_over: false,
        },
    );
    let only_project: ProjectScope = serde_json::from_value(json!({"project": project})).unwrap();
    bench
        .index
        .state
        .extensions_used_in
        .insert("own:toy".to_owned(), only_project);

    let ask = |panel: &str| LookAtPanel {
        thread: space_thread,
        panel: panel.to_owned(),
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_copy: false,
    };

    assert_eq!(
        ask("own:toy").who_answers(&bench.index),
        Who::Is("a".into())
    );
    assert_eq!(ask("changes").who_answers(&bench.index), Who::Nobody);

    bench
        .index
        .spaces
        .get_mut(&space)
        .unwrap()
        .linked_projects
        .clear();
    bench.index.state.spaces = meh_link::api::spaces::refs(&bench.index.spaces);
    assert_eq!(ask("own:toy").who_answers(&bench.index), Who::Nobody);
}

impl Bench {
    fn on(stores: Stores) -> Self {
        let mut threads = Threads::new();
        let (thread, project) = (threads.thread("Cart", |_| {}), threads.project);
        let mut index = threads.index;
        let all = [Inside::Thread, Inside::Project, Inside::Account];
        let toys = all.map(|inside| place_of("own:toy", inside, "a"));
        let settings = place_of("sentry", Inside::Settings, "a");
        index.views = Some(toys.into_iter().chain([settings]).collect());
        Self::with(stores, index, thread, project)
    }

    fn with(stores: Stores, index: Index, thread: ThreadId, project: ProjectId) -> Self {
        let says = Arc::<Says>::default();
        for name in [LOOK, WAIT, "LookAtPage", "LookAtSettings", "GetPanels"] {
            says.holds(name);
        }
        for name in ["ClickInPanel", "ClickInSettings"] {
            says.holds(name);
        }
        let (mut board, happened) = ClientState::new(stores);
        board.connects(says.link());
        let mut bench = Self {
            board,
            happened,
            says,
            index,
            thread,
            project,
        };
        bench.hears();
        bench
    }

    fn new() -> Self {
        Self::on(Stores::memory())
    }

    fn hears(&mut self) {
        let index = Box::new(self.index.clone());
        self.board.hears(News::All { index });
    }

    fn drops(&mut self) {
        self.board.is_cut_off();
        self.hears();
    }

    fn answers_as(&mut self, from: &str) {
        for place in self.index.views.iter_mut().flatten() {
            from.clone_into(&mut place.from);
        }
        self.board.hears(News::State {
            state: Box::new(self.index.state.clone()),
            questions: vec![],
            may_answer: BTreeSet::new(),
            views: self.index.views.clone(),
        });
    }

    async fn settles(&mut self) -> Vec<Notice> {
        let mut notices = vec![];
        loop {
            meh_testing::comes_to_rest().await;
            let Ok(it) = self.happened.try_recv() else {
                notices.retain(|it| matches!(it, Notice::Problem(_)));
                return notices;
            };
            notices.extend(self.board.happened(it));
        }
    }

    fn says(&self, name: &'static str, answer: impl serde::Serialize) {
        self.says.will_say_to(name, Ok(json!(answer)));
    }

    fn at(&self, at: Option<Value>) -> LookAtPanel {
        LookAtPanel {
            thread: self.thread,
            panel: "own:toy".into(),
            at,
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        }
    }

    async fn looks(&mut self, title: &str) -> LiveQuery<LookAtPanel> {
        let shown = self.board.shows(self.at(None));
        self.says(LOOK, looked(title, "a"));
        self.settles().await;
        shown
    }

    fn click(&self) -> Clicks<ClickInPanel> {
        Clicks::new(ClickInPanel {
            thread: self.thread,
            panel: "own:toy".into(),
            click: ClickId::made_at(1),
            from: "a".into(),
            action: json!({"does": "merge"}),
            at: None,
            page_hash: None,
            user_activation: true,
            supports_prompt: false,
            supports_copy: false,
        })
    }

    fn asked(&self, name: &str) -> Vec<Value> {
        let all = self.says.asked_for().into_iter();
        let all = all.filter(|(asked, _)| *asked == name);
        all.map(|(_, body)| body).collect()
    }
}

fn now(title: &str) -> Option<(String, Fresh)> {
    Some((title.to_owned(), Fresh::Now))
}

#[tokio::test]
async fn whats_from_the_account_before_is_gone_at_once_and_asked_for_again() {
    let mut bench = Bench::new();
    let extension = "sentry".parse().unwrap();
    let settings = LookAtSettings {
        extension,
        at: None,
        supports_copy: false,
    };
    let shown = bench.board.shows(settings);
    bench.says("LookAtSettings", looked("Ada's", "a"));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("Ada's"));
    bench.answers_as("b");
    assert_eq!(title(shown.now()), None);
    assert!(!matches!(shown.now(), Shows::Before { .. }));
    bench.says("LookAtSettings", looked("Bo's", "b"));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("Bo's"));
}

#[tokio::test]
async fn whats_on_the_disk_shows_at_once_unless_somebody_else_answers_now() {
    for (from, shows) in [("a", true), ("b", false)] {
        let local = LocalStore::memory();
        let stores = || Stores {
            local: local.clone(),
            ..Stores::memory()
        };
        let mut before = Bench::on(stores());
        drop(before.looks("Whole").await);
        before.board.finish_keeping();
        let Bench {
            index,
            thread,
            project,
            ..
        } = before;
        let mut after = Bench::with(stores(), index, thread, project);
        after.answers_as(from);
        after.board.is_cut_off();
        let shown = after.board.shows(after.at(None));
        assert_eq!(shown.now().here().is_some(), shows, "{from}");
        let mut other = after.board.shows(after.at(Some(json!(1))));
        other.turns_to(after.at(None));
        after.settles().await;
        assert_eq!(other.now().here().is_some(), shows, "{from}");
    }
}

#[tokio::test]
async fn whats_on_the_disk_waits_until_the_index_names_who_answers() {
    let local = LocalStore::memory();
    let stores = || Stores {
        local: local.clone(),
        ..Stores::memory()
    };
    let mut before = Bench::on(stores());
    drop(before.looks("Whole").await);
    before.board.finish_keeping();
    let Bench {
        mut index,
        thread,
        project,
        ..
    } = before;
    let views = index.views.take();
    let mut after = Bench::with(stores(), index, thread, project);
    let shown = after.board.shows(after.at(None));
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
    after.index.views = views;
    after.answers_as("a");
    assert_eq!(title(shown.now()).unwrap().0, "Whole");
}

#[tokio::test]
async fn what_somebody_looked_at_before_goes_with_the_account_too() {
    let mut bench = Bench::new();
    let mut shown = bench.looks("Whole").await;
    shown.turns_to(bench.at(Some(json!("part"))));
    assert!(matches!(shown.now(), Shows::Before { .. }));
    bench.answers_as("b");
    assert!(matches!(shown.now(), Shows::NotYet { .. }));
}

#[tokio::test]
async fn whats_being_tried_shows_though_the_index_names_another() {
    let mut bench = Bench::new();
    let thread = bench.thread;
    let trying = |since| Trying {
        folder: "/toy".into(),
        since,
        agreed: None,
    };
    bench.index.threads.get_mut(&thread).unwrap().summary.trying = Some(trying(1));
    bench.hears();
    let shown = bench.board.shows(bench.at(None));
    bench.says(LOOK, looked("Mine", "tried"));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("Mine"));
    bench.index.threads.get_mut(&thread).unwrap().summary.trying = None;
    bench.hears();
    assert_eq!(title(shown.now()), None);
}

#[tokio::test]
async fn mehs_own_panels_answer_for_nobody() {
    let mut bench = Bench::new();
    let asked = LookAtPanel {
        panel: "pull_request".into(),
        ..bench.at(None)
    };
    let shown = bench.board.shows(asked);
    bench.says(LOOK, looked("#7", ""));
    bench.settles().await;
    bench.answers_as("b");
    assert_eq!(title(shown.now()).unwrap().0, "#7");
}

#[tokio::test]
async fn while_the_device_is_away_the_tabs_stay() {
    let mut bench = Bench::new();
    let thread = bench.thread;
    let shown = bench.board.shows(GetPanels { thread, only: None });
    let toy = Tab {
        id: "own:toy".into(),
        ..Tab::default()
    };
    let there = Panels {
        tabs: vec![toy],
        as_of: "1".into(),
        ..Panels::default()
    };
    bench.says("GetPanels", &there);
    bench.settles().await;
    shown.asks_again();
    let away = Panels {
        is_away: true,
        as_of: "2".into(),
        ..Panels::default()
    };
    bench.says("GetPanels", &away);
    bench.settles().await;
    bench.drops();
    bench.settles().await;
    let here = shown.now().here().unwrap().clone();
    assert_eq!((here.tabs.len(), here.is_away), (1, true));
}

#[tokio::test]
async fn while_the_device_is_away_only_the_tabs_of_whats_removed_go() {
    let mut bench = Bench::new();
    let thread = bench.thread;
    let summary = &mut bench.index.threads.get_mut(&thread).unwrap().summary;
    summary.trying = Some(Trying {
        folder: "/tried".into(),
        since: 1,
        agreed: None,
    });
    bench.hears();
    let shown = bench.board.shows(GetPanels { thread, only: None });
    let all = [
        "own:toy",
        "own:removed",
        "own:tried",
        "changes",
        "terminal",
        "pull_request",
    ];
    let tabs = all.map(|id| Tab {
        id: id.into(),
        ..Tab::default()
    });
    let there = Panels {
        tabs: tabs.to_vec(),
        tried: Some(BeingTried {
            extension: "own:tried".into(),
            since: 1,
            is: None,
            program: None,
            problem: None,
            tab: None,
            icon_of_screens: String::new(),
            lets_run: None,
            keep: None,
        }),
        as_of: "1".into(),
        ..Panels::default()
    };
    bench.says("GetPanels", &there);
    bench.settles().await;
    for at in ["2", "3"] {
        shown.asks_again();
        let away = Panels {
            is_away: true,
            as_of: at.into(),
            ..Panels::default()
        };
        bench.says("GetPanels", &away);
        bench.settles().await;
        let here = shown.now().here().unwrap().clone();
        let ids: Vec<_> = here.tabs.iter().map(|tab| tab.id.as_str()).collect();
        let expected = ["own:toy", "own:tried", "terminal", "pull_request"];
        assert_eq!(ids, expected, "{at}");
    }
}

#[tokio::test]
async fn one_wait_has_whats_on_the_screen_and_marks_whats_different_old() {
    let mut bench = Bench::new();
    let toy = bench.looks("Toy").await;
    let page = LookAtPage {
        extension: "own:toy".into(),
        page: None,
        of: PageOf::Project {
            project: bench.project,
        },
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: false,
    };
    let page = bench.board.shows(page);
    let settings = LookAtSettings {
        extension: "sentry".parse().unwrap(),
        at: None,
        supports_copy: false,
    };
    let _settings = bench.board.shows(settings);
    bench.asked("");
    bench.says("LookAtPage", looked("Page", "a"));
    bench.says("LookAtSettings", looked("Settings", "a"));
    bench.settles().await;
    let waits = bench.asked(WAIT);
    let views = waits.last().unwrap()["views"].as_array().unwrap().clone();
    let what = |view: &Value| (view["what"].clone(), view["as_of"].clone());
    let what: BTreeSet<_> = views.iter().map(|it| json!(what(it)).to_string()).collect();
    let expected = [
        json!(["page", "Page by a"]).to_string(),
        json!(["panel", "Toy by a"]).to_string(),
    ];
    assert_eq!(what, expected.into(), "settings aren't watched");
    let at = views.iter().position(|it| it["what"] == "page").unwrap();
    bench.says(WAIT, [at]);
    bench.settles().await;
    assert_eq!(page.now().is(), Fresh::Coming);
    assert_eq!(toy.now().is(), Fresh::Now);
    let waits = bench.asked(WAIT);
    assert_eq!(waits.len(), 1, "it goes on with the rest");
    assert_eq!(waits[0]["views"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn it_goes_on_waiting_when_nothing_was_different_and_stops_when_nobody_looks() {
    let mut bench = Bench::new();
    let toy = bench.looks("Toy").await;
    assert_eq!(bench.asked(WAIT).len(), 1);
    bench.settles().await;
    assert_eq!(bench.asked(WAIT).len(), 0, "one is enough");
    bench.says(WAIT, Vec::<usize>::new());
    bench.settles().await;
    assert_eq!(bench.asked(WAIT).len(), 1);
    drop(toy);
    bench.settles().await;
    bench.says(WAIT, [0]);
    bench.settles().await;
    assert_eq!(bench.asked(WAIT).len(), 0);
    assert_eq!(bench.asked(LOOK).len(), 0);
}

#[tokio::test]
async fn whats_in_an_account_is_read_when_its_opened_and_not_waited_for() {
    let mut bench = Bench::new();
    let page = LookAtPage {
        extension: "own:toy".into(),
        page: None,
        of: PageOf::Account,
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: false,
    };
    let page = bench.board.shows(page);
    bench.says("LookAtPage", looked("Page", "a"));
    bench.settles().await;
    assert_eq!(title(page.now()), now("Page"));
    assert_eq!(bench.asked(WAIT).len(), 0);
}

#[tokio::test]
async fn a_look_for_the_account_before_makes_room_for_the_next_one() {
    let mut bench = Bench::new();
    let shown = bench.board.shows(bench.at(None));
    bench.settles().await;
    assert_eq!(bench.asked(LOOK).len(), 1);
    bench.answers_as("b");
    bench.settles().await;
    assert_eq!(bench.asked(LOOK).len(), 1, "it doesn't wait for the other");
    bench.says(LOOK, looked("Bo's", "b"));
    bench.says(LOOK, looked("Bo's", "b"));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("Bo's"));
}

#[tokio::test]
async fn whats_old_or_couldnt_be_asked_for_isnt_waited_for() {
    let mut bench = Bench::new();
    let toy = bench.looks("Toy").await;
    bench.asked(WAIT);
    let _failed = bench.board.shows(bench.at(Some(json!("gone"))));
    bench.says.will_say_to(LOOK, Err(ClientError::Lost));
    bench.settles().await;
    toy.is_old();
    bench.settles().await;
    assert_eq!(bench.asked(WAIT), Vec::<Value>::new());
}

#[tokio::test]
async fn it_waits_for_as_many_as_one_screen_shows_and_always_for_what_was_opened_first() {
    let mut bench = Bench::new();
    let _first = bench.looks("First").await;
    let mut all = vec![];
    for at in 0..WaitForViews::MOST_AT_ONCE + 3 {
        all.push(bench.board.shows(bench.at(Some(json!(at)))));
        bench.says(LOOK, looked(&at.to_string(), "a"));
    }
    bench.settles().await;
    let waits = bench.asked(WAIT);
    let views = |it: &Value| it["views"].as_array().unwrap().clone();
    let most = waits.iter().map(|it| views(it).len());
    assert_eq!(most.max(), Some(WaitForViews::MOST_AT_ONCE));
    let has_the_first = |it: &Value| views(it).iter().any(|its| its["as_of"] == "First by a");
    assert!(waits.iter().all(has_the_first), "{waits:?}");
}

fn clicked(did: Did) -> Clicked {
    let now = Some(looked("After", "a"));
    Clicked { did, now }
}

#[tokio::test]
async fn what_a_click_answered_shows_at_once_and_isnt_asked_for_again() {
    let mut bench = Bench::new();
    let shown = bench.looks("Before").await;
    bench.asked("");
    let doing = bench.board.does(bench.click());
    bench.says("ClickInPanel", clicked(Did::DONE));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("After"));
    assert_eq!(bench.asked(LOOK).len(), 0);
    let ended = doing.ended().await.unwrap().unwrap();
    assert_eq!(ended.did, Did::DONE);
}

#[tokio::test]
async fn what_a_click_answered_is_there_for_who_looks_next_and_after_a_restart() {
    let local = LocalStore::memory();
    let stores = || Stores {
        local: local.clone(),
        ..Stores::memory()
    };
    let mut bench = Bench::on(stores());
    let elsewhere = bench.board.shows(bench.at(Some(json!("new"))));
    bench.says(LOOK, looked("New", "a"));
    bench.settles().await;
    let _doing = bench.board.does(bench.click());
    bench.says("ClickInPanel", clicked(Did::DONE));
    bench.settles().await;
    bench.asked("");
    let shown = bench.board.shows(bench.at(None));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("After"));
    assert_eq!(bench.asked(LOOK).len(), 0, "it page_hash just come");
    drop((shown, elsewhere));
    bench.board.finish_keeping();
    let Bench {
        index,
        thread,
        project,
        ..
    } = bench;
    let mut later = Bench::with(stores(), index, thread, project);
    later.board.is_cut_off();
    let shown = later.board.shows(later.at(None));
    assert_eq!(title(shown.now()).unwrap().0, "After");
}

#[tokio::test]
async fn a_click_that_answers_late_doesnt_replace_what_the_next_one_said() {
    let local = LocalStore::memory();
    let stores = || Stores {
        local: local.clone(),
        ..Stores::memory()
    };
    let mut bench = Bench::on(stores());
    let shown = bench.looks("Ada's").await;
    let _doing = bench.board.does(bench.click());
    bench.answers_as("b");
    bench.says(LOOK, looked("Bo's", "b"));
    bench.settles().await;
    assert_eq!(title(shown.now()), now("Bo's"));
    bench.says("ClickInPanel", clicked(Did::DONE));
    bench.settles().await;
    assert_eq!(title(shown.now()).unwrap().0, "Bo's");
    bench.board.finish_keeping();
    let Bench {
        index,
        thread,
        project,
        ..
    } = bench;
    let mut later = Bench::with(stores(), index, thread, project);
    later.answers_as("b");
    later.board.is_cut_off();
    let shown = later.board.shows(later.at(None));
    assert_eq!(title(shown.now()).unwrap().0, "Bo's");
}

#[tokio::test]
async fn an_older_gateway_is_known_once_it_has_said_what_it_has_also_when_its_away() {
    let mut bench = Bench::new();
    assert!(!bench.board.cant_ask_for_views());
    bench.board.connects(bench.says.link());
    bench.index.views = None;
    assert!(
        !bench.board.cant_ask_for_views(),
        "it hasn't said a thing yet"
    );
    bench.hears();
    assert!(bench.board.cant_ask_for_views());
    bench.board.is_cut_off();
    assert!(bench.board.cant_ask_for_views());
}

#[tokio::test]
async fn a_choice_that_makes_another_answer_shows_before_the_news_of_it() {
    let mut bench = Bench::new();
    let settings = LookAtSettings {
        extension: "sentry".parse().unwrap(),
        at: None,
        supports_copy: false,
    };
    let shown = bench.board.shows(settings);
    bench.says("LookAtSettings", looked("Off", "a"));
    bench.settles().await;
    let asked = ClickInSettings {
        extension: "sentry".parse().unwrap(),
        inside: SettingsIn::Export,
        click: ClickId::made_at(1),
        from: "a".into(),
        action: json!({"does": "goes"}),
        at: None,
        supports_copy: false,
    };
    let _doing = bench.board.does(Clicks::new(asked));
    let now_shows = Some(looked("On", "b"));
    let did = Did::DONE;
    bench.says(
        "ClickInSettings",
        Clicked {
            did,
            now: now_shows,
        },
    );
    bench.settles().await;
    assert_eq!(title(shown.now()), now("On"));
    bench.answers_as("b");
    assert_eq!(title(shown.now()), now("On"));
    bench.answers_as("c");
    assert_eq!(title(shown.now()), None);
}

#[tokio::test]
async fn each_outcome_of_a_click_says_what_happened() {
    let couldnt = |why: &str| Problem::once("Couldn't do that", why);
    let but = Did::Done {
        thread: None,
        says: None,
        copy: None,
        but: Some("my-app is there, but your threads don't go there".into()),
        nothing: false,
    };
    let refused = Did::Refused {
        why: "it's merged already".into(),
    };
    let may = Did::MayHaveWorked {
        why: "Sentry didn't answer".into(),
    };
    let unsure = "meh tried to do that, but Sentry didn't answer";
    for (did, problem) in [
        (Did::DONE, None),
        (
            but,
            Some(Problem::once(
                "Some changes failed",
                "My-app is there, but your threads don't go there.",
            )),
        ),
        (refused, Some(couldnt("it's merged already"))),
        (
            Did::Changed,
            Some(couldnt(
                "it changed in the meantime. Review it and try again",
            )),
        ),
        (
            may,
            Some(Problem::once("Couldn't confirm the change", unsure)),
        ),
    ] {
        let mut bench = Bench::new();
        let of = Of::Field {
            thread: bench.thread,
            on: "own:toy".into(),
        };
        bench.board.types(&of, "ship it");
        let mut click = bench.click();
        let is_done = matches!(did, Did::Done { .. });
        click.said = bench.board.drafts().says(&of, "ship it");
        let doing = bench.board.does(click);
        bench.says("ClickInPanel", clicked(did));
        let mut told = bench.settles().await;
        let ended = doing.ended().await.unwrap();
        assert_eq!(ended.is_ok(), is_done);
        drop((ended, doing));
        told.extend(bench.settles().await);
        let expected: Vec<_> = problem.into_iter().map(Notice::Problem).collect();
        assert_eq!(told, expected);
        let is_left = !bench.board.drafts().text(&of).is_empty();
        assert_eq!(is_left, !is_done, "only what was sent goes");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_whose_answer_was_lost_goes_again_as_the_same_one() {
    let mut bench = Bench::new();
    let doing = bench.board.does(bench.click());
    bench
        .says
        .will_say_to("ClickInPanel", Err(ClientError::Lost));
    bench.says("ClickInPanel", clicked(Did::DONE));
    let ended = async {
        loop {
            let it = bench.happened.recv().await.unwrap();
            bench.board.happened(it);
            if !bench.board.is_doing(|_: &Clicks<ClickInPanel>| true) {
                return;
            }
        }
    };
    ended.await;
    assert!(doing.ended().await.unwrap().is_ok());
    let sent = bench.asked("ClickInPanel");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1]);
}

#[test]
fn a_place_is_there_while_its_extension_is_on() {
    let mut index = Index::default();
    assert!(needs_a_newer_gateway(&index));
    let mut diff = place_of("changes", Inside::Thread, "a");
    diff.opens = vec![CHANGE.to_owned()];
    index.views = Some(vec![diff, place_of("sentry", Inside::Account, "a")]);
    assert!(!needs_a_newer_gateway(&index));
    assert_eq!(what_opens(&index, CHANGE), Some("changes"));
    assert_eq!(what_opens(&index, FILE), None);
    assert!(place(&index, "sentry", None, Inside::Account).is_some());
    assert!(place(&index, "sentry", None, Inside::Settings).is_none());
    index.state.extensions_off.insert("changes".to_owned());
    assert_eq!(what_opens(&index, CHANGE), None);
    let mut theirs = place_of("acme/tree", Inside::Thread, "a");
    theirs.opens = vec![FILE.to_owned()];
    index.views = Some(vec![theirs]);
    assert_eq!(what_opens(&index, FILE), Some("acme/tree"));
}

#[tokio::test]
async fn named_pin_is_never_sent_to_an_older_gateway() {
    let mut bench = Bench::new();
    let sentry: meh_proto::extension::ExtensionId = "sentry".parse().unwrap();
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    bench.index.knows_extensions = 18;
    bench.hears();
    bench.settles().await;
    bench.asked("");

    bench.board.change(meh_link::api::extensions::PinPage {
        extension: sentry,
        page: Some(traces),
        pinned: true,
    });
    bench.settles().await;
    assert_eq!(
        bench.asked("PinPage").len(),
        0,
        "named pin must not be sent to an older gateway"
    );
    assert!(bench.board.has_an_older_gateway());
}

#[tokio::test]
async fn queued_named_pin_waits_for_fresh_capabilities_before_sending() {
    let mut bench = Bench::new();
    let sentry: meh_proto::extension::ExtensionId = "sentry".parse().unwrap();
    let traces: meh_proto::extension::PageId = "traces".parse().unwrap();
    bench.index.knows_extensions = meh_proto::extension::SINCE_PAGES;
    bench.hears();
    bench.settles().await;
    bench.asked("");

    bench.board.is_cut_off();
    bench.board.change(meh_link::api::extensions::PinPage {
        extension: sentry,
        page: Some(traces),
        pinned: true,
    });
    bench.board.reaches();
    bench.settles().await;
    assert_eq!(
        bench.asked("PinPage").len(),
        0,
        "named pin must wait for fresh News::All"
    );
    assert!(!bench.board.has_an_older_gateway());

    bench.index.knows_extensions = meh_proto::extension::SINCE_PAGES - 1;
    bench.hears();
    bench.settles().await;
    assert_eq!(
        bench.asked("PinPage").len(),
        0,
        "downgraded gateway must never receive queued named pin"
    );
    assert!(bench.board.has_an_older_gateway());
}

#[tokio::test]
async fn look_at_page_enables_supports_destination_and_sends_one_shot_reload() {
    use crate::query::Query;
    let project = ProjectId::made_at(9);
    let normal = LookAtPage {
        extension: "own:toy".into(),
        page: None,
        of: PageOf::Project { project },
        at: Some(json!({"id": 1})),
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: false,
    };
    let forced = LookAtPage {
        reload: true,
        ..normal.clone()
    };
    assert_eq!(
        normal.key(),
        forced.key(),
        "reload must not be part of client query key"
    );
    let sample = looked("Page", "a");
    assert_eq!(
        normal.on_screen(&sample),
        forced.on_screen(&sample),
        "reload must not be part of client watch identity"
    );
    let watch = serde_json::to_value(forced.on_screen(&sample).unwrap()).unwrap();
    assert!(
        watch.get("reload").is_none(),
        "watch must not serialize reload: {watch}"
    );

    let mut bench = Bench::new();
    let shown = bench.board.shows(LookAtPage {
        extension: "own:toy".into(),
        page: None,
        of: PageOf::Account,
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: true,
    });
    bench.settles().await;
    let asked = bench.asked("LookAtPage");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].get("supports_prompt"), Some(&json!(true)));
    assert_eq!(asked[0].get("supports_destination"), Some(&json!(true)));
    assert_eq!(
        asked[0].get("reload"),
        None,
        "live queries must not persistently send reload: true"
    );
    assert!(!shown.is_reloading());

    shown.reload();
    assert!(shown.is_reloading());
    bench.settles().await;
    let reloaded = bench.asked("LookAtPage");
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded[0].get("reload"), Some(&json!(true)));
    assert!(shown.is_reloading());

    bench.says("LookAtPage", looked("Fresh reload", "a"));
    bench.settles().await;
    assert!(!shown.is_reloading());
    assert_eq!(title(shown.now()), now("Fresh reload"));

    shown.asks_again();
    bench.settles().await;
    let ordinary = bench.asked("LookAtPage");
    assert_eq!(ordinary.len(), 1);
    assert_eq!(
        ordinary[0].get("reload"),
        None,
        "subsequent ordinary refreshes must not stay stuck on reload: true"
    );
    bench.says("LookAtPage", looked("Stale ordinary", "a"));
    meh_testing::comes_to_rest().await;
    shown.reload();
    bench.settles().await;
    let second_reload = bench.asked("LookAtPage");
    assert_eq!(second_reload.len(), 1);
    assert_eq!(second_reload[0].get("reload"), Some(&json!(true)));
    assert_eq!(
        title(shown.now()).map(|(t, _)| t),
        Some("Fresh reload".to_owned()),
        "older in-flight response must not overwrite a newer reload"
    );
    bench.says("LookAtPage", looked("Newest reload", "a"));
    bench.settles().await;
    assert!(!shown.is_reloading());
    assert_eq!(title(shown.now()), now("Newest reload"));
}

#[test]
fn segmented_pick_eligibility_checks_top_nav_count_selection_and_label_length() {
    use meh_proto::ui::Choice;

    let choice = |label: &str, value: &str| Choice {
        label: label.to_owned(),
        value: json!(value),
    };
    let valid = SelectControl {
        label: "Range".into(),
        choices: vec![
            choice("Last 24h", "24h"),
            choice("Last 7d", "7d"),
            choice("Last 14d", "14d"),
            choice("Last 30d", "30d"),
        ],
        chosen: Some(json!("7d")),
        does: None,
        none: None,
        create: None,
        detail: None,
    };
    assert!(is_segmented_pick(&valid));
    assert!(is_segmented_pick(&SelectControl {
        choices: valid.choices[..2].to_vec(),
        chosen: Some(json!("24h")),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        choices: valid.choices[..1].to_vec(),
        chosen: Some(json!("24h")),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        choices: [valid.choices.as_slice(), &[choice("Last 90d", "90d")],].concat(),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        does: Some("change".into()),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        none: Some("Off".into()),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        create: Some(choice("New", "new")),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        chosen: None,
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        chosen: Some(json!("missing")),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        choices: vec![choice("A", "same"), choice("B", "same")],
        chosen: Some(json!("same")),
        ..valid.clone()
    }));
    let exact_limit = "a".repeat(MAX_SEGMENT_LABEL_CHARS);
    assert!(is_segmented_pick(&SelectControl {
        choices: vec![choice(&exact_limit, "a"), choice("Short", "b")],
        chosen: Some(json!("a")),
        ..valid.clone()
    }));
    let too_long = "a".repeat(MAX_SEGMENT_LABEL_CHARS + 1);
    assert!(!is_segmented_pick(&SelectControl {
        choices: vec![choice(&too_long, "a"), choice("Short", "b")],
        chosen: Some(json!("a")),
        ..valid.clone()
    }));
    assert!(!is_segmented_pick(&SelectControl {
        choices: vec![choice("   ", "a"), choice("Short", "b")],
        chosen: Some(json!("b")),
        ..valid
    }));
}

#[test]
fn updated_label_handles_just_now_future_minutes_hours_and_days() {
    let now = 1_797_300_000_000_u64;
    assert_eq!(updated_label(now, now), "Updated just now");
    assert_eq!(updated_label(now + 120_000, now), "Updated just now");
    assert_eq!(updated_label(now - 59_999, now), "Updated just now");
    assert_eq!(updated_label(now - 60_000, now), "Updated 1m ago");
    assert_eq!(updated_label(now - 2 * 60_000, now), "Updated 2m ago");
    assert_eq!(updated_label(now - 59 * 60_000, now), "Updated 59m ago");
    assert_eq!(updated_label(now - 3_600_000, now), "Updated 1h ago");
    assert_eq!(updated_label(now - 23 * 3_600_000, now), "Updated 23h ago");
    assert_eq!(updated_label(now - 86_400_000, now), "Updated 1d ago");
    assert_eq!(updated_label(now - 3 * 86_400_000, now), "Updated 3d ago");
}

#[test]
fn page_history_pushes_matches_landing_and_pops_in_order() {
    let traces: PageId = "traces".parse().unwrap();
    let issues: PageId = "issues".parse().unwrap();
    let mut history = PageHistory::default();
    assert!(history.is_empty());

    let entry = PageHistoryEntry {
        page: Some(issues),
        at: Some(json!({"id": "ISS-1"})),
        scroll: -180.0_f32,
        label: Some("Issues".into()),
        takes_a_step: true,
        landed_page: Some(traces),
        landed_at: Some(json!({"trace": "abc"})),
    };
    history.push(entry.clone());
    assert_eq!(history.len(), 1);
    assert!(history.matches_landing(Some(traces), Some(&json!({"trace": "abc"}))));
    assert!(!history.matches_landing(Some(traces), Some(&json!({"span": "s1"}))));
    assert!(!history.matches_landing(Some(issues), Some(&json!({"trace": "abc"}))));

    let popped = history.pop().unwrap();
    assert_eq!(popped, entry);
    assert!(history.is_empty());
}
