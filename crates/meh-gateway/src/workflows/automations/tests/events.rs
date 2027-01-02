use super::{
    super::{
        actions::CreateAutomationAction,
        dispatch::{run_now, tick_one},
        requests::update_automation,
        worker_api::{check_create, propose_create_for_agent, report_run_for_agent},
    },
    every_hour, run_of,
};
use crate::{
    Core, Gateway, Keep, While,
    base::{secrets::SecretId, work::Next},
    components::{automations, events as subscriptions},
    now_ms,
    shared::{
        access::Caller,
        permissions::{self, GuardedAction as _},
    },
    test_harness::{
        Adds, Bench, Worker,
        acme::{self, Acme},
        connector, hello, joins, project, summary,
    },
    workflows::{
        events,
        permissions::{approve_permission, get_permission},
    },
};
use meh_link::{
    api::{
        GatewayRequest, Scope, StartThread, WorkerInfo,
        automations::{
            AutomationApprovalEdit, AutomationDetail, AutomationReportInput,
            AutomationReportOutcome, AutomationRun, AutomationSchedule, CreateAutomationInput,
            MAX_EVENT_RUNS_PER_DAY, PausedReason, RunLifecycle, RunStatus, UpdateAutomation,
            UpdateAutomationPatch,
        },
        permissions::{ApprovePermission, GetPermission},
        settings::Change,
    },
    pairing::DeviceKind,
    rpc::RpcError,
    shared::{LegacyScope, McpServer, Profile, ProjectScope, limits::LimitChange},
};
use meh_proto::{
    content::Block,
    event::EventOutcome,
    id::{AutomationId, AutomationRunId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use meh_testing::{EventServer, PollFailure, until, webhook_event};
use serde_json::{Value, json};

const CREATED: &str = "ticket.created";
const MINUTE_MS: u64 = 60_000;

struct Desk {
    bench: Bench,
    gateway: Gateway,
    worker: Worker,
    server: EventServer,
    project: ProjectId,
    automation: AutomationId,
}

impl Desk {
    async fn new() -> Self {
        Self::on(Bench::new()).await
    }

    async fn on(bench: Bench) -> Self {
        let gateway = bench.gateway.clone();
        let worker = Worker::joins(&gateway, 10);
        let server = EventServer::start().await;
        let (on, api, profile) = (
            LimitChange::Automations(true),
            ProjectId::made_at(20),
            ProfileId::made_at(21),
        );
        let limit = Change::Advanced {
            limit: on,
            from: None,
        };
        gateway.set(limit).unwrap();
        gateway.set(project(api, "api")).unwrap();
        let added = Adds::Connector {
            id: connector(),
            name: "Tracker".into(),
            server: McpServer::Http {
                url: format!("http://0.0.0.0:{}/mcp", server.port),
                secrets: [("Authorization".to_owned(), "KEY".to_owned())].into(),
                sign_in: false,
            },
        };
        gateway.set(added).unwrap();
        let key = SecretId::Connector {
            connector: connector(),
            name: "KEY".to_owned(),
        };
        bench.is_given(&key, "one").unwrap();
        let its = Profile {
            name: "Claude".into(),
            harness: Harness::IN_MEH[0],
            account: Account::Subscription {
                email: None,
                plan: Some("pro".into()),
                organization: None,
            },
            group: None,
        };
        let added = bench.edits(|state| drop(state.profiles.insert(profile, its)));
        added.unwrap();
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.projects.has.insert(api);
        info.agents.profiles.insert(profile);
        info.threads.hears_once = true;
        info.threads.runs_unattended = true;
        worker.reports(&gateway, hello(info, []));
        Self {
            bench,
            gateway,
            worker,
            server,
            project: api,
            automation: AutomationId::made_at(now_ms()),
        }
    }

    async fn with_automation() -> Self {
        let desk = Self::new().await;
        desk.save(|step| automations::insert_automation(step, &desk.its_start()));
        desk.follow();
        desk.polls().await;
        desk
    }

    fn its_start(&self) -> AutomationDetail {
        let mut its = every_hour(self.automation, self.project.into(), self.project);
        its.next_run_ms = None;
        its.definition.schedule = AutomationSchedule::Event {
            whose: connector().into(),
            name: CREATED.into(),
            arguments: Value::Null,
        };
        its
    }

    fn save(&self, work: impl FnOnce(&mut crate::Step) -> crate::Result<()>) {
        let saved = self
            .gateway
            .with(|core| core.save(While::ItsTheGateway, Keep::ForSure, work));
        saved.unwrap();
    }

    fn changes(&self, change: impl FnOnce(&mut AutomationDetail)) {
        let mut its = self.its();
        change(&mut its);
        self.save(|step| automations::update_automation(step, &its));
        self.follow();
    }

    fn follow(&self) {
        self.gateway.with(events::follow_automations).unwrap();
    }

    fn its(&self) -> AutomationDetail {
        its(&self.gateway, self.automation)
    }

    fn book(&self) -> subscriptions::Book {
        self.gateway
            .with(|core| subscriptions::of(&core.view()).clone())
    }

    fn has_run_all_day(&self) {
        let detail = self.its();
        for _ in 0..MAX_EVENT_RUNS_PER_DAY {
            let run = AutomationRun {
                id: AutomationRunId::made_at(now_ms() - MINUTE_MS),
                ..run_of(&detail, ThreadId::made_at(now_ms()), RunLifecycle::Running)
            };
            self.save(|step| {
                automations::reserve_run(step, &run, &detail)?;
                let quiet = RunStatus::Quiet;
                automations::finish_run(step, run.id, quiet, None, None, now_ms(), &detail)?;
                Ok(())
            });
        }
    }

    fn person(&self) -> Caller {
        let app = joins(&self.gateway, 11, "laptop", DeviceKind::App);
        let scopes = [Scope::Admin, Scope::Manage, Scope::Operate, Scope::Read];
        self.gateway.lets_in(app, &scopes).unwrap()
    }

    async fn person_changes(&self, patch: UpdateAutomationPatch) {
        let asked = UpdateAutomation {
            automation: self.automation,
            patch,
        };
        let changed = update_automation(self.gateway.clone(), self.person(), asked);
        changed.await.unwrap();
        self.follow();
        self.polls().await;
    }

    fn input(&self, event: &str) -> CreateAutomationInput {
        let input = json!({
            "owner": {"project": self.project},
            "name": "Triage",
            "prompt": "Triage it",
            "schedule": {"kind": "event", "whose": connector(), "name": event},
        });
        serde_json::from_value(input).unwrap()
    }

    async fn polls(&self) {
        let ids: Vec<_> = self.book().subscriptions.into_keys().collect();
        self.save(|step| {
            subscriptions::edit(step, |book| {
                for its in book.subscriptions.values_mut() {
                    its.progress.next_ms = 0;
                }
            })
        });
        for id in ids {
            events::poll(self.gateway.clone(), id).await.unwrap();
        }
    }

    async fn happens(&self, data: Value) {
        self.server.fire(CREATED, data);
        self.polls().await;
    }

    fn waiting(&self) -> EventOutcome {
        waiting(&self.gateway, self.automation)
    }

    async fn ticks(&self) -> Next {
        tick_one(self.gateway.clone(), self.automation)
            .await
            .unwrap()
    }

    async fn starts(&mut self) -> (u64, StartThread) {
        let gateway = self.gateway.clone();
        tokio::spawn(tick_one(gateway, self.automation));
        self.next_start().await
    }

    async fn next_start(&mut self) -> (u64, StartThread) {
        loop {
            let order = self.worker.next_order().await;
            match order.what {
                GatewayRequest::Start(its) => return (order.id, *its.start),
                GatewayRequest::StartInSandbox(its) => return (order.id, *its.start.start),
                _ => (),
            }
        }
    }

    async fn runs(&self, ready: impl Fn(&AutomationDetail) -> bool) {
        meh_testing::until(async || self.its(), |its| ready(its)).await;
    }

    fn rows(&self) -> Vec<RunStatus> {
        let runs = self.gateway.with(|core| {
            let view = core.view();
            view.read(|db| automations::load_runs(db, self.automation, true, None, 200))
        });
        runs.unwrap().runs.iter().map(|its| its.status).collect()
    }
}

fn its(gateway: &Gateway, id: AutomationId) -> AutomationDetail {
    let its = gateway.with(|core| core.view().read(|db| automations::load_one(db, id)));
    its.unwrap().unwrap()
}

fn waiting(gateway: &Gateway, id: AutomationId) -> EventOutcome {
    let its = gateway.with(|core| core.view().read(|db| automations::waiting_events(db, id)));
    its.unwrap().map(|its| its.outcome).unwrap_or_default()
}

fn ids(outcome: &EventOutcome) -> Vec<&str> {
    outcome.events.iter().map(|its| its.id.as_str()).collect()
}

fn prompt(its: &StartThread) -> String {
    let words = its.content.iter().filter_map(|block| match block {
        Block::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    words.collect()
}

fn minutes_until(next: &Next) -> u64 {
    let Next::At(at_ms) = next else {
        panic!("it waits: {next:?}");
    };
    at_ms.saturating_sub(now_ms()).div_ceil(MINUTE_MS)
}

#[tokio::test]
async fn an_event_starts_a_run_and_the_next_waits_for_its_turn() {
    let mut desk = Desk::with_automation().await;
    assert!(
        matches!(desk.ticks().await, Next::Usual),
        "nothing happened"
    );
    desk.happens(json!({"title": "Printer on fire"})).await;
    let (order, start) = desk.starts().await;
    let said = prompt(&start);
    assert!(said.contains("Printer on fire") && said.contains("data from outside"));
    desk.worker.answers(&desk.gateway, order, &start.id);
    assert_eq!(desk.waiting(), EventOutcome::default());

    desk.happens(json!({"title": "Still on fire"})).await;
    desk.save(|step| automations::thread_is_gone(step, start.id));
    let its = desk.its();
    assert!(its.definition.enabled && its.next_run_ms.is_none());
    assert_eq!(ids(&desk.waiting()), ["e2"]);
    assert_eq!(minutes_until(&desk.ticks().await), 5);
}

#[tokio::test]
async fn a_restart_keeps_what_waits() {
    let desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    let again = desk.bench.opened_again();
    assert_eq!(ids(&waiting(&again, desk.automation)), ["e1"]);
    let its = again.with(|core| subscriptions::of(&core.view()).clone());
    assert_eq!(its, desk.book());
}

#[tokio::test]
async fn a_refused_run_gives_its_events_back() {
    let mut desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    let (order, _) = desk.starts().await;
    desk.worker
        .refuses(&desk.gateway, order, RpcError::from("no room"));
    desk.runs(|its| its.progress.last_status == Some(RunStatus::Failed))
        .await;
    assert_eq!(ids(&desk.waiting()), ["e1"]);
    assert_eq!(minutes_until(&desk.ticks().await), 5);
}

#[tokio::test]
async fn a_run_that_may_have_started_doesnt_give_its_events_to_another() {
    let desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    let detail = desk.its();
    let run = run_of(&detail, ThreadId::made_at(1), RunLifecycle::Reserved);
    desk.save(|step| {
        automations::reserve_run(step, &run, &detail)?;
        assert!(automations::claim_events(step, detail.id, run.id)?);
        let failed = RunStatus::Failed;
        automations::finish_run(step, run.id, failed, None, None, now_ms(), &detail)?;
        Ok(())
    });
    let waiting = desk.waiting();
    assert!(waiting.events.is_empty() && waiting.missed_since_ms.is_some());
    assert!(
        matches!(desk.ticks().await, Next::Usual),
        "it starts nothing"
    );
}

#[tokio::test]
async fn pausing_or_another_event_drops_what_waits() {
    let changes: [fn(&mut AutomationDetail); 3] = [
        |its| its.definition.enabled = false,
        |its| {
            its.definition.schedule = AutomationSchedule::Event {
                whose: connector().into(),
                name: CREATED.into(),
                arguments: json!({"project": "web"}),
            }
        },
        |its| {
            its.definition.schedule = AutomationSchedule::Interval {
                every_ms: 60 * MINUTE_MS,
            }
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let desk = Desk::with_automation().await;
        desk.happens(json!({})).await;
        desk.changes(change);
        assert_eq!(desk.waiting(), EventOutcome::default(), "{at}");
        let book = desk.book();
        let arguments: Vec<_> = book
            .subscriptions
            .values()
            .map(|its| &its.arguments)
            .collect();
        match at {
            1 => assert_eq!(arguments, [&json!({"project": "web"})]),
            _ => assert_eq!(book, subscriptions::Book::default()),
        }
    }
}

#[tokio::test]
async fn turning_automations_off_stops_listening() {
    let desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    let off = Change::Advanced {
        limit: LimitChange::Automations(false),
        from: None,
    };
    desk.gateway.set(off).unwrap();
    desk.follow();
    assert_eq!(desk.book(), subscriptions::Book::default());
    assert_eq!(desk.waiting(), EventOutcome::default());
}

#[tokio::test]
async fn too_many_runs_in_a_day_pause_it_until_a_person_resumes_it() {
    for paused_by_its_run in [false, true] {
        let mut desk = Desk::with_automation().await;
        desk.has_run_all_day();
        if paused_by_its_run {
            desk.changes(|its| {
                its.definition.enabled = false;
                its.definition.paused_reason = Some(PausedReason::Agent);
            });
        } else {
            desk.happens(json!({})).await;
            desk.ticks().await;
            let why = desk.its().definition.paused_reason;
            assert_eq!(why, Some(PausedReason::TooManyRuns));
        }
        assert_eq!(desk.waiting(), EventOutcome::default());
        let resumes = UpdateAutomationPatch {
            enabled: Some(true),
            ..UpdateAutomationPatch::default()
        };
        desk.person_changes(resumes).await;
        desk.happens(json!({"title": "Printer"})).await;
        let (_, start) = desk.starts().await;
        assert!(prompt(&start).contains("Printer"), "it counts anew");
    }
}

#[tokio::test]
async fn runs_on_a_schedule_dont_count_once_an_event_starts_it() {
    let mut desk = Desk::new().await;
    let on_event = desk.its_start();
    let mut hourly = on_event.clone();
    hourly.definition.schedule = AutomationSchedule::Interval {
        every_ms: 60 * MINUTE_MS,
    };
    desk.save(|step| automations::insert_automation(step, &hourly));
    desk.has_run_all_day();
    let patch = UpdateAutomationPatch {
        schedule: Some(on_event.definition.schedule),
        ..UpdateAutomationPatch::default()
    };
    desk.changes(|its| its.definition.enabled = false);
    desk.person_changes(patch).await;
    desk.changes(|its| its.definition.enabled = true);
    desk.polls().await;
    desk.happens(json!({"title": "Printer"})).await;
    let (_, start) = desk.starts().await;
    assert!(prompt(&start).contains("Printer"));
}

#[tokio::test]
async fn a_refused_run_gives_nothing_back_to_an_automation_that_changed() {
    let changes: [fn(&mut AutomationDetail); 2] = [
        |its| its.definition.enabled = false,
        |its| {
            its.definition.schedule = AutomationSchedule::Event {
                whose: connector().into(),
                name: CREATED.into(),
                arguments: json!({"project": "web"}),
            }
        },
    ];
    for change in changes {
        let mut desk = Desk::with_automation().await;
        desk.happens(json!({})).await;
        let (order, _) = desk.starts().await;
        desk.changes(change);
        desk.worker
            .refuses(&desk.gateway, order, RpcError::from("no room"));
        desk.runs(|its| its.progress.last_status == Some(RunStatus::Failed))
            .await;
        assert_eq!(desk.waiting(), EventOutcome::default());
    }
}

#[tokio::test]
async fn a_run_that_never_started_isnt_sent_again_once_its_automation_changed() {
    let desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    let detail = desk.its();
    let run = AutomationRun {
        id: AutomationRunId::made_at(now_ms() - 2 * MINUTE_MS),
        worker_device_id: Some(desk.worker.id),
        ..run_of(&detail, ThreadId::made_at(1), RunLifecycle::Reserved)
    };
    desk.save(|step| {
        automations::reserve_run(step, &run, &detail)?;
        assert!(automations::claim_events(step, detail.id, run.id)?);
        Ok(())
    });
    desk.changes(|its| its.definition.enabled = false);
    desk.ticks().await;
    assert_eq!(desk.rows(), [RunStatus::SkippedOffline]);
    assert_eq!(desk.its().progress.consecutive_failures, 0);
    assert_eq!(desk.waiting(), EventOutcome::default());
}

#[tokio::test]
async fn trouble_with_the_event_before_doesnt_pause_the_one_it_has_now() {
    let desk = Desk::with_automation().await;
    let mut its = desk.its();
    its.definition.schedule = AutomationSchedule::Event {
        whose: connector().into(),
        name: CREATED.into(),
        arguments: json!({"project": "web"}),
    };
    desk.save(|step| automations::update_automation(step, &its));
    desk.server.set(|its| {
        its.events.clear();
        its.fails_polls = Some(meh_testing::PollFailure::rpc(-32023));
    });
    desk.polls().await;
    assert!(desk.its().definition.enabled);
}

#[tokio::test]
async fn one_that_ran_cant_wait_for_a_time_that_wont_come() {
    let desk = Desk::with_automation().await;
    let ran_ms = now_ms();
    desk.changes(|its| its.progress.last_started_at_ms = Some(ran_ms));
    let once = |at_ms| UpdateAutomation {
        automation: desk.automation,
        patch: UpdateAutomationPatch {
            schedule: Some(AutomationSchedule::Once { at_ms }),
            ..UpdateAutomationPatch::default()
        },
    };
    let person = desk.person();
    let asks = |at_ms| update_automation(desk.gateway.clone(), person.clone(), once(at_ms));
    let why = asks(ran_ms - MINUTE_MS).await.unwrap_err();
    assert!(why.to_string().contains("no future run"));
    let at_ms = ran_ms + 60 * MINUTE_MS;
    assert_eq!(asks(at_ms).await.unwrap().next_run_ms, Some(at_ms));
}

#[tokio::test]
async fn an_event_chosen_while_approving_is_checked_too() {
    let desk = Desk::new().await;
    let thread = ThreadId::made_at(30);
    let info = desk.gateway.index().workers[&desk.worker.id].clone();
    let its = summary(ProfileId::made_at(21));
    let listed = (desk.project, its);
    desk.worker
        .reports(&desk.gateway, hello(info, [(thread, listed)]));
    let asks = |core: &mut Core| {
        propose_create_for_agent(core, thread, "call".into(), desk.input(CREATED))
    };
    let permission = desk.gateway.with(asks).unwrap().permission.unwrap();
    let person = desk.person();
    let asked = GetPermission { permission };
    let question = get_permission(desk.gateway.clone(), person.clone(), asked);
    let question = question.await.unwrap();
    assert!(!question.question.text.contains("null"));
    let edit = AutomationApprovalEdit {
        schedule: Some(desk.input("ticket.burned").schedule),
        ..AutomationApprovalEdit::default()
    };
    let approves = ApprovePermission {
        permission,
        hash: question.hash,
        format: question.format,
        leaves_out: Default::default(),
        automation: Some(Box::new(edit)),
    };
    approve_permission(desk.gateway.clone(), person, approves)
        .await
        .unwrap();
    let approved = desk
        .gateway
        .with(|core| permissions::approved::<CreateAutomationAction>(&core.view(), permission));
    let look = permissions::Look::new(desk.gateway.clone());
    let why = CreateAutomationAction::prepare(&look, &approved.unwrap().unwrap()).await;
    assert!(why.unwrap_err().to_string().contains("no event called"));
}

#[tokio::test]
async fn it_pauses_with_the_reason_when_its_event_cant_come_any_more() {
    let desk = Desk::with_automation().await;
    let change = Change::UseIn {
        whose: connector().into(),
        from: ProjectScope::default(),
        used_in: LegacyScope::Group("Work".to_owned()).into(),
    };
    desk.gateway.set(change).unwrap();
    desk.polls().await;
    let its = desk.its().definition;
    assert_eq!(its.paused_reason, Some(PausedReason::Drift));
    assert!(its.paused_error.unwrap().contains("isn't used where"));

    let desk = Desk::with_automation().await;
    desk.server.set(|its| its.events.clear());
    desk.server
        .set(|its| its.fails_polls = Some(meh_testing::PollFailure::rpc(-32023)));
    desk.polls().await;
    let why = desk.its().definition.paused_error.unwrap();
    assert_eq!(why, "The connector doesn't offer that event any more.");
    assert_eq!(desk.rows(), [RunStatus::SkippedDrift], "people see it");
    assert_eq!(desk.book(), subscriptions::Book::default());
}

#[tokio::test]
async fn it_waits_without_a_trace_while_no_device_can_run_it() {
    let desk = Desk::with_automation().await;
    desk.happens(json!({})).await;
    desk.gateway.unlink(desk.worker.id, desk.worker.link);
    for _ in 0..2 {
        assert_eq!(minutes_until(&desk.ticks().await), 1);
    }
    assert_eq!(desk.rows(), []);
    assert_eq!(ids(&desk.waiting()), ["e1"]);
}

#[tokio::test]
async fn running_it_by_hand_takes_what_waits() {
    let mut desk = Desk::with_automation().await;
    desk.happens(json!({"title": "Printer"})).await;
    let gateway = desk.gateway.clone();
    tokio::spawn(run_now_of(gateway, desk.automation));
    let (_, start) = desk.next_start().await;
    assert!(prompt(&start).contains("Printer"));
    assert_eq!(desk.waiting(), EventOutcome::default());
}

async fn run_now_of(gateway: Gateway, id: AutomationId) {
    let _ = run_now(&gateway, id).await;
}

#[tokio::test]
async fn only_an_event_that_can_come_is_accepted() {
    let desk = Desk::new().await;
    let asked = |name: &str| desk.input(name);
    check_create(&desk.gateway, &asked(CREATED)).await.unwrap();
    let why = check_create(&desk.gateway, &asked("ticket.burned")).await;
    assert!(why.unwrap_err().to_string().contains("no event called"));
    let invalid = meh_testing::PollFailure::rpc(-32602);
    desk.server.set(|its| its.fails_polls = Some(invalid));
    check_create(&desk.gateway, &asked(CREATED))
        .await
        .unwrap_err();
}

#[tokio::test]
async fn a_run_cant_plan_the_next_one() {
    let desk = Desk::with_automation().await;
    let (detail, thread) = (desk.its(), ThreadId::made_at(1));
    let run = run_of(&detail, thread, RunLifecycle::Running);
    desk.save(|step| automations::reserve_run(step, &run, &detail).map(drop));
    let report = AutomationReportInput {
        outcome: AutomationReportOutcome::Quiet,
        summary: None,
        state_json: None,
        next_run_in_ms: Some(MINUTE_MS),
        pause: false,
        complete: false,
    };
    let why = desk
        .gateway
        .with(|core| report_run_for_agent(core, thread, detail.id, run.id, report));
    assert!(why.unwrap_err().to_string().contains("next_run_in_ms"));
}

#[tokio::test]
async fn an_app_lists_the_events_that_can_start_it() {
    let desk = Desk::new().await;
    let listed = events::list_in(&desk.gateway, desk.project.into()).await;
    assert!(listed.iter().any(|its| its.name == CREATED));
    assert!(listed.iter().all(|its| its.whose == connector().into()));
}

async fn paused_when_a_webhook_is_refused(code: i64) -> String {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(acme::webhook_relay());
    acme.signs_in().await;
    let desk = Desk::on(bench).await;
    desk.server.set(|its| {
        its.events = vec![webhook_event(CREATED)];
        its.relay = Some(acme.relay());
        its.fails_subscribes = Some(PollFailure::rpc(code));
    });
    let works = tokio::spawn(desk.gateway.clone().works());
    desk.save(|step| automations::insert_automation(step, &desk.its_start()));
    desk.follow();
    let paused = async || {
        events::poll_now(&desk.gateway);
        desk.its().definition.paused_error
    };
    let why = until(paused, Option::is_some).await.unwrap();
    works.abort();
    why
}

#[tokio::test]
async fn a_webhook_that_was_never_accepted_pauses_its_automation_and_says_why() {
    let why = paused_when_a_webhook_is_refused(-32602).await;
    assert_eq!(
        why,
        "The connector doesn't accept these arguments for the event."
    );
    for code in [-32026, -32027] {
        let why = paused_when_a_webhook_is_refused(code).await;
        assert_eq!(
            why,
            "The connector didn't accept the event subscription: it returned an error (400)."
        );
    }
}
