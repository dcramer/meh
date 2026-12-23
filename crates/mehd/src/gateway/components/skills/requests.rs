use super::{
    State, change_one, looking,
    model::{NOT_LISTED, Source},
    name,
    reading::{read_skill, read_skill_file},
    settle,
    there::there,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result,
        base::work::Asking,
        shared::{access::Caller, api::Routes},
    },
    packs::is_a_name,
};
use meh_link::{
    api::{
        SkillsThere, Whose,
        skill_sources::{SetSkills, SetSource},
        skills::{CheckSkills, GetProjectSkills, GetThreadSkills, On},
    },
    shared::SkillsFrom,
};
use std::collections::{BTreeMap, BTreeSet};

const ODD_NAME: &str = "it has a name that no agent can use";
const OF: &str = "\u{0}";

pub fn routes() -> Routes {
    Routes::default()
        .on(get_thread_skills)
        .on(get_project_skills)
        .on(read_skill)
        .on(read_skill_file)
        .on(set_skills)
        .on(set_source)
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
            settle(step, |all| {
                for repository in &asked {
                    let from = SkillsFrom::Repository(repository.clone());
                    change_one(all, &from, |source| {
                        source.at.iter_mut().for_each(|at| at.refused = None);
                    });
                }
            })?;
            Ok(asked)
        })?;
        let mut view = core.view();
        let looks = asked.into_iter().map(|repository| {
            let look = looking::now(&mut view, &SkillsFrom::Repository(repository.clone()));
            (repository, look)
        });
        Ok(looks.collect())
    })
}

pub async fn check(gateway: Gateway, caller: Caller, asked: CheckSkills) -> Result<()> {
    look_now(&gateway, &caller, asked.repository.as_deref()).map(drop)
}

fn refused(why: &str) -> GatewayError {
    GatewayError::Worker(why.into())
}

fn changes(
    gateway: &Gateway,
    caller: &Caller,
    from: &SkillsFrom,
    change: impl FnOnce(&mut Source, &mut Vec<String>) -> std::result::Result<(), &'static str>,
    answered: impl IntoIterator<Item = String>,
) -> Result<()> {
    gateway.with(|core| {
        core.act(caller, Keep::ForSure, |step| {
            if !step.settings().has_source(from) {
                return Err(refused(NOT_LISTED));
            }
            let mut lines = vec![];
            let mut changed = Ok(());
            settle(step, |all| {
                change_one(all, from, |source| changed = change(source, &mut lines));
            })?;
            changed.map_err(refused)?;
            let source = step.mine::<State>().sources.get(from).cloned();
            let source = source.unwrap_or_default();
            let of = name(step.settings(), from, &source).unwrap_or_else(|| from.to_string());
            for line in lines {
                step.log(line.replace(OF, &of));
            }
            step.edit(|state| {
                for id in answered {
                    state.has_answered_for_skill(from, &id);
                }
                Ok(())
            })?;
            settle(step, |_| {})
        })?;
        super::follow(&mut core.view());
        Ok(())
    })
}

fn turns_on(
    source: &mut Source,
    yes: &BTreeMap<String, String>,
    lines: &mut Vec<String>,
) -> std::result::Result<(), &'static str> {
    for (id, sum) in yes {
        source.yes(id, sum)?;
        let name = source.now(id).map_or(id, |now| &now.name);
        if !is_a_name(name) {
            return Err(ODD_NAME);
        }
        lines.push(format!("approved {name} from {OF}"));
    }
    Ok(())
}

fn turns_off(source: &mut Source, off: &BTreeSet<String>, lines: &mut Vec<String>) {
    for id in off {
        if source.entries.contains_key(id) || source.takes_all {
            let name = source.called(id);
            lines.push(format!("turned {name} from {OF} off"));
        }
        source.off(id);
    }
}

pub(super) async fn set_skills(gateway: Gateway, caller: Caller, asked: SetSkills) -> Result<()> {
    let SetSkills { from, yes, off } = asked;
    let answered: Vec<_> = yes.keys().chain(&off).cloned().collect();
    let change = |source: &mut Source, lines: &mut Vec<String>| {
        turns_on(source, &yes, lines)?;
        turns_off(source, &off, lines);
        Ok(())
    };
    changes(&gateway, &caller, &from, change, answered)
}

pub(super) async fn set_source(gateway: Gateway, caller: Caller, asked: SetSource) -> Result<()> {
    let SetSource {
        from,
        is_trusted,
        takes_all,
        yes,
        off,
    } = asked;
    let answered: Vec<_> = yes.keys().chain(&off).cloned().collect();
    let change = |source: &mut Source, lines: &mut Vec<String>| {
        turns_off(source, &off, lines);
        if let Some(is_trusted) = is_trusted.filter(|now| *now != source.is_trusted) {
            lines.push(match is_trusted {
                true => format!("approved every new version from {OF}, without a review"),
                false => format!("wants to review new versions from {OF}"),
            });
            source.is_trusted(is_trusted);
        }
        if let Some(takes_all) = takes_all.filter(|now| *now != source.takes_all) {
            lines.push(match takes_all {
                true => format!("turned on every skill from {OF}, also new ones"),
                false => format!("only turns on chosen skills from {OF}"),
            });
            source.takes_all(takes_all);
        }
        turns_on(source, &yes, lines)
    };
    changes(&gateway, &caller, &from, change, answered)
}
