use super::{Gets, Query, Reads, Result, Version};
use crate::{
    connectors::state,
    link::BoxFuture,
    provider_keys::{ends_of, what_models_depend_on},
};
use meh_link::api::devices::GetCloneFolders;
use meh_link::api::devices::GetIndex;
use meh_link::api::gateway_migration::{CheckGateway, MoveBlockers};
use meh_link::api::permissions::{GetPermission, ReadRequestedSkill, ReadRequestedSkillFile};
use meh_link::api::profiles::GetAccounts;
use meh_link::api::project_guide::GetGuideFile;
use meh_link::api::project_guide::GetGuidePart;
use meh_link::api::projects::GetProjectOffers;
use meh_link::api::projects::GetUnstarted;
use meh_link::api::skill_sources::ReadSkill;
use meh_link::api::skill_sources::ReadSkillFile;
use meh_link::api::skills::GetThreadSkills;
use meh_link::api::skills::{GetChatSkills, GetProjectSkills};
use meh_link::api::threads::GetThread;
use meh_link::api::threads::ListScreens;
use meh_link::api::threads::ListTurns;
use meh_link::api::threads::LookInFolder;
use meh_link::api::threads::ReadTurn;
use meh_link::api::threads::SearchTitles;
use meh_link::api::threads::{FindInThread, ListEvents, ListThreads};
use meh_link::api::updates::GetBuildPart;
use meh_link::api::updates::GetBuildsToJoin;
use meh_link::api::views::ReadThreadDetails;
use meh_link::{
    api::{
        Index,
        activity::GetActivity,
        artifacts::{ListArtifactVersions, ReadArtifact},
        automations::{GetAutomation, ListAutomationEvents, ListAutomationRuns},
        background_jobs::{JobKey, JobKind},
        connectors::{GetConnector, GetOffers},
        devices::GetLoad,
        extensions::{GetExtension, GetExtensions},
        family,
        notifications::ListNotifications,
        project_guide::GetProjectGuide,
        provider_keys::{GetKeysCredit, GetKeysModels},
        spaces::{GetSpaceBrief, GetSpaceFiles, GetSpaceMemory},
        threads::{CountExpiring, ListArchived, ListThings},
        tools::GetConnectorTools,
        usage::{GetThreadUsage, GetUsage},
    },
    shared::ToolOwner,
};
use meh_proto::id::{SpaceId, ThreadId};
use serde::Serialize;

pub const USED_AT_MOST_EVERY_MS: u64 = 3_000;

macro_rules! known {
    ($($request:ident: |$it:ident, $index:ident| $version:expr
        $(, kept as |$kept:ident| $kept_as:expr)? $(, with $thread:expr)? $(, at most every $ms:expr)? $(, kept: $is_kept:expr)?;)*) => {
        $(
            impl Reads for $request {}

            impl Query for $request {
                type Answer = <Self as meh_link::api::Endpoint>::Answer;

                const NAME: &'static str = <Self as meh_link::api::Endpoint>::NAME;

                $(const IS_KEPT: bool = $is_kept;)?

                fn key(&self) -> String {
                    let kept_as = self.clone();
                    $(let kept_as = {
                        let $kept = &kept_as;
                        $kept_as
                    };)?
                    serde_json::to_string(&kept_as).unwrap_or_default()
                }

                fn version(&self, $index: &Index) -> Version {
                    let $it = self;
                    $version
                }

                $(fn goes_with(&self) -> Option<ThreadId> {
                    let $it = self;
                    Some($thread)
                })?

                $(fn at_most_every_ms(&self) -> u64 {
                    $ms
                })?

                fn ask(
                    &self,
                    _: &Index,
                    gets: Gets<Self::Answer>,
                ) -> BoxFuture<Result<Self::Answer>> {
                    let asked = self.clone();
                    Box::pin(async move { gets.ask(asked).await })
                }
            }
        )*
    };
}

fn seq(index: &Index, thread: ThreadId) -> Option<u64> {
    index.threads.get(&thread).map(|its| its.summary.seq)
}

fn with_those_below(index: &Index, thread: ThreadId) -> Vec<(ThreadId, Option<u64>)> {
    let below = family(&index.threads, thread);
    let all = std::iter::once(thread).chain(below);
    all.map(|it| (it, seq(index, it))).collect()
}

pub fn thread_version(index: &Index, thread: ThreadId) -> Version {
    Version::newest_of(with_those_below(index, thread))
}

fn folder_of(index: &Index, space: SpaceId) -> impl Serialize {
    let its = index.spaces.get(&space);
    let is_there = its.map(|its| {
        let is_online = index.device(its.owner_device_id).is_online();
        (its.unavailable, is_online)
    });
    let seqs = its.map(|its| with_those_below(index, its.thread_id));
    (is_there, seqs)
}

fn repositories(index: &Index) -> impl Serialize {
    let is_one = |key: &JobKey| matches!(key.of, JobKind::ExtensionRepositories | JobKind::Skills);
    let work = index.work.iter().filter(|(key, _)| is_one(key));
    let looks = work.map(|(key, its)| (key.clone(), its.trouble.clone(), its.last_ms.is_some()));
    let sources = index.skill_sources.iter();
    let skills = sources.map(|its| (its.name.clone(), its.skills.len()));
    (
        index.extension_catalogs.clone(),
        looks.collect::<Vec<_>>(),
        skills.collect::<Vec<_>>(),
    )
}

known! {
    GetAccounts: |it, index| {
        let device = index.device(it.device);
        Version::newest_of((device.is_online(), device.agents_here()))
    }, kept: false;
    GetAutomation: |it, index| {
        let its = index.automations.get(&it.automation);
        Version::newest_of((
            index.state.advanced.automations,
            its.map(|a| {
                (
                    a.definition_rev,
                    a.enabled,
                    a.paused_reason,
                    a.next_run_ms,
                    a.active_run,
                    a.last_started_at_ms,
                    a.last_status,
                    a.consecutive_failures,
                )
            }),
        ))
    };
    ListAutomationEvents: |_it, index| {
        Version::newest_of((&index.state.connectors, &index.state.extensions))
    }, kept: false;
    ListAutomationRuns: |it, index| {
        let its = index.automations.get(&it.automation);
        let findings: Vec<_> = index
            .automation_findings
            .iter()
            .filter(|(_, f)| f.automation_id == it.automation)
            .map(|(id, f)| (*id, f.status, f.promoted_at_ms))
            .collect();
        Version::newest_of((
            index.state.advanced.automations,
            its.map(|a| (a.active_run, a.last_started_at_ms, a.last_status, a.definition_rev)),
            findings,
        ))
    }, kept: false;
    GetCloneFolders: |it, index| Version::newest_of(index.device(it.device).is_online()),
        kept: false;
    GetConnector: |it, index| match state(index, it.connector) {
        Some(its) if !its.page.is_empty() => Version::of_sum(&its.page),
        _ => Version::newest(),
    };
    GetConnectorTools: |it, index| match it.connector {
        ToolOwner::Connector(id) => match index.connector_tools.get(&id) {
            Some(sum) if !sum.is_empty() => Version::of_sum(sum),
            _ => Version::newest(),
        },
        ToolOwner::Extension(id) => Version::newest_of(index.services.get(id.as_str())),
    };
    GetKeysCredit: |it, index| Version::newest_of(ends_of(&index.state, it.key));
    GetKeysModels: |it, index| Version::newest_of(what_models_depend_on(&index.state, it.key));
    GetLoad: |_it, _index| Version::newest(),
        kept as |it| GetLoad { knows_spaces: false, knows_chats: false, ..*it };
    ListArchived: |it, index| {
        let there = index.threads.iter().filter(|(_, its)| its.worker == it.device);
        let archived = there.filter_map(|(id, its)| {
            let summary = &its.summary;
            Some((id, summary.archived_at_ms?, summary.expired_at_ms))
        });
        Version::newest_of(archived.collect::<Vec<_>>())
    }, kept: false;
    GetExtension: |it, index| {
        let its = &index.extension(it.extension.as_str()).mark;
        Version::newest_of((its, repositories(index)))
    };
    GetExtensions: |_it, index| {
        let all = index.state.extension_ids();
        let marks = all.map(|id| index.extension(id).mark.clone());
        Version::newest_of((marks.collect::<Vec<_>>(), repositories(index)))
    };
    GetSpaceBrief: |it, index| {
        let its = index.spaces.get(&it.space);
        let links = its.into_iter().flat_map(|its| &its.linked_projects);
        let names = links.map(|id| index.state.project_name(*id).to_string());
        let rev = its.map(|its| its.inputs_rev);
        Version::newest_of((rev, names.collect::<Vec<_>>()))
    };
    GetSpaceMemory: |it, index| {
        let memory_hash = index
            .spaces
            .get(&it.space)
            .and_then(|its| its.memory_hash.as_deref());
        Version::newest_of((folder_of(index, it.space), memory_hash))
    }, at most every USED_AT_MOST_EVERY_MS;
    GetSpaceFiles: |it, index| {
        let files_rev = index.spaces.get(&it.space).map(|its| its.files_rev);
        Version::newest_of((folder_of(index, it.space), files_rev))
    }, at most every USED_AT_MOST_EVERY_MS;
    GetProjectGuide: |_it, _index| Version::newest();
    GetThreadUsage: |it, index| {
        Version::newest_of((with_those_below(index, it.thread), index.usage_version))
    },
        with it.thread, at most every USED_AT_MOST_EVERY_MS;
    ListNotifications: |it, index| {
        let is_first = it.after.is_none();
        let concerns = index.state.devices.iter().map(|(id, its)| (id, &its.concerns));
        let concerns = concerns.filter(|(_, all)| !all.is_empty()).collect::<Vec<_>>();
        let updated_ms = is_first.then_some(index.notifications.updated_ms);
        Version::newest_of((updated_ms, concerns))
    }, kept as |it| ListNotifications {
        knows_spaces: false,
        knows_chats: false,
        ..it.clone()
    };
}

impl Reads for GetChatSkills {
    fn read(self, link: &crate::link::Link) -> crate::link::Asked<Self::Answer> {
        if link.chats.knows_chats() {
            link.read(self)
        } else {
            link.read(self.as_project())
        }
    }
}

macro_rules! reads {
    ($($request:ident),* $(,)?) => {
        $(impl Reads for $request {})*
    };
}

reads!(
    GetProjectOffers,
    CheckGateway,
    MoveBlockers,
    CountExpiring,
    FindInThread,
    GetActivity,
    GetBuildPart,
    GetBuildsToJoin,
    GetGuideFile,
    GetGuidePart,
    GetIndex,
    GetOffers,
    GetPermission,
    GetProjectSkills,
    ReadRequestedSkill,
    ReadRequestedSkillFile,
    ReadSkill,
    ReadSkillFile,
    GetThread,
    GetThreadSkills,
    GetUnstarted,
    GetUsage,
    ListArtifactVersions,
    ListEvents,
    ListThreads,
    ListScreens,
    ListThings,
    ListTurns,
    ReadArtifact,
    ReadThreadDetails,
    LookInFolder,
    ReadTurn,
    SearchTitles,
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::DeviceId;

    #[test]
    fn a_kept_answer_is_found_by_an_app_that_knows_spaces() {
        let device = DeviceId::made_at(1);
        let load = GetLoad {
            knows_chats: true,
            device,
            knows_spaces: true,
        };
        let page = ListNotifications {
            knows_spaces: true,
            ..ListNotifications::default()
        };
        assert_eq!(load.key(), format!(r#"{{"device":"{device}"}}"#));
        assert!(!page.key().contains("knows_spaces"), "{}", page.key());
    }

    #[test]
    fn space_files_and_thread_versions_advance_on_thread_and_subthread_seq() {
        let mut bench = Bench::new();
        let (space, thread) = bench.space("Home");
        let child = bench.thread("Subtask", |s| s.parent = Some(thread));

        let files = GetSpaceFiles {
            space,
            path: "notes.md".into(),
        };
        assert_eq!(files.at_most_every_ms(), USED_AT_MOST_EVERY_MS);

        let v0 = files.version(&bench.index);
        let tv0 = thread_version(&bench.index, thread);

        bench.index.threads.get_mut(&thread).unwrap().summary.seq += 1;
        let v1 = files.version(&bench.index);
        let tv1 = thread_version(&bench.index, thread);
        assert_ne!(
            v1, v0,
            "GetSpaceFiles version must advance on space thread.seq"
        );
        assert_ne!(tv1, tv0, "thread_version must advance on thread.seq");

        bench.index.threads.get_mut(&child).unwrap().summary.seq += 1;
        let v2 = files.version(&bench.index);
        let tv2 = thread_version(&bench.index, thread);
        assert_ne!(
            v2, v1,
            "GetSpaceFiles version must advance on subthread seq"
        );
        assert_ne!(tv2, tv1, "thread_version must advance on subthread seq");
    }

    #[test]
    fn space_memory_and_files_versions_track_memory_hash_and_files_rev_independently() {
        let mut bench = Bench::new();
        let (space, thread) = bench.space("Home");
        let memory = GetSpaceMemory { space };
        let files = GetSpaceFiles {
            space,
            path: String::new(),
        };

        let m0 = memory.version(&bench.index);
        let f0 = files.version(&bench.index);

        bench.index.spaces.get_mut(&space).unwrap().memory_hash = Some("hash-1".into());
        let m1 = memory.version(&bench.index);
        let f1 = files.version(&bench.index);
        assert_ne!(m1, m0, "GetSpaceMemory must advance on memory_hash change");
        assert_eq!(
            f1, f0,
            "GetSpaceFiles must not change on memory_hash change"
        );

        bench.index.spaces.get_mut(&space).unwrap().memory_hash = Some("hash-empty".into());
        let m2 = memory.version(&bench.index);
        assert_ne!(m2, m1, "GetSpaceMemory must advance when memory clears");

        bench.index.spaces.get_mut(&space).unwrap().files_rev = 1;
        let m3 = memory.version(&bench.index);
        let f2 = files.version(&bench.index);
        assert_eq!(m3, m2, "GetSpaceMemory must not change on files_rev bump");
        assert_ne!(f2, f1, "GetSpaceFiles must advance on files_rev bump");

        bench.index.threads.get_mut(&thread).unwrap().summary.seq += 1;
        let m4 = memory.version(&bench.index);
        assert_ne!(m4, m3, "GetSpaceMemory must still advance on thread.seq");
    }
}
