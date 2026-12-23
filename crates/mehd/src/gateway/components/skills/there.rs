use super::{
    State,
    brought::{self, By},
};
use crate::{
    connectors::given,
    gateway::{
        Gateway, GatewayError, Keep, Result, View, While, base::work::Failed,
        shared::access::Caller,
    },
    now_ms,
    packs::sum_of,
};
use meh_link::{
    answer::read,
    api::{
        Index, OffSkill, SkillsThere, Whose, for_worker, order,
        work::{Key, Kind},
    },
    place,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    skills::Skill,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const AGAIN_AFTER: Duration = Duration::from_secs(60);
const AGAIN_AFTER_IT_FAILED: Duration = Duration::from_secs(5);
const FORGOTTEN_AFTER: Duration = Duration::from_secs(10 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Of {
    worker: DeviceId,
    profile: ProfileId,
    project: ProjectId,
    thread: Option<ThreadId>,
}

impl Of {
    fn key(&self, given: &[Skill]) -> Key {
        let given = serde_json::to_vec(given).expect("skills always serialize");
        let Self {
            worker,
            profile,
            project,
            thread,
        } = self;
        let thread = thread.map_or_else(String::new, |thread| thread.to_string());
        let which = format!("{worker}/{profile}/{project}/{thread}/{}", sum_of(&given));
        Key::new(Kind::AgentSkills, which)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct List {
    asked_ms: u64,
    given: Vec<Skill>,
    its: Option<Vec<Skill>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lists(BTreeMap<Of, List>);

fn is_within(since_ms: u64, time: Duration, now_ms: u64) -> bool {
    let age = now_ms.checked_sub(since_ms);
    age.is_some_and(|age| age < time.as_millis() as u64)
}

impl Lists {
    fn of(&self, of: Of, given: &[Skill]) -> Option<&List> {
        self.0.get(&of).filter(|list| list.given == given)
    }

    fn is_fresh(&self, of: Of, given: &[Skill], now_ms: u64) -> bool {
        self.of(of, given).is_some_and(|list| {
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

    fn asks(&mut self, of: Of, given: &[Skill], now_ms: u64) {
        let is_kept = |list: &List| is_within(list.asked_ms, FORGOTTEN_AFTER, now_ms);
        self.0.retain(|_, list| is_kept(list));
        let its = self.of(of, given).and_then(|list| list.its.clone());
        let list = List {
            asked_ms: now_ms,
            given: given.to_vec(),
            its,
        };
        self.0.insert(of, list);
    }

    fn answers(&mut self, of: Of, given: &[Skill], found: Option<Vec<Skill>>, now_ms: u64) {
        let list = self.0.get_mut(&of).filter(|list| list.given == given);
        let Some(list) = list else { return };
        if found.is_none() {
            list.asked_ms = now_ms;
        }
        list.its = found;
    }
}

fn given(index: &Index, project: ProjectId) -> Vec<Skill> {
    let repositories = index.state.skills_for(project);
    let sources = index.state.skill_sources();
    let picked = repositories.flat_map(|(repository, picked)| {
        let source = &sources[repository];
        let known = index.skills.get(repository);
        let its = known.into_iter().flat_map(|known| &known.skills);
        its.filter(|skill| picked.has(&skill.name))
            .map(move |skill| Skill {
                name: format!("{source}:{}", skill.name),
                about: skill.about.clone(),
                ..Skill::default()
            })
    });
    picked.collect()
}

fn add_connectors(index: &Index, project: ProjectId, skills: &mut Vec<Skill>) -> Vec<OffSkill> {
    let from = skills.iter().filter_map(|its| its.name.rsplit_once(':'));
    let taken: BTreeSet<_> = from.map(|(from, _)| from.to_owned()).collect();
    let on = given::given(&index.state, project, &taken).into_iter();
    let on = on.filter(|its| {
        let whose = its.serving.whose();
        !whose.is_some_and(|whose| index.lacks_its_sign_in(whose))
    });
    skills.extend(on.map(|its| its.shown()));
    given::that_are_off(index, project, &taken)
}

struct Asked {
    of: By,
    given: Vec<Skill>,
    runs_on: Option<Of>,
    asks: Option<Of>,
    is_sure: bool,
}

fn can_say(index: &Index, of: Of) -> bool {
    let info = index.workers.get(&of.worker);
    info.is_some_and(|info| info.online && info.agents.profiles.contains(&of.profile))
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
        given: given(index, by.project),
        runs_on,
        asks,
        is_sure,
    })
}

fn now(view: &mut View, asked: &Asked) -> SkillsThere {
    let given = &asked.given;
    let state = view.mine::<State>();
    let says_it_itself = asked.asks.filter(|_| asked.asks == asked.runs_on);
    let list = says_it_itself.and_then(|of| state.lists.of(of, given));
    let its = list.and_then(|list| list.its.clone());
    let is_all = its.is_some() && asked.is_sure;
    let from_the_agent = its.map(|its| {
        let is_given = |skill: &Skill| given.iter().any(|its| its.name == skill.name);
        let others = its.into_iter().filter(|skill| !is_given(skill));
        given.iter().cloned().chain(others).collect()
    });
    let mut skills: Vec<_> = from_the_agent.unwrap_or_else(|| {
        let index = view.index();
        let has_no_clone = |of: &Of| {
            let info = index.workers.get(&of.worker);
            info.is_some_and(|info| info.online && !info.projects.has.contains(&of.project))
        };
        let runs_on = asked.runs_on.filter(|of| !has_no_clone(of));
        let runs_on = runs_on.map(|of| of.worker);
        state.brought.with(asked.of, runs_on, given.clone())
    });
    let key = asked.asks.map(|of| of.key(given));
    SkillsThere {
        off: add_connectors(view.index(), asked.of.project, &mut skills),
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
    let asking = asked.asks.and_then(|of| {
        let given = &asked.given;
        let key = of.key(given);
        let asks = ask(gateway.clone(), caller, of, given.clone());
        gateway.with(|core| {
            let (mut view, now) = (core.view(), now_ms());
            let lists = &mut view.mine_mut::<State>().lists;
            if lists.is_fresh(of, given, now) {
                return view.work(|work| work.joins(&key));
            }
            lists.asks(of, given, now);
            Some(view.work(|work| work.once(key, ANSWERS_WITHIN, asks, now)))
        })
    });
    if let Some(asking) = asking.filter(|_| wait) {
        let _ = asking.ends().await;
    }
    gateway.with(|core| {
        let mut view = core.view();
        let asked = whose(view.index(), &whose_are_they)?;
        Ok(now(&mut view, &asked))
    })
}

async fn ask(
    gateway: Gateway,
    caller: Caller,
    of: Of,
    given: Vec<Skill>,
) -> std::result::Result<(), Failed> {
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
        tracing::warn!("exception.message" = %error, "an agent didn't say which skills it has");
    }
    let its = found.as_ref().ok().cloned();
    gateway.with(|core| {
        let mut view = core.view();
        let lists = &mut view.mine_mut::<State>().lists;
        lists.answers(of, &given, its, now_ms());
    });
    let found = found?;
    if of.thread.is_none() {
        let by = By {
            project: of.project,
            profile: of.profile,
        };
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                brought::learn(step, by, of.worker, &found, &given)
            })
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkill, KnownSkills},
        shared::{Project, Skills},
    };
    use meh_proto::skills::Picked;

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

    fn its(lists: &Lists, of: Of, given: &[Skill]) -> Option<Vec<Skill>> {
        lists.of(of, given)?.its.clone()
    }

    #[test]
    fn an_agent_is_asked_once_a_minute_and_sooner_if_that_failed() {
        let (mut lists, of, given) = (Lists::default(), of(), skill("acme-skills:ship"));
        assert!(!lists.is_fresh(of, &given, START));
        lists.asks(of, &given, START);
        lists.answers(of, &given, Some(skill("test")), START + 9);
        assert!(lists.is_fresh(of, &given, START + 59_999));
        assert!(!lists.is_fresh(of, &given, START + 60_000));
        assert!(
            !lists.is_fresh(of, &given, START - 1),
            "the clock was set back"
        );
        let again = START + 60_000;
        lists.asks(of, &given, again);
        assert_eq!(
            its(&lists, of, &given),
            Some(skill("test")),
            "until it answers"
        );
        lists.answers(of, &given, None, again + 10);
        assert_eq!(its(&lists, of, &given), None);
        assert!(
            lists.is_fresh(of, &given, again + 5_009),
            "it only just failed"
        );
        assert!(
            !lists.is_fresh(of, &given, again + 5_010),
            "it may work now"
        );
        let other = Of {
            thread: Some(ThreadId::made_at(1)),
            ..of
        };
        lists.asks(other, &given, again + 11 * 60_000);
        assert_eq!(lists.0.len(), 1, "nobody asked for the other for long");
    }

    #[test]
    fn what_you_picked_since_counts_at_once() {
        let (mut lists, of) = (Lists::default(), of());
        let (before, now) = (skill("a:ship"), skill("a:test"));
        assert_ne!(of.key(&before), of.key(&now));
        lists.asks(of, &before, START);
        lists.asks(of, &now, START);
        lists.answers(of, &before, Some(skill("ship")), START);
        assert_eq!(its(&lists, of, &now), None);
        lists.answers(of, &now, Some(skill("test")), START);
        assert_eq!(its(&lists, of, &now), Some(skill("test")));
    }

    #[test]
    fn meh_gives_what_you_picked_in_the_repositories_a_project_shares() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        index.state.projects.insert(project, Project::default());
        let skills = Skills {
            picked: Picked::Only(["ship".to_owned()].into()),
            ..Skills::default()
        };
        index.state.skills.insert("acme/skills".to_owned(), skills);
        let known = |name: &str| KnownSkill {
            name: name.to_owned(),
            about: String::new(),
        };
        let known = KnownSkills {
            skills: ["ship", "test"].map(known).into(),
            ..KnownSkills::default()
        };
        index.skills.insert("acme/skills".to_owned(), known);
        assert_eq!(given(&index, project), skill("acme-skills:ship"));
        assert_eq!(given(&index, ProjectId::made_at(2)), []);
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
                info.agents.profiles.insert(of.profile);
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
