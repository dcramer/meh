use super::*;
use meh_client::link::stub_gateway::Says;
use meh_link::{api::Index, client::ClientError, pairing::DeviceKind};

const SPACE_AUTOMATIONS: &str = "space/automations";

struct PhoneAutomations {
    bench: Bench,
    done: UnboundedReceiver<Done>,
    mock: Mock,
    index: Index,
    heard: Vec<Value>,
}

fn phone_automations() -> PhoneAutomations {
    let mut bench = bench();
    let mock = Mock::for_device(Scenario::Automations, Pacing::Instant, DeviceKind::Phone);
    let link = mock.link(bench.actor.runtime.clone());
    let index = bench
        .actor
        .runtime
        .block_on(link.index())
        .expect("an index");
    bench.actor.news = Some(link.follow());
    bench.actor.board.connects(link);
    let (done, finished) = unbounded_channel();
    bench.actor.done = done;
    let mut its = PhoneAutomations {
        bench,
        done: finished,
        mock,
        index: index.clone(),
        heard: vec![],
    };
    while !its.bench.actor.board.is_online() {
        its.pump_once();
    }
    its.bench.is_ready();
    its.ask(json!({"ask": "in_front"}));
    its
}

impl PhoneAutomations {
    fn told(&mut self, index: Index) {
        let index = Box::new(index);
        self.bench.actor.told(Told::News(News::All { index }));
        self.draws();
    }

    fn draws(&mut self) {
        self.bench.actor.settle();
        self.bench.actor.flush();
        self.heard.extend(self.bench.heard());
    }

    fn ask(&mut self, ask: Value) {
        self.bench.ask(ask);
        self.draws();
    }

    #[track_caller]
    fn pump_once(&mut self) {
        let actor = &mut self.bench.actor;
        let (happened, done) = (&mut self.bench.happened, &mut self.done);
        let (news, came, large) = (
            actor.news.as_mut(),
            &mut self.bench.came,
            comes(actor.large.as_mut()),
        );
        let next = async {
            tokio::select! {
                Some(it) = happened.recv() => (Some(it), None, None, None, None),
                Some(it) = done.recv() => (None, Some(it), None, None, None),
                Some(it) = super::super::next(news) => (None, None, Some(it), None, None),
                Some(it) = came.recv() => (None, None, None, Some(it), None),
                it = large => (None, None, None, None, Some(it)),
            }
        };
        let heard = &self.heard;
        let (happened, done, told, came, large) =
            self.bench
                ._runtime
                .block_on(meh_testing::soon_or_say(next, || {
                    heard.iter().map(|v| v["heard"].clone()).collect::<Vec<_>>()
                }));
        let actor = &mut self.bench.actor;
        happened.into_iter().for_each(|it| actor.happened(it));
        done.into_iter().for_each(|it| actor.finished(it));
        told.into_iter().for_each(|it| actor.told(it));
        came.into_iter()
            .for_each(|it| actor.page.came(it, &actor.board));
        large
            .into_iter()
            .for_each(|it| actor.came_for_the_panel(it));
        self.draws();
    }

    #[track_caller]
    fn until(&mut self, is_it: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let Some(at) = self.heard.iter().position(&is_it) {
                return self.heard.drain(..=at).next_back().expect("it's there");
            }
            self.pump_once();
        }
    }

    fn view(&mut self) -> Value {
        self.bench.actor.dirty = true;
        self.draws();
        self.heard
            .iter()
            .rev()
            .find(|said| said["heard"] == "view")
            .expect("a view")
            .clone()
    }

    fn space(&self, name: &str) -> ThreadId {
        self.index
            .spaces
            .values()
            .find(|its| its.name == name)
            .expect("a space")
            .thread_id
    }

    fn all_subthreads(&mut self, name: &str) -> Vec<Value> {
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "list", "thread": thread, "subthreads": true}));
        let said =
            self.until(|said| said["heard"] == "subthreads" && said["thread"] == json!(thread));
        self.ask(json!({"ask": "list_away"}));
        said["groups"]
            .as_array()
            .expect("subthread groups")
            .iter()
            .flat_map(|group| group["rows"].as_array().expect("rows"))
            .cloned()
            .collect()
    }

    fn overview(&mut self, name: &str) -> Value {
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "list", "thread": thread}));
        let said =
            self.until(|said| said["heard"] == "overview" && said["thread"] == json!(thread));
        self.ask(json!({"ask": "list_away"}));
        said
    }

    fn looks(&mut self, name: &str, panel: &str) -> Value {
        let thread = self.space(name);
        self.heard.clear();
        self.ask(json!({"ask": "look", "thread": thread, "panel": panel, "at": ""}));
        self.until(|said| {
            said["heard"] == "look"
                && said["panel"] == panel
                && said["waits"] == false
                && !said["view"].is_null()
        })
    }

    fn found(&mut self, typed: &str) -> Vec<Value> {
        self.heard.clear();
        self.ask(json!({"ask": "jump", "typed": typed}));
        let said = self.until(|said| said["heard"] == "found");
        said["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .flat_map(|group| group["found"].as_array().expect("rows"))
            .cloned()
            .collect()
    }
}

fn panel_names(all: &Value) -> Vec<&str> {
    all.as_array()
        .expect("rows")
        .iter()
        .map(|it| it["name"].as_str().expect("a name"))
        .collect()
}

#[test]
fn space_overview_shows_read_only_automations_panel_and_hides_when_disabled() {
    let mut its = phone_automations();
    let overview = its.overview("Launch");
    let panels = overview["panels"].as_array().expect("panels");
    assert_eq!(
        &panel_names(&overview["panels"])[..2],
        ["Files", "Automations"]
    );
    assert_eq!(
        panel_names(&overview["space"]["documents"]),
        ["Brief", "Memory"]
    );
    let auto_panel = panels
        .iter()
        .find(|p| p["panel"] == SPACE_AUTOMATIONS)
        .expect("Automations panel row");
    assert_eq!(auto_panel["icon"], "clock");
    assert_eq!(auto_panel["failed"], true);
    assert_eq!(auto_panel["about"], "1 needs attention");

    let looked = its.looks("Launch", SPACE_AUTOMATIONS);
    assert_eq!(looked["title"], "Automations");
    assert_eq!(looked["view"]["view"], "column");
    let children = looked["view"]["children"].as_array().expect("children");
    assert_eq!(children[0]["view"], "rows");
    let rows = children[0]["rows"].as_array().expect("automation rows");
    assert!(rows.len() >= 2, "expected Launch automations, got {rows:?}");
    assert!(
        rows.iter()
            .any(|row| row["title"] == "Sentry & PR health check"
                && row["tone"] == "good"
                && row["detail"]
                    .as_str()
                    .is_some_and(|d| d.contains("Every hour"))
                && row["body"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("Next: "))),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row["tone"] == "bad"
            && row["body"].as_str().is_some_and(|s| s.contains("Paused"))),
        "expected drift/attention automation row, got {rows:?}"
    );
    assert_eq!(children[1]["view"], "quiet");
    assert_eq!(children[1]["text"], "Manage automations on your computer.");

    its.heard.clear();
    its.bench
        .actor
        .told(Told::Offline("The gateway is offline.".to_owned()));
    its.draws();
    let offline = its
        .heard
        .iter()
        .find(|said| said["heard"] == "look" && said["panel"] == SPACE_AUTOMATIONS)
        .expect("offline staleness note in Space Automations panel");
    let offline_parts = offline["view"]["children"].as_array().expect("parts");
    assert_eq!(offline_parts[0]["view"], "quiet");
    assert!(
        offline_parts[0]["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("As of ")),
        "offline automations view must show staleness note: {offline}"
    );
    its.told(its.index.clone());

    let empty = its.looks("Research", SPACE_AUTOMATIONS);
    assert_eq!(empty["view"]["view"], "nothing");
    assert_eq!(empty["view"]["title"], "No automations yet.");
    assert_eq!(
        empty["view"]["text"],
        "Manage automations on your computer."
    );

    its.looks("Launch", SPACE_AUTOMATIONS);
    its.heard.clear();
    let mut disabled = (*its.bench.actor.board.index).clone();
    disabled.state.advanced.automations = false;
    its.told(disabled);
    assert!(
        its.heard
            .iter()
            .any(|said| said["heard"] == "looks_are_old" && said["is_gone"] == true),
        "turning off automations must close an open Space Automations panel: {:?}",
        its.heard
    );
    let hidden_overview = its.overview("Launch");
    let hidden_panels = panel_names(&hidden_overview["panels"]);
    assert_eq!(&hidden_panels[..1], ["Files"]);
    assert!(
        !hidden_panels.contains(&"Automations"),
        "Automations panel must be hidden when disabled: {hidden_panels:?}"
    );
}

#[test]
fn space_finding_cards_work_on_mobile_and_hide_desktop_only_actions() {
    let mut its = phone_automations();
    let launch = its.space("Launch");
    its.heard.clear();
    its.ask(json!({"ask": "open", "thread": launch}));
    let perm_said = its.until(|said| {
        said["js"]
            .as_str()
            .is_some_and(|js| js.contains("\"tell\":\"permissions\""))
    });
    let perm_tell: Value = serde_json::from_str(
        perm_said["js"]
            .as_str()
            .unwrap()
            .strip_prefix("meh.hear(")
            .unwrap()
            .strip_suffix(')')
            .unwrap(),
    )
    .unwrap();
    let perm_rows = perm_tell["rows"].as_array().expect("permission rows");
    assert!(
        !perm_rows.is_empty(),
        "Scenario::Automations seeds a waiting Launch automation permission"
    );
    for perm in perm_rows {
        assert_eq!(
            perm["canReview"], false,
            "phone defaults to admin off for automation approvals"
        );
    }

    let findings_said = its.until(|said| {
        said["js"]
            .as_str()
            .is_some_and(|js| js.contains("\"tell\":\"automationFindings\""))
    });
    let last_findings: Value = serde_json::from_str(
        findings_said["js"]
            .as_str()
            .unwrap()
            .strip_prefix("meh.hear(")
            .unwrap()
            .strip_suffix(')')
            .unwrap(),
    )
    .unwrap();
    let rows = last_findings["rows"].as_array().expect("finding rows");
    assert!(
        !rows.is_empty(),
        "Launch must have findings: {last_findings}"
    );
    let reported = rows
        .iter()
        .find(|row| !row["threadId"].is_null())
        .expect("a finding with a run thread");
    assert_eq!(reported["canDismiss"], true);
    assert_eq!(
        reported["canManage"], false,
        "Pause/Edit must stay hidden on mobile"
    );

    let run_id = reported["id"].as_str().expect("run id").to_owned();
    let run_thread = reported["threadId"]
        .as_str()
        .expect("run thread")
        .to_owned();
    let auto_id = reported["automationId"]
        .as_str()
        .expect("auto id")
        .to_owned();

    its.heard.clear();
    says(
        &mut its.bench,
        launch,
        json!({"call": "discussAutomationFinding", "run": run_id}),
    );
    its.draws();
    let draft = its
        .heard
        .iter()
        .find(|said| said["heard"] == "replace_draft" && said["key"] == json!(launch))
        .expect("replace_draft for Discuss");
    assert_eq!(draft["focus"], true);
    assert!(
        draft["text"]
            .as_str()
            .is_some_and(|t| t.contains("From automation") && t.contains(&run_thread)),
        "{draft}"
    );

    its.heard.clear();
    says(
        &mut its.bench,
        launch,
        json!({"call": "openAutomationRun", "runThread": run_thread}),
    );
    its.draws();
    assert!(
        its.heard
            .iter()
            .any(|said| said["heard"] == "go" && said["thread"] == run_thread),
        "Open run must navigate to the run thread: {:?}",
        its.heard
    );

    its.heard.clear();
    says(
        &mut its.bench,
        launch,
        json!({"call": "pauseAutomation", "automation": auto_id}),
    );
    its.draws();
    assert!(
        its.heard.iter().any(|said| {
            said["heard"] == "toasts"
                && said["toasts"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|t| t["what"] == ON_YOUR_COMPUTER))
        }),
        "desktop-only pauseAutomation must toast ON_YOUR_COMPUTER on mobile"
    );

    its.heard.clear();
    says(
        &mut its.bench,
        launch,
        json!({"call": "dismissAutomationFinding", "run": run_id}),
    );
    its.until(|said| {
        said["heard"] == "view"
            && said["automation_findings"]
                .as_array()
                .is_some_and(|all| all.iter().all(|f| f["id"] != run_id))
    });
    assert!(
        !its.bench
            .actor
            .board
            .index
            .automation_findings
            .contains_key(&run_id.parse().unwrap())
    );
}

#[test]
fn mobile_inbox_lists_and_dismisses_automation_findings_and_respects_lock() {
    let mut its = phone_automations();
    let view = its.view();
    let findings = view["automation_findings"]
        .as_array()
        .expect("automation_findings in view");
    assert!(!findings.is_empty());
    let first = &findings[0];
    let run_id = first["id"].as_str().expect("run id").to_owned();
    assert_eq!(first["can_dismiss"], true);
    assert!(!first["owner_name"].as_str().unwrap_or_default().is_empty());
    assert!(!first["summary"].as_str().unwrap_or_default().is_empty());

    its.ask(json!({"ask": "choose_lock", "on": true}));
    its.ask(json!({"ask": "lock"}));
    its.heard.clear();
    its.ask(json!({"ask": "dismiss_automation_findings", "runs": [run_id]}));
    assert!(
        its.heard
            .iter()
            .any(|said| said["heard"] == "reply" && said["error"] == "meh is locked"),
        "DismissAutomationFindings must be refused while locked: {:?}",
        its.heard
    );
    its.ask(json!({"ask": "unlock"}));

    its.heard.clear();
    its.ask(json!({"ask": "dismiss_automation_findings", "runs": [run_id]}));
    its.until(|said| {
        said["heard"] == "view"
            && said["automation_findings"]
                .as_array()
                .is_some_and(|all| all.iter().all(|f| f["id"] != run_id))
    });
}

#[test]
fn unpromoted_runs_stay_hidden_on_mobile_until_replied_to() {
    let mut its = phone_automations();
    let (launch_space, launch) = its
        .index
        .spaces
        .iter()
        .find(|(_, s)| s.name == "Launch")
        .map(|(id, s)| (*id, s.thread_id))
        .expect("Launch space");
    let run_thread = its
        .index
        .automation_findings
        .values()
        .find_map(|f| {
            (f.owner == meh_proto::thread::ThreadTarget::Space(launch_space))
                .then_some(f.thread_id)
                .flatten()
        })
        .expect("seeded unpromoted Launch run thread");
    assert!(
        its.bench
            .actor
            .board
            .index
            .threads
            .get(&run_thread)
            .is_none_or(|l| l.automation.is_some_and(|a| !a.promoted))
    );

    let view = its.view();
    let sidebar_threads: Vec<String> = view["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .flat_map(|s| s["rows"].as_array().expect("rows"))
        .filter_map(|r| r["thread"].as_str().map(str::to_owned))
        .collect();
    assert!(
        !sidebar_threads.contains(&run_thread.to_string()),
        "unpromoted run must never appear in mobile sidebar"
    );
    assert!(
        !view["waiting"]
            .as_array()
            .expect("waiting")
            .iter()
            .any(|id| id == &json!(run_thread)),
        "unpromoted run must never appear in mobile waiting list"
    );

    let found = its.found("Sentry");
    assert!(
        found
            .iter()
            .all(|row| row["place"]["thread"] != json!(run_thread)),
        "unpromoted run must never appear in mobile search: {found:?}"
    );

    let launch_overview = its.overview("Launch");
    if let Some(subs) = launch_overview["subthreads"]["rows"].as_array() {
        assert!(
            subs.iter().all(|row| row["thread"] != json!(run_thread)),
            "unpromoted run must never appear in Space Overview subthreads"
        );
    }
    assert!(
        its.all_subthreads("Launch")
            .iter()
            .all(|row| row["thread"] != json!(run_thread)),
        "unpromoted run must never appear in Space all-subthreads list"
    );

    its.heard.clear();
    its.ask(json!({"ask": "open", "thread": run_thread}));
    its.until(|said| {
        said["heard"] == "waiting" && said["thread"] == json!(run_thread) && said["waiting"] == "no"
    });
    assert!(!its.view()["threads"][run_thread.to_string()].is_null());
    its.ask(json!({"ask": "in_back"}));
    assert_ne!(
        its.view()["last"]["thread"],
        json!(run_thread),
        "unpromoted run must not be restored as last open thread"
    );
    its.ask(json!({"ask": "in_front"}));

    its.heard.clear();
    its.bench.say(run_thread, "Let's dig into this panic");
    its.draws();
    if let Some(err) = its
        .heard
        .iter()
        .find(|said| said["heard"] == "reply" && !said["error"].is_null())
    {
        panic!("replying to unpromoted run failed: {err}");
    }
    its.until(|said| {
        said["heard"] == "view"
            && said["threads"][run_thread.to_string()]["parent"] == json!(launch)
    });
    assert!(
        its.bench
            .actor
            .board
            .index
            .threads
            .get(&run_thread)
            .is_some_and(|l| l.automation.is_some_and(|a| a.promoted)),
        "replying on mobile must promote the run"
    );
    let sub_rows = its.all_subthreads("Launch");
    assert!(
        sub_rows
            .iter()
            .any(|row| row["thread"] == json!(run_thread)),
        "promoted run must appear under Space subthreads: {sub_rows:?}"
    );
    let _ = its.mock;
}

#[test]
fn dismiss_automation_findings_handles_older_gateway_gracefully() {
    let mut bench = bench();
    let says = Says::with(|_, _| {
        Err(ClientError::OlderGateway {
            gateway: "studio".into(),
        })
    });
    let within = bench._runtime.enter();
    bench.actor.board.connects(says.link());
    drop(within);
    bench.heard();
    let run_id = meh_proto::id::AutomationRunId::made_at(1);
    bench.ask(json!({"ask": "dismiss_automation_findings", "runs": [run_id]}));
    bench.happens();
    let reply = bench._runtime.block_on(meh_testing::until(
        async || {
            bench
                .heard()
                .into_iter()
                .find(|said| said["heard"] == "reply" && said["id"] == 1)
        },
        Option::is_some,
    ));
    let reply = reply.expect("reply");
    assert!(
        reply["error"]
            .as_str()
            .is_some_and(|e| e.contains("newer mehd")),
        "older gateway 404 should produce a clean error reply, not panic: {reply}"
    );
}
