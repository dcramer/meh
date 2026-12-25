use super::{
    State,
    brought::{self, By},
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, View, While,
        base::work::Failed,
        shared::{access::Caller, commands::list_commands},
    },
    mcp_servers::skill_sources::{SkillSourceEntry, list_skill_sources},
    now_ms,
};
use meh_link::{
    answer::read,
    api::{
        Index, OffSkill, Scope, SkillsThere, Whose, for_worker, order,
        skill_sources::SkillIsNow,
        work::{Key, Kind},
    },
    place,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    skills::Skill,
};
use std::{collections::BTreeMap, time::Duration};

const AGAIN_AFTER: Duration = Duration::from_secs(60);
const AGAIN_AFTER_IT_FAILED: Duration = Duration::from_secs(5);
const FORGOTTEN_AFTER: Duration = Duration::from_secs(10 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Of {
    worker: DeviceId,
    profile: ProfileId,
    project: ProjectId,
    thread: Option<ThreadId>,
}

impl Of {
    fn key(&self) -> Key {
        let Self {
            worker,
            profile,
            project,
            thread,
        } = self;
        let thread = thread.map_or_else(String::new, |thread| thread.to_string());
        let which = format!("{worker}/{profile}/{project}/{thread}");
        Key::new(Kind::AgentSkills, which)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct List {
    asked_ms: u64,
    its: Option<Vec<Skill>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lists(BTreeMap<Of, List>);

fn is_within(since_ms: u64, time: Duration, now_ms: u64) -> bool {
    let age = now_ms.checked_sub(since_ms);
    age.is_some_and(|age| age < time.as_millis() as u64)
}

impl Lists {
    fn is_fresh(&self, of: Of, now_ms: u64) -> bool {
        self.0.get(&of).is_some_and(|list| {
            let lasts = match list.its {
                Some(_) => AGAIN_AFTER,
                None => AGAIN_AFTER_IT_FAILED,
            };
            is_within(list.asked_ms, lasts, now_ms)
        })
    }

    pub fn forget(&mut self, gone: &[DeviceId]) {
        self.0.retain(|of, _| !gone.contains(&of.worker));
    }

    fn asks(&mut self, of: Of, now_ms: u64) {
        let is_kept = |list: &List| is_within(list.asked_ms, FORGOTTEN_AFTER, now_ms);
        self.0.retain(|_, list| is_kept(list));
        let its = self.0.get(&of).and_then(|list| list.its.clone());
        let list = List {
            asked_ms: now_ms,
            its,
        };
        self.0.insert(of, list);
    }

    fn answers(&mut self, of: Of, found: Option<Vec<Skill>>, now_ms: u64) {
        let Some(list) = self.0.get_mut(&of) else {
            return;
        };
        if found.is_none() {
            list.asked_ms = now_ms;
        }
        list.its = found;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct FromSources {
    on: Vec<Skill>,
    off: Vec<OffSkill>,
}

fn from_sources(index: &Index, project: ProjectId) -> FromSources {
    let mut found = FromSources::default();
    let there = list_skill_sources(index, project).into_iter();
    for SkillSourceEntry { label, source, .. } in there.filter(|its| !its.is_signed_out) {
        let skills = source.into_iter().flat_map(|source| &source.skills);
        for skill in skills {
            let (name, about) = (format!("{label}:{}", skill.name), skill.about.clone());
            match skill.is {
                SkillIsNow::On => found.on.push(Skill {
                    name,
                    about,
                    ..Skill::default()
                }),
                SkillIsNow::Off if skill.sum.is_some() => {
                    found.off.extend(source.map(|source| OffSkill {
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

struct Asked {
    of: By,
    given: FromSources,
    runs_on: Option<Of>,
    asks: Option<Of>,
    is_sure: bool,
}

fn can_say(index: &Index, of: Of) -> bool {
    let info = index.workers.get(&of.worker);
    info.is_some_and(|info| info.online)
}

fn who_can_say(index: &Index, by: By, runs_on: Option<Of>) -> Option<Of> {
    let runs_on = runs_on.filter(|of| can_say(index, *of));
    let has_it = |of: &Of| {
        let has = &index.workers[&of.worker].projects.has;
        of.thread.is_some() || has.contains(&by.project)
    };
    let others = index.workers.keys().map(|worker| Of {
        worker: *worker,
        profile: by.profile,
        project: by.project,
        thread: None,
    });
    let mut others = others.filter(|of| can_say(index, *of));
    let first = runs_on.filter(has_it).or_else(|| others.find(has_it));
    first.or(runs_on)
}

fn whose(index: &Index, of: &Whose) -> Result<Asked> {
    let (by, runs_on, is_sure) = match of {
        Whose::Thread { thread } => {
            let listed = index.threads.get(thread).ok_or(GatewayError::NoThread)?;
            let by = By {
                project: listed.project,
                profile: listed.summary.profile,
            };
            (by, Some((listed.worker, Some(*thread))), true)
        }
        Whose::New {
            project,
            profile,
            on,
        } => {
            let by = By {
                project: *project,
                profile: *profile,
            };
            let pick = || place::pick_or_wait_for_a_sign_in(index, *project, *profile, None, on);
            let (worker, is_sure) = match on {
                Where::Computer { id } => (Some(*id), true),
                Where::Anywhere | Where::Tag { .. } => (pick().ok(), false),
            };
            (by, worker.map(|worker| (worker, None)), is_sure)
        }
    };
    let runs_on = runs_on.map(|(worker, thread)| Of {
        worker,
        profile: by.profile,
        project: by.project,
        thread,
    });
    let asks = who_can_say(index, by, runs_on);
    Ok(Asked {
        of: by,
        given: from_sources(index, by.project),
        runs_on,
        asks,
        is_sure,
    })
}

fn now(view: &mut View, asked: &Asked) -> SkillsThere {
    let given = &asked.given.on;
    let state = view.mine::<State>();
    let says_it_itself = asked.asks.filter(|_| asked.asks == asked.runs_on);
    let list = says_it_itself.and_then(|of| state.lists.0.get(&of));
    let its = list.and_then(|list| list.its.clone());
    let is_all = its.is_some() && asked.is_sure;
    let from_the_agent = its.map(|its| {
        let is_given = |skill: &Skill| given.iter().any(|its| its.name == skill.name);
        let others = its.into_iter().filter(|skill| !is_given(skill));
        given.iter().cloned().chain(others).collect()
    });
    let skills: Vec<_> = from_the_agent.unwrap_or_else(|| {
        let index = view.index();
        let has_no_clone = |of: &Of| {
            let info = index.workers.get(&of.worker);
            info.is_some_and(|info| info.online && !info.projects.has.contains(&of.project))
        };
        let runs_on = asked.runs_on.filter(|of| !has_no_clone(of));
        let runs_on = runs_on.map(|of| of.worker);
        state.brought.with(asked.of, runs_on, given.clone())
    });
    let key = asked.asks.map(|of| of.key());
    let (worker, thread) = (
        asked.runs_on.map(|of| of.worker),
        asked.runs_on.and_then(|of| of.thread),
    );
    SkillsThere {
        commands: list_commands(view.index(), worker, thread),
        off: asked.given.off.clone(),
        skills,
        is_all,
        is_looking: key.is_some_and(|key| view.work(|work| work.joins(&key).is_some())),
    }
}

pub async fn there(
    gateway: Gateway,
    caller: Caller,
    whose_are_they: Whose,
    wait: bool,
) -> Result<SkillsThere> {
    let asked = gateway.with(|core| whose(core.view().index(), &whose_are_they))?;
    let by = caller.device();
    let asking = asked.asks.and_then(|of| {
        let key = of.key();
        let asks = ask(gateway.clone(), caller, of);
        gateway.with(|core| {
            let (mut view, now) = (core.view(), now_ms());
            let lists = &mut view.mine_mut::<State>().lists;
            if lists.is_fresh(of, now) {
                return view.work(|work| work.joins(&key));
            }
            lists.asks(of, now);
            Some(view.work(|work| work.once(key, ANSWERS_WITHIN, asks, now)))
        })
    });
    if let Some(asking) = asking.filter(|_| wait) {
        let _ = asking.ends().await;
    }
    let turns_on = gateway.lets_in(by, &[Scope::Manage]).is_ok();
    gateway.with(|core| {
        let mut view = core.view();
        let mut asked = whose(view.index(), &whose_are_they)?;
        if !turns_on {
            asked.given.off.clear();
        }
        Ok(now(&mut view, &asked))
    })
}

async fn ask(gateway: Gateway, caller: Caller, of: Of) -> std::result::Result<(), Failed> {
    let command = for_worker::Skills {
        profile: of.profile,
        project: of.project,
        thread: of.thread,
    };
    let command = command.into();
    let what = order::Worker { command }.into();
    let found = gateway.ask_device(&caller, of.worker, None, what, ANSWERS_WITHIN);
    let found = found
        .await
        .and_then(|found| Ok(read::<for_worker::Skills>(found)?));
    if let Err(error) = &found {
        tracing::warn!("exception.message" = %error, "a device didn't say which skills a project has");
    }
    let its = found.as_ref().ok().cloned();
    gateway.with(|core| {
        let mut view = core.view();
        let lists = &mut view.mine_mut::<State>().lists;
        lists.answers(of, its, now_ms());
    });
    let found = found?;
    if of.thread.is_none() {
        let by = By {
            project: of.project,
            profile: of.profile,
        };
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                brought::learn(step, by, of.worker, &found)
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
        shared::{Project, Skills, SkillsFrom},
    };

    const START: u64 = 1_000_000_000;

    fn of() -> Of {
        Of {
            worker: DeviceId::made_at(1),
            profile: ProfileId::made_at(1),
            project: ProjectId::made_at(1),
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

    fn its(lists: &Lists, of: Of) -> Option<Vec<Skill>> {
        lists.0.get(&of)?.its.clone()
    }

    #[test]
    fn a_device_is_asked_once_a_minute_and_sooner_if_that_failed() {
        let (mut lists, of) = (Lists::default(), of());
        assert!(!lists.is_fresh(of, START));
        lists.asks(of, START);
        lists.answers(of, Some(skill("test")), START + 9);
        assert!(lists.is_fresh(of, START + 59_999));
        assert!(!lists.is_fresh(of, START + 60_000));
        assert!(!lists.is_fresh(of, START - 1), "the clock was set back");
        let again = START + 60_000;
        lists.asks(of, again);
        assert_eq!(its(&lists, of), Some(skill("test")), "until it answers");
        lists.answers(of, None, again + 10);
        assert_eq!(its(&lists, of), None);
        assert!(lists.is_fresh(of, again + 5_009), "it only just failed");
        assert!(!lists.is_fresh(of, again + 5_010), "it may work now");
        let other = Of {
            thread: Some(ThreadId::made_at(1)),
            ..of
        };
        lists.asks(other, again + 11 * 60_000);
        assert_eq!(lists.0.len(), 1, "nobody asked for the other for long");
    }

    #[test]
    fn meh_gives_whats_on_in_the_repositories_a_project_shares_and_offers_the_rest() {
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
            from: SkillsFrom::Repository(repository()),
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
        let found = from_sources(&index, project);
        assert_eq!(found.on, skill("acme-skills:ship"));
        let off: Vec<_> = found.off.iter().map(|its| &*its.name).collect();
        assert_eq!(off, ["acme-skills:test"]);
        index.skill_sources[0].lacks_its_account = true;
        assert_eq!(from_sources(&index, project), FromSources::default());
        let elsewhere = from_sources(&index, ProjectId::made_at(2));
        assert_eq!(elsewhere, FromSources::default());
    }

    #[test]
    fn who_has_a_clone_is_asked_if_where_it_runs_has_none_or_is_off() {
        let of = of();
        let by = By {
            project: of.project,
            profile: of.profile,
        };
        let other = Of {
            worker: DeviceId::made_at(2),
            ..of
        };
        let in_a_thread = Of {
            thread: Some(ThreadId::made_at(1)),
            ..of
        };
        let index = |clones: [bool; 2], online: [bool; 2]| {
            let mut index = Index::default();
            for (at, worker) in [of.worker, other.worker].into_iter().enumerate() {
                let info = index.workers.entry(worker).or_default();
                info.online = online[at];
                if clones[at] {
                    info.projects.has.insert(of.project);
                }
            }
            index
        };
        let on = [true, true];
        for (clones, online, runs_on, asked) in [
            ([true, true], on, Some(of), Some(of)),
            ([false, true], on, Some(of), Some(other)),
            ([true, true], [false, true], Some(of), Some(other)),
            ([true, true], [false, true], Some(in_a_thread), Some(other)),
            ([false, true], on, Some(in_a_thread), Some(in_a_thread)),
            ([false, true], on, None, Some(other)),
            ([false, false], on, Some(of), Some(of)),
            ([true, true], [false, false], Some(of), None),
            ([false, false], on, None, None),
        ] {
            let index = index(clones, online);
            assert_eq!(
                who_can_say(&index, by, runs_on),
                asked,
                "{clones:?} {online:?}"
            );
        }
    }
}
