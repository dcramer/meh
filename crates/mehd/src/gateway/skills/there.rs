use super::{Answer, Gateway};
use crate::gateway::GatewayError;
use meh_link::{
    api::{Index, SkillsThere, WantSkills, Whose, for_worker},
    place,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    skills::{Skill, pack_name},
};
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tracing::Instrument;

const AGAIN_AFTER: Duration = Duration::from_secs(60);
const AGAIN_AFTER_IT_FAILED: Duration = Duration::from_secs(5);
const FORGOTTEN_AFTER: Duration = Duration::from_secs(10 * 60);

type Of = (DeviceId, ProfileId, ProjectId, Option<ThreadId>);

struct List {
    asked: Instant,
    given: Vec<Skill>,
    its: Option<Vec<Skill>>,
    looking: Option<watch::Receiver<()>>,
}

impl List {
    fn look(&self) -> Option<&watch::Receiver<()>> {
        let looking = self.looking.as_ref();
        looking.filter(|look| look.has_changed().is_ok())
    }

    fn is_fresh(&self) -> bool {
        let lasts = match self.its {
            Some(_) => AGAIN_AFTER,
            None => AGAIN_AFTER_IT_FAILED,
        };
        self.look().is_some() || self.asked.elapsed() < lasts
    }
}

#[derive(Default)]
pub struct Lists(Mutex<BTreeMap<Of, List>>);

impl Lists {
    pub fn is_broken(&self) -> bool {
        self.0.is_poisoned()
    }

    fn begin(&self, of: Of, given: &[Skill]) -> Option<watch::Sender<()>> {
        let mut lists = self.0.lock().unwrap();
        lists.retain(|_, list| list.look().is_some() || list.asked.elapsed() < FORGOTTEN_AFTER);
        let known = lists.get_mut(&of).filter(|list| list.given == given);
        if known.as_ref().is_some_and(|list| list.is_fresh()) {
            return None;
        }
        let its = known.and_then(|list| list.its.take());
        let (ends, looking) = watch::channel(());
        let list = List {
            asked: Instant::now(),
            given: given.to_vec(),
            its,
            looking: Some(looking),
        };
        lists.insert(of, list);
        Some(ends)
    }

    fn end(&self, of: Of, look: &watch::Sender<()>, found: Option<Vec<Skill>>) {
        let mut lists = self.0.lock().unwrap();
        let is_its = |list: &&mut List| {
            let looking = list.looking.as_ref();
            looking.is_some_and(|its| its.same_channel(&look.subscribe()))
        };
        let Some(list) = lists.get_mut(&of).filter(is_its) else {
            return;
        };
        if found.is_none() {
            list.asked = Instant::now();
        }
        (list.looking, list.its) = (None, found);
    }

    fn looking(&self, of: Of) -> Option<watch::Receiver<()>> {
        self.0.lock().unwrap().get(&of)?.look().cloned()
    }

    fn now(&self, of: Of, given: Vec<Skill>) -> SkillsThere {
        let lists = self.0.lock().unwrap();
        let list = lists.get(&of).filter(|list| list.given == given);
        let its = list.and_then(|list| list.its.clone());
        SkillsThere {
            is_all: its.is_some(),
            is_looking: list.is_some_and(|list| list.look().is_some()),
            skills: its.unwrap_or(given),
        }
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

fn can_say(index: &Index, (worker, profile, ..): Of) -> bool {
    let info = index.workers.get(&worker);
    info.is_some_and(|info| info.online && info.profiles.contains(&profile))
}

impl Gateway {
    fn whose(&self, of: &Whose) -> Answer<(Option<Of>, Vec<Skill>)> {
        let index = &self.core().index;
        let (project, of) = match of {
            Whose::Thread { thread } => {
                let listed = index.threads.get(thread).ok_or(GatewayError::NoThread)?;
                let project = listed.project;
                let of = (
                    listed.worker,
                    listed.summary.profile,
                    project,
                    Some(*thread),
                );
                (project, Some(of))
            }
            Whose::New {
                project,
                profile,
                on,
            } => {
                let worker = place::pick_or_wait_for_a_sign_in(index, *project, *profile, None, on);
                let of = worker.ok().map(|worker| (worker, *profile, *project, None));
                (*project, of)
            }
        };
        Ok((of.filter(|of| can_say(index, *of)), given(index, project)))
    }

    pub async fn skills_there(&self, want: WantSkills) -> Answer<SkillsThere> {
        let (of, given) = self.whose(&want.of)?;
        let Some(of) = of else {
            return Ok(SkillsThere {
                skills: given,
                ..SkillsThere::default()
            });
        };
        if let Some(look) = self.0.listed_skills.begin(of, &given) {
            let looking = self.clone().look_at_an_agents_skills(of, look);
            tokio::spawn(looking.in_current_span());
        }
        if want.wait
            && let Some(mut looking) = self.0.listed_skills.looking(of)
        {
            let _ = looking.changed().await;
        }
        let there = self.0.listed_skills.now(of, given);
        Ok(SkillsThere {
            is_all: there.is_all && runs_there_for_sure(&want.of),
            ..there
        })
    }

    async fn look_at_an_agents_skills(self, of: Of, look: watch::Sender<()>) {
        let (worker, profile, project, thread) = of;
        let asks = for_worker::Skills {
            profile,
            project,
            thread,
        };
        let found = self.ask_worker(None, worker, asks).await;
        if let Err(error) = &found {
            tracing::warn!("exception.message" = %error, "an agent didn't say which skills it has");
        }
        self.0.listed_skills.end(of, &look, found.ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkill, KnownSkills},
        shared::{Op, Project},
    };
    use meh_proto::skills::Picked;

    fn of() -> Of {
        let (worker, profile) = (DeviceId::made_at(1), ProfileId::made_at(1));
        (worker, profile, ProjectId::made_at(1), None)
    }

    fn skill(name: &str) -> Vec<Skill> {
        vec![Skill {
            name: name.to_owned(),
            about: String::new(),
        }]
    }

    #[test]
    fn an_agent_is_asked_once_a_minute_and_sooner_if_that_failed() {
        let (lists, of, given) = (Lists::default(), of(), skill("acme-skills:ship"));
        let look = lists.begin(of, &given).unwrap();
        assert!(lists.begin(of, &given).is_none(), "one look at a time");
        let now = lists.now(of, given.clone());
        assert_eq!((now.is_all, now.is_looking), (false, true));
        assert_eq!(now.skills, given);
        lists.end(of, &look, Some(skill("test")));
        drop(look);
        assert!(lists.begin(of, &given).is_none(), "it's fresh");
        let now = lists.now(of, given.clone());
        assert_eq!((now.is_all, now.is_looking), (true, false));
        assert_eq!(now.skills, skill("test"));

        lists.0.lock().unwrap().get_mut(&of).unwrap().asked -= AGAIN_AFTER;
        let look = lists.begin(of, &given).unwrap();
        assert_eq!(lists.now(of, given.clone()).skills, skill("test"));
        lists.end(of, &look, None);
        let now = lists.now(of, given.clone());
        assert_eq!((now.skills, now.is_all), (given.clone(), false));
        assert!(lists.begin(of, &given).is_none(), "it only just failed");
        let failed = AGAIN_AFTER_IT_FAILED;
        lists.0.lock().unwrap().get_mut(&of).unwrap().asked -= failed;
        assert!(lists.begin(of, &given).is_some(), "it may work now");
    }

    #[test]
    fn what_you_picked_since_counts_at_once() {
        let (lists, of) = (Lists::default(), of());
        let (before, now) = (skill("a:ship"), skill("a:test"));
        let old = lists.begin(of, &before).unwrap();
        let new = lists.begin(of, &now).unwrap();
        lists.end(of, &old, Some(skill("ship")));
        let there = lists.now(of, now.clone());
        assert_eq!((there.skills, there.is_looking), (now.clone(), true));
        lists.end(of, &new, Some(skill("test")));
        assert_eq!(lists.now(of, now).skills, skill("test"));
    }

    #[test]
    fn a_look_that_broke_off_isnt_waited_for() {
        let (lists, of, given) = (Lists::default(), of(), skill("a:ship"));
        drop(lists.begin(of, &given).unwrap());
        assert!(lists.looking(of).is_none());
        assert!(!lists.now(of, given).is_looking);
    }

    #[test]
    fn meh_gives_what_you_picked_in_the_repositories_a_project_shares() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        index.state.projects.insert(project, Project::default());
        index.state.apply(Op::Skills {
            repository: "acme/skills".to_owned(),
            picked: Some(Picked::Only(["ship".to_owned()].into())),
        });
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
