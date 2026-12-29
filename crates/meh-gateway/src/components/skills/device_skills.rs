use super::{
    State,
    reported::{self, By},
};
use crate::{
    Gateway, GatewayError, Keep, Result, View, While,
    base::work::Failed,
    now_ms,
    shared::{access::Caller, commands::list_commands},
};
use meh_daemon_common::mcp_servers::skill_sources::{SkillSourceEntry, list_skill_sources};
use meh_link::{
    api::{
        Index, OffSkill, Scope, SkillsThere, Whose,
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
        skill_sources::SkillIsNow,
        worker_commands,
    },
    placement,
    rpc::read,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    skills::Skill,
    thread::ThreadTarget,
};
use std::{collections::BTreeMap, time::Duration};

const QUERY_INTERVAL: Duration = Duration::from_secs(60);
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const CACHE_RETENTION: Duration = Duration::from_secs(10 * 60);
const QUERY_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct QueryKey {
    worker: DeviceId,
    profile: ProfileId,
    target: ThreadTarget,
    thread: Option<ThreadId>,
}

impl QueryKey {
    fn job_key(&self) -> JobKey {
        let Self {
            worker,
            profile,
            target,
            thread,
        } = self;
        let by = By {
            target: *target,
            profile: *profile,
        };
        let thread = thread.map_or_else(String::new, |thread| thread.to_string());
        let which = format!("{worker}/{by}/{thread}");
        JobKey::new(JobKind::AgentSkills, which)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CachedSkills {
    queried_ms: u64,
    skills: Option<Vec<Skill>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct DeviceSkillCache(BTreeMap<QueryKey, CachedSkills>);

fn is_within(since_ms: u64, time: Duration, now_ms: u64) -> bool {
    let age = now_ms.checked_sub(since_ms);
    age.is_some_and(|age| age < time.as_millis() as u64)
}

impl DeviceSkillCache {
    fn should_defer_query(&self, key: QueryKey, now_ms: u64) -> bool {
        self.0.get(&key).is_some_and(|entry| {
            let interval = match entry.skills {
                Some(_) => QUERY_INTERVAL,
                None => RETRY_INTERVAL,
            };
            is_within(entry.queried_ms, interval, now_ms)
        })
    }

    pub fn forget(&mut self, gone: &[DeviceId]) {
        self.0.retain(|key, _| !gone.contains(&key.worker));
    }

    fn record_query(&mut self, key: QueryKey, now_ms: u64) {
        let keep = |entry: &CachedSkills| is_within(entry.queried_ms, CACHE_RETENTION, now_ms);
        self.0.retain(|_, entry| keep(entry));
        let skills = self.0.get(&key).and_then(|entry| entry.skills.clone());
        let entry = CachedSkills {
            queried_ms: now_ms,
            skills,
        };
        self.0.insert(key, entry);
    }

    fn record_response(&mut self, key: QueryKey, found: Option<Vec<Skill>>, now_ms: u64) {
        let Some(entry) = self.0.get_mut(&key) else {
            return;
        };
        if found.is_none() {
            entry.queried_ms = now_ms;
        }
        entry.skills = found;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct SourceSkills {
    enabled: Vec<Skill>,
    disabled: Vec<OffSkill>,
}

fn skills_from_sources(index: &Index, target: ThreadTarget) -> SourceSkills {
    let mut found = SourceSkills::default();
    let sources = list_skill_sources(index, target).into_iter();
    for SkillSourceEntry { label, source, .. } in sources.filter(|entry| !entry.is_signed_out) {
        let skills = source.into_iter().flat_map(|source| &source.skills);
        for skill in skills {
            let (name, about) = (format!("{label}:{}", skill.name), skill.about.clone());
            match skill.is {
                SkillIsNow::On => found.enabled.push(Skill {
                    name,
                    about,
                    ..Skill::default()
                }),
                SkillIsNow::Off if skill.sum.is_some() => {
                    found.disabled.extend(source.map(|source| OffSkill {
                        from: source.from.clone(),
                        id: skill.id.clone(),
                        name,
                        about,
                        was_on: skill.was_on,
                    }))
                }
                _ => {}
            }
        }
    }
    found
}

struct ResolvedQuery {
    target: Option<By>,
    commands_for: (Option<DeviceId>, Option<ThreadId>),
    from_sources: SourceSkills,
    runs_on: Option<QueryKey>,
    query_target: Option<QueryKey>,
    is_worker_certain: bool,
}

fn is_worker_online(index: &Index, key: QueryKey) -> bool {
    let info = index.workers.get(&key.worker);
    info.is_some_and(|info| info.online)
}

fn pick_query_target(index: &Index, by: By, runs_on: Option<QueryKey>) -> Option<QueryKey> {
    let runs_on = runs_on.filter(|key| is_worker_online(index, *key));
    let has_clone = |key: &QueryKey| {
        let info = &index.workers[&key.worker];
        key.thread.is_some() || placement::has_checkout(info, by.target)
    };
    let others = index.workers.keys().map(|worker| QueryKey {
        worker: *worker,
        profile: by.profile,
        target: by.target,
        thread: None,
    });
    let mut others = others.filter(|key| is_worker_online(index, *key));
    let first = runs_on.filter(has_clone).or_else(|| others.find(has_clone));
    first.or(runs_on)
}

fn resolve_query(index: &Index, scope: &Whose) -> Result<ResolvedQuery> {
    let (by, runs_on, is_worker_certain) = match scope {
        Whose::Thread { thread } => {
            let listed = index.threads.get(thread).ok_or(GatewayError::NoThread)?;
            if listed.target.space().is_some() {
                return Ok(ResolvedQuery {
                    target: None,
                    commands_for: (Some(listed.worker), Some(*thread)),
                    from_sources: skills_from_sources(index, listed.target),
                    runs_on: None,
                    query_target: None,
                    is_worker_certain: true,
                });
            }
            let by = By {
                target: listed.target,
                profile: listed.summary.profile,
            };
            (by, Some((listed.worker, Some(*thread))), true)
        }
        Whose::New {
            target,
            profile,
            on,
        } => {
            let by = By {
                target: *target,
                profile: *profile,
            };
            let pick = || placement::pick_or_wait_for_a_sign_in(index, *target, *profile, None, on);
            let (worker, is_worker_certain) = match on {
                Where::Computer { id } => (Some(*id), true),
                Where::Anywhere | Where::Tag { .. } => (pick().ok(), false),
            };
            (by, worker.map(|worker| (worker, None)), is_worker_certain)
        }
    };
    let runs_on = runs_on.map(|(worker, thread)| QueryKey {
        worker,
        profile: by.profile,
        target: by.target,
        thread,
    });
    let query_target = pick_query_target(index, by, runs_on);
    Ok(ResolvedQuery {
        target: Some(by),
        commands_for: (
            runs_on.map(|key| key.worker),
            runs_on.and_then(|key| key.thread),
        ),
        from_sources: skills_from_sources(index, by.target),
        runs_on,
        query_target,
        is_worker_certain,
    })
}

fn build_response(view: &mut View, resolved: &ResolvedQuery) -> SkillsThere {
    let enabled = &resolved.from_sources.enabled;
    let state = view.mine::<State>();
    let target_matches_runner = resolved
        .query_target
        .filter(|_| resolved.query_target == resolved.runs_on);
    let cached = target_matches_runner.and_then(|key| state.device_skills.0.get(&key));
    let reported = cached.and_then(|entry| entry.skills.clone());
    let is_all = reported.is_some() && resolved.is_worker_certain;
    let from_agent = reported.map(|reported| {
        let is_from_source = |skill: &Skill| enabled.iter().any(|item| item.name == skill.name);
        let others = reported.into_iter().filter(|skill| !is_from_source(skill));
        enabled.iter().cloned().chain(others).collect()
    });
    let skills: Vec<_> = from_agent.unwrap_or_else(|| {
        let index = view.index();
        let lacks_clone = |key: &QueryKey| {
            let info = index.workers.get(&key.worker);
            info.is_some_and(|info| info.online && !placement::has_checkout(info, key.target))
        };
        let runs_on = resolved.runs_on.filter(|key| !lacks_clone(key));
        let runs_on = runs_on.map(|key| key.worker);
        match resolved.target {
            Some(by) => state.brought.with(by, runs_on, enabled.clone()),
            None => enabled.clone(),
        }
    });
    let job_key = resolved.query_target.map(|key| key.job_key());
    let (worker, thread) = resolved.commands_for;
    SkillsThere {
        commands: list_commands(view.index(), worker, thread),
        off: resolved.from_sources.disabled.clone(),
        skills,
        is_all,
        is_looking: job_key.is_some_and(|key| view.work(|work| work.joins(&key).is_some())),
    }
}

pub async fn query_skills(
    gateway: Gateway,
    caller: Caller,
    scope: Whose,
    wait: bool,
) -> Result<SkillsThere> {
    let resolved = gateway.with(|core| resolve_query(core.view().index(), &scope))?;
    let by = caller.device();
    let pending = resolved.query_target.and_then(|key| {
        let job_key = key.job_key();
        let query = query_worker(gateway.clone(), caller.clone(), key);
        gateway.with(|core| {
            let (mut view, now) = (core.view(), now_ms());
            let cache = &mut view.mine_mut::<State>().device_skills;
            if cache.should_defer_query(key, now) {
                return view.work(|work| work.joins(&job_key));
            }
            cache.record_query(key, now);
            Some(view.work(|work| work.once(job_key, QUERY_TIMEOUT, query, now)))
        })
    });
    if let Some(pending) = pending.filter(|_| wait) {
        let _ = pending.ends().await;
    }
    let can_manage = gateway.admits(by, &[Scope::Manage]).is_ok();
    gateway.with(|core| {
        let mut view = core.view();
        let mut resolved = resolve_query(view.index(), &scope)?;
        if !can_manage {
            resolved.from_sources.disabled.clear();
        }
        Ok(build_response(&mut view, &resolved))
    })
}

async fn query_worker(
    gateway: Gateway,
    caller: Caller,
    key: QueryKey,
) -> std::result::Result<(), Failed> {
    let command = worker_commands::Skills {
        profile: key.profile,
        target: key.target,
        thread: key.thread,
    };
    let command = command.into();
    let what = gateway_rpc::Worker { command }.into();
    let found = gateway.ask_device(&caller, key.worker, None, what, QUERY_TIMEOUT);
    let found = found
        .await
        .and_then(|found| Ok(read::<worker_commands::Skills>(found)?));
    if let Err(error) = &found {
        tracing::warn!("exception.message" = %error, "a device didn't say which skills a project has");
    }
    let skills = found.as_ref().ok().cloned();
    gateway.with(|core| {
        let mut view = core.view();
        let cache = &mut view.mine_mut::<State>().device_skills;
        cache.record_response(key, skills, now_ms());
    });
    let found = found?;
    if key.thread.is_none() {
        let by = By {
            target: key.target,
            profile: key.profile,
        };
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                reported::learn(step, by, key.worker, &found)
            })
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::skill_sources::{SkillSource, SourceSkill},
        shared::{Project, SkillOrigin, Skills},
    };
    use meh_proto::id::ProjectId;

    const START: u64 = 1_000_000_000;

    fn sample_key() -> QueryKey {
        QueryKey {
            worker: DeviceId::made_at(1),
            profile: ProfileId::made_at(1),
            target: ProjectId::made_at(1).into(),
            thread: None,
        }
    }

    fn skill(name: &str) -> Vec<Skill> {
        vec![Skill {
            name: name.to_owned(),
            about: String::new(),
            ..Skill::default()
        }]
    }

    fn cached_skills(cache: &DeviceSkillCache, key: QueryKey) -> Option<Vec<Skill>> {
        cache.0.get(&key)?.skills.clone()
    }

    #[test]
    fn defers_repeat_queries_until_interval_elapses_and_retries_sooner_after_failure() {
        let (mut cache, key) = (DeviceSkillCache::default(), sample_key());
        assert!(!cache.should_defer_query(key, START));
        cache.record_query(key, START);
        cache.record_response(key, Some(skill("test")), START + 9);
        assert!(cache.should_defer_query(key, START + 59_999));
        assert!(!cache.should_defer_query(key, START + 60_000));
        assert!(
            !cache.should_defer_query(key, START - 1),
            "the clock was set back"
        );
        let again = START + 60_000;
        cache.record_query(key, again);
        assert_eq!(
            cached_skills(&cache, key),
            Some(skill("test")),
            "until it answers"
        );
        cache.record_response(key, None, again + 10);
        assert_eq!(cached_skills(&cache, key), None);
        assert!(
            cache.should_defer_query(key, again + 5_009),
            "it only just failed"
        );
        assert!(
            !cache.should_defer_query(key, again + 5_010),
            "it may work now"
        );
        let other = QueryKey {
            thread: Some(ThreadId::made_at(1)),
            ..key
        };
        cache.record_query(other, again + 11 * 60_000);
        assert_eq!(cache.0.len(), 1, "nobody asked for the other for long");
    }

    #[test]
    fn source_skills_includes_enabled_and_offers_disabled_for_shared_repos() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        index.state.projects.insert(project, Project::default());
        let repository = || "acme/skills".to_owned();
        index.state.skills.insert(repository(), Skills::default());
        let is = |name: &str, is: SkillIsNow| SourceSkill {
            id: name.to_owned(),
            name: name.to_owned(),
            sum: Some("1".into()),
            is,
            ..SourceSkill::default()
        };
        index.skill_sources = vec![SkillSource {
            from: SkillOrigin::Repository(repository()),
            name: repository(),
            is_trusted: false,
            takes_all: false,
            skills: vec![
                is("ship", SkillIsNow::On),
                is("soon", SkillIsNow::Coming),
                is("test", SkillIsNow::Off),
            ],
            has_more: false,
            review: None,
            waits_since_ms: 0,
            lacks_its_account: false,
        }];
        let found = skills_from_sources(&index, project.into());
        assert_eq!(found.enabled, skill("acme-skills:ship"));
        let off: Vec<_> = found.disabled.iter().map(|item| &*item.name).collect();
        assert_eq!(off, ["acme-skills:test"]);
        index.skill_sources[0].lacks_its_account = true;
        assert_eq!(
            skills_from_sources(&index, project.into()),
            SourceSkills::default()
        );
        let elsewhere = skills_from_sources(&index, ProjectId::made_at(2).into());
        assert_eq!(elsewhere, SourceSkills::default());
    }

    #[test]
    fn prefers_online_worker_with_project_clone() {
        let key = sample_key();
        let by = By {
            target: key.target,
            profile: key.profile,
        };
        let other = QueryKey {
            worker: DeviceId::made_at(2),
            ..key
        };
        let in_a_thread = QueryKey {
            thread: Some(ThreadId::made_at(1)),
            ..key
        };
        let index = |clones: [bool; 2], online: [bool; 2]| {
            let mut index = Index::default();
            for (at, worker) in [key.worker, other.worker].into_iter().enumerate() {
                let info = index.workers.entry(worker).or_default();
                info.online = online[at];
                if clones[at] {
                    info.projects.has.extend(key.target.project());
                }
            }
            index
        };
        let on = [true, true];
        for (clones, online, runs_on, asked) in [
            ([true, true], on, Some(key), Some(key)),
            ([false, true], on, Some(key), Some(other)),
            ([true, true], [false, true], Some(key), Some(other)),
            ([true, true], [false, true], Some(in_a_thread), Some(other)),
            ([false, true], on, Some(in_a_thread), Some(in_a_thread)),
            ([false, true], on, None, Some(other)),
            ([false, false], on, Some(key), Some(key)),
            ([true, true], [false, false], Some(key), None),
            ([false, false], on, None, None),
        ] {
            let index = index(clones, online);
            assert_eq!(
                pick_query_target(&index, by, runs_on),
                asked,
                "{clones:?} {online:?}"
            );
        }
    }
}
