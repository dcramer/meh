use super::*;
use meh_link::{
    api::{
        automations::{
            AutomationSchedule, CreateAutomation, CreateAutomationInput, DismissAutomationFindings,
            GetAutomation, ListAutomationRuns, ReportMode, RunAutomation, RunStatus,
        },
        spaces::{CreateSpace, SendToSpace},
    },
    shared::limits::LimitChange,
};
use meh_proto::id::SpaceId;
use mehd::runner::HostCall as _;

#[tokio::test(flavor = "multi_thread")]
async fn headless_automation_run_hiding_space_access_report_and_reply_to_promote() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    tokio::spawn(remote.local_device.clone().bring_facts_to_threads());

    change(
        &remote.app,
        [Asks::Set(Change::Advanced {
            limit: LimitChange::Automations(true),
            from: None,
        })],
    )
    .await;

    let space = SpaceId::made_at(1);
    let made_space = remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Ops".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: [remote.project].into(),
            icon: None,
            brief: Some("Keep systems healthy".into()),
        })
        .await
        .unwrap();

    let space_thread = remote
        .app
        .ask(SendToSpace {
            space,
            id: MessageId::made_at(1),
            content: vec![Block::text("Hello Ops")],
            profile: Some(remote.profile),
            choice: Some(ModelChoice {
                model: "m".into(),
                effort: None,
            }),
            seen: None,
            reply_to: None,
        })
        .await
        .unwrap()
        .thread;
    meh_testing::until(
        async || remote.local_device.mcp_servers(space_thread),
        |servers| servers.iter().any(|s| s == meh_link::servers::AUTOMATIONS),
    )
    .await;

    let created = remote
        .app
        .ask(CreateAutomation {
            input: CreateAutomationInput {
                owner: ThreadTarget::Space(space),
                name: "Health Check".into(),
                prompt: "Check build health\nand wait for automation report.".into(),
                schedule: AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                min_interval_ms: Some(3_600_000),
                timezone: Some("UTC".into()),
                profile: Some(remote.profile),
                model: Some("m".into()),
                effort: None,
                on: Where::Computer { id: remote.worker },
                target_project: Some(remote.project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
                enabled: true,
            },
        })
        .await
        .unwrap();

    let detail = remote
        .app
        .ask(GetAutomation {
            automation: created.id,
        })
        .await
        .unwrap();
    assert_eq!(detail.definition.name, "Health Check");
    let idx = remote.app.ask(GetIndex::OURS).await.unwrap();
    assert!(idx.automations.contains_key(&created.id));
    let old_idx = remote
        .app
        .ask(GetIndex {
            knows_automations: false,
            ..GetIndex::OURS
        })
        .await
        .unwrap();
    assert!(old_idx.automations.is_empty());
    assert!(old_idx.automation_findings.is_empty());

    let run = remote
        .app
        .ask(RunAutomation {
            automation: created.id,
        })
        .await
        .unwrap();
    let run_thread = run.thread_id.expect("run must create a thread");

    meh_testing::until(
        async || remote.local_device.worker().local(run_thread).ok(),
        |local| local.as_ref().is_some_and(|l| l.automation.is_some()),
    )
    .await;
    assert_eq!(remote.local_device.space_for(run_thread), Some(space));
    let run_servers = remote.local_device.mcp_servers(run_thread);
    assert!(
        run_servers
            .iter()
            .any(|s| s == meh_link::servers::AUTOMATIONS)
    );
    assert!(run_servers.iter().any(|s| s == meh_link::servers::SPACES));

    let idx_running = remote.app.ask(GetIndex::OURS).await.unwrap();
    assert!(
        !idx_running.threads.contains_key(&run_thread),
        "unpromoted automation run must NEVER appear in ListedThreads / GetIndex.threads"
    );
    let fetched = remote
        .app
        .ask(GetThread {
            thread: run_thread,
            knows_spaces: true,
            knows_chats: true,
        })
        .await
        .unwrap();
    assert!(fetched.threads.contains_key(&run_thread));
    assert_eq!(fetched.threads[&run_thread].summary.parent, None);

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let coord_list = soon(tools.ask_server(
        space_thread,
        mehd::runner::CallContext::default(),
        meh_link::servers::AUTOMATIONS.into(),
        "tools/list".into(),
        json!({}),
    ))
    .await
    .unwrap();
    let coord_names: Vec<&str> = coord_list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(coord_names.contains(&"automation_list"), "{coord_names:?}");
    assert!(
        coord_names.contains(&"automation_create"),
        "{coord_names:?}"
    );
    assert!(
        coord_names.contains(&"automation_update"),
        "{coord_names:?}"
    );
    assert!(
        !coord_names.contains(&"automation_report"),
        "{coord_names:?}"
    );

    let run_list = soon(tools.ask_server(
        run_thread,
        mehd::runner::CallContext::default(),
        meh_link::servers::AUTOMATIONS.into(),
        "tools/list".into(),
        json!({}),
    ))
    .await
    .unwrap();
    let run_names: Vec<&str> = run_list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(run_names, vec!["automation_report"]);

    for (tool_name, args) in [
        ("thread_start", json!({"prompt": "spawn child"})),
        (
            "thread_send",
            json!({"thread": space_thread, "message": "hello"}),
        ),
        ("thread_adopt", json!({"thread": space_thread})),
        ("wait", json!({"seconds": 5, "why": "check"})),
        ("settings_change", json!({"change": "advanced", "with": {}})),
    ] {
        let err = soon(tools.run(run_thread, tool_name, args))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.to_lowercase().contains("unattended"),
            "{tool_name} must be refused while unattended, got: {err}"
        );
    }

    let report_mcp = soon(tools.ask_server(
        run_thread,
        mehd::runner::CallContext::default(),
        meh_link::servers::AUTOMATIONS.into(),
        "tools/call".into(),
        json!({
            "name": "automation_report",
            "arguments": {
                "outcome": "report",
                "summary": "Disk alert on worker",
                "state_json": {"alerts": 1}
            }
        }),
    ))
    .await
    .unwrap();
    assert_eq!(report_mcp["isError"], json!(false), "{report_mcp}");

    automation_turn_release().notify_waiters();

    meh_testing::until(
        async || {
            remote
                .app
                .ask(GetIndex::OURS)
                .await
                .unwrap()
                .automation_findings
        },
        |findings| findings.contains_key(&run.id),
    )
    .await;

    let runs_page = remote
        .app
        .ask(ListAutomationRuns {
            automation: created.id,
            include_quiet: true,
            before: None,
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(runs_page.runs.len(), 1);
    assert_eq!(runs_page.runs[0].status, RunStatus::Reported);

    remote
        .app
        .ask(DismissAutomationFindings {
            runs: vec![run.id],
            automation: None,
        })
        .await
        .unwrap();
    let idx_dismissed = remote.app.ask(GetIndex::OURS).await.unwrap();
    assert!(!idx_dismissed.automation_findings.contains_key(&run.id));

    remote
        .app
        .ask(SendMessage {
            thread: run_thread,
            id: MessageId::made_at(50),
            content: vec![Block::text("Investigate this further")],
            seen: None,
            reply_to: None,
        })
        .await
        .unwrap();
    meh_testing::until(
        async || remote.app.ask(GetIndex::OURS).await.unwrap().threads,
        |threads| {
            threads.get(&run_thread).is_some_and(|l| {
                !l.is_hidden_automation() && l.summary.parent == Some(made_space.thread_id)
            })
        },
    )
    .await;
    meh_testing::until(
        async || remote.local_device.worker().local(run_thread).unwrap(),
        |local| !local.unattended,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_automation_run_marks_automation_report_always_load() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    tokio::spawn(remote.local_device.clone().bring_facts_to_threads());

    change(
        &remote.app,
        [Asks::Set(Change::Advanced {
            limit: LimitChange::Automations(true),
            from: None,
        })],
    )
    .await;

    let claude_profile = ProfileId::made_at(88);
    remote
        .app
        .ask(AddProfile {
            id: claude_profile,
            group: None,
            from: ProfileSource::Key {
                device: remote.worker,
                harness: Harness::ClaudeCode,
                key: Hidden("sk-good-4f2a".into()),
            },
        })
        .await
        .unwrap();
    meh_testing::until(
        async || {
            let has_state = remote
                .local_device
                .state()
                .profiles
                .contains_key(&claude_profile);
            let index = remote.net.gateway.index();
            let signed_in = index
                .workers
                .get(&remote.worker)
                .is_some_and(|info| info.agents.profiles.contains(&claude_profile));
            has_state && signed_in
        },
        |ready| *ready,
    )
    .await;

    let space = SpaceId::made_at(88);
    remote
        .app
        .ask(CreateSpace {
            id: space,
            name: "Claude Ops".into(),
            owner_device_id: remote.worker,
            group: None,
            linked_projects: [remote.project].into(),
            icon: None,
            brief: Some("Keep systems healthy".into()),
        })
        .await
        .unwrap();

    let space_thread = remote
        .app
        .ask(SendToSpace {
            space,
            id: MessageId::made_at(88),
            content: vec![Block::text("Hello Claude Ops")],
            profile: Some(claude_profile),
            choice: Some(ModelChoice {
                model: "m".into(),
                effort: None,
            }),
            seen: None,
            reply_to: None,
        })
        .await
        .unwrap()
        .thread;
    meh_testing::until(
        async || remote.local_device.mcp_servers(space_thread),
        |servers| servers.iter().any(|s| s == meh_link::servers::AUTOMATIONS),
    )
    .await;

    let created = remote
        .app
        .ask(CreateAutomation {
            input: CreateAutomationInput {
                owner: ThreadTarget::Space(space),
                name: "Claude Health Check".into(),
                prompt: "Check build health".into(),
                schedule: AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                min_interval_ms: Some(3_600_000),
                timezone: Some("UTC".into()),
                profile: Some(claude_profile),
                model: Some("m".into()),
                effort: None,
                on: Where::Computer { id: remote.worker },
                target_project: Some(remote.project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
                enabled: true,
            },
        })
        .await
        .unwrap();

    let run = remote
        .app
        .ask(RunAutomation {
            automation: created.id,
        })
        .await
        .unwrap();
    let run_thread = run.thread_id.expect("run must create a thread");
    meh_testing::until(
        async || remote.local_device.worker().local(run_thread).ok(),
        |local| local.as_ref().is_some_and(|l| l.automation.is_some()),
    )
    .await;

    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let coord_list = soon(tools.ask_server(
        space_thread,
        mehd::runner::CallContext::default(),
        meh_link::servers::AUTOMATIONS.into(),
        "tools/list".into(),
        json!({}),
    ))
    .await
    .unwrap();
    for tool in coord_list["tools"].as_array().unwrap() {
        assert!(tool.get("_meta").is_none(), "{tool}");
    }

    let run_list = soon(tools.ask_server(
        run_thread,
        mehd::runner::CallContext::default(),
        meh_link::servers::AUTOMATIONS.into(),
        "tools/list".into(),
        json!({}),
    ))
    .await
    .unwrap();
    assert_eq!(run_list["tools"].as_array().unwrap().len(), 1);
    assert_eq!(run_list["tools"][0]["name"], "automation_report");
    assert_eq!(
        run_list["tools"][0]["_meta"],
        json!({"anthropic/alwaysLoad": true})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_of_a_connector_starts_an_automation() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    tokio::spawn(remote.local_device.clone().follow());
    let server = meh_testing::EventServer::start().await;
    let tracker = ConnectorId::made_at(1);
    let limit = LimitChange::Automations(true);
    let on = Asks::Set(Change::Advanced { limit, from: None });
    let connector = Asks::Connector {
        id: tracker,
        name: "Tracker".into(),
        server: McpServer::Http {
            url: format!("http://0.0.0.0:{}/mcp", server.port),
            secrets: [].into(),
            sign_in: false,
        },
    };
    change(&remote.app, [on, connector]).await;
    let input = json!({
        "owner": {"project": remote.project},
        "name": "Triage",
        "prompt": "Triage the ticket",
        "schedule": {"kind": "event", "whose": tracker, "name": "ticket.created"},
        "profile": remote.profile,
        "model": "m",
    });
    let input = serde_json::from_value(input).unwrap();
    let automation = remote.app.ask(CreateAutomation { input }).await.unwrap().id;
    let polls = async || server.polls().len();
    meh_testing::until(polls, |polls| *polls > 1).await;

    server.fire("ticket.created", json!({"title": "It broke"}));
    meh_gateway::poll_events_now(&remote.net.gateway);
    let runs = async || {
        let asked = ListAutomationRuns {
            automation,
            include_quiet: true,
            before: None,
            limit: None,
        };
        remote.app.ask(asked).await.unwrap().runs
    };
    let is_over = |runs: &Vec<meh_link::api::automations::AutomationRun>| {
        runs.iter().any(|run| run.finished_at_ms.is_some())
    };
    let runs = meh_testing::until(runs, is_over).await;
    assert_eq!(runs.len(), 1, "{runs:?}");
    let log = remote.local_device.worker();
    let log = log.after(runs[0].thread_id.unwrap(), 0, 1000).unwrap();
    let told = serde_json::to_string(&log).unwrap();
    assert!(told.contains("It broke") && told.contains("data from outside"));
    let asked = GetAutomation { automation };
    let its = remote.app.ask(asked).await.unwrap();
    assert!(its.definition.enabled && its.next_run_ms.is_none());
}
