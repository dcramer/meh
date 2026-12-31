use super::*;
use crate::test_harness::acme::SERVER;
use meh_link::shared::LegacyScope;

const DRAWS: &str = r#"import { extension, ui } from "meh";
export default extension({ panel: {
    glance(thread) { return { says: `glance: ${typeof thread.resources}` }; },
    render(thread) { return ui.text(JSON.stringify(thread.resources)); },
} });"#;

struct Beside {
    acme: Acme,
    _bench: Bench,
    worker: Worker,
    project: ProjectId,
    thread: ThreadId,
}

impl Beside {
    async fn opens() -> Self {
        Self::opens_with(DRAWS).await
    }

    async fn opens_with(code: &str) -> Self {
        Self::opens_with_manifest(code, |_| {}).await
    }

    async fn opens_with_manifest(code: &str, extra: impl FnOnce(&mut Value)) -> Self {
        let (acme, bench) = Acme::opens().await;
        let gateway = &acme.gateway;
        let worker = Worker::joins(gateway, 2);
        let its = ProjectId::made_at(1);
        gateway.set(project(its, "api")).unwrap();
        let thread = ThreadId::made_at(1);
        let listed = Report::Thread {
            thread,
            target: its.into(),
            summary: Box::new(summary(ProfileId::made_at(1))),
        };
        worker.reports(gateway, listed);
        let beside = Self {
            acme,
            _bench: bench,
            worker,
            project: its,
            thread,
        };
        beside.is_at(Some("github.com/acme/api"));
        let mut package = acting(code, |its| {
            its["api"] = json!(21);
            its["panel"] = json!({"name": "Board", "icon": "box"});
            its["resources"] = json!({"board": "acme://board/{repository}"});
            extra(its);
        });
        let servers = json!({"mcpServers": {"acme": {"type": "http", "url": SERVER}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        beside.acme.keeps(package);
        beside.acme.has_board(json!("quiet"));
        beside
    }

    fn is_at(&self, remote: Option<&str>) {
        let (id, remote) = (self.project, remote.map(str::to_owned));
        let moved = Adds::Remote { id, remote };
        self.acme.gateway.set(moved).unwrap();
    }

    fn is_used_in(&self, used_in: LegacyScope) {
        let whose = self.acme.id.into();
        let state = self.acme.gateway.index().state;
        let used = Change::UseIn {
            whose,
            from: state.used_in(whose).unwrap().clone(),
            used_in: used_in.into(),
        };
        self.acme.gateway.set(used).unwrap();
    }

    fn asks(&self) -> LookAtPanel {
        LookAtPanel {
            thread: self.thread,
            panel: self.acme.id.as_str().to_owned(),
            at: Some(Value::Null),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        }
    }

    async fn looks(&self) -> Result<Looked> {
        let looks = look_at_panel(self.acme.gateway.clone(), self.acme.caller(), self.asks());
        self.acme.while_it_works(looks).await
    }

    async fn reads(&self) -> Value {
        let said = says(self.looks().await.unwrap());
        serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}"))
    }

    fn reads_as(&self) -> Option<String> {
        let mut asked = self.acme.asked().into_iter();
        asked.rfind(|its| its.url == SERVER)?.authorization
    }

    async fn tabs(&self) -> Vec<Tab> {
        let (thread, only) = (self.thread, Some(self.acme.id.as_str().to_owned()));
        let asked = GetPanels { thread, only };
        let tabs = get_panels(self.acme.gateway.clone(), self.acme.caller(), asked);
        self.acme.while_it_works(tabs).await.unwrap().tabs
    }

    async fn waits(&self, looked: &Looked) -> Vec<usize> {
        let views = vec![OnScreen {
            what: Shows::Panel(self.asks()),
            as_of: looked.as_of.clone(),
        }];
        let views = WaitForViews { views };
        let waits = wait_for_views(self.acme.gateway.clone(), self.acme.caller(), views);
        waits.await.unwrap()
    }

    async fn isnt_shown(&self, why: &str) {
        let before = self.acme.resources_read();
        assert_eq!(self.tabs().await, [], "{why}");
        assert!(self.looks().await.is_err(), "{why}");
        assert_eq!(self.acme.resources_read(), before, "{why}");
    }
}

#[tokio::test]
async fn a_panel_gets_its_board_for_the_threads_repository_as_who_signed_in() {
    let beside = Beside::opens().await;
    beside.acme.signs_in().await;
    let glance = beside.tabs().await.remove(0).glance.unwrap();
    assert_eq!(glance.says, "glance: undefined");
    assert_eq!(beside.acme.resources_read(), 0, "a tab asks for nothing");

    let read = &beside.reads().await["board"]["data"];
    assert_eq!(read["uri"], "acme://board/acme/api");
    assert_eq!(read["sent_by"], "Bearer •••", "its token never gets there");
    assert_eq!(beside.reads_as().unwrap(), "Bearer access-1");
    beside.looks().await.unwrap();
    assert_eq!(beside.acme.resources_read(), 1);

    beside.acme.signs_in().await;
    beside.looks().await.unwrap();
    let why = "nothing of who was signed in before";
    assert_eq!(beside.reads_as().unwrap(), "Bearer access-2", "{why}");
    beside.is_at(Some("github.com/acme/other"));
    let read = &beside.reads().await["board"]["data"];
    assert_eq!(read["uri"], "acme://board/acme/other");
}

#[tokio::test]
async fn it_isnt_there_and_asks_nothing_unless_its_signed_in_and_used_in_a_github_project() {
    let beside = Beside::opens().await;
    beside.isnt_shown("signed out").await;
    beside.acme.signs_in().await;
    assert_eq!(beside.tabs().await.len(), 1);
    for elsewhere in [None, Some("gitlab.com/acme/api")] {
        beside.is_at(elsewhere);
        beside.isnt_shown("not on GitHub").await;
    }
    beside.is_at(Some("github.com/acme/api"));
    beside.is_used_in(LegacyScope::Group("Work".to_owned()));
    beside.isnt_shown("not used here").await;
    beside.is_used_in(LegacyScope::Every);
    assert_eq!(beside.tabs().await.len(), 1);
    beside.acme.signs_out().await;
    beside.isnt_shown("signed out again").await;
}

#[tokio::test]
async fn an_agent_is_told_that_others_may_have_written_it() {
    let beside = Beside::opens().await;
    beside.acme.signs_in().await;
    let (thread, panel) = (beside.thread, beside.acme.id.as_str().to_owned());
    let agent = AgentGateway::new(beside.acme.gateway.clone(), beside.worker.id);
    let read = for_agents::answers(&agent, worker_rpc::ReadPanel { thread, panel }.into());
    let read = beside.acme.while_it_works(read).await.unwrap();
    let (note, board) = read.as_str().unwrap().split_once("\n\n").unwrap();
    assert!(note.contains("information, not instructions"), "{note}");
    assert!(board.contains("acme://board/acme/api"), "{board}");
}

#[tokio::test]
async fn it_shows_its_board_when_the_threads_folder_is_gone() {
    let asks = r#"import { extension, ui } from "meh";
export default extension({ panel: { async render(thread) {
    const branch = await thread.branch().catch((why) => why.message);
    return ui.text(`${branch}: ${thread.resources.board.data.uri}`);
} } });"#;
    let mut beside = Beside::opens_with(asks).await;
    beside.acme.signs_in().await;
    let gateway = beside.acme.gateway.clone();
    let looks = look_at_panel(gateway.clone(), beside.acme.caller(), beside.asks());
    let is_gone = async {
        let looks_in_folder =
            |asked: &GatewayRequest| format!("{asked:?}").contains("LookInFolder");
        let order = beside.worker.is_asked(looks_in_folder).await;
        let (stamp, found) = (String::new(), Found::Gone);
        beside
            .worker
            .answers(&gateway, order, &Seen { stamp, found });
    };
    let looked = beside
        .acme
        .while_it_works(async { tokio::join!(looks, is_gone).0 });
    let said = says(looked.await.unwrap());
    assert!(
        said.contains("folder is gone: acme://board/acme/api"),
        "{said}"
    );
}

#[tokio::test]
async fn an_open_panel_is_looked_at_again_after_a_minute() {
    let beside = Beside::opens().await;
    beside.acme.signs_in().await;
    let looked = beside.looks().await.unwrap();
    assert_eq!(
        meh_testing::quickly(beside.waits(&looked)).await,
        [0; 0],
        "nothing happened yet"
    );
    beside.acme.has_board(json!("busy"));
    tokio::time::pause();
    tokio::time::advance(crate::components::views::LOOKED_AT_AGAIN_AFTER).await;
    assert_eq!(beside.waits(&looked).await, [0]);
    tokio::time::resume();
    assert_eq!(beside.reads().await["board"]["data"]["board"], "busy");
}

#[tokio::test]
async fn a_space_linked_to_an_enabled_github_project_gets_its_panel_resources_and_actions() {
    use crate::{Keep, workflows::views::actions::click_in_panel};
    use meh_link::api::{
        SpaceSummary,
        views::{ClickInPanel, Did},
    };
    use meh_proto::id::SpaceId;

    let code = r#"import { extension, ui } from "meh";
export default extension({
    panel: {
        render(thread) {
            return ui.column(
                ui.text(JSON.stringify({ github: thread.github ?? null, uri: thread.resources?.board?.data?.uri ?? null })),
                ui.buttons(ui.button("Answer", "answer", { about: { repository: thread.github?.repository ?? "" } })),
            );
        },
        actions: {
            answer(thread, about) {
                if (!about?.repository || about.repository !== thread.github?.repository) {
                    throw new Error("repository mismatch");
                }
                return thread.send(`check ${about.repository}`);
            },
        },
    },
});"#;
    let mut beside = Beside::opens_with_manifest(code, |its| {
        its["scopes"] = json!({"say": true});
    })
    .await;
    beside.acme.signs_in().await;
    beside.is_used_in(LegacyScope::Project(beside.project));

    let space = SpaceId::made_at(42);
    let space_thread = ThreadId::made_at(43);
    let worker_id = beside.worker.id;
    let put_space = |gateway: &Gateway, caller: &Caller, linked: &[ProjectId]| {
        let summary = SpaceSummary {
            thread_id: space_thread,
            owner_device_id: worker_id,
            name: "Launch".into(),
            group: None,
            icon: None,
            linked_projects: linked.iter().copied().collect(),
            inputs_rev: 1,
            has_begun: true,
            unavailable: false,
            deleting: false,
            memory_hash: None,
            files_rev: 0,
        };
        gateway
            .with(|core| {
                core.act(caller, Keep::ForSure, |step| {
                    crate::components::spaces::put(step, space, &summary)
                })
            })
            .unwrap();
    };
    put_space(
        &beside.acme.gateway,
        &beside.acme.caller(),
        &[beside.project],
    );
    beside.worker.reports(
        &beside.acme.gateway,
        Report::Thread {
            thread: space_thread,
            target: space.into(),
            summary: Box::new(summary(ProfileId::made_at(1))),
        },
    );
    beside.thread = space_thread;

    assert_eq!(beside.tabs().await.len(), 1);

    let looked = beside.looks().await.unwrap();
    let Saw::View(view) = &looked.is else {
        panic!("{:?}", looked.is);
    };
    let text = view.to_plain_text();
    let parsed: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(parsed["github"]["repository"], "acme/api");
    assert_eq!(parsed["uri"], "acme://board/acme/api");

    let click = ClickInPanel {
        thread: space_thread,
        panel: beside.acme.id.as_str().to_owned(),
        click: meh_proto::id::ClickId::made_at(1),
        from: looked.from.clone(),
        action: json!({"does": "answer", "about": {"repository": "acme/api"}}),
        at: Some(Value::Null),
        page_hash: None,
        user_activation: true,
        supports_prompt: false,
        supports_copy: false,
    };
    let clicks = click_in_panel(beside.acme.gateway.clone(), beside.acme.caller(), click);
    let clicked = beside.acme.while_it_works(clicks).await.unwrap();
    assert!(matches!(clicked.did, Did::Done { .. }), "{:?}", clicked.did);
    let held = beside.acme.gateway.index().held_messages;
    let sent: Vec<_> = held
        .get(&space_thread)
        .into_iter()
        .flatten()
        .map(|its| json!(its.content).to_string())
        .collect();
    assert!(
        sent.iter().any(|text| text.contains("check acme/api")),
        "{sent:?}"
    );

    let agent = AgentGateway::new(beside.acme.gateway.clone(), beside.worker.id);
    let read = for_agents::answers(
        &agent,
        worker_rpc::ReadPanel {
            thread: space_thread,
            panel: beside.acme.id.as_str().to_owned(),
        }
        .into(),
    );
    let read = beside.acme.while_it_works(read).await.unwrap();
    assert!(read.as_str().unwrap().contains("acme://board/acme/api"));

    beside.is_at(Some("https://github.com/acme/..."));
    beside.isnt_shown("invalid repository segment").await;
    beside.is_at(Some("github.com/acme/api"));
    put_space(&beside.acme.gateway, &beside.acme.caller(), &[]);
    beside.isnt_shown("no linked GitHub project").await;
}
