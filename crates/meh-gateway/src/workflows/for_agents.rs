mod agent_gateway;
pub(crate) mod authorization;
#[cfg(test)]
mod tests;

pub use agent_gateway::AgentGateway;
pub(crate) use authorization::{may_access_existing_artifact, may_access_space, may_update_space};

use super::{
    threads::{is_below_another_project, starts_in_others},
    wanted_skills,
};
use crate::{
    Result, now_ms,
    shared::{access::is_for, legacy_chats},
};
use authorization::{may_ask, may_get, not_for_agents};
use axum::body::Body;
use meh_link::{
    api::{
        Index, Listed, PutAway, ThreadCommand, UsableProfile, WorkerRequest,
        agents::{self, EVERY_DEVICE_TAKES, Has, Offered, has},
        files::{About, GetEnclosed},
        with_families,
        worker_rpc::{self, KnownComputer, KnownThread},
    },
    placement::{self, Computer},
    rpc::{RpcError, RpcResult, answer, answer_now, fine},
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    profile::Model,
    thread::ThreadTarget,
};
use std::{collections::BTreeMap, time::Duration};

const WITHOUT_COMMITS: &str = "a thread on another device needs its parent's commits";

fn usable_models(
    index: &Index,
    asker: DeviceId,
    target: ThreadTarget,
    profile: ProfileId,
) -> Vec<Model> {
    let offered = agents::offered(index, target, profile, &Where::Anywhere);
    let its = index.state.profiles.get(&profile);
    let has_a_provider = its.is_some_and(|its| its.account.provider().is_some());
    if offered.is_empty() && !has_a_provider {
        return vec![whatever_the_agent_picks()];
    }
    let is_there = |its: &Offered| has(index, asker, profile, &its.model.id) != Has::No;
    let first = agents::first_choice(&offered, is_there).map(|its| its.model.id.clone());
    let marked = |its: Offered| Model {
        is_default: first.as_ref() == Some(&its.model.id),
        ..its.model
    };
    offered.into_iter().map(marked).collect()
}

fn whatever_the_agent_picks() -> Model {
    Model {
        id: EVERY_DEVICE_TAKES.to_owned(),
        name: EVERY_DEVICE_TAKES.to_owned(),
        description: String::new(),
        efforts: vec![],
        default_effort: None,
        is_default: true,
        is_older: false,
    }
}

pub async fn answers(agent: &AgentGateway, what: WorkerRequest) -> RpcResult {
    let device = agent.device();
    agent.read(|index| may_ask(index, device, &what))?;
    match what {
        WorkerRequest::Computers(computers) => answer_now(computers, |its| {
            fine(agent.read(|index| match its.target {
                target @ (ThreadTarget::Project(_) | ThreadTarget::Chat(_)) => {
                    known_computers(index, target)
                }
                ThreadTarget::Space(_) => vec![],
            }))
        }),
        WorkerRequest::Profiles(profiles) => answer_now(profiles, |its| {
            fine(agent.read(|index| usable_profiles(index, device, &its).into()))
        }),
        WorkerRequest::Projects(projects) => answer_now(projects, |its| {
            fine(agent.read(|index| placement::projects_beside(index, device, its.target)))
        }),
        WorkerRequest::Threads(threads) => answer_now(threads, |its| {
            fine(agent.read(|index| known_threads(index, device, &its)))
        }),
        WorkerRequest::Start(start) => {
            answer(start, async |its| start_below(agent, its).await).await
        }
        WorkerRequest::Thread(worker_rpc::Thread {
            thread,
            command,
            parcel,
        }) => {
            answer(command, async |command| match command {
                ThreadCommand::Send {
                    id, content, from, ..
                } => {
                    let sent = agent.send_message(thread, id, content, from, parcel);
                    sent.await
                }
                command => tell_thread(agent, thread, command).await,
            })
            .await
        }
        WorkerRequest::TryExtension(tries) => {
            answer(tries, |its| agent.try_extension(its.thread, its.folder)).await
        }
        WorkerRequest::ReadPanel(read) => {
            answer(read, |its| agent.read_panel(its.thread, its.panel)).await
        }
        WorkerRequest::Permission(asked) => answer(asked, |its| agent.ask_permission(its)).await,
        WorkerRequest::ReadSettings(read) => {
            answer_now(read, |its| agent.read_settings(its.thread, &its.about))
        }
        WorkerRequest::Describe(describe) => agent.describe_thread(describe).await,
        WorkerRequest::Commits(commits) => agent.commits_of(commits).await,
        WorkerRequest::Finished(finished) => agent.tell_parent(finished).await,
        WorkerRequest::Search(search) => {
            answer(search, async |its| {
                agent.search(&its.search, its.in_group_of).await
            })
            .await
        }
        WorkerRequest::Pr(pr) => {
            answer(pr, async |its| {
                let at_most = Duration::from_millis(its.at_most_ms);
                agent.pull_request(&its.pr, at_most).await
            })
            .await
        }
        WorkerRequest::OpenPr(open) => answer(open, |its| agent.open_pull_request(*its.new)).await,
        WorkerRequest::Pushed(pushed) => {
            answer_now(pushed, |its| agent.has_pushed(&its.repository, &its.branch))
        }
        WorkerRequest::ChangePr(change) => {
            answer(change, async |its| {
                agent.change_pull_request(&its.pr, its.change).await
            })
            .await
        }
        WorkerRequest::WantSkill(want) => {
            answer(want, |its| wanted_skills::wants(agent, its)).await
        }
        WorkerRequest::GitHubToken(token) => answer_now(token, |_| fine(())),
        WorkerRequest::TurnsUsed(used) => answer_now(used, |its| agent.record_turns(&its)),
        WorkerRequest::Mismatches(found) => answer_now(found, |its| agent.record_mismatches(its)),
        WorkerRequest::SpaceMemory(memory) => answer_now(memory, |its| {
            agent.take_space_memory(its.space, its.snapshot)
        }),
        WorkerRequest::ReadSpaceContext(asked) => {
            answer(asked, |its| agent.read_space_context(its)).await
        }
        WorkerRequest::ReadSpaceFile(asked) => {
            answer(asked, |its| agent.read_space_file(its)).await
        }
        WorkerRequest::UpdateSpace(asked) => answer(asked, |its| agent.update_space(its)).await,
        WorkerRequest::CreateArtifact(asked) => {
            answer(asked, |its| async move {
                let req = its.request;
                let check = |index: &Index| authorization::may_create_artifact(index, device, &req);
                agent.create_artifact(&req, check).await
            })
            .await
        }
        WorkerRequest::EditArtifact(asked) => {
            answer(asked, |its| async move {
                let req = its.request;
                let check = |index: &Index| authorization::may_edit_artifact(index, device, &req);
                agent.edit_artifact(&req, check).await
            })
            .await
        }
        WorkerRequest::ReadArtifact(asked) => {
            answer(asked, |its| async move {
                let req = its.request;
                let check = |index: &Index| authorization::may_read_artifact(index, device, &req);
                agent.read_artifact(&req, check).await
            })
            .await
        }
        WorkerRequest::MutateArtifactState(asked) => {
            answer(asked, |its| async move {
                let req = its.request;
                let check =
                    |index: &Index| authorization::may_mutate_artifact_state(index, device, &req);
                agent.mutate_artifact_state(&req, check).await
            })
            .await
        }
        WorkerRequest::ListArtifacts(asked) => answer_now(asked, |its| {
            let check =
                |index: &Index| authorization::may_list_artifacts(index, device, &its.request);
            agent.list_artifacts(&its.request, check)
        }),
        WorkerRequest::ManageArtifact(asked) => {
            answer(asked, |its| async move {
                let req = its.request;
                let check = |index: &Index| authorization::may_manage_artifact(index, device, &req);
                agent.manage_artifact(&req, check).await
            })
            .await
        }
        WorkerRequest::ListAutomations(asked) => {
            answer_now(asked, |its| agent.list_automations(its.owner))
        }
        WorkerRequest::ProposeCreateAutomation(asked) => {
            answer(asked, |its| {
                agent.propose_create_automation(its.thread, its.call, *its.request)
            })
            .await
        }
        WorkerRequest::ProposeUpdateAutomation(asked) => {
            answer(asked, |its| {
                agent.propose_update_automation(its.thread, its.call, its.automation, *its.patch)
            })
            .await
        }
        WorkerRequest::ReportAutomationRun(asked) => answer_now(asked, |its| {
            agent.report_automation_run(its.thread, its.automation, its.run, *its.report)
        }),
        WorkerRequest::ListEvents(asked) => {
            answer(asked, |its| agent.list_events(its.thread)).await
        }
        WorkerRequest::SubscribeToEvent(asked) => {
            answer(asked, |its| agent.subscribe_to_event(its)).await
        }
        WorkerRequest::EvalArtifact(asked) => {
            answer(asked, |its| {
                let for_check = WorkerRequest::EvalArtifact(its.clone());
                let check = move |index: &Index| may_ask(index, device, &for_check);
                let request = its.request;
                async move { agent.eval_artifact(&request, check).await }
            })
            .await
        }
        WorkerRequest::Measured(measured) => {
            answer_now(measured, |its| agent.record_measurements(&its))
        }
    }
}

async fn tell_thread(
    agent: &AgentGateway,
    thread: ThreadId,
    command: ThreadCommand,
) -> Result<Option<PutAway>> {
    match command {
        ThreadCommand::Stop => agent.stop_thread(thread).await,
        ThreadCommand::AnswerAsThread {
            question,
            answer,
            from,
        } => agent.answer_question(thread, question, answer, from).await,
        ThreadCommand::RenameAsThread { title, from } => {
            agent.rename_thread(thread, title, from).await
        }
        ThreadCommand::ArchiveAsThread { from } => agent.archive_thread(thread, from).await,
        ThreadCommand::SetParent { parent: Some(from) } => {
            agent.adopt_thread(thread, from).map(|()| None)
        }
        _ => Err(not_for_agents()),
    }
}

async fn start_below(agent: &AgentGateway, its: worker_rpc::Start) -> Result<DeviceId> {
    let worker_rpc::Start {
        start,
        from,
        parcel,
    } = its;
    let is_its_own = start.on == (Where::Computer { id: agent.device() });
    let is_in_another = agent.read(|index| is_below_another_project(index, &start));
    let from = from.filter(|_| !is_in_another);
    if from.is_none() && !is_in_another && !is_its_own {
        return Err(RpcError::from(WITHOUT_COMMITS).into());
    }
    agent.start_below(*start, from, parcel).await
}

fn usable_profiles(
    index: &Index,
    asker: DeviceId,
    asked: &worker_rpc::Profiles,
) -> Vec<UsableProfile> {
    let worker_rpc::Profiles { target, only } = *asked;
    if target.space().is_some() {
        return vec![];
    }
    let all = placement::profiles(index, target).into_iter();
    let all = all.filter(|(id, _)| only.is_none_or(|only| only == *id));
    let usable = |(id, devices): (ProfileId, Vec<DeviceId>)| {
        let profile = &index.state.profiles[&id];
        let models = usable_models(index, asker, target, id);
        let no_models_because = match placement::needs_a_model(index, id) {
            Some(_) => Some("no model is on"),
            None if index.models.contains_key(&id) => None,
            None => Some("no device it's signed in on has listed its models yet"),
        };
        let names = devices.iter().map(|its| index.state.device_name(*its));
        UsableProfile {
            id,
            name: index.state.name_for_agents(id).unwrap_or_default(),
            harness: profile.harness,
            devices: names.collect(),
            no_models_because: no_models_because.map(str::to_owned),
            models,
            state: index.profile(id, now_ms()).into_owned(),
        }
    };
    all.map(usable).collect()
}

pub async fn enclosed(agent: &AgentGateway, asked: GetEnclosed) -> Result<(About, Body)> {
    agent.read(|index| may_get(index, agent.device(), asked.thread))?;
    agent.enclosed(asked).await
}

fn known_computers(index: &Index, target: ThreadTarget) -> Vec<KnownComputer> {
    let all = placement::computers(index, target).into_iter();
    let known = |its: Computer| KnownComputer {
        gone_ms: index.device(its.id).seen_ms,
        streams_files: true,
        starts_in_others: starts_in_others(index, its.id),
        its,
    };
    all.map(known).collect()
}

fn known_threads(
    index: &Index,
    asker: DeviceId,
    asked: &worker_rpc::Threads,
) -> BTreeMap<ThreadId, KnownThread> {
    let is_asked = |id| asked.only.as_ref().is_none_or(|only| only.contains(id));
    let related = asked.with_families.then(|| {
        let all = index.threads.iter();
        let all = all.map(|(id, its)| (*id, (its.target, its.summary.parent)));
        with_families(&all.collect(), asked.target)
    });
    let asker_info = index.workers.get(&asker);
    let knows_spaces = asker_info.is_some_and(|info| info.spaces.is_supported);
    let knows_chats = asker_info.is_some_and(|info| info.threads.knows_chats);
    let is_related = |id| related.as_ref().is_some_and(|its| its.contains(id));
    let its = index.threads.iter();
    let is_in_reach = |id, its: ThreadTarget| {
        if its.space().is_some() && !knows_spaces {
            return false;
        }
        its == asked.target
            || asked.in_its_group && placement::shares_a_group(&index.state, asked.target, its)
            || is_related(id) && is_for(&index.state, asker, its)
    };
    let its = its.filter(|(id, listed)| {
        !listed.is_hidden_automation() && is_in_reach(id, listed.target) && is_asked(id)
    });
    let known = |(id, listed): (&ThreadId, &Listed)| {
        let known = KnownThread {
            listed: listed.clone(),
            hears_once: true,
        };
        (*id, known)
    };
    let mut all = its.map(known).collect();
    legacy_chats::reply_as_known(knows_chats, &mut all);
    all
}
