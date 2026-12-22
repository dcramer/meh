use super::{
    State, changed_versions, key,
    reading::{get_skill, get_skill_file},
    settle,
    there::there,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result,
        base::work::Asking,
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::api::{
    SkillsThere, Whose,
    skills::{CheckSkills, GetProjectSkills, GetThreadSkills, On, UpdateSkills},
};

const CHANGED_SINCE: &str = "they've changed again since. Look at what's new first";

pub fn routes() -> Routes {
    Routes::default()
        .on(get_thread_skills)
        .on(get_project_skills)
        .on(get_skill)
        .on(get_skill_file)
        .on(check)
        .on(update)
}

async fn get_thread_skills(
    gateway: Gateway,
    caller: Caller,
    asked: GetThreadSkills,
) -> Result<SkillsThere> {
    let GetThreadSkills { thread, wait } = asked;
    there(gateway, caller, Whose::Thread { thread }, wait).await
}

async fn get_project_skills(
    gateway: Gateway,
    caller: Caller,
    asked: GetProjectSkills,
) -> Result<SkillsThere> {
    let GetProjectSkills {
        project,
        profile,
        on: On(on),
        wait,
    } = asked;
    let of = Whose::New {
        project,
        profile,
        on,
    };
    there(gateway, caller, of, wait).await
}

pub fn look_now(
    gateway: &Gateway,
    caller: &Caller,
    only: Option<&str>,
) -> Result<Vec<(String, Asking)>> {
    gateway.with(|core| {
        let asked = core.act(caller, Keep::Soon, |step| {
            let listed = step.settings().skills.keys();
            let asked = listed.filter(|its| only.is_none_or(|only| only == *its));
            let asked: Vec<_> = asked.cloned().collect();
            settle(step, |known| {
                for repository in &asked {
                    if let Some(newest) = known.newest.get_mut(repository) {
                        newest.refused = None;
                    }
                }
            })?;
            Ok(asked)
        })?;
        let looks = core.view().work(|work| {
            let looks = asked.into_iter().map(|repository| {
                let look = work.now(&key(&repository), now_ms());
                (repository, look)
            });
            looks.collect()
        });
        Ok(looks)
    })
}

pub async fn check(gateway: Gateway, caller: Caller, asked: CheckSkills) -> Result<()> {
    look_now(&gateway, &caller, asked.repository.as_deref()).map(drop)
}

pub async fn update(gateway: Gateway, caller: Caller, asked: UpdateSkills) -> Result<()> {
    let UpdateSkills { repository, to } = asked;
    gateway.with(|core| {
        core.act(&caller, Keep::Soon, |step| {
            let newest = step.mine::<State>().known.newest.get(&repository);
            let newest = newest.and_then(|newest| newest.is.as_ref());
            let newest = newest.filter(|newest| newest.commit == to);
            let newest = newest.ok_or_else(|| GatewayError::Worker(CHANGED_SINCE.into()))?;
            step.log(format!("updated the skills of {}", newest.name));
            settle(step, |known| {
                drop(known.in_use.insert(repository, newest.clone()))
            })
        })?;
        changed_versions(&mut core.view());
        Ok(())
    })
}
