use crate::gateway::{
    Gateway, Result,
    components::{connectors, extensions, skills, updates},
    shared::{access::Caller, api::Routes},
};
use meh_link::api::skills::CheckSkills;
use meh_link::api::updates::{CheckForUpdates, FoundSkills, FoundUpdates, LookForRelease};
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    join,
    time::{Instant, timeout_at},
};

const LONGEST: Duration = Duration::from_secs(30);

pub fn routes() -> Routes {
    Routes::default().on(check_for_updates).on(check_all_skills)
}

fn updated_ms(gateway: &Gateway) -> BTreeMap<String, u64> {
    gateway.with(|core| {
        let view = core.view();
        let known = view.index().skills.iter();
        known
            .map(|(repository, its)| (repository.clone(), its.updated_ms))
            .collect()
    })
}

fn to_review(gateway: &Gateway, repository: &str) -> bool {
    gateway.with(|core| {
        let view = core.view();
        view.index().skills_to_review(repository).next().is_some()
    })
}

async fn check_release(gateway: &Gateway, caller: &Caller, ends_by: Instant) -> FoundUpdates {
    let look = updates::look_for_release(gateway.clone(), caller.clone(), LookForRelease {});
    let mut found = FoundUpdates::default();
    match timeout_at(ends_by, look).await {
        Ok(Ok(release)) => found.release = release,
        Ok(Err(error)) => found.release_trouble = Some(error.to_string()),
        Err(_) => found.is_still_looking = true,
    }
    found
}

async fn check_agents(gateway: &Gateway, ends_by: Instant) -> FoundUpdates {
    let looked = timeout_at(ends_by, updates::check_agents(gateway)).await;
    FoundUpdates {
        is_still_looking: looked.is_err(),
        agents: looked
            .unwrap_or_else(|_| gateway.with(|core| core.view().index().newest_agents.clone())),
        ..FoundUpdates::default()
    }
}

async fn check_skills(
    gateway: &Gateway,
    caller: &Caller,
    ends_by: Instant,
) -> Result<FoundUpdates> {
    let before = updated_ms(gateway);
    let mut found = FoundUpdates::default();
    for (repository, look) in skills::look_now(gateway, caller, None)? {
        let trouble = match timeout_at(ends_by, look.ends()).await {
            Ok(ended) => ended.err().map(|failed| failed.to_string()),
            Err(_) => {
                found.is_still_looking = true;
                None
            }
        };
        let is_newer = to_review(gateway, &repository);
        found
            .skills
            .insert(repository, FoundSkills { is_newer, trouble });
    }
    let now = updated_ms(gateway);
    for (repository, its) in &mut found.skills {
        let before = before.get(repository).filter(|ms| **ms > 0);
        its.is_newer |= before.is_some_and(|before| now.get(repository) > Some(before));
    }
    Ok(found)
}

async fn check_all_skills(gateway: Gateway, caller: Caller, asked: CheckSkills) -> Result<()> {
    let is_for_all = asked.repository.is_none();
    skills::check(gateway.clone(), caller.clone(), asked).await?;
    if is_for_all {
        gateway.with(|core| connectors::looks_for_skills_now(&mut core.view(), &caller));
    }
    Ok(())
}

async fn check_extensions(gateway: &Gateway, ends_by: Instant) -> FoundUpdates {
    let mut found = FoundUpdates::default();
    for look in gateway.with(|core| extensions::look_now(&mut core.view())) {
        match timeout_at(ends_by, look.ends()).await {
            Ok(Ok(_)) => {}
            Ok(Err(failed)) => found.extensions_trouble = Some(failed.to_string()),
            Err(_) => found.is_still_looking = true,
        }
    }
    found
}

async fn check_for_updates(
    gateway: Gateway,
    caller: Caller,
    _: CheckForUpdates,
) -> Result<FoundUpdates> {
    let ends_by = Instant::now() + LONGEST;
    let release = check_release(&gateway, &caller, ends_by);
    let agents = check_agents(&gateway, ends_by);
    let skills = check_skills(&gateway, &caller, ends_by);
    let extensions = check_extensions(&gateway, ends_by);
    let (release, agents, skills, extensions) = join!(release, agents, skills, extensions);
    let skills = skills?;
    let all = [&release, &agents, &skills, &extensions];
    let is_still_looking = all.iter().any(|its| its.is_still_looking);
    Ok(FoundUpdates {
        release: release.release,
        release_trouble: release.release_trouble,
        agents: agents.agents,
        skills: skills.skills,
        extensions_trouble: extensions.extensions_trouble,
        is_still_looking,
    })
}
