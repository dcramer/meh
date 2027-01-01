mod events;

use super::{
    actions::CreateAutomationAction,
    dispatch::{DispatchPlan, determine_completed_status, finish_run_in_core, pick_dispatch_plan},
    worker_api::{propose_create_for_agent, propose_update_for_agent, report_run_for_agent},
};
use crate::{
    Keep, While,
    base::subscriptions::ListedThreads,
    components::{automations, notifications, spaces, threads},
    now_ms,
    shared::permissions,
    test_harness::{Bench, at_once, joins},
    workflows::{
        for_agents::authorization::may_access_space,
        permissions::{approve_permission, get_permission},
        spaces::delete_space,
        threads::reparent::promote_automation_if_needed,
    },
};
use meh_link::{
    api::{
        ListedAutomation, Scope, WorkerInfo,
        automations::{
            ApprovedEnvelope, AutomationApprovalEdit, AutomationDefinition, AutomationDetail,
            AutomationProgress, AutomationReportInput, AutomationReportOutcome, AutomationRun,
            AutomationSchedule, AutomationUpdateOutcome, CreateAutomationInput, CreatedBy,
            PausedReason, ReportMode, RunLifecycle, RunStatus, UpdateAutomationPatch,
        },
        permissions::{ApprovePermission, FORMAT, GetPermission, MayApprove},
        settings::Change,
        spaces::DeleteSpace,
    },
    pairing::DeviceKind,
    recent_defaults,
    shared::{Where, limits::LimitChange},
    system_load::{Capacity, SystemLoad},
};
use meh_proto::{
    event::Archived,
    id::{AutomationId, AutomationRunId, DeviceId, ProfileId, ProjectId, SpaceId, ThreadId},
    profile::{Account, Harness},
    quota::Reading,
    thread::ThreadTarget,
};
use std::collections::BTreeSet;

fn setup_gateway() -> (
    Bench,
    DeviceId,
    DeviceId,
    ProjectId,
    ProfileId,
    SpaceId,
    ThreadId,
) {
    let bench = Bench::new();
    let gw = &bench.gateway;
    let worker = joins(gw, 10, "worker", DeviceKind::Computer);
    let desktop_a = joins(gw, 11, "desktop-a", DeviceKind::App);
    let project = ProjectId::made_at(20);
    let profile = ProfileId::made_at(21);
    let space = SpaceId::made_at(22);
    let space_thread = ThreadId::made_at(23);

    gw.set(Change::Advanced {
        limit: LimitChange::Automations(true),
        from: None,
    })
    .unwrap();
    gw.set(crate::test_harness::project(project, "api"))
        .unwrap();
    bench
        .edits(|state| {
            state.profiles.insert(
                profile,
                meh_link::shared::Profile {
                    name: "Claude".into(),
                    harness: Harness::IN_MEH[0],
                    account: Account::Subscription {
                        email: Some("dana@acme.dev".into()),
                        plan: Some("pro".into()),
                        organization: None,
                    },
                    group: None,
                },
            );
        })
        .unwrap();

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let summary = meh_link::api::SpaceSummary {
                thread_id: space_thread,
                owner_device_id: worker,
                name: "Launch".into(),
                group: None,
                icon: Default::default(),
                linked_projects: BTreeSet::from([project]),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            };
            spaces::put(step, space, &summary)?;
            Ok(())
        })
    })
    .unwrap();

    let mut info = WorkerInfo {
        online: true,
        ..Default::default()
    };
    info.projects.has.insert(project);
    info.agents.profiles.insert(profile);
    info.threads.hears_once = true;
    info.threads.sets_parents = true;
    info.threads.runs_unattended = true;
    info.spaces.is_supported = true;
    info.spaces.folders.insert(space);

    let (link, _orders) = gw.link(worker);
    let mut space_summary = crate::test_harness::summary(profile);
    space_summary.title = "Launch".into();
    space_summary.seq = 1;
    let mut hello = crate::test_harness::hello(info, []);
    if let meh_link::api::Report::Hello { threads, .. } = &mut hello {
        threads.insert(space_thread, (ThreadTarget::Space(space), space_summary));
    }
    gw.report(worker, link, vec![hello]).unwrap();

    (
        bench,
        worker,
        desktop_a,
        project,
        profile,
        space,
        space_thread,
    )
}

#[test]
fn two_desktop_conflicting_edits_revise_validation_and_format_guard() {
    let (bench, _worker, desktop_a, project, profile, space, space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let desktop_b = joins(gw, 12, "desktop-b", DeviceKind::App);
    let caller_a = gw
        .lets_in(
            desktop_a,
            &[Scope::Admin, Scope::Manage, Scope::Operate, Scope::Read],
        )
        .unwrap();
    let caller_b = gw
        .lets_in(
            desktop_b,
            &[Scope::Admin, Scope::Manage, Scope::Operate, Scope::Read],
        )
        .unwrap();

    let input = CreateAutomationInput {
        owner: ThreadTarget::Space(space),
        name: "Nightly CI".into(),
        prompt: "Step 1: check CI\nStep 2: summarize failures".into(),
        schedule: AutomationSchedule::Interval {
            every_ms: 3_600_000,
        },
        active_hours: None,
        min_interval_ms: Some(1_800_000),
        timezone: Some("UTC".into()),
        profile: Some(profile),
        model: None,
        effort: None,
        on: Where::Anywhere,
        target_project: Some(project),
        allow_pay_per_use: false,
        report_mode: ReportMode::QuietUnlessFindings,
        enabled: true,
    };
    let answer = gw
        .with(|core| propose_create_for_agent(core, space_thread, "call-1".into(), input.clone()))
        .unwrap();
    let permission = answer.permission.expect("should create waiting permission");

    let mut second_input = input.clone();
    second_input.name = "Second CI".into();
    let second_err = gw
        .with(|core| propose_create_for_agent(core, space_thread, "call-2".into(), second_input))
        .unwrap_err();
    assert!(
        second_err
            .to_string()
            .contains("already has an automation proposal"),
        "{second_err}"
    );

    const { assert!(FORMAT >= 3) };
    let idx = gw.index();
    let req = &idx.permissions[&permission];
    assert_eq!(req.format, 3);
    assert_eq!(req.may_approve(|_| true), MayApprove::Yes);

    let question = at_once(get_permission(
        gw.clone(),
        caller_a.clone(),
        GetPermission { permission },
    ))
    .unwrap();
    assert_eq!(question.format, 3);
    assert!(question.question.automation.is_some());

    let old_err = at_once(approve_permission(
        gw.clone(),
        caller_a.clone(),
        ApprovePermission {
            permission,
            hash: question.hash.clone(),
            format: 2,
            leaves_out: BTreeSet::new(),
            automation: None,
        },
    ))
    .unwrap_err();
    assert!(old_err.to_string().contains("Update meh"), "{old_err}");

    let bad_edit = AutomationApprovalEdit {
        min_interval_ms: Some(1_000),
        ..Default::default()
    };
    let bad_err = at_once(approve_permission(
        gw.clone(),
        caller_a.clone(),
        ApprovePermission {
            permission,
            hash: question.hash.clone(),
            format: 3,
            leaves_out: BTreeSet::new(),
            automation: Some(Box::new(bad_edit)),
        },
    ))
    .unwrap_err();
    assert!(bad_err.to_string().contains("min_interval_ms"), "{bad_err}");
    assert_eq!(
        gw.index().permissions[&permission].state,
        meh_link::api::permissions::PermissionState::Waiting
    );

    let edit_a = AutomationApprovalEdit {
        name: Some("CI Hourly (Edited)".into()),
        min_interval_ms: Some(3_600_000),
        ..Default::default()
    };
    let approve_a = ApprovePermission {
        permission,
        hash: question.hash.clone(),
        format: 3,
        leaves_out: BTreeSet::new(),
        automation: Some(Box::new(edit_a)),
    };
    let ans_a = at_once(approve_permission(
        gw.clone(),
        caller_a.clone(),
        approve_a.clone(),
    ))
    .unwrap();
    assert!(ans_a.changed.is_none());

    let retry_a = at_once(approve_permission(gw.clone(), caller_a.clone(), approve_a)).unwrap();
    assert!(retry_a.changed.is_none());

    let edit_b = AutomationApprovalEdit {
        name: Some("Conflicting Name".into()),
        min_interval_ms: Some(7_200_000),
        ..Default::default()
    };
    let err_b = at_once(approve_permission(
        gw.clone(),
        caller_b.clone(),
        ApprovePermission {
            permission,
            hash: question.hash.clone(),
            format: 3,
            leaves_out: BTreeSet::new(),
            automation: Some(Box::new(edit_b)),
        },
    ))
    .unwrap_err();
    assert!(
        err_b.to_string().contains("with different choices"),
        "{err_b}"
    );

    let err_none = at_once(approve_permission(
        gw.clone(),
        caller_b,
        ApprovePermission {
            permission,
            hash: question.hash,
            format: 3,
            leaves_out: BTreeSet::new(),
            automation: None,
        },
    ))
    .unwrap_err();
    assert!(
        err_none.to_string().contains("with different choices"),
        "{err_none}"
    );

    let approved = gw
        .with(|core| permissions::approved::<CreateAutomationAction>(&core.view(), permission))
        .unwrap()
        .expect("approved action stored");
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            permissions::apply(step, approved, ())
        })
    })
    .unwrap();
    let stored_done = gw
        .with(|core| core.view().read(|db| permissions::one(db, permission)))
        .unwrap()
        .unwrap();
    let says = &stored_done
        .outcome()
        .expect("outcome recorded")
        .for_the_agent;
    assert!(says.contains("CI Hourly (Edited)"), "{says}");
    assert!(says.contains("user edited:"), "{says}");
    let created_id = *gw.index().automations.keys().next().unwrap();
    assert_eq!(
        gw.index().automations[&created_id].name,
        "CI Hourly (Edited)"
    );

    let update_outcome = gw
        .with(|core| {
            propose_update_for_agent(
                core,
                space_thread,
                "upd-1".into(),
                created_id,
                UpdateAutomationPatch {
                    prompt: Some("New wider prompt".into()),
                    ..Default::default()
                },
            )
        })
        .unwrap();
    let AutomationUpdateOutcome::NeedsPermission { answer } = update_outcome else {
        panic!("prompt change must require approval");
    };
    let upd_perm = answer.permission.unwrap();
    let upd_q = at_once(get_permission(
        gw.clone(),
        caller_a.clone(),
        GetPermission {
            permission: upd_perm,
        },
    ))
    .unwrap();
    assert_eq!(upd_q.format, 3);
    gw.with(|core| {
        let mut detail = core
            .view()
            .read(|db| automations::load_one(db, created_id))?
            .unwrap();
        detail.definition_rev += 1;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::update_automation(step, &detail)
        })
    })
    .unwrap();
    let moot_err = at_once(get_permission(
        gw.clone(),
        caller_a,
        GetPermission {
            permission: upd_perm,
        },
    ))
    .unwrap_err();
    assert!(moot_err.to_string().contains("updated since"), "{moot_err}");
}

#[test]
fn parentless_hiding_space_auth_reply_to_promote_and_space_deletion() {
    let (bench, worker, desktop_a, project, profile, space, space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let caller_a = gw
        .lets_in(
            desktop_a,
            &[Scope::Admin, Scope::Manage, Scope::Operate, Scope::Read],
        )
        .unwrap();

    let aid = AutomationId::made_at(100);
    let run_hidden = AutomationRunId::made_at(101);
    let run_promoted = AutomationRunId::made_at(102);
    let thread_hidden = ThreadId::made_at(103);
    let thread_promoted = ThreadId::made_at(104);

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let def = AutomationDefinition {
                name: "Monitor".into(),
                prompt: "Check".into(),
                schedule: AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                envelope: ApprovedEnvelope {
                    min_interval_ms: 3_600_000,
                    active_hours: None,
                    timezone: "UTC".into(),
                    profile: Some(profile),
                    model: None,
                    effort: None,
                    on: Where::Anywhere,
                    target_project: Some(project),
                    allow_pay_per_use: false,
                    report_mode: ReportMode::QuietUnlessFindings,
                },
                created_by: CreatedBy::User,
                enabled: false,
                paused_reason: Some(PausedReason::User),
                paused_error: None,
            };
            let detail = AutomationDetail {
                id: aid,
                owner: ThreadTarget::Space(space),
                definition_rev: 1,
                next_run_ms: None,
                active_run: None,
                definition: def,
                progress: AutomationProgress::default(),
            };
            automations::insert_automation(step, &detail)?;
            for (rid, tid) in [(run_hidden, thread_hidden), (run_promoted, thread_promoted)] {
                let run = AutomationRun {
                    id: rid,
                    automation_id: aid,
                    thread_id: Some(tid),
                    worker_device_id: Some(worker),
                    scheduled_for_ms: 1,
                    started_at_ms: Some(1),
                    finished_at_ms: Some(2),
                    lifecycle: RunLifecycle::Finished,
                    status: RunStatus::Reported,
                    summary: Some("Found issue".into()),
                    error: None,
                    reviewed_at_ms: None,
                    promoted_at_ms: None,
                };
                automations::insert_finished_skip_run(step, &run, &detail)?;
                threads::set_automation(
                    step,
                    tid,
                    ListedAutomation {
                        id: aid,
                        run: rid,
                        owner: ThreadTarget::Space(space),
                        promoted: false,
                    },
                )?;
            }
            Ok(())
        })
    })
    .unwrap();

    let mut s1 = crate::test_harness::summary(profile);
    s1.title = "Hidden Run".into();
    s1.seq = 2;
    s1.unread = Some(2);
    let mut s2 = s1.clone();
    s2.title = "Promoted Run".into();
    s2.archived = Some(Archived::ByHand);
    s2.archived_at_ms = Some(now_ms());
    let (link, _) = gw.link(worker);
    gw.report(
        worker,
        link,
        vec![
            meh_link::api::Report::Thread {
                thread: thread_hidden,
                target: ThreadTarget::Project(project),
                summary: Box::new(s1),
            },
            meh_link::api::Report::Thread {
                thread: thread_promoted,
                target: ThreadTarget::Project(project),
                summary: Box::new(s2),
            },
        ],
    )
    .unwrap();

    let index = gw.index();
    assert!(index.threads[&thread_hidden].is_hidden_automation());
    assert_eq!(index.threads[&thread_hidden].summary.parent, None);

    let listed_set = ListedThreads::new(&index, now_ms());
    assert!(!listed_set.contains(thread_hidden));
    assert!(!listed_set.contains(thread_promoted));
    assert_eq!(
        recent_defaults::device(&index, ThreadTarget::Project(project)),
        None
    );
    assert!(notifications::whats_news(thread_hidden, &index.threads[&thread_hidden]).is_none());

    assert!(may_access_space(&index, worker, thread_hidden, space).is_ok());
    assert_eq!(
        meh_link::api::artifacts::root_of(&index, thread_hidden),
        space_thread
    );

    gw.with(|core| promote_automation_if_needed(core, desktop_a, thread_promoted, true))
        .unwrap();
    let after_promote = gw.index();
    assert!(!after_promote.threads[&thread_promoted].is_hidden_automation());
    assert!(
        after_promote.threads[&thread_promoted]
            .summary
            .archived
            .is_none()
    );
    assert_eq!(
        after_promote.threads[&thread_promoted].summary.parent,
        Some(space_thread)
    );
    let listed_after = ListedThreads::new(&after_promote, now_ms());
    assert!(listed_after.contains(thread_promoted));
    assert!(!listed_after.contains(thread_hidden));

    at_once(delete_space(
        gw.clone(),
        caller_a,
        DeleteSpace {
            space,
            delete_children: false,
            expected_children: Some(BTreeSet::from([thread_promoted])),
        },
    ))
    .unwrap();
    let after_delete = gw.index();
    assert!(!after_delete.automations.contains_key(&aid));
    assert!(!after_delete.threads.contains_key(&thread_hidden));
    assert!(after_delete.threads.contains_key(&thread_promoted));
}

#[test]
fn concurrency_one_timeout_no_report_three_failures_auto_failed_and_quota_drift() {
    let (bench, worker, _desktop_a, project, profile, space, _space_thread) = setup_gateway();
    let gw = &bench.gateway;

    let aid = AutomationId::made_at(200);
    let make_detail = |enabled: bool| AutomationDetail {
        id: aid,
        owner: ThreadTarget::Space(space),
        definition_rev: 1,
        next_run_ms: Some(1),
        active_run: None,
        definition: AutomationDefinition {
            name: "Watchdog".into(),
            prompt: "Watch".into(),
            schedule: AutomationSchedule::Interval {
                every_ms: 3_600_000,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 3_600_000,
                active_hours: None,
                timezone: "UTC".into(),
                profile: Some(profile),
                model: None,
                effort: None,
                on: Where::Computer { id: worker },
                target_project: Some(project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled,
            paused_reason: None,
            paused_error: None,
        },
        progress: AutomationProgress::default(),
    };

    let detail = make_detail(true);
    let run1 = AutomationRun {
        id: AutomationRunId::made_at(201),
        automation_id: aid,
        thread_id: Some(ThreadId::made_at(202)),
        worker_device_id: Some(worker),
        scheduled_for_ms: 1,
        started_at_ms: Some(1),
        finished_at_ms: None,
        lifecycle: RunLifecycle::Running,
        status: RunStatus::Running,
        summary: None,
        error: None,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };
    let run2 = AutomationRun {
        id: AutomationRunId::made_at(203),
        ..run1.clone()
    };
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::insert_automation(step, &detail)?;
            assert!(automations::reserve_run(step, &run1, &detail)?);
            assert!(!automations::reserve_run(step, &run2, &detail)?);
            Ok(())
        })
    })
    .unwrap();

    let mut d = detail.clone();
    let tid = run1.thread_id.unwrap();
    let mut done_summary = crate::test_harness::summary(profile);
    done_summary.seq = 2;
    let (link, _) = gw.link(worker);
    gw.report(
        worker,
        link,
        vec![meh_link::api::Report::Thread {
            thread: tid,
            target: ThreadTarget::Project(project),
            summary: Box::new(done_summary),
        }],
    )
    .unwrap();
    let (status, _) = determine_completed_status(&gw.index(), &d, &run1);
    assert_eq!(status, RunStatus::NoReport);

    for i in 0..3 {
        let rid = if i == 0 {
            run1.id
        } else {
            let r = AutomationRun {
                id: AutomationRunId::made_at(210 + i),
                ..run1.clone()
            };
            gw.with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    assert!(automations::reserve_run(step, &r, &d)?);
                    Ok(())
                })
            })
            .unwrap();
            r.id
        };
        let r = AutomationRun {
            id: rid,
            ..run1.clone()
        };
        gw.with(|core| {
            finish_run_in_core(
                core,
                &mut d,
                &r,
                RunStatus::NoReport,
                None,
                Some("omitted report".into()),
                1000 + i * 1000,
            )
        })
        .unwrap();
    }
    assert!(!d.definition.enabled);
    assert_eq!(d.definition.paused_reason, Some(PausedReason::AutoFailed));
    assert_eq!(d.progress.consecutive_failures, 3);

    let api_key_profile = ProfileId::made_at(29);
    bench
        .edits(|state| {
            state.profiles.insert(
                api_key_profile,
                meh_link::shared::Profile {
                    name: "Claude API".into(),
                    harness: Harness::IN_MEH[0],
                    account: Account::key("sk-test"),
                    group: None,
                },
            );
        })
        .unwrap();
    let mut worker_info_both = WorkerInfo {
        online: true,
        ..Default::default()
    };
    worker_info_both.projects.has.insert(project);
    worker_info_both.agents.profiles.insert(profile);
    worker_info_both.agents.profiles.insert(api_key_profile);
    worker_info_both.threads.hears_once = true;
    worker_info_both.threads.sets_parents = true;
    worker_info_both.threads.runs_unattended = true;
    worker_info_both.spaces.is_supported = true;
    worker_info_both.spaces.folders.insert(space);
    let (link2, _) = gw.link(worker);
    gw.report(
        worker,
        link2,
        vec![crate::test_harness::hello(worker_info_both.clone(), [])],
    )
    .unwrap();

    let now = now_ms();
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            step.show(meh_link::api::News::Quota {
                profile,
                readings: vec![Reading {
                    limit: "all".into(),
                    name: None,
                    window: "5-hour".into(),
                    used_percent: 100.0,
                    resets_at_ms: Some(now + 600_000),
                    as_of_ms: now,
                }],
            });
            Ok(())
        })
    })
    .unwrap();
    let plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &make_detail(true), now))
        .unwrap();
    assert!(matches!(plan, DispatchPlan::Quota { .. }));

    let mut auto_no_pay = make_detail(true);
    auto_no_pay.definition.envelope.profile = None;
    auto_no_pay.definition.envelope.allow_pay_per_use = false;
    let auto_plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &auto_no_pay, now))
        .unwrap();
    assert!(
        matches!(auto_plan, DispatchPlan::Quota { .. }),
        "Auto mode must not fall back to pay-per-use API key when allow_pay_per_use is false"
    );

    auto_no_pay.definition.envelope.allow_pay_per_use = true;
    let auto_pay_plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &auto_no_pay, now))
        .unwrap();
    assert!(
        matches!(auto_pay_plan, DispatchPlan::Ready(_)),
        "Auto mode may pick pay-per-use API key when allow_pay_per_use is true"
    );

    let mut old_worker_info = worker_info_both.clone();
    old_worker_info.threads.runs_unattended = false;
    let (link3, _) = gw.link(worker);
    gw.report(
        worker,
        link3,
        vec![crate::test_harness::hello(old_worker_info, [])],
    )
    .unwrap();
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            step.show(meh_link::api::News::Quota {
                profile,
                readings: vec![],
            });
            Ok(())
        })
    })
    .unwrap();
    let old_worker_plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &make_detail(true), now))
        .unwrap();
    assert!(
        matches!(old_worker_plan, DispatchPlan::Offline(ref why) if why.contains("unattended"))
    );

    let (link4, _) = gw.link(worker);
    gw.report(
        worker,
        link4,
        vec![crate::test_harness::hello(worker_info_both, [])],
    )
    .unwrap();

    let stop_run = AutomationRun {
        id: AutomationRunId::made_at(250),
        automation_id: aid,
        thread_id: Some(ThreadId::made_at(251)),
        worker_device_id: Some(worker),
        scheduled_for_ms: now,
        started_at_ms: Some(now),
        finished_at_ms: None,
        lifecycle: RunLifecycle::Running,
        status: RunStatus::Running,
        summary: None,
        error: None,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };
    let overlap_run = AutomationRun {
        id: AutomationRunId::made_at(252),
        ..stop_run.clone()
    };
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            assert!(automations::reserve_run(step, &stop_run, &d)?);
            automations::mark_run_stop_requested(step, stop_run.id)?;
            assert!(
                !automations::reserve_run(step, &overlap_run, &d)?,
                "StopRequested run must still block any new run via partial UNIQUE index"
            );
            automations::finish_run(
                step,
                stop_run.id,
                RunStatus::TimedOut,
                None,
                Some("timed out".into()),
                now,
                &d,
            )?;
            Ok(())
        })
    })
    .unwrap();

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let load = SystemLoad {
                disk: Capacity {
                    left_bytes: 100,
                    all_bytes: 100_000_000_000,
                },
                ..Default::default()
            };
            step.show(meh_link::api::News::Load { worker, load });
            Ok(())
        })
    })
    .unwrap();
    let disk_plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &make_detail(true), now))
        .unwrap();
    assert!(matches!(disk_plan, DispatchPlan::Offline(ref why) if why.contains("disk")));

    bench
        .edits(|state| {
            state.remove_profile(profile);
        })
        .unwrap();
    let after_drift = gw
        .with(|core| core.view().read(|db| automations::load_one(db, aid)))
        .unwrap()
        .unwrap();
    assert_eq!(after_drift.definition.envelope.profile, None);
    assert!(!after_drift.definition.enabled);
    assert_eq!(
        after_drift.definition.paused_reason,
        Some(PausedReason::Drift)
    );
}

#[test]
fn report_automation_run_is_idempotent_and_rejects_after_promotion() {
    let (bench, worker, desktop_a, project, profile, space, _space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let aid = AutomationId::made_at(300);
    let rid = AutomationRunId::made_at(301);
    let tid = ThreadId::made_at(302);

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let def = AutomationDefinition {
                name: "Checker".into(),
                prompt: "Check".into(),
                schedule: AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                envelope: ApprovedEnvelope {
                    min_interval_ms: 3_600_000,
                    active_hours: None,
                    timezone: "UTC".into(),
                    profile: Some(profile),
                    model: None,
                    effort: None,
                    on: Where::Anywhere,
                    target_project: Some(project),
                    allow_pay_per_use: false,
                    report_mode: ReportMode::QuietUnlessFindings,
                },
                created_by: CreatedBy::User,
                enabled: true,
                paused_reason: None,
                paused_error: None,
            };
            let detail = AutomationDetail {
                id: aid,
                owner: ThreadTarget::Space(space),
                definition_rev: 1,
                next_run_ms: Some(100),
                active_run: Some(rid),
                definition: def,
                progress: AutomationProgress::default(),
            };
            automations::insert_automation(step, &detail)?;
            let run = AutomationRun {
                id: rid,
                automation_id: aid,
                thread_id: Some(tid),
                worker_device_id: Some(worker),
                scheduled_for_ms: 1,
                started_at_ms: Some(1),
                finished_at_ms: None,
                lifecycle: RunLifecycle::Running,
                status: RunStatus::Running,
                summary: None,
                error: None,
                reviewed_at_ms: None,
                promoted_at_ms: None,
            };
            automations::reserve_run(step, &run, &detail)?;
            threads::set_automation(
                step,
                tid,
                ListedAutomation {
                    id: aid,
                    run: rid,
                    owner: ThreadTarget::Space(space),
                    promoted: false,
                },
            )?;
            Ok(())
        })
    })
    .unwrap();

    let first = gw
        .with(|core| {
            report_run_for_agent(
                core,
                tid,
                aid,
                rid,
                AutomationReportInput {
                    outcome: AutomationReportOutcome::Report,
                    summary: Some("Found 2 broken builds".into()),
                    state_json: Some(serde_json::json!({"seen": 2})),
                    next_run_in_ms: Some(1_000),
                    pause: false,
                    complete: false,
                },
            )
        })
        .unwrap();
    assert!(first.recorded);
    assert_eq!(first.status, RunStatus::Reported);
    assert!(first.next_run_ms.unwrap() >= now_ms() + 3_500_000);

    let second = gw
        .with(|core| {
            report_run_for_agent(
                core,
                tid,
                aid,
                rid,
                AutomationReportInput {
                    outcome: AutomationReportOutcome::Quiet,
                    summary: None,
                    state_json: None,
                    next_run_in_ms: None,
                    pause: false,
                    complete: false,
                },
            )
        })
        .unwrap();
    assert!(!second.recorded);
    assert_eq!(second.status, RunStatus::Reported);

    let mut sum = crate::test_harness::summary(profile);
    sum.seq = 1;
    let (link, _) = gw.link(worker);
    gw.report(
        worker,
        link,
        vec![meh_link::api::Report::Thread {
            thread: tid,
            target: ThreadTarget::Project(project),
            summary: Box::new(sum),
        }],
    )
    .unwrap();
    gw.with(|core| promote_automation_if_needed(core, desktop_a, tid, false))
        .unwrap();
    let after_promote = gw
        .with(|core| {
            report_run_for_agent(
                core,
                tid,
                aid,
                rid,
                AutomationReportInput {
                    outcome: AutomationReportOutcome::Quiet,
                    summary: None,
                    state_json: None,
                    next_run_in_ms: None,
                    pause: false,
                    complete: false,
                },
            )
        })
        .unwrap_err();
    assert!(after_promote.to_string().contains("promoted"));
}

#[test]
fn review_fixes_dismiss_inflight_hidden_spaces_adopt_guard_and_promoted_completion() {
    let (bench, worker, desktop_a, project, profile, space, space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let aid = AutomationId::made_at(400);
    let rid = AutomationRunId::made_at(401);
    let tid = ThreadId::made_at(402);

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let detail = AutomationDetail {
                id: aid,
                owner: ThreadTarget::Space(space),
                definition_rev: 1,
                next_run_ms: Some(100),
                active_run: Some(rid),
                definition: AutomationDefinition {
                    name: "Guard Check".into(),
                    prompt: "Check".into(),
                    schedule: AutomationSchedule::Interval {
                        every_ms: 3_600_000,
                    },
                    active_hours: None,
                    envelope: ApprovedEnvelope {
                        min_interval_ms: 3_600_000,
                        active_hours: None,
                        timezone: "UTC".into(),
                        profile: Some(profile),
                        model: None,
                        effort: None,
                        on: Where::Anywhere,
                        target_project: Some(project),
                        allow_pay_per_use: false,
                        report_mode: ReportMode::QuietUnlessFindings,
                    },
                    created_by: CreatedBy::User,
                    enabled: true,
                    paused_reason: None,
                    paused_error: None,
                },
                progress: AutomationProgress::default(),
            };
            automations::insert_automation(step, &detail)?;
            let run = AutomationRun {
                id: rid,
                automation_id: aid,
                thread_id: Some(tid),
                worker_device_id: Some(worker),
                scheduled_for_ms: 1,
                started_at_ms: Some(1),
                finished_at_ms: None,
                lifecycle: RunLifecycle::Running,
                status: RunStatus::Running,
                summary: None,
                error: None,
                reviewed_at_ms: None,
                promoted_at_ms: None,
            };
            automations::reserve_run(step, &run, &detail)?;
            threads::set_automation(
                step,
                tid,
                ListedAutomation {
                    id: aid,
                    run: rid,
                    owner: ThreadTarget::Space(space),
                    promoted: false,
                },
            )?;
            Ok(())
        })
    })
    .unwrap();

    let dismissed = gw
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                automations::dismiss_findings(step, &[rid], Some(aid), 5_000)
            })
        })
        .unwrap();
    assert!(dismissed.is_empty());
    let still_unreviewed = gw
        .with(|core| core.view().read(|db| automations::run_by_id(db, rid)))
        .unwrap()
        .unwrap();
    assert_eq!(still_unreviewed.reviewed_at_ms, None);

    let mut hidden_index = gw.index();
    assert!(hidden_index.automations.contains_key(&aid));
    crate::workflows::index_stream::HiddenSpaces::default().remove_from(&mut hidden_index);
    assert!(!hidden_index.automations.contains_key(&aid));

    let mut sum = crate::test_harness::summary(profile);
    sum.seq = 1;
    let (link, _) = gw.link(worker);
    gw.report(
        worker,
        link,
        vec![meh_link::api::Report::Thread {
            thread: tid,
            target: ThreadTarget::Project(project),
            summary: Box::new(sum),
        }],
    )
    .unwrap();
    let adopt_err = gw
        .with(|core| {
            crate::workflows::threads::reparent::adopt_thread(
                core,
                desktop_a,
                tid,
                meh_proto::event::Sender {
                    thread: space_thread,
                    title: "Launch".into(),
                },
            )
        })
        .unwrap_err();
    assert!(adopt_err.to_string().contains("unpromoted"), "{adopt_err}");

    let plain = ThreadId::made_at(77);
    let report = meh_link::api::Report::Thread {
        thread: plain,
        target: ThreadTarget::Project(project),
        summary: Box::new(crate::test_harness::summary(profile)),
    };
    gw.report(worker, link, vec![report]).unwrap();
    let hidden = meh_proto::event::Sender {
        thread: tid,
        title: "Run".into(),
    };
    let refused = gw.with(|core| {
        crate::workflows::threads::reparent::adopt_thread(core, desktop_a, plain, hidden)
    });
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("can't coordinate"), "{why}");

    gw.with(|core| promote_automation_if_needed(core, desktop_a, tid, false))
        .unwrap();
    let promoted_run = gw
        .with(|core| core.view().read(|db| automations::run_by_id(db, rid)))
        .unwrap()
        .unwrap();
    let detail = gw
        .with(|core| core.view().read(|db| automations::load_one(db, aid)))
        .unwrap()
        .unwrap();
    let (status, err) = determine_completed_status(&gw.index(), &detail, &promoted_run);
    assert_eq!(status, RunStatus::Quiet);
    assert_eq!(err, None);
}

#[tokio::test]
async fn rolling_upgrade_old_worker_skipped_format_2_refused_and_phone_scope() {
    let (bench, new_worker, desktop_a, project, profile, space, space_thread) = setup_gateway();
    let gw = &bench.gateway;

    let old_worker = crate::test_harness::Worker::joins(gw, 9).id;
    let phone = joins(gw, 19, "phone", DeviceKind::Phone);
    bench
        .edits(|state| {
            if let Some(d) = state.devices.get_mut(&new_worker) {
                d.tags.insert("ci".into());
            }
            if let Some(d) = state.devices.get_mut(&old_worker) {
                d.tags.insert("ci".into());
            }
        })
        .unwrap();

    let mut old_info = WorkerInfo {
        online: true,
        ..Default::default()
    };
    old_info.projects.has.insert(project);
    old_info.agents.profiles.insert(profile);
    old_info.threads.hears_once = true;
    old_info.threads.sets_parents = true;
    old_info.threads.runs_unattended = false;
    old_info.spaces.is_supported = true;
    old_info.spaces.folders.insert(space);
    let (old_link, mut old_rx) = gw.link(old_worker);
    gw.report(
        old_worker,
        old_link,
        vec![crate::test_harness::hello(old_info, [])],
    )
    .unwrap();

    let make_detail = |on: Where| AutomationDetail {
        id: AutomationId::made_at(500),
        owner: ThreadTarget::Space(space),
        definition_rev: 1,
        next_run_ms: Some(100),
        active_run: None,
        definition: AutomationDefinition {
            name: "Compat Check".into(),
            prompt: "Check".into(),
            schedule: AutomationSchedule::Interval {
                every_ms: 3_600_000,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 3_600_000,
                active_hours: None,
                timezone: "UTC".into(),
                profile: Some(profile),
                model: None,
                effort: None,
                on,
                target_project: Some(project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled: true,
            paused_reason: None,
            paused_error: None,
        },
        progress: AutomationProgress::default(),
    };

    let now = now_ms();
    let anywhere_plan = gw
        .with(|core| pick_dispatch_plan(&core.view(), &make_detail(Where::Anywhere), now))
        .unwrap();
    match anywhere_plan {
        DispatchPlan::Ready(ready) => assert_eq!(
            ready.device, new_worker,
            "placement must skip old worker with runs_unattended=false and pick new worker"
        ),
        other => panic!(
            "expected Ready(new_worker), got different plan: {}",
            matches!(other, DispatchPlan::Offline(_))
        ),
    }

    let tag_plan = gw
        .with(|core| {
            pick_dispatch_plan(
                &core.view(),
                &make_detail(Where::Tag { tag: "ci".into() }),
                now,
            )
        })
        .unwrap();
    match tag_plan {
        DispatchPlan::Ready(ready) => assert_eq!(
            ready.device, new_worker,
            "tag placement must skip old worker with runs_unattended=false"
        ),
        _ => panic!("expected Ready(new_worker) for tag placement"),
    }

    let pinned_old = make_detail(Where::Computer { id: old_worker });
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::insert_automation(step, &pinned_old)
        })
    })
    .unwrap();
    while old_rx.try_recv().is_ok() {}
    let run_err = super::dispatch::run_now(gw, pinned_old.id)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        run_err.contains("unattended"),
        "run_now pinned to old worker must refuse cleanly, got: {run_err}"
    );
    if let Ok(msg) = old_rx.try_recv() {
        panic!("gateway must never send orders to an old worker on failed run_now, got {msg:?}");
    }
    assert_eq!(
        gw.with(|core| core
            .view()
            .read(|db| automations::active_run(db, pinned_old.id)))
            .unwrap(),
        None,
        "failed dispatch to old worker must not leave an active run reserved"
    );

    let input = CreateAutomationInput {
        owner: ThreadTarget::Space(space),
        name: "Format 3 Request".into(),
        prompt: "Watch CI".into(),
        schedule: AutomationSchedule::Interval {
            every_ms: 3_600_000,
        },
        active_hours: None,
        min_interval_ms: Some(3_600_000),
        timezone: Some("UTC".into()),
        profile: Some(profile),
        model: None,
        effort: None,
        on: Where::Anywhere,
        target_project: Some(project),
        allow_pay_per_use: false,
        report_mode: ReportMode::QuietUnlessFindings,
        enabled: true,
    };
    let answer = gw
        .with(|core| {
            propose_create_for_agent(core, space_thread, "call-format-check".into(), input)
        })
        .unwrap();
    let perm_id = answer.permission.expect("should create waiting permission");
    let listed_perm = gw.index().permissions[&perm_id].clone();
    assert_eq!(listed_perm.format, 3);
    assert_eq!(listed_perm.may_approve(|_| true), MayApprove::Yes);
    let mut future_perm = listed_perm.clone();
    future_perm.format = FORMAT + 1;
    assert_eq!(
        future_perm.may_approve(|_| true),
        MayApprove::NeedsANewerApp
    );

    let desktop_caller = gw
        .lets_in(
            desktop_a,
            &[Scope::Admin, Scope::Manage, Scope::Operate, Scope::Read],
        )
        .unwrap();
    let question = get_permission(
        gw.clone(),
        desktop_caller.clone(),
        GetPermission {
            permission: perm_id,
        },
    )
    .await
    .unwrap();
    let old_format_err = approve_permission(
        gw.clone(),
        desktop_caller,
        ApprovePermission {
            permission: perm_id,
            hash: question.hash,
            format: 2,
            leaves_out: BTreeSet::new(),
            automation: None,
        },
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        old_format_err.contains("Update meh"),
        "old FORMAT=2 client approval must be refused cleanly, got: {old_format_err}"
    );

    use meh_link::api::Endpoint as _;
    assert!(
        gw.lets_in(
            phone,
            &[meh_link::api::automations::DismissAutomationFindings::SCOPE]
        )
        .is_ok(),
        "Phone must be allowed to dismiss automation findings (Scope::Operate)"
    );
    assert!(
        gw.lets_in(phone, &[meh_link::api::automations::GetAutomation::SCOPE])
            .is_ok(),
        "Phone must be allowed to read automations (Scope::Read)"
    );
    assert!(
        gw.lets_in(
            phone,
            &[meh_link::api::automations::ListAutomationRuns::SCOPE]
        )
        .is_ok(),
        "Phone must be allowed to list automation runs (Scope::Read)"
    );
    let read_only_script = joins(gw, 20, "script-ro", DeviceKind::Script);
    bench
        .edits(|state| {
            if let Some(d) = state.devices.get_mut(&read_only_script) {
                d.may = Some(BTreeSet::from(["read".into()]));
            }
        })
        .unwrap();
    assert!(
        gw.lets_in(
            read_only_script,
            &[meh_link::api::automations::DismissAutomationFindings::SCOPE]
        )
        .is_err(),
        "Script without Operate scope must not be allowed to dismiss automation findings"
    );
    for admin_scope in [
        meh_link::api::automations::CreateAutomation::SCOPE,
        meh_link::api::automations::UpdateAutomation::SCOPE,
        meh_link::api::automations::DeleteAutomation::SCOPE,
        meh_link::api::automations::RunAutomation::SCOPE,
    ] {
        assert!(
            gw.lets_in(phone, &[admin_scope]).is_err(),
            "Phone must not be allowed admin automation mutation scope {admin_scope:?}"
        );
    }
}

#[test]
fn dismiss_findings_clears_skipped_drift_runs_by_id_and_by_automation() {
    let (bench, _worker, _desktop, project, profile, space, _space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let aid = AutomationId::made_at(600);
    let drift_run_1 = AutomationRunId::made_at(601);
    let drift_run_2 = AutomationRunId::made_at(602);
    let detail = AutomationDetail {
        id: aid,
        owner: ThreadTarget::Space(space),
        definition_rev: 1,
        next_run_ms: None,
        active_run: None,
        definition: AutomationDefinition {
            name: "Drift Check".into(),
            prompt: "Check".into(),
            schedule: AutomationSchedule::Interval {
                every_ms: 3_600_000,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 3_600_000,
                active_hours: None,
                timezone: "UTC".into(),
                profile: Some(profile),
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: Some(project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled: false,
            paused_reason: Some(PausedReason::Drift),
            paused_error: Some("Pinned profile signed out".into()),
        },
        progress: AutomationProgress::default(),
    };
    let make_drift = |id| AutomationRun {
        id,
        automation_id: aid,
        thread_id: None,
        worker_device_id: None,
        scheduled_for_ms: 1_000,
        started_at_ms: None,
        finished_at_ms: Some(1_001),
        lifecycle: RunLifecycle::Finished,
        status: RunStatus::SkippedDrift,
        summary: None,
        error: Some("Pinned profile signed out".into()),
        reviewed_at_ms: None,
        promoted_at_ms: None,
    };

    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::insert_automation(step, &detail)?;
            automations::insert_finished_skip_run(step, &make_drift(drift_run_1), &detail)?;
            automations::insert_finished_skip_run(step, &make_drift(drift_run_2), &detail)?;
            Ok(())
        })
    })
    .unwrap();
    assert!(gw.index().automation_findings.contains_key(&drift_run_1));
    assert!(gw.index().automation_findings.contains_key(&drift_run_2));

    let dismissed_one = gw
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                automations::dismiss_findings(step, &[drift_run_1], None, 2_000)
            })
        })
        .unwrap();
    assert_eq!(dismissed_one, vec![drift_run_1]);
    assert!(!gw.index().automation_findings.contains_key(&drift_run_1));
    assert!(gw.index().automation_findings.contains_key(&drift_run_2));

    let dismissed_all = gw
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                automations::dismiss_findings(step, &[], Some(aid), 3_000)
            })
        })
        .unwrap();
    assert_eq!(dismissed_all, vec![drift_run_2]);
    assert!(!gw.index().automation_findings.contains_key(&drift_run_2));
}

#[tokio::test]
async fn prune_old_runs_exempts_artifact_owning_run_without_promoting() {
    use crate::workflows::artifacts::create as create_artifact;
    use meh_link::{api::artifacts::CreateArtifactRequest, pairing::Bytes};
    use meh_proto::artifact::{ArtifactKind, INDEX_HTML};
    use std::collections::BTreeMap;

    let (bench, worker, _desktop, project, profile, _space, _space_thread) = setup_gateway();
    let gw = &bench.gateway;
    let aid = AutomationId::made_at(700);
    let detail = AutomationDetail {
        id: aid,
        owner: ThreadTarget::Project(project),
        definition_rev: 1,
        next_run_ms: None,
        active_run: None,
        definition: AutomationDefinition {
            name: "Daily Dashboard".into(),
            prompt: "Update".into(),
            schedule: AutomationSchedule::Interval {
                every_ms: 86_400_000,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 3_600_000,
                active_hours: None,
                timezone: "UTC".into(),
                profile: Some(profile),
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: Some(project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled: true,
            paused_reason: None,
            paused_error: None,
        },
        progress: AutomationProgress::default(),
    };

    let mut run_threads = Vec::new();
    gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::insert_automation(step, &detail)?;
            for i in 0u64..202 {
                let rid = AutomationRunId::made_at(1000 + i);
                let tid = ThreadId::made_at(2000 + i);
                run_threads.push((rid, tid));
                let run = AutomationRun {
                    id: rid,
                    automation_id: aid,
                    thread_id: Some(tid),
                    worker_device_id: Some(worker),
                    scheduled_for_ms: 1000 + i,
                    started_at_ms: Some(1000 + i),
                    finished_at_ms: Some(1001 + i),
                    lifecycle: RunLifecycle::Finished,
                    status: RunStatus::Quiet,
                    summary: None,
                    error: None,
                    reviewed_at_ms: None,
                    promoted_at_ms: None,
                };
                automations::insert_finished_skip_run(step, &run, &detail)?;
                let mut s = crate::test_harness::summary(profile);
                s.archived = Some(Archived::ByHand);
                s.archived_at_ms = Some(1001 + i);
                let mut listed = meh_link::api::Listed::new(worker, project, s);
                listed.automation = Some(ListedAutomation {
                    id: aid,
                    run: rid,
                    owner: ThreadTarget::Project(project),
                    promoted: false,
                });
                step.show(meh_link::api::News::Thread {
                    thread: tid,
                    listed: Box::new(listed),
                });
            }
            Ok(())
        })
    })
    .unwrap();

    let _art_worker = crate::test_harness::artifact_worker::ArtifactWorkerHandle::spawn_for_device(
        gw.clone(),
        worker,
    );
    let (art_run_id, art_thread) = run_threads[0];
    let (plain_run_id, plain_thread) = run_threads[1];
    let art = create_artifact(
        gw,
        worker,
        &CreateArtifactRequest {
            thread: art_thread,
            kind: ArtifactKind::Widget,
            name: "Daily Metric".into(),
            icon: None,
            files: BTreeMap::from([(INDEX_HTML.to_owned(), Bytes(b"<h1>Metric</h1>".to_vec()))]),
            initial_state: None,
            idempotency_key: None,
        },
        |_| Ok(()),
    )
    .await
    .unwrap()
    .summary
    .id;

    super::prune_old_runs(gw).await;

    let idx = gw.index();
    assert!(
        idx.threads.contains_key(&art_thread),
        "artifact-owning automation run thread must be exempt from pruning"
    );
    assert!(
        idx.threads[&art_thread].is_hidden_automation(),
        "exempted run must remain unpromoted"
    );
    assert!(idx.artifacts.contains_key(&art));
    assert!(
        !idx.threads.contains_key(&plain_thread),
        "non-artifact old run should be pruned"
    );

    let (art_run_kept, plain_run_kept) = gw
        .with(|core| {
            core.view().read(|db| {
                Ok((
                    automations::run_by_id(db, art_run_id)?.is_some(),
                    automations::run_by_id(db, plain_run_id)?.is_some(),
                ))
            })
        })
        .unwrap();
    assert!(
        art_run_kept,
        "automation_runs row must be preserved for artifact-owning run"
    );
    assert!(!plain_run_kept, "pruned run row should be removed");
}

fn every_hour(id: AutomationId, owner: ThreadTarget, project: ProjectId) -> AutomationDetail {
    AutomationDetail {
        id,
        owner,
        definition_rev: 1,
        next_run_ms: Some(now_ms()),
        active_run: None,
        definition: AutomationDefinition {
            name: "Checker".into(),
            prompt: "Check".into(),
            schedule: AutomationSchedule::Interval {
                every_ms: 3_600_000,
            },
            active_hours: None,
            envelope: ApprovedEnvelope {
                min_interval_ms: 300_000,
                active_hours: None,
                timezone: "UTC".into(),
                profile: None,
                model: None,
                effort: None,
                on: Where::Anywhere,
                target_project: Some(project),
                allow_pay_per_use: false,
                report_mode: ReportMode::QuietUnlessFindings,
            },
            created_by: CreatedBy::User,
            enabled: true,
            paused_reason: None,
            paused_error: None,
        },
        progress: AutomationProgress::default(),
    }
}

fn run_of(its: &AutomationDetail, thread: ThreadId, lifecycle: RunLifecycle) -> AutomationRun {
    let now = now_ms();
    AutomationRun {
        id: AutomationRunId::made_at(now),
        automation_id: its.id,
        thread_id: Some(thread),
        worker_device_id: None,
        scheduled_for_ms: now,
        started_at_ms: (lifecycle == RunLifecycle::Running).then_some(now),
        finished_at_ms: None,
        lifecycle,
        status: RunStatus::Running,
        summary: None,
        error: None,
        reviewed_at_ms: None,
        promoted_at_ms: None,
    }
}

#[test]
fn a_run_cant_take_over_the_pause_of_a_person() {
    let (bench, _, _, project, _, space, _) = setup_gateway();
    let gw = &bench.gateway;
    let thread = ThreadId::made_at(402);
    let mut detail = every_hour(AutomationId::made_at(400), space.into(), project);
    let run = run_of(&detail, thread, RunLifecycle::Running);
    let asked = AutomationReportInput {
        outcome: AutomationReportOutcome::Quiet,
        summary: None,
        state_json: None,
        next_run_in_ms: None,
        pause: true,
        complete: false,
    };
    let reply = gw.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            automations::insert_automation(step, &detail)?;
            automations::reserve_run(step, &run, &detail)?;
            detail.definition.enabled = false;
            detail.definition.paused_reason = Some(PausedReason::User);
            automations::update_automation(step, &detail)
        })?;
        report_run_for_agent(core, thread, detail.id, run.id, asked)
    });
    assert_eq!(reply.unwrap().paused_reason, Some(PausedReason::User));
}
