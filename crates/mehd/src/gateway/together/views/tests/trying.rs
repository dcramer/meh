use super::{
    super::{
        clicking::click_in_panel,
        trying::{keep_tried, tries_extension},
    },
    *,
};
use crate::gateway::together::for_agents;
use meh_link::api::{
    ask,
    views::{BeingTried, ClickInPanel, Did, Inside, KeepTried, Panels},
};
use meh_proto::{
    extension::{CODE, MANIFEST},
    id::ClickId,
};

const FOLDER: &str = "panels/toy";

impl Desk {
    fn writes(&self, package: &Package) {
        self.has(&format!("{FOLDER}/{MANIFEST}"), &package.manifest);
        self.has(&format!("{FOLDER}/{CODE}"), &package.code);
    }

    fn tries(&self, package: &Package) {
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

    async fn keeps_it(&self, mark: String) -> Result<()> {
        let thread = self.thread;
        let by = self
            .gateway
            .lets_in(self.laptop.id, &[Scope::Admin])
            .unwrap();
        let keeps = keep_tried(self.gateway.clone(), by, KeepTried { thread, mark });
        meh_testing::soon(keeps).await
    }
}

fn shows(text: &str) -> Package {
    toy(
        &json!({"scopes": {"say": true}}),
        &format!(
            "panel() {{ return ui.text(\"{text}\"); }},
            actions: {{ async keeps(thread) {{ await thread.keep(\"{text}\"); }} }}"
        ),
    )
}

fn broken() -> Package {
    toy(&json!({}), "panel() { throw new Error(\"No luck\"); }")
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
    let waited = desk.begins(by(), &on_screen);
    meh_testing::comes_to_rest().await;
    desk.writes(&shows("Two"));
    let waited = meh_testing::soon(waited).await.unwrap().unwrap();
    assert!(!waited.is_empty());
    assert_eq!(desk.says().await, "Two");

    desk.goes_on([EventKind::Trying {
        folder: None,
        agreed: None,
    }]);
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
        let asked = ClickInPanel {
            thread: desk.thread,
            panel: TOY.to_owned(),
            click: ClickId::made_at(1),
            from: looked.from,
            action: json!({"does": "keeps"}),
            at: None,
        };
        let by = desk.gateway.lets_in(desk.laptop.id, &[Scope::Operate]);
        let clicked = click_in_panel(desk.gateway.clone(), by.unwrap(), asked);
        assert_eq!(clicked.await.unwrap().did, Did::DONE);
    }
}

#[tokio::test]
async fn an_agent_hears_what_it_drew_or_what_is_wrong_with_no_app_open() {
    let desk = Desk::with(shows("Kept"));
    desk.writes(&shows("One"));
    let gateway = &desk.gateway;
    let (thread, folder) = (desk.thread, FOLDER.to_owned());
    let tries = async || {
        let by = gateway.lets_in(desk.worker.0, &[Scope::Work]).unwrap();
        let tried = tries_extension(gateway.clone(), by, thread, folder.clone());
        meh_testing::soon(tried).await.unwrap()
    };
    let tried = tries().await;
    assert!(tried.drew.unwrap().contains("One"));
    assert_eq!(desk.says().await, "Kept", "nobody said that it's tried");
    desk.writes(&broken());
    assert!(tries().await.problem.unwrap().contains("No luck"));

    let its = json!({"api": 3, "page": {"name": "All", "icon": "box"}});
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": its}});
    let code = "import { extension, ui } from \"meh\";
        export default extension({ page: (project) => ui.text(project.name) });";
    desk.tries(&Package::new(manifest.to_string(), code));
    assert!(tries().await.drew.unwrap().contains("api"));
    assert_eq!(desk.says().await, "api", "its page is what there is to see");

    let elses = Worker::joins(gateway, 3);
    let panel = TOY.to_owned();
    let asks = [
        ask::TryExtension { thread, folder }.into(),
        ask::ReadPanel { thread, panel }.into(),
    ];
    for asked in asks {
        let answer = for_agents::answers(gateway, elses.id, asked).await;
        assert!(answer.unwrap_err().words.contains("its own threads"));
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
    assert!(why.contains("changed while you looked"), "{why}");
    let had = desk.gateway.index().state.extensions[TOY].mark.clone();
    assert_eq!(had, shows("Kept").mark());
    desk.keeps_it(shows("Two").mark()).await.unwrap();
    let has = desk.gateway.index().state.extensions[TOY].mark.clone();
    assert_eq!(has, shows("Two").mark());
    assert!(desk.there.lock().unwrap().has_stopped);
    let state = desk.gateway.index().state;
    assert!(state.who_answers(TOY, Inside::Thread).is_some());
}
