use super::repository_look::LookForRepository;
use crate::{
    Result,
    components::skills::{AddSkills, SkillsFound, SkillsToTurnOn, SkillsWanted, VisitedSkills},
    shared::{
        github::Visited,
        permissions::{AnyAction, AskedBy, Leads, Look},
    },
};
use meh_link::shared::SkillOrigin;

pub async fn add(look: Look, by: AskedBy, wanted: SkillsWanted) -> Result<Leads> {
    let repository = match look.view(|view| wanted.find(view, by))? {
        SkillsFound::Leads(leads) => return Ok(leads),
        SkillsFound::CanTurnOn(skills) => return asks(&look, by, *skills).await,
        SkillsFound::IsntListed(repository) => repository,
    };
    look.may_ask(
        by.thread,
        &AddSkills::any_from(SkillOrigin::Repository(repository.clone()), by.project),
    )?;
    let asks_next = AnyAction::new(&LookForRepository {
        repository: repository.clone(),
        asked_in: Some(by.project),
        for_skills: true,
    });
    let reads = async |visited: Visited| VisitedSkills::read(&repository, &visited).await;
    let which = (&*repository, &asks_next);
    let visited = look.read_public_repository(by.thread, which, reads).await?;
    let Some(visited) = visited else {
        return Ok(Leads::Asks(asks_next));
    };
    match wanted.choose(&repository, visited)? {
        SkillsFound::Leads(leads) => Ok(leads),
        SkillsFound::CanTurnOn(skills) => asks(&look, by, *skills).await,
        SkillsFound::IsntListed(_) => Ok(Leads::Asks(asks_next)),
    }
}

async fn asks(look: &Look, by: AskedBy, skills: SkillsToTurnOn) -> Result<Leads> {
    look.may_ask(by.thread, &skills.any_from_there(by.project))?;
    skills.asks(look, by).await
}
