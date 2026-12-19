use super::State;
use crate::{
    gateway::{Gateway, GatewayError, Result, View, base::work::Failed, shared::access::Caller},
    now_ms,
    packs::sum_of,
};
use meh_link::{
    answer::read,
    api::{
        Index, SkillsThere, Whose, for_worker, order,
        work::{Key, Kind},
    },
    place,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    skills::{Skill, pack_name},
};
use std::{collections::BTreeMap, time::Duration};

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
    let given = repositories.flat_map(|(repository, picked)| {
        let known = index.skills.get(repository);
        let its = known.into_iter().flat_map(|known| &known.skills);
        its.filter(|skill| picked.has(&skill.name))
            .map(|skill| Skill {
                name: format!("{}:{}", pack_name(repository), skill.name),
                about: skill.about.clone(),
            })
    });
    given.collect()
}

fn runs_there_for_sure(of: &Whose) -> bool {
    match of {
        Whose::Thread { .. } => true,
        Whose::New { on, .. } => matches!(on, Where::Computer { .. }),
    }
}

fn can_say(index: &Index, of: Of) -> bool {
    let info = index.workers.get(&of.worker);
    info.is_some_and(|info| info.online && info.agents.profiles.contains(&of.profile))
}

fn whose(index: &Index, of: &Whose) -> Result<(Option<Of>, Vec<Skill>)> {
    let (project, of) = match of {
        Whose::Thread { thread } => {
            let listed = index.threads.get(thread).ok_or(GatewayError::NoThread)?;
            let of = Of {
                worker: listed.worker,
                profile: listed.summary.profile,
                project: listed.project,
                thread: Some(*thread),
            };
            (listed.project, Some(of))
        }
        Whose::New {
            project,
            profile,
            on,
        } => {
            let worker = place::pick_or_wait_for_a_sign_in(index, *project, *profile, None, on);
            let of = worker.ok().map(|worker| Of {
                worker,
                profile: *profile,
                project: *project,
                thread: None,
            });
            (*project, of)
        }
    };
    Ok((of.filter(|of| can_say(index, *of)), given(index, project)))
}

fn now(view: &mut View, of: Of, given: Vec<Skill>) -> SkillsThere {
    let key = of.key(&given);
    let list = view.mine::<State>().lists.of(of, &given);
    let its = list.and_then(|list| list.its.clone());
    SkillsThere {
        is_all: its.is_some(),
        is_looking: view.work(|work| work.joins(&key).is_some()),
        skills: its.unwrap_or(given),
    }
}

pub async fn there(
    gateway: Gateway,
    caller: Caller,
    whose_are_they: Whose,
    wait: bool,
) -> Result<SkillsThere> {
    let (of, given) = gateway.with(|core| whose(core.view().index(), &whose_are_they))?;
    let Some(of) = of else {
        return Ok(SkillsThere {
            skills: given,
            ..SkillsThere::default()
        });
    };
    let key = of.key(&given);
    let asks = ask(gateway.clone(), caller, of, given.clone());
    let asking = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        let lists = &mut view.mine_mut::<State>().lists;
        if lists.is_fresh(of, &given, now) {
            return view.work(|work| work.joins(&key));
        }
        lists.asks(of, &given, now);
        Some(view.work(|work| work.once(key, ANSWERS_WITHIN, asks, now)))
    });
    if let Some(asking) = asking.filter(|_| wait) {
        let _ = asking.ends().await;
    }
    let there = gateway.with(|core| now(&mut core.view(), of, given));
    Ok(SkillsThere {
        is_all: there.is_all && runs_there_for_sure(&whose_are_they),
        ..there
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
    found?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkill, KnownSkills, settings::Change},
        shared::Project,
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
        let picked = Change::PickSkills {
            repository: "acme/skills".to_owned(),
            picked: Picked::Only(["ship".to_owned()].into()),
        };
        index.state.show(&picked, 1).unwrap();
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
}
