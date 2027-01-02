use super::{
    Mock, World,
    fixtures::{self, MINUTE, ThreadLog},
    parse, reply,
};
use meh_automations::{
    envelope::{apply_approval_edit, apply_user_update, build_definition_from_create},
    schedule::compute_next_run_ms,
};
use meh_client::{
    automations::{HOUR_MS, MINUTE_MS},
    link::{Told, unavailable},
};
use meh_link::{
    api::{
        Endpoint, ErrorCode, Index, News,
        automations::{
            ActiveHours, ApprovedEnvelope, AutomationApprovalEdit, AutomationDefinition,
            AutomationDetail, AutomationFinding, AutomationProgress, AutomationQuestion,
            AutomationQuestionKind, AutomationRun, AutomationRunsPage, AutomationSchedule,
            AutomationSummary, CreateAutomation, CreatedBy, DeleteAutomation,
            DismissAutomationFindings, GetAutomation, ListAutomationEvents, ListAutomationRuns,
            ListedAutomation, PausedReason, ReportMode, RunAutomation, RunLifecycle, RunStatus,
            UpdateAutomation,
        },
        events::AvailableEvent,
    },
    client::ClientError,
    shared::{Connector, McpServer, ProjectScope, Where},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{
        AutomationId, AutomationRunId, ConnectorId, DeviceId, MessageId, PermissionId, ProfileId,
        ProjectId, SpaceId, ThreadId,
    },
    thread::ThreadTarget,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const HANDLED: [&str; 8] = [
    CreateAutomation::NAME,
    GetAutomation::NAME,
    UpdateAutomation::NAME,
    DeleteAutomation::NAME,
    RunAutomation::NAME,
    ListAutomationRuns::NAME,
    ListAutomationEvents::NAME,
    DismissAutomationFindings::NAME,
];

pub fn handles(name: &str) -> bool {
    HANDLED.contains(&name)
}

#[derive(Default)]
pub struct AutomationContents {
    pub details: BTreeMap<AutomationId, AutomationDetail>,
    pub runs: BTreeMap<AutomationId, Vec<AutomationRun>>,
}

pub fn summary_of(detail: &AutomationDetail) -> AutomationSummary {
    let d = &detail.definition;
    AutomationSummary {
        id: detail.id,
        owner: detail.owner,
        name: d.name.clone(),
        enabled: d.enabled,
        paused_reason: d.paused_reason,
        paused_error: d.paused_error.clone(),
        schedule: d.schedule.clone(),
        timezone: d.envelope.timezone.clone(),
        active_hours: d.active_hours.clone(),
        min_interval_ms: d.envelope.min_interval_ms,
        target_project: d.envelope.target_project,
        on: d.envelope.on.clone(),
        profile: d.envelope.profile,
        model: d.envelope.model.clone(),
        effort: d.envelope.effort.clone(),
        allow_pay_per_use: d.envelope.allow_pay_per_use,
        report_mode: d.envelope.report_mode,
        next_run_ms: detail.next_run_ms,
        definition_rev: detail.definition_rev,
        consecutive_failures: detail.progress.consecutive_failures,
        last_started_at_ms: detail.progress.last_started_at_ms,
        last_status: detail.progress.last_status,
        active_run: detail.active_run,
    }
}

fn events_of(index: &Index) -> Vec<AvailableEvent> {
    let connector = index
        .state
        .connectors
        .iter()
        .find(|(_, its)| its.name == "sentry");
    let described = [
        ("issue.created", "Issue created"),
        ("issue.regressed", "Issue regressed"),
    ];
    let listed = connector.into_iter().flat_map(|(&id, its)| {
        described.map(|(name, title)| AvailableEvent {
            whose: id.into(),
            connector: its.name.clone(),
            name: name.to_owned(),
            title: Some(title.to_owned()),
            description: None,
            input_schema: json!({"type": "object", "properties": {"project": {"type": "string"}}}),
        })
    });
    listed.collect()
}

pub struct Seeded {
    pub contents: AutomationContents,
    pub threads: Vec<(ThreadId, ThreadLog, ListedAutomation)>,
    pub permission: Option<(PermissionId, ThreadId, AutomationQuestion, String)>,
}

pub fn seed(
    index: &mut Index,
    worker: DeviceId,
    api_project: ProjectId,
    (profile, choice): (ProfileId, &ModelChoice),
    now: u64,
) -> Seeded {
    index.state.advanced.automations = true;

    let mut sentry_scope = ProjectScope::default();
    sentry_scope.chats = false;
    sentry_scope.projects = true;
    index.state.connectors.insert(
        ConnectorId::made_at(now.saturating_sub(900 * MINUTE)),
        Connector {
            name: "sentry".to_owned(),
            server: McpServer::Http {
                url: "https://sentry.io/mcp".to_owned(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in: sentry_scope,
        },
    );

    let launch_space: Option<(SpaceId, ThreadId)> = index
        .spaces
        .iter()
        .find(|(_, s)| s.name == "Launch")
        .map(|(id, s)| (*id, s.thread_id));
    let home_space: Option<(SpaceId, ThreadId)> = index
        .spaces
        .iter()
        .find(|(_, s)| s.name == "Home")
        .map(|(id, s)| (*id, s.thread_id));

    let launch_owner = launch_space
        .map(|(id, _)| ThreadTarget::Space(id))
        .unwrap_or(ThreadTarget::Project(api_project));
    let home_owner = home_space
        .map(|(id, _)| ThreadTarget::Space(id))
        .unwrap_or(ThreadTarget::Project(api_project));

    let mut contents = AutomationContents::default();
    let mut threads = vec![];

    let auto1_id = AutomationId::made_at(now.saturating_sub(480 * MINUTE));
    let run1_id = AutomationRunId::made_at(now.saturating_sub(25 * MINUTE));
    let run1_thread = ThreadId::made_at(now.saturating_sub(25 * MINUTE));
    let run1_q1 = AutomationRunId::made_at(now.saturating_sub(85 * MINUTE));
    let run1_q2 = AutomationRunId::made_at(now.saturating_sub(145 * MINUTE));

    let mut run1_log = fixtures::start_log(
        worker,
        api_project,
        "Sentry & PR health check",
        profile,
        choice.clone(),
        None,
        now.saturating_sub(25 * MINUTE),
    );
    run1_log.push(
        now.saturating_sub(25 * MINUTE),
        EventKind::UserMessage {
            id: MessageId::made_at(now.saturating_sub(25 * MINUTE)),
            content: vec![Block::text(
                "Check Sentry for new unresolved issues and open PRs for CI failures.",
            )],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        },
    );
    run1_log.push(now.saturating_sub(24 * MINUTE), EventKind::TurnStarted);
    run1_log.push(
        now.saturating_sub(24 * MINUTE),
        EventKind::AgentMessage {
            id: MessageId::made_at(now.saturating_sub(24 * MINUTE)),
            content: vec![Block::text(
                "Checked Sentry and open PRs.\n\n**MEH-4182**: `IconLoader::finish` panic on reconnect (14 events in the last hour). Reported via `automation_report`.",
            )],
        },
    );
    run1_log.push(
        now.saturating_sub(24 * MINUTE),
        EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
    );

    let run1_meta = ListedAutomation {
        id: auto1_id,
        run: run1_id,
        owner: launch_owner,
        promoted: false,
    };
    threads.push((run1_thread, run1_log, run1_meta));

    let active_hours = ActiveHours {
        start_minute: 8 * 60,
        end_minute: 20 * 60,
        days: (1..=5).collect(),
    };
    let auto1 = AutomationDetail {
        id: auto1_id,
        owner: launch_owner,
        definition_rev: 2,
        next_run_ms: Some(now + 35 * MINUTE),
        active_run: None,
        definition: AutomationDefinition {
            name: "Sentry & PR health check".to_owned(),
            prompt: "Check Sentry for new unresolved issues and open PRs for CI failures. Stay quiet if nothing changed; otherwise report a concise summary.".to_owned(),
            schedule: AutomationSchedule::Interval { every_ms: HOUR_MS },
            active_hours: Some(active_hours.clone()),
            envelope: ApprovedEnvelope {
                min_interval_ms: 30 * MINUTE_MS,
                active_hours: Some(active_hours.clone()),
                timezone: "America/Los_Angeles".to_owned(),
                profile: Some(profile),
                model: None,
                effort: Some("low".to_owned()),
                on: Where::Anywhere,
                target_project: Some(api_project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::Agent,
            enabled: true,
            paused_reason: None,
            paused_error: None,
        },
        progress: AutomationProgress {
            consecutive_failures: 0,
            last_started_at_ms: Some(now.saturating_sub(25 * MINUTE)),
            last_finished_at_ms: Some(now.saturating_sub(24 * MINUTE)),
            last_status: Some(RunStatus::Reported),
            last_summary: Some("MEH-4182: IconLoader::finish panic on reconnect (14 events).".to_owned()),
            state_json: Some(json!({"last_sentry_id": "MEH-4182", "quiet_streak": 0})),
            runs_count_from_ms: None,
            created_at_ms: now.saturating_sub(480 * MINUTE),
            updated_at_ms: now.saturating_sub(24 * MINUTE),
        },
    };
    index.automations.insert(auto1_id, summary_of(&auto1));
    contents.details.insert(auto1_id, auto1);
    contents.runs.insert(
        auto1_id,
        vec![
            AutomationRun {
                id: run1_id,
                automation_id: auto1_id,
                thread_id: Some(run1_thread),
                worker_device_id: Some(worker),
                scheduled_for_ms: now.saturating_sub(25 * MINUTE),
                started_at_ms: Some(now.saturating_sub(25 * MINUTE)),
                finished_at_ms: Some(now.saturating_sub(24 * MINUTE)),
                lifecycle: RunLifecycle::Finished,
                status: RunStatus::Reported,
                summary: Some(
                    "MEH-4182: IconLoader::finish panic on reconnect (14 events).".to_owned(),
                ),
                error: None,
                reviewed_at_ms: None,
                promoted_at_ms: None,
            },
            AutomationRun {
                id: run1_q1,
                automation_id: auto1_id,
                thread_id: None,
                worker_device_id: Some(worker),
                scheduled_for_ms: now.saturating_sub(85 * MINUTE),
                started_at_ms: Some(now.saturating_sub(85 * MINUTE)),
                finished_at_ms: Some(now.saturating_sub(84 * MINUTE)),
                lifecycle: RunLifecycle::Finished,
                status: RunStatus::Quiet,
                summary: Some("No new Sentry issues or CI failures.".to_owned()),
                error: None,
                reviewed_at_ms: None,
                promoted_at_ms: None,
            },
            AutomationRun {
                id: run1_q2,
                automation_id: auto1_id,
                thread_id: None,
                worker_device_id: Some(worker),
                scheduled_for_ms: now.saturating_sub(145 * MINUTE),
                started_at_ms: Some(now.saturating_sub(145 * MINUTE)),
                finished_at_ms: Some(now.saturating_sub(144 * MINUTE)),
                lifecycle: RunLifecycle::Finished,
                status: RunStatus::Quiet,
                summary: None,
                error: None,
                reviewed_at_ms: None,
                promoted_at_ms: None,
            },
        ],
    );
    index.automation_findings.insert(
        run1_id,
        AutomationFinding {
            id: run1_id,
            automation_id: auto1_id,
            automation_name: "Sentry & PR health check".to_owned(),
            owner: launch_owner,
            thread_id: Some(run1_thread),
            status: RunStatus::Reported,
            summary: Some(
                "MEH-4182: IconLoader::finish panic on reconnect (14 events).".to_owned(),
            ),
            error: None,
            scheduled_for_ms: now.saturating_sub(25 * MINUTE),
            started_at_ms: Some(now.saturating_sub(25 * MINUTE)),
            finished_at_ms: Some(now.saturating_sub(24 * MINUTE)),
            promoted_at_ms: None,
        },
    );

    let auto2_id = AutomationId::made_at(now.saturating_sub(720 * MINUTE));
    let run2_id = AutomationRunId::made_at(now.saturating_sub(50 * MINUTE));
    let auto2 = AutomationDetail {
        id: auto2_id,
        owner: launch_owner,
        definition_rev: 1,
        next_run_ms: None,
        active_run: None,
        definition: AutomationDefinition {
            name: "CI flake monitor".to_owned(),
            prompt: "Inspect recent main branch test failures and report recurring flaky tests."
                .to_owned(),
            schedule: AutomationSchedule::Interval {
                every_ms: 6 * HOUR_MS,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 6 * HOUR_MS,
                active_hours: None,
                timezone: "America/Los_Angeles".to_owned(),
                profile: None,
                model: None,
                effort: None,
                on: Where::Computer { id: worker },
                target_project: Some(api_project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled: false,
            paused_reason: Some(PausedReason::Drift),
            paused_error: Some("Pinned profile signed out".to_owned()),
        },
        progress: AutomationProgress {
            consecutive_failures: 1,
            last_started_at_ms: Some(now.saturating_sub(50 * MINUTE)),
            last_finished_at_ms: Some(now.saturating_sub(50 * MINUTE)),
            last_status: Some(RunStatus::SkippedDrift),
            last_summary: None,
            state_json: None,
            runs_count_from_ms: None,
            created_at_ms: now.saturating_sub(720 * MINUTE),
            updated_at_ms: now.saturating_sub(50 * MINUTE),
        },
    };
    index.automations.insert(auto2_id, summary_of(&auto2));
    contents.details.insert(auto2_id, auto2);
    contents.runs.insert(
        auto2_id,
        vec![AutomationRun {
            id: run2_id,
            automation_id: auto2_id,
            thread_id: None,
            worker_device_id: None,
            scheduled_for_ms: now.saturating_sub(50 * MINUTE),
            started_at_ms: None,
            finished_at_ms: Some(now.saturating_sub(50 * MINUTE)),
            lifecycle: RunLifecycle::Finished,
            status: RunStatus::SkippedDrift,
            summary: None,
            error: Some("Pinned profile signed out".to_owned()),
            reviewed_at_ms: None,
            promoted_at_ms: None,
        }],
    );
    index.automation_findings.insert(
        run2_id,
        AutomationFinding {
            id: run2_id,
            automation_id: auto2_id,
            automation_name: "CI flake monitor".to_owned(),
            owner: launch_owner,
            thread_id: None,
            status: RunStatus::SkippedDrift,
            summary: None,
            error: Some("Pinned profile signed out.".to_owned()),
            scheduled_for_ms: now.saturating_sub(50 * MINUTE),
            started_at_ms: None,
            finished_at_ms: Some(now.saturating_sub(50 * MINUTE)),
            promoted_at_ms: None,
        },
    );

    let auto3_id = AutomationId::made_at(now.saturating_sub(960 * MINUTE));
    let auto3 = AutomationDetail {
        id: auto3_id,
        owner: home_owner,
        definition_rev: 1,
        next_run_ms: None,
        active_run: None,
        definition: AutomationDefinition {
            name: "Weekly changelog draft".to_owned(),
            prompt: "Summarize merged PRs from the past 7 days into a draft changelog.".to_owned(),
            schedule: AutomationSchedule::Cron {
                expr: "0 9 * * 5".to_owned(),
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 24 * HOUR_MS,
                active_hours: None,
                timezone: "America/Los_Angeles".to_owned(),
                profile: None,
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: None,
                allow_pay_per_use: false,
                report_mode: ReportMode::AlwaysReport,
            },
            created_by: CreatedBy::User,
            enabled: false,
            paused_reason: Some(PausedReason::User),
            paused_error: None,
        },
        progress: AutomationProgress {
            consecutive_failures: 0,
            last_started_at_ms: None,
            last_finished_at_ms: None,
            last_status: None,
            last_summary: None,
            state_json: Some(json!({"last_pr": 412})),
            runs_count_from_ms: None,
            created_at_ms: now.saturating_sub(960 * MINUTE),
            updated_at_ms: now.saturating_sub(960 * MINUTE),
        },
    };
    index.automations.insert(auto3_id, summary_of(&auto3));
    contents.details.insert(auto3_id, auto3);
    contents.runs.insert(auto3_id, vec![]);

    let permission = launch_space.map(|(_, thread_id)| {
        let perm_id = PermissionId::made_at(now.saturating_sub(5 * MINUTE));
        let question = AutomationQuestion {
            kind: AutomationQuestionKind::Create,
            owner: launch_owner,
            name: "Daily release readiness check".to_owned(),
            prompt: "Check open release blockers, failing CI workflows, and unreviewed Sentry spikes. Stay quiet if everything is green; otherwise report a concise summary.".to_owned(),
            schedule: AutomationSchedule::Interval { every_ms: HOUR_MS },
            active_hours: Some(active_hours),
            envelope: ApprovedEnvelope {
                min_interval_ms: 30 * MINUTE_MS,
                active_hours: Some(ActiveHours {
                    start_minute: 8 * 60,
                    end_minute: 20 * 60,
                    days: (1..=5).collect(),
                }),
                timezone: "America/Los_Angeles".to_owned(),
                profile: Some(profile),
                model: None,
                effort: Some("low".to_owned()),
                on: Where::Anywhere,
                target_project: Some(api_project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            enabled: true,
        };
        (perm_id, thread_id, question, "Launch".to_owned())
    });

    Seeded {
        contents,
        threads,
        permission,
    }
}

pub(super) fn promote_if_unpromoted(world: &mut World, thread: ThreadId) {
    let Some(listed) = world.index.threads.get(&thread).cloned() else {
        return;
    };
    let Some(mut meta) = listed.automation else {
        return;
    };
    if meta.promoted {
        return;
    }
    meta.promoted = true;
    let now = world.clock_ms;

    if let Some(runs) = world.automations.runs.get_mut(&meta.id)
        && let Some(run) = runs.iter_mut().find(|r| r.id == meta.run)
    {
        run.promoted_at_ms = Some(now);
    }
    if let Some(mut finding) = world.index.automation_findings.get(&meta.run).cloned() {
        finding.promoted_at_ms = Some(now);
        world
            .index
            .automation_findings
            .insert(meta.run, finding.clone());
        world.broadcast(Told::News(News::AutomationFinding {
            run: meta.run,
            finding: Some(Box::new(finding)),
        }));
    }

    let adopt_parent = match meta.owner {
        ThreadTarget::Space(space_id) => world
            .index
            .spaces
            .get(&space_id)
            .filter(|s| s.has_begun)
            .map(|s| s.thread_id),
        _ => None,
    };

    if let Some(log) = world.threads.get_mut(&thread)
        && let Some(parent) = adopt_parent
    {
        log.summary.parent = Some(parent);
    }
    if let Some(listed_mut) = world.index.threads.get_mut(&thread) {
        listed_mut.automation = Some(meta);
        if let Some(parent) = adopt_parent {
            listed_mut.summary.parent = Some(parent);
        }
        let updated = Box::new(listed_mut.clone());
        world.broadcast(Told::News(News::Thread {
            thread,
            listed: updated,
        }));
    }
}

pub(super) fn apply_approved_automation(
    world: &mut World,
    q: &AutomationQuestion,
    edit: Option<&AutomationApprovalEdit>,
) -> Result<String, ClientError> {
    let now = world.clock_ms;
    let base_def = AutomationDefinition {
        name: q.name.clone(),
        prompt: q.prompt.clone(),
        schedule: q.schedule.clone(),
        active_hours: q.active_hours.clone(),
        envelope: q.envelope.clone(),
        created_by: CreatedBy::Agent,
        enabled: q.enabled,
        paused_reason: (!q.enabled).then_some(PausedReason::User),
        paused_error: None,
    };
    let final_def = match edit {
        Some(edit) => {
            apply_approval_edit(&base_def, edit, now).map_err(|msg| ClientError::Refused {
                code: ErrorCode::Refused,
                message: msg,
            })?
        }
        None => base_def,
    };
    let next_run_ms = if final_def.enabled {
        compute_next_run_ms(
            &final_def.schedule,
            final_def.active_hours.as_ref(),
            &final_def.envelope,
            None,
            now,
        )
        .map_err(|msg| ClientError::Refused {
            code: ErrorCode::Refused,
            message: msg,
        })?
    } else {
        None
    };

    let (id, detail) = match &q.kind {
        AutomationQuestionKind::Update {
            automation,
            definition_rev,
            ..
        } => {
            let mut detail = world
                .automations
                .details
                .get(automation)
                .cloned()
                .ok_or_else(unavailable)?;
            if detail.definition_rev != *definition_rev {
                return Err(ClientError::Refused {
                    code: ErrorCode::Refused,
                    message: "automation changed while waiting for approval".to_owned(),
                });
            }
            detail.definition = final_def;
            detail.definition_rev += 1;
            detail.next_run_ms = next_run_ms;
            detail.progress.updated_at_ms = now;
            (*automation, detail)
        }
        _ => {
            let id = AutomationId::made_at(
                now.saturating_add(world.automations.details.len() as u64 + 1),
            );
            let detail = AutomationDetail {
                id,
                owner: q.owner,
                definition_rev: 1,
                next_run_ms,
                active_run: None,
                definition: final_def,
                progress: AutomationProgress {
                    created_at_ms: now,
                    updated_at_ms: now,
                    ..AutomationProgress::default()
                },
            };
            (id, detail)
        }
    };

    let name = detail.definition.name.clone();
    let summary = summary_of(&detail);
    world.automations.details.insert(id, detail);
    world.automations.runs.entry(id).or_default();
    world.index.automations.insert(id, summary.clone());
    world.broadcast(Told::News(News::Automation {
        automation: id,
        summary: Some(Box::new(summary)),
    }));
    Ok(name)
}

impl Mock {
    pub(super) fn handle_automation_ask(
        &self,
        name: &'static str,
        body: Value,
    ) -> Result<Value, ClientError> {
        let mut world = self.lock();
        if !world.index.state.advanced.automations {
            return Err(ClientError::Refused {
                code: ErrorCode::Refused,
                message: "automations are turned off".into(),
            });
        }
        let now = world.clock_ms;
        match name {
            CreateAutomation::NAME => {
                let asked: CreateAutomation = parse(body)?;
                let def = build_definition_from_create(&asked.input, CreatedBy::User, now)
                    .map_err(|msg| ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: msg,
                    })?;
                let next_run_ms = if def.enabled {
                    compute_next_run_ms(
                        &def.schedule,
                        def.active_hours.as_ref(),
                        &def.envelope,
                        None,
                        now,
                    )
                    .map_err(|msg| ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: msg,
                    })?
                } else {
                    None
                };
                let id = AutomationId::made_at(
                    now.saturating_add(world.automations.details.len() as u64 + 10),
                );
                let detail = AutomationDetail {
                    id,
                    owner: asked.input.owner,
                    definition_rev: 1,
                    next_run_ms,
                    active_run: None,
                    definition: def,
                    progress: AutomationProgress {
                        created_at_ms: now,
                        updated_at_ms: now,
                        ..AutomationProgress::default()
                    },
                };
                let summary = summary_of(&detail);
                world.automations.details.insert(id, detail.clone());
                world.automations.runs.entry(id).or_default();
                world.index.automations.insert(id, summary.clone());
                world.broadcast(Told::News(News::Automation {
                    automation: id,
                    summary: Some(Box::new(summary)),
                }));
                reply(&detail)
            }
            GetAutomation::NAME => {
                let asked: GetAutomation = parse(body)?;
                let detail = world
                    .automations
                    .details
                    .get(&asked.automation)
                    .ok_or_else(unavailable)?;
                reply(detail)
            }
            UpdateAutomation::NAME => {
                let asked: UpdateAutomation = parse(body)?;
                let mut detail = world
                    .automations
                    .details
                    .get(&asked.automation)
                    .cloned()
                    .ok_or_else(unavailable)?;
                if detail.active_run.is_some() {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: "automation already has a run in progress".to_owned(),
                    });
                }
                let updated =
                    apply_user_update(&detail.definition, &asked.patch, now).map_err(|msg| {
                        ClientError::Refused {
                            code: ErrorCode::Refused,
                            message: msg,
                        }
                    })?;
                detail.definition = updated;
                detail.definition_rev += 1;
                detail.progress.updated_at_ms = now;
                if asked.patch.enabled == Some(true) {
                    detail.progress.consecutive_failures = 0;
                }
                if asked.patch.clear_state {
                    detail.progress.state_json = None;
                }
                detail.next_run_ms = if detail.definition.enabled {
                    compute_next_run_ms(
                        &detail.definition.schedule,
                        detail.definition.active_hours.as_ref(),
                        &detail.definition.envelope,
                        detail.progress.last_started_at_ms,
                        now,
                    )
                    .map_err(|msg| ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: msg,
                    })?
                } else {
                    None
                };
                let summary = summary_of(&detail);
                world
                    .automations
                    .details
                    .insert(asked.automation, detail.clone());
                world
                    .index
                    .automations
                    .insert(asked.automation, summary.clone());
                world.broadcast(Told::News(News::Automation {
                    automation: asked.automation,
                    summary: Some(Box::new(summary)),
                }));
                reply(&detail)
            }
            DeleteAutomation::NAME => {
                let asked: DeleteAutomation = parse(body)?;
                world.automations.details.remove(&asked.automation);
                world.automations.runs.remove(&asked.automation);
                world.index.automations.remove(&asked.automation);
                let finding_ids: Vec<_> = world
                    .index
                    .automation_findings
                    .iter()
                    .filter(|(_, f)| f.automation_id == asked.automation)
                    .map(|(id, _)| *id)
                    .collect();
                for run_id in finding_ids {
                    world.index.automation_findings.remove(&run_id);
                    world.broadcast(Told::News(News::AutomationFinding {
                        run: run_id,
                        finding: None,
                    }));
                }
                let unpromoted_threads: Vec<_> = world
                    .index
                    .threads
                    .iter()
                    .filter(|(_, l)| {
                        l.automation
                            .is_some_and(|a| a.id == asked.automation && !a.promoted)
                    })
                    .map(|(tid, _)| *tid)
                    .collect();
                for tid in unpromoted_threads {
                    world.threads.remove(&tid);
                    world.index.threads.remove(&tid);
                    world.broadcast(Told::News(News::ThreadGone { thread: tid }));
                }
                let promoted_threads: Vec<_> = world
                    .index
                    .threads
                    .iter()
                    .filter(|(_, l)| {
                        l.automation
                            .is_some_and(|a| a.id == asked.automation && a.promoted)
                    })
                    .map(|(tid, _)| *tid)
                    .collect();
                for tid in promoted_threads {
                    if let Some(listed) = world.index.threads.get_mut(&tid) {
                        listed.automation = None;
                        let updated = Box::new(listed.clone());
                        world.broadcast(Told::News(News::Thread {
                            thread: tid,
                            listed: updated,
                        }));
                    }
                }
                world.broadcast(Told::News(News::Automation {
                    automation: asked.automation,
                    summary: None,
                }));
                reply(&())
            }
            RunAutomation::NAME => {
                let asked: RunAutomation = parse(body)?;
                let mut detail = world
                    .automations
                    .details
                    .get(&asked.automation)
                    .cloned()
                    .ok_or_else(unavailable)?;
                if detail.active_run.is_some() {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: "automation already has a run in progress".to_owned(),
                    });
                }
                let worker = world
                    .index
                    .workers
                    .keys()
                    .next()
                    .copied()
                    .ok_or_else(unavailable)?;
                let profile = detail
                    .definition
                    .envelope
                    .profile
                    .or_else(|| world.index.state.profiles.keys().next().copied())
                    .ok_or_else(unavailable)?;
                let seq_offset = world
                    .automations
                    .runs
                    .get(&asked.automation)
                    .map_or(1, |r| r.len() as u64 + 1);
                let run_ts = now.saturating_add(seq_offset);
                let run_id = AutomationRunId::made_at(run_ts);
                let run_thread = ThreadId::made_at(run_ts);
                let target = detail
                    .definition
                    .envelope
                    .target_project
                    .map(ThreadTarget::Project)
                    .unwrap_or(detail.owner);
                let mut log = fixtures::start_log(
                    worker,
                    target,
                    &detail.definition.name,
                    profile,
                    ModelChoice {
                        model: detail
                            .definition
                            .envelope
                            .model
                            .clone()
                            .or_else(|| {
                                world
                                    .index
                                    .models
                                    .get(&profile)
                                    .and_then(|m| m.all.first())
                                    .map(|o| o.model.id.clone())
                            })
                            .unwrap_or_default(),
                        effort: detail.definition.envelope.effort.clone(),
                    },
                    None,
                    run_ts,
                );
                log.push(
                    run_ts,
                    EventKind::AgentMessage {
                        id: MessageId::made_at(run_ts),
                        content: vec![Block::text(format!(
                            "Manual run of **{}** completed with 1 notable update.",
                            detail.definition.name
                        ))],
                    },
                );
                log.push(
                    run_ts,
                    EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
                );
                let mut listed = log.listed();
                listed.automation = Some(ListedAutomation {
                    id: asked.automation,
                    run: run_id,
                    owner: detail.owner,
                    promoted: false,
                });
                world.threads.insert(run_thread, log);
                world.index.threads.insert(run_thread, listed.clone());
                world.broadcast(Told::News(News::Thread {
                    thread: run_thread,
                    listed: Box::new(listed),
                }));

                let summary_text = format!(
                    "Manual run of {} reported findings.",
                    detail.definition.name
                );
                let run = AutomationRun {
                    id: run_id,
                    automation_id: asked.automation,
                    thread_id: Some(run_thread),
                    worker_device_id: Some(worker),
                    scheduled_for_ms: run_ts,
                    started_at_ms: Some(run_ts),
                    finished_at_ms: Some(run_ts),
                    lifecycle: RunLifecycle::Finished,
                    status: RunStatus::Reported,
                    summary: Some(summary_text.clone()),
                    error: None,
                    reviewed_at_ms: None,
                    promoted_at_ms: None,
                };
                world
                    .automations
                    .runs
                    .entry(asked.automation)
                    .or_default()
                    .insert(0, run.clone());
                detail.progress.last_started_at_ms = Some(run_ts);
                detail.progress.last_finished_at_ms = Some(run_ts);
                detail.progress.last_status = Some(RunStatus::Reported);
                detail.progress.last_summary = Some(summary_text.clone());
                detail.progress.updated_at_ms = run_ts;
                let summary = summary_of(&detail);
                world
                    .automations
                    .details
                    .insert(asked.automation, detail.clone());
                world
                    .index
                    .automations
                    .insert(asked.automation, summary.clone());

                let finding = AutomationFinding {
                    id: run_id,
                    automation_id: asked.automation,
                    automation_name: detail.definition.name.clone(),
                    owner: detail.owner,
                    thread_id: Some(run_thread),
                    status: RunStatus::Reported,
                    summary: Some(summary_text),
                    error: None,
                    scheduled_for_ms: run_ts,
                    started_at_ms: Some(run_ts),
                    finished_at_ms: Some(run_ts),
                    promoted_at_ms: None,
                };
                world
                    .index
                    .automation_findings
                    .insert(run_id, finding.clone());
                world.broadcast(Told::News(News::Automation {
                    automation: asked.automation,
                    summary: Some(Box::new(summary)),
                }));
                world.broadcast(Told::News(News::AutomationFinding {
                    run: run_id,
                    finding: Some(Box::new(finding)),
                }));
                reply(&run)
            }
            ListAutomationRuns::NAME => {
                let asked: ListAutomationRuns = parse(body)?;
                let limit = asked.limit.unwrap_or(50);
                let all = world
                    .automations
                    .runs
                    .get(&asked.automation)
                    .cloned()
                    .unwrap_or_default();
                let mut filtered: Vec<_> = all
                    .into_iter()
                    .filter(|r| asked.include_quiet || r.status != RunStatus::Quiet)
                    .filter(|r| asked.before.is_none_or(|b| r.id < b))
                    .collect();
                let has_more = filtered.len() > limit;
                filtered.truncate(limit);
                reply(&AutomationRunsPage {
                    runs: filtered,
                    has_more,
                })
            }
            ListAutomationEvents::NAME => reply(&events_of(&world.index)),
            DismissAutomationFindings::NAME => {
                let asked: DismissAutomationFindings = parse(body)?;
                let mut dismissed = vec![];
                for (&run_id, finding) in &world.index.automation_findings {
                    let matches_run = asked.runs.contains(&run_id);
                    let matches_auto = asked.automation == Some(finding.automation_id);
                    if matches_run || matches_auto {
                        dismissed.push((finding.automation_id, run_id));
                    }
                }
                for (auto_id, run_id) in dismissed {
                    world.index.automation_findings.remove(&run_id);
                    if let Some(runs) = world.automations.runs.get_mut(&auto_id)
                        && let Some(r) = runs.iter_mut().find(|r| r.id == run_id)
                    {
                        r.reviewed_at_ms = Some(now);
                    }
                    world.broadcast(Told::News(News::AutomationFinding {
                        run: run_id,
                        finding: None,
                    }));
                }
                reply(&())
            }
            _ => Err(unavailable()),
        }
    }
}
