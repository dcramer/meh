use super::{
    super::{
        dispatch::{run_now, tick_one},
        worker_api::{check_create, report_run_for_agent},
    },
    every_hour, run_of,
};
use crate::{
    Gateway, Keep, While,
    base::{secrets::SecretId, work::Next},
    components::{automations, events as subscriptions},
    now_ms,
    test_harness::{Adds, Bench, Worker, connector, hello, project},
    workflows::events,
};
use meh_link::{
    api::{
        GatewayRequest, StartThread, WorkerInfo,
        automations::{
            AutomationDetail, AutomationReportInput, AutomationReportOutcome, AutomationSchedule,
            CreateAutomationInput, MAX_EVENT_RUNS_PER_DAY, PausedReason, RunLifecycle, RunStatus,
        },
        settings::Change,
    },
    rpc::RpcError,
    shared::{LegacyScope, McpServer, Profile, ProjectScope, limits::LimitChange},
};
use meh_proto::{
    content::Block,
    event::EventOutcome,
    id::{AutomationId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use meh_testing::EventServer;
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
        let bench = Bench::new();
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
    let mut desk = Desk::with_automation().await;
    let detail = desk.its();
    for _ in 0..MAX_EVENT_RUNS_PER_DAY {
        let run = run_of(&detail, ThreadId::made_at(now_ms()), RunLifecycle::Running);
        desk.save(|step| {
            automations::reserve_run(step, &run, &detail)?;
            let quiet = RunStatus::Quiet;
            automations::finish_run(step, run.id, quiet, None, None, now_ms(), &detail)?;
            Ok(())
        });
    }
    desk.happens(json!({})).await;
    desk.ticks().await;
    let its = desk.its();
    assert_eq!(
        its.definition.paused_reason,
        Some(PausedReason::TooManyRuns)
    );
    assert_eq!(desk.waiting(), EventOutcome::default());
    let paused_ms = its.progress.updated_at_ms;
    meh_testing::until(async || now_ms(), |now| *now > paused_ms).await;
    desk.changes(|its| {
        its.definition.enabled = true;
        its.definition.paused_reason = None;
    });
    desk.happens(json!({"title": "Printer"})).await;
    let (_, start) = desk.starts().await;
    assert!(prompt(&start).contains("Printer"), "it counts anew");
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
    let asked = |name: &str| {
        let definition = json!({
            "owner": {"project": desk.project},
            "name": "Triage",
            "prompt": "Triage it",
            "schedule": {
                "kind": "event", "whose": connector(), "name": name,
            },
        });
        serde_json::from_value::<CreateAutomationInput>(definition)
    };
    let asked = |name: &str| asked(name).unwrap();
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
