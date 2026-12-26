mod rights;

use super::{
    notifications::found_on,
    reports,
    threads::{
        GIVES_UP_AFTER, Sent, adopt_thread, is_below_another_project, passes, searches,
        sends_or_holds, starts, starts_in_others, stays_open_at_the_gateway, streams_files,
        waits_for_a_check,
    },
    views::{reads_panel, tries_extension},
    wanted_skills,
};
use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        components::{
            exports, github,
            threads::{self, has_heard_from_all},
            usage,
        },
        shared::{
            access::is_for,
            api::{LINKS_AGAIN_WITHIN, comes_back, where_it_runs},
        },
    },
    log_error, now_ms,
    thread_validation::ThreadValidationError,
};
use axum::body::Body;
use meh_link::{
    answer::{Answer, Failure, FailureKind, answer, answer_now, fine, written},
    api::{
        Ask, Index, Listed, Scope, StartThread, ThreadCommand, UsableProfile, What,
        agents::{self, EVERY_DEVICE_TAKES, Has, Offered, has},
        ask::{self, KnownComputer, KnownThread},
        files::{About, GetEnclosed},
        order, with_families,
    },
    place::{self, Computer},
    search::Searched,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, MessageId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use rights::{may_ask, may_get};
use std::{collections::BTreeMap, time::Duration};

const WITHOUT_COMMITS: &str = "a thread on another device needs its parent's commits";

fn usable_models(
    index: &Index,
    asker: DeviceId,
    project: ProjectId,
    profile: ProfileId,
) -> Vec<Model> {
    let offered = agents::offered(index, project, profile, &Where::Anywhere);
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

pub async fn answers(gateway: &Gateway, device: DeviceId, what: Ask) -> Answer {
    may_ask(gateway, device, &what)?;
    match what {
        Ask::Computers(computers) => answer_now(computers, |its| {
            fine(gateway.with(|core| known_computers(core.view().index(), its.project)))
        }),
        Ask::Profiles(profiles) => answer_now(profiles, |its| {
            let index = |view: &View| usable_profiles(view.index(), device, &its).into();
            fine(gateway.with(|core| index(&core.view())))
        }),
        Ask::Projects(projects) => answer_now(projects, |its| {
            let beside = |index: &Index| place::projects_beside(index, device, its.project);
            fine(gateway.with(|core| beside(core.view().index())))
        }),
        Ask::Threads(threads) => answer_now(threads, |its| {
            fine(gateway.with(|core| known_threads(core.view().index(), device, &its)))
        }),
        Ask::Start(start) => {
            answer(start, async |its| start_below(gateway, device, its).await).await
        }
        Ask::Thread(ask::Thread {
            thread,
            command,
            parcel,
        }) => {
            answer(command, async |command| match command {
                ThreadCommand::Send {
                    id,
                    mut content,
                    from,
                    ..
                } => {
                    content.retain(|block| {
                        !matches!(block, meh_proto::content::Block::ResourceLink { .. })
                    });
                    let sent = Sent {
                        id: id.unwrap_or_else(|| MessageId::made_at(now_ms())),
                        content,
                        from,
                        asked_by: Some(device),
                        seen: None,
                    };
                    sends_or_holds(gateway, None, thread, sent, parcel).await
                }
                ThreadCommand::AnswerAsThread { question, .. } => {
                    let is_answered = |view: &View| {
                        let index = view.index();
                        let mut held = threads::waiting_answers(index, thread).iter();
                        held.any(|its| its.question == question && threads::may_go(index, its))
                    };
                    if gateway.with(|core| is_answered(&core.view())) {
                        return Err(Failure::from(ThreadValidationError::NoQuestion).into());
                    }
                    passes(gateway, thread, command).await
                }
                ThreadCommand::ArchiveAsThread { .. } => {
                    let why = gateway.with(|core| stays_open_at_the_gateway(&core.view(), thread));
                    if let Some(why) = why {
                        return Err(Failure::from(ThreadValidationError::StaysOpen(why)).into());
                    }
                    passes(gateway, thread, command).await
                }
                ThreadCommand::SetParent { parent: Some(from) } => {
                    let by = gateway.lets_in(device, &[Scope::Work])?;
                    gateway.with(|core| adopt_thread(core, &by, thread, from))?;
                    Ok(None)
                }
                command => passes(gateway, thread, command).await,
            })
            .await
        }
        Ask::TryExtension(tries) => {
            answer(tries, async |its| {
                let by = gateway.lets_in(device, &[Scope::Work])?;
                tries_extension(gateway.clone(), by, its.thread, its.folder).await
            })
            .await
        }
        Ask::ReadPanel(read) => {
            answer(read, async |its| {
                let by = gateway.lets_in(device, &[Scope::Work])?;
                reads_panel(gateway.clone(), by, its.thread, its.panel).await
            })
            .await
        }
        Ask::Describe(describe) => relay(gateway, describe.thread, describe).await,
        Ask::Commits(commits) => relay(gateway, commits.thread, commits).await,
        Ask::Finished(finished) => pass_on_news(gateway, finished).await,
        Ask::Search(search) => {
            answer(search, async |its| {
                let by = gateway.lets_in(device, &[Scope::Work])?;
                let mut answers = searches(gateway, &by, &its.search);
                let mut searched = Searched::default();
                while let Some(results) = answers.recv().await {
                    searched.take(results);
                }
                Result::Ok(searched)
            })
            .await
        }
        Ask::Pr(pr) => {
            answer(pr, async |its| {
                let at_most = Duration::from_millis(its.at_most_ms);
                github::that_a_device_asks_for(gateway, device, &its.pr, at_most).await
            })
            .await
        }
        Ask::OpenPr(open) => answer(open, |its| github::open(gateway, device, *its.new)).await,
        Ask::ChangePr(change) => {
            answer(change, async |its| {
                github::change(gateway, device, &its.pr, its.change).await
            })
            .await
        }
        Ask::WantSkill(want) => {
            answer(want, |its| wanted_skills::wants(gateway, device, its)).await
        }
        Ask::GitHubToken(token) => answer_now(token, |_| fine(())),
        Ask::TurnsUsed(used) => answer_now(used, |its| turns_ended(gateway, device, &its)),
        Ask::Mismatches(its) => {
            answer_now(its, |its| gateway.with(|core| found_on(core, device, its)))
        }
        Ask::Measured(measured) => answer_now(measured, |its| {
            gateway.with(|core| reports::has_measured(core, device, &its))
        }),
    }
}

pub fn turns_ended(gateway: &Gateway, device: DeviceId, its: &ask::TurnsUsed) -> Result<u64> {
    let (book, wanted) = gateway.with(|core| {
        let view = core.view();
        let wanted = its
            .turns
            .iter()
            .filter(|turn| exports::wants(&view.index().state, turn));
        let wanted: Vec<_> = wanted.cloned().collect();
        (view.mine::<usage::Book>().clone(), wanted)
    });
    let new = book.not_yet(wanted)?;
    if !new.is_empty() {
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                exports::turns_ended(step, &new)
            })?;
            exports::there_is_more(&mut core.view());
            Result::Ok(())
        })?;
    }
    Ok(book.take(device, &its.ledger, &its.turns)?)
}

async fn start_below(gateway: &Gateway, device: DeviceId, its: ask::Start) -> Result<DeviceId> {
    let ask::Start {
        start,
        from,
        parcel,
    } = its;
    let is_in_another = gateway.with(|core| is_below_another_project(core.view().index(), &start));
    let from = from.filter(|_| !is_in_another);
    if from.is_none() && !is_in_another && start.on != (Where::Computer { id: device }) {
        return Err(Failure::from(WITHOUT_COMMITS).into());
    }
    let by = gateway.lets_in(device, &[Scope::Work])?;
    let did = format!("started subthread {}", start.id);
    let noted = gateway.with(|core| core.note(&by, &[did]));
    log_error("couldn't write the audit log", noted);
    let mut start = StartThread {
        habitat: None,
        ..*start
    };
    if start.on != (Where::Computer { id: device }) {
        start
            .content
            .retain(|block| !matches!(block, meh_proto::content::Block::ResourceLink { .. }));
    }
    let is_checked = |view: &View| waits_for_a_check(view, &start);
    comes_back(gateway, LINKS_AGAIN_WITHIN, is_checked).await;
    starts(gateway, None, start, from, parcel).await
}

fn usable_profiles(index: &Index, asker: DeviceId, asked: &ask::Profiles) -> Vec<UsableProfile> {
    let ask::Profiles { project, only } = *asked;
    let all = place::profiles(index, project).into_iter();
    let all = all.filter(|(id, _)| only.is_none_or(|only| only == *id));
    let usable = |(id, devices): (ProfileId, Vec<DeviceId>)| {
        let profile = &index.state.profiles[&id];
        let models = usable_models(index, asker, project, id);
        let no_models_because = match place::needs_a_model(index, id) {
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

async fn pass_on_news(gateway: &Gateway, news: order::Finished) -> Answer {
    let gives_up_when_told = news.finished.line.is_some();
    match relay(gateway, news.finished.parent, news).await {
        Err(gone) if gone.kind == FailureKind::NoThread && !gives_up_when_told => {
            written::<order::Finished>(())
        }
        answer => answer,
    }
}

pub async fn enclosed(
    gateway: &Gateway,
    device: DeviceId,
    asked: GetEnclosed,
) -> Result<(About, Body)> {
    may_get(gateway, device, asked.thread)?;
    threads::enclosed(gateway, asked).await
}

async fn relay(gateway: &Gateway, thread: ThreadId, what: impl Into<What>) -> Answer {
    let device = gateway.with(|core| {
        let view = core.view();
        where_it_runs(&view, thread).map_err(|gone| match has_heard_from_all(view.index()) {
            true => gone.into(),
            false => Failure::new(
                FailureKind::Unreachable,
                "a device that may have that thread hasn't linked yet",
            ),
        })
    })?;
    let told = gateway.ask_device(None, device, None, what.into(), GIVES_UP_AFTER);
    Ok(told.await?)
}

fn known_computers(index: &Index, project: ProjectId) -> Vec<KnownComputer> {
    let all = place::computers(index, project).into_iter();
    let known = |its: Computer| KnownComputer {
        gone_ms: index.device(its.id).seen_ms,
        streams_files: streams_files(index, its.id),
        starts_in_others: starts_in_others(index, its.id),
        its,
    };
    all.map(known).collect()
}

fn known_threads(
    index: &Index,
    asker: DeviceId,
    asked: &ask::Threads,
) -> BTreeMap<ThreadId, KnownThread> {
    let is_asked = |id| asked.only.as_ref().is_none_or(|only| only.contains(id));
    let related = asked.with_families.then(|| {
        let all = index.threads.iter();
        let all = all.map(|(id, its)| (*id, (its.project, its.summary.parent)));
        with_families(&all.collect(), asked.project)
    });
    let is_related = |id| related.as_ref().is_some_and(|its| its.contains(id));
    let its = index.threads.iter();
    let is_in_reach = |id, its: ProjectId| {
        its == asked.project
            || asked.in_its_group && place::shares_a_group(&index.state, asked.project, its)
            || is_related(id) && is_for(&index.state, asker, its)
    };
    let its = its.filter(|(id, listed)| is_in_reach(id, listed.project) && is_asked(id));
    let known = |(id, listed): (&ThreadId, &Listed)| {
        let worker = index.workers.get(&listed.worker);
        let known = KnownThread {
            listed: listed.clone(),
            hears_once: worker.is_some_and(|its| its.threads.hears_once),
        };
        (*id, known)
    };
    its.map(known).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::summary;
    use meh_link::{api::agents::ModelsOf, shared::Project};

    #[test]
    fn an_agents_default_is_a_model_that_its_own_device_has() {
        let mut index = Index::default();
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let [laptop, gpu, older] = [1, 2, 3].map(DeviceId::made_at);
        let defaults = |index: &Index, asker| {
            let models = usable_models(index, asker, project, profile);
            let defaults = models.into_iter().filter(|its| its.is_default);
            defaults.map(|its| its.id).collect::<Vec<_>>()
        };
        assert_eq!(defaults(&index, gpu), ["default"], "nobody said any");
        let model = |id: &str, only_on| Offered {
            model: Model {
                id: id.into(),
                is_default: id == "big-2",
                ..whatever_the_agent_picks()
            },
            only_on,
        };
        let newest = model("big-2", Some([laptop].into()));
        let models = ModelsOf {
            said_by: [laptop, gpu].into(),
            all: vec![newest, model("big-1", None)],
        };
        index.models.insert(profile, models);
        assert_eq!(defaults(&index, laptop), ["big-2"]);
        assert_eq!(defaults(&index, gpu), ["big-1"]);
        assert_eq!(defaults(&index, older), ["big-2"], "it may have it");
    }

    #[test]
    fn a_device_gets_only_the_threads_it_asks_for() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        let all = [1, 2].map(ThreadId::made_at);
        for thread in all {
            let its = Listed::new(
                DeviceId::made_at(1),
                project,
                summary(ProfileId::made_at(1)),
            );
            index.threads.insert(thread, its);
        }
        let known = |project, only: Option<&[ThreadId]>| {
            let only = only.map(|only| only.iter().copied().collect());
            let asked = ask::Threads {
                project,
                only,
                in_its_group: false,
                with_families: false,
            };
            let known = known_threads(&index, DeviceId::made_at(1), &asked);
            known.into_keys().collect::<Vec<_>>()
        };
        assert_eq!(known(project, None).len(), 2);
        assert_eq!(known(project, Some(&all[1..])), all[1..]);
        assert_eq!(known(ProjectId::made_at(2), Some(&all)), []);
    }

    #[test]
    fn a_thread_of_another_project_is_only_known_in_exactly_the_same_group() {
        let mut index = Index::default();
        let [api, web, work] = [1, 2, 3].map(ProjectId::made_at);
        let [first, second, third] = [1, 2, 3].map(ThreadId::made_at);
        let all = [
            (first, api, None),
            (second, web, None),
            (third, work, Some("Work")),
        ];
        for (thread, project, group) in all {
            let shared = Project {
                group: group.map(str::to_owned),
                ..Project::default()
            };
            index.state.projects.insert(project, shared);
            let its = summary(ProfileId::made_at(1));
            let its = Listed::new(DeviceId::made_at(1), project, its);
            index.threads.insert(thread, its);
        }
        let known = |project, in_its_group| {
            let asked = ask::Threads {
                project,
                only: None,
                in_its_group,
                with_families: false,
            };
            let known = known_threads(&index, DeviceId::made_at(1), &asked).into_keys();
            known.collect::<Vec<_>>()
        };
        assert_eq!(known(api, true), [first, second]);
        assert_eq!(known(api, false), [first]);
        assert_eq!(known(work, true), [third]);
        assert_eq!(known(ProjectId::made_at(9), true), []);
    }
}
