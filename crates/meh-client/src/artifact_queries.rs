use meh_link::api::{Index, automations::RunStatus, devices::DeviceIs};
use meh_proto::{
    id::{AutomationId, DeviceId, LivingArtifactId, ProfileId, ProjectId, SpaceId, ThreadId},
    living_artifact::{LivingArtifactScope, LivingArtifactSummary},
    ui::artifact::{
        ArtifactAutomationStatus, ArtifactAutomationView, ArtifactContextView,
        ArtifactDeviceLoadView, ArtifactDeviceStatus, ArtifactDeviceView, ArtifactIdentityView,
        ArtifactOwnerView, ArtifactPrView, ArtifactProfileView, ArtifactProjectView, ArtifactQuery,
        ArtifactQueryTopic, ArtifactQuotaView, ArtifactScopeFilter, ArtifactScopeView,
        ArtifactSpaceView, ArtifactSummaryView, ArtifactThreadPrView, ArtifactThreadState,
        ArtifactThreadView, ArtifactTopicData, ArtifactsQueryFilter, PrsQueryFilter,
        ThreadsQueryFilter,
    },
};
use std::collections::BTreeMap;

const DEFAULT_THREAD_LIMIT: usize = 100;
const MAX_THREAD_LIMIT: usize = 200;
const DEFAULT_PR_LIMIT: usize = 100;
const MAX_PR_LIMIT: usize = 200;

#[derive(Clone, Debug)]
pub struct ArtifactQueryContext {
    pub artifact: LivingArtifactSummary,
    pub thread: Option<ThreadId>,
    pub space: Option<SpaceId>,
    pub project: Option<ProjectId>,
}

pub fn context_from_index(
    index: &Index,
    artifact: LivingArtifactSummary,
    active_thread: Option<ThreadId>,
) -> ArtifactQueryContext {
    let mut space = None;
    let mut project = None;
    match artifact.scope {
        LivingArtifactScope::Space(id) => space = Some(id),
        LivingArtifactScope::Project(id) => project = Some(id),
        LivingArtifactScope::Thread(t) => {
            if let Some(listed) = index.threads.get(&t) {
                space = listed.target.space();
                project = listed.target.project();
            }
        }
        LivingArtifactScope::Global => {}
    }
    if let Some(t) = active_thread
        && let Some(listed) = index.threads.get(&t)
    {
        if space.is_none() {
            space = listed.target.space();
        }
        if project.is_none() {
            project = listed.target.project();
        }
    }
    ArtifactQueryContext {
        artifact,
        thread: active_thread,
        space,
        project,
    }
}

pub fn run_query(
    index: &Index,
    ctx: &ArtifactQueryContext,
    query: &ArtifactQuery,
    now_ms: u64,
) -> ArtifactTopicData {
    match query {
        ArtifactQuery::Context => ArtifactTopicData::Context(query_context(ctx)),
        ArtifactQuery::Devices => ArtifactTopicData::Devices(query_devices(index)),
        ArtifactQuery::Profiles => ArtifactTopicData::Profiles(query_profiles(index, now_ms)),
        ArtifactQuery::Projects => ArtifactTopicData::Projects(query_projects(index)),
        ArtifactQuery::Spaces => ArtifactTopicData::Spaces(query_spaces(index)),
        ArtifactQuery::Threads(filter) => ArtifactTopicData::Threads(query_threads(index, filter)),
        ArtifactQuery::Prs(filter) => ArtifactTopicData::Prs(query_prs(index, filter)),
        ArtifactQuery::Artifacts(filter) => {
            ArtifactTopicData::Artifacts(query_artifacts(index, ctx, filter))
        }
        ArtifactQuery::Automations => ArtifactTopicData::Automations(query_automations(index)),
    }
}

pub fn query_topic_default(
    index: &Index,
    ctx: &ArtifactQueryContext,
    topic: ArtifactQueryTopic,
    now_ms: u64,
) -> ArtifactTopicData {
    run_query(index, ctx, &ArtifactQuery::default_for(topic), now_ms)
}

fn query_context(ctx: &ArtifactQueryContext) -> ArtifactContextView {
    ArtifactContextView {
        artifact: ArtifactIdentityView {
            id: ctx.artifact.id,
            name: ctx.artifact.name.clone(),
            icon: ctx.artifact.icon.clone(),
            version: ctx.artifact.latest_version,
            scope: ArtifactScopeView::from(ctx.artifact.scope),
            has_errors: ctx.artifact.has_errors,
        },
        thread_id: ctx.thread,
        space_id: ctx.space,
        project_id: ctx.project,
    }
}

fn map_device_status(is: DeviceIs) -> ArtifactDeviceStatus {
    match is {
        DeviceIs::Online => ArtifactDeviceStatus::Online,
        DeviceIs::Restarting => ArtifactDeviceStatus::Restarting,
        DeviceIs::Offline => ArtifactDeviceStatus::Offline,
        DeviceIs::Suspended => ArtifactDeviceStatus::Suspended,
        DeviceIs::Unknown => ArtifactDeviceStatus::Unknown,
    }
}

fn query_devices(index: &Index) -> Vec<ArtifactDeviceView> {
    let mut rows: Vec<(String, DeviceId, ArtifactDeviceView)> = index
        .workers
        .iter()
        .map(|(&id, worker)| {
            let state = index.device(id);
            let name = index
                .state
                .devices
                .get(&id)
                .map(|d| d.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_string());
            let load = index.loads.get(&id).map(|l| ArtifactDeviceLoadView {
                cores: l.cores,
                cpu_percent: l.cpu_percent,
                average: l.average,
                memory_used_bytes: l.memory.all_bytes.saturating_sub(l.memory.left_bytes),
                memory_total_bytes: l.memory.all_bytes,
                disk_used_bytes: l.disk.all_bytes.saturating_sub(l.disk.left_bytes),
                disk_total_bytes: l.disk.all_bytes,
                most_turns: l.most_turns,
            });
            let row = ArtifactDeviceView {
                id,
                name: name.clone(),
                status: map_device_status(state.is),
                is_online: state.is_online(),
                seen_ms: state.seen_ms,
                system: worker.system.clone(),
                machine: worker.machine.clone(),
                tags: worker.tags.iter().cloned().collect(),
                problems_count: state.problems.len(),
                load,
            };
            (name.to_lowercase(), id, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn query_profiles(index: &Index, now_ms: u64) -> Vec<ArtifactProfileView> {
    let mut rows: Vec<(String, ProfileId, ArtifactProfileView)> = index
        .state
        .profiles
        .iter()
        .map(|(&id, profile)| {
            let state = index.profile(id, now_ms);
            let quotas = state
                .meters
                .iter()
                .map(|m| ArtifactQuotaView {
                    limit: m.reading.limit.clone(),
                    name: m.reading.limit_name().to_owned(),
                    window: m.reading.window.clone(),
                    used_percent: m.reading.used_percent,
                    left_percent: m.left_percent,
                    resets_at_ms: m.reading.resets_at_ms,
                    as_of_ms: m.reading.as_of_ms,
                })
                .collect();
            let row = ArtifactProfileView {
                id,
                name: profile.name.clone(),
                harness: profile.harness.name().to_owned(),
                group: profile.group.clone(),
                needs_sign_in: state.needs_sign_in,
                quotas,
            };
            (profile.name.to_lowercase(), id, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn sanitize_remote(remote: &str) -> String {
    if let Some((scheme, rest)) = remote.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some((_, host)) = authority.rsplit_once('@') {
            return format!("{scheme}://{host}{tail}");
        }
        return remote.to_owned();
    }
    if let Some((before_at, after_at)) = remote.split_once('@')
        && !before_at.contains('/')
        && after_at.contains(':')
    {
        return after_at.to_owned();
    }
    remote.to_owned()
}

fn query_projects(index: &Index) -> Vec<ArtifactProjectView> {
    let mut devices_by_project: BTreeMap<ProjectId, Vec<DeviceId>> = BTreeMap::new();
    for (&device_id, worker) in &index.workers {
        for &project_id in &worker.projects.has {
            devices_by_project
                .entry(project_id)
                .or_default()
                .push(device_id);
        }
    }
    let mut rows: Vec<(String, ProjectId, ArtifactProjectView)> = index
        .state
        .projects
        .iter()
        .map(|(&id, project)| {
            let row = ArtifactProjectView {
                id,
                name: project.name.clone(),
                group: project.group.clone(),
                remote: project.remote.as_deref().map(sanitize_remote),
                is_for_chats: project.is_for_chats,
                is_folder: project.is_folder,
                devices: devices_by_project.remove(&id).unwrap_or_default(),
            };
            (project.name.to_lowercase(), id, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn query_spaces(index: &Index) -> Vec<ArtifactSpaceView> {
    let mut rows: Vec<(String, SpaceId, ArtifactSpaceView)> = index
        .spaces
        .iter()
        .filter(|(_, space)| !space.deleting)
        .map(|(&id, space)| {
            let row = ArtifactSpaceView {
                id,
                name: space.name.clone(),
                group: space.group.clone(),
                thread_id: space.thread_id,
                owner_device_id: space.owner_device_id,
                linked_projects: space.linked_projects.iter().copied().collect(),
                has_begun: space.has_begun,
                unavailable: space.unavailable,
            };
            (space.name.to_lowercase(), id, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn query_threads(index: &Index, filter: &ThreadsQueryFilter) -> Vec<ArtifactThreadView> {
    let limit = filter
        .limit
        .map(|n| n.clamp(1, MAX_THREAD_LIMIT))
        .unwrap_or(DEFAULT_THREAD_LIMIT);
    let mut rows: Vec<(u64, ThreadId, ArtifactThreadView)> = index
        .threads
        .iter()
        .filter(|(_, listed)| !listed.is_hidden_automation())
        .filter(|(_, listed)| filter.include_archived || listed.summary.archived.is_none())
        .filter(|(_, listed)| {
            if let Some(p) = filter.project
                && listed.target.project() != Some(p)
            {
                return false;
            }
            if let Some(s) = filter.space
                && listed.target.space() != Some(s)
            {
                return false;
            }
            if let Some(d) = filter.device
                && listed.worker != d
            {
                return false;
            }
            if let Some(st) = filter.state
                && ArtifactThreadState::from(listed.status.state()) != st
            {
                return false;
            }
            true
        })
        .map(|(&id, listed)| {
            let pr = listed.summary.pr.as_ref().map(|pr| ArtifactThreadPrView {
                number: pr.number,
                title: pr.title.clone(),
                state: pr.state,
                url: pr.url.clone(),
            });
            let row = ArtifactThreadView {
                id,
                title: listed.summary.title.clone(),
                state: ArtifactThreadState::from(listed.status.state()),
                project: listed.target.project(),
                space: listed.target.space(),
                device: listed.worker,
                profile: listed.summary.profile,
                model: listed.summary.choice.model.clone(),
                parent: listed.summary.parent,
                pinned: listed.summary.pinned,
                unread: listed.summary.unread.is_some(),
                archived: listed.summary.archived.is_some(),
                is_sandboxed: listed.summary.is_sandboxed,
                updated_at_ms: listed.summary.last_active_ms,
                pr,
            };
            (listed.summary.last_active_ms, id, row)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    rows.truncate(limit);
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn query_prs(index: &Index, filter: &PrsQueryFilter) -> Vec<ArtifactPrView> {
    let limit = filter
        .limit
        .map(|n| n.clamp(1, MAX_PR_LIMIT))
        .unwrap_or(DEFAULT_PR_LIMIT);
    let mut rows: Vec<(u64, String, ArtifactPrView)> = index
        .prs
        .iter()
        .filter(|(_, pr)| filter.state.is_none_or(|wanted| pr.state == wanted))
        .map(|(id, pr)| {
            let id_str = id.to_string();
            let row = ArtifactPrView {
                id: id_str.clone(),
                number: pr.number,
                title: pr.title.clone(),
                url: pr.url.clone(),
                state: pr.state,
                status: pr.status,
                size: pr.size,
            };
            (pr.number, id_str, row)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    rows.truncate(limit);
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn query_artifacts(
    index: &Index,
    ctx: &ArtifactQueryContext,
    filter: &ArtifactsQueryFilter,
) -> Vec<ArtifactSummaryView> {
    let mut rows: Vec<(u64, LivingArtifactId, ArtifactSummaryView)> = index
        .living_artifacts
        .values()
        .filter(|summary| filter.include_archived || summary.archived_at_ms.is_none())
        .filter(|summary| match filter.scope {
            None | Some(ArtifactScopeFilter::All) => true,
            Some(ArtifactScopeFilter::Current) => match summary.scope {
                LivingArtifactScope::Thread(t) => ctx.thread == Some(t),
                LivingArtifactScope::Space(s) => ctx.space == Some(s),
                LivingArtifactScope::Project(p) => ctx.project == Some(p),
                LivingArtifactScope::Global => false,
            },
            Some(ArtifactScopeFilter::Thread) => {
                matches!(summary.scope, LivingArtifactScope::Thread(_))
            }
            Some(ArtifactScopeFilter::Space) => {
                matches!(summary.scope, LivingArtifactScope::Space(_))
            }
            Some(ArtifactScopeFilter::Project) => {
                matches!(summary.scope, LivingArtifactScope::Project(_))
            }
            Some(ArtifactScopeFilter::Global) => {
                matches!(summary.scope, LivingArtifactScope::Global)
            }
        })
        .map(|summary| {
            let row = ArtifactSummaryView {
                id: summary.id,
                name: summary.name.clone(),
                icon: summary.icon.clone(),
                scope: ArtifactScopeView::from(summary.scope),
                version: summary.latest_version,
                updated_at_ms: summary.updated_at_ms,
                has_errors: summary.has_errors,
                archived: summary.archived_at_ms.is_some(),
                pinned: index.state.artifacts_pinned.get(&summary.id) == Some(&true),
            };
            (summary.updated_at_ms, summary.id, row)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn map_run_status(status: RunStatus) -> ArtifactAutomationStatus {
    match status {
        RunStatus::Starting => ArtifactAutomationStatus::Starting,
        RunStatus::Running => ArtifactAutomationStatus::Running,
        RunStatus::Quiet => ArtifactAutomationStatus::Quiet,
        RunStatus::Reported => ArtifactAutomationStatus::Reported,
        RunStatus::NoReport => ArtifactAutomationStatus::NoReport,
        RunStatus::Failed => ArtifactAutomationStatus::Failed,
        RunStatus::TimedOut => ArtifactAutomationStatus::TimedOut,
        RunStatus::SkippedBusy => ArtifactAutomationStatus::SkippedBusy,
        RunStatus::SkippedOffline => ArtifactAutomationStatus::SkippedOffline,
        RunStatus::SkippedQuota => ArtifactAutomationStatus::SkippedQuota,
        RunStatus::SkippedDrift => ArtifactAutomationStatus::SkippedDrift,
        RunStatus::Unknown => ArtifactAutomationStatus::Unknown,
    }
}

fn query_automations(index: &Index) -> Vec<ArtifactAutomationView> {
    let mut findings_by_auto: BTreeMap<AutomationId, usize> = BTreeMap::new();
    for finding in index.automation_findings.values() {
        *findings_by_auto.entry(finding.automation_id).or_default() += 1;
    }
    let mut rows: Vec<(String, AutomationId, ArtifactAutomationView)> = index
        .automations
        .values()
        .map(|auto| {
            let row = ArtifactAutomationView {
                id: auto.id,
                name: auto.name.clone(),
                enabled: auto.enabled,
                owner: ArtifactOwnerView::from(auto.owner),
                last_status: auto.last_status.map(map_run_status),
                last_started_at_ms: auto.last_started_at_ms,
                next_run_ms: auto.next_run_ms,
                consecutive_failures: auto.consecutive_failures,
                findings_count: findings_by_auto.get(&auto.id).copied().unwrap_or(0),
            };
            (auto.name.to_lowercase(), auto.id, row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{Listed, WorkerInfo, spaces::SpaceSummary},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile, Project},
        system_load::{Capacity, SystemLoad},
    };
    use meh_proto::{
        living_artifact::LivingArtifactKind,
        profile::{Account, Harness},
        quota::Reading,
        thread::ThreadTarget,
    };
    use serde_json::json;

    #[test]
    fn queries_devices_profiles_projects_spaces_threads_and_context_with_typed_views() {
        let mut index = Index::default();
        let dev = DeviceId::made_at(1);
        let proj = ProjectId::made_at(2);
        let space = SpaceId::made_at(3);
        let prof = ProfileId::made_at(4);
        let thread = ThreadId::made_at(5);
        let art_id = LivingArtifactId::made_at(6);

        index.state.devices.insert(
            dev,
            Device::new(
                "Truckee".into(),
                DeviceKind::Computer,
                DeviceKey::generate().public(),
            ),
        );
        let mut worker = WorkerInfo {
            online: true,
            system: "linux".into(),
            ..WorkerInfo::default()
        };
        worker.projects.has.insert(proj);
        index.workers.insert(dev, worker);
        index.loads.insert(
            dev,
            SystemLoad {
                cores: 16,
                cpu_percent: 42,
                average: 2.5,
                memory: Capacity {
                    left_bytes: 16_000,
                    all_bytes: 64_000,
                },
                disk: Capacity {
                    left_bytes: 100_000,
                    all_bytes: 500_000,
                },
                most_turns: 4,
            },
        );
        index.state.profiles.insert(
            prof,
            Profile {
                name: "Claude Main".into(),
                harness: Harness::ClaudeCode,
                account: Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: Some("work".into()),
            },
        );
        index.quotas.insert(
            prof,
            vec![Reading {
                limit: "five_hour".into(),
                name: Some("5h".into()),
                window: "5-hour".into(),
                used_percent: 25.0,
                resets_at_ms: Some(9_999_999),
                as_of_ms: 1_000,
            }],
        );
        index.state.projects.insert(
            proj,
            Project {
                name: "meh".into(),
                remote: Some("https://token:ghp_secret@github.com/dcramer/meh.git".into()),
                ..Project::default()
            },
        );
        index.spaces.insert(
            space,
            SpaceSummary {
                thread_id: thread,
                owner_device_id: dev,
                name: "Songs of Syx".into(),
                group: None,
                icon: None,
                linked_projects: [proj].into_iter().collect(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 1,
            },
        );
        let mut summary = meh_testing::thread_summary("Megacity", prof, 5_000);
        summary.choice.model = "claude-opus".into();
        index.threads.insert(
            thread,
            Listed::new(dev, ThreadTarget::Space(space), summary),
        );

        let art_summary = LivingArtifactSummary {
            id: art_id,
            kind: LivingArtifactKind::Widget,
            scope: LivingArtifactScope::Space(space),
            name: "Megacity Map".into(),
            icon: Some("map".into()),
            latest_version: 2,
            state_schema_version: 1,
            state_rev: 3,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1_000,
            updated_at_ms: 5_000,
            archived_at_ms: None,
        };
        index.living_artifacts.insert(art_id, art_summary.clone());

        let ctx = context_from_index(&index, art_summary, Some(thread));

        let ArtifactTopicData::Devices(devices) =
            query_topic_default(&index, &ctx, ArtifactQueryTopic::Devices, 2_000)
        else {
            panic!("expected devices");
        };
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Truckee");
        assert_eq!(devices[0].load.as_ref().unwrap().cpu_percent, 42);
        assert_eq!(devices[0].load.as_ref().unwrap().memory_used_bytes, 48_000);

        let ArtifactTopicData::Profiles(profiles) =
            query_topic_default(&index, &ctx, ArtifactQueryTopic::Profiles, 2_000)
        else {
            panic!("expected profiles");
        };
        assert_eq!(profiles[0].name, "Claude Main");
        assert_eq!(profiles[0].quotas[0].left_percent, Some(75.0));

        let ArtifactTopicData::Projects(projects) =
            query_topic_default(&index, &ctx, ArtifactQueryTopic::Projects, 2_000)
        else {
            panic!("expected projects");
        };
        assert_eq!(projects[0].name, "meh");
        assert_eq!(
            projects[0].remote.as_deref(),
            Some("https://github.com/dcramer/meh.git")
        );
        assert_eq!(projects[0].devices, vec![dev]);

        let ArtifactTopicData::Spaces(spaces) =
            query_topic_default(&index, &ctx, ArtifactQueryTopic::Spaces, 2_000)
        else {
            panic!("expected spaces");
        };
        assert_eq!(spaces[0].name, "Songs of Syx");

        let thread_query = ArtifactQuery::from_parts(
            ArtifactQueryTopic::Threads,
            json!({"space": space.to_string()}),
        )
        .unwrap();
        let ArtifactTopicData::Threads(threads) = run_query(&index, &ctx, &thread_query, 2_000)
        else {
            panic!("expected threads");
        };
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].title, "Megacity");

        let ArtifactTopicData::Context(art_ctx) =
            query_topic_default(&index, &ctx, ArtifactQueryTopic::Context, 2_000)
        else {
            panic!("expected context");
        };
        assert_eq!(art_ctx.artifact.name, "Megacity Map");
        assert_eq!(art_ctx.space_id, Some(space));

        assert!(
            ArtifactQuery::from_parts(ArtifactQueryTopic::Threads, json!({"bogus_field": 1}))
                .is_err()
        );
    }
}
