use super::{State, packs::bring};
use crate::{
    gateway::{Gateway, GatewayError, Result, shared::access::Caller},
    mcp::skills::SHEET,
    packs::{Pack, Packed, about::whole, as_shown, as_text},
};
use meh_link::api::{
    connector_skills::{FileToReview, SkillFile, SkillToReview},
    skills::{GetSkill, GetSkillFile},
};
use std::collections::BTreeMap;

const NOT_THERE: &str = "its repository doesn't have that skill any more";
const CHANGED_SINCE: &str = "it changed just now. Look at it again";

fn refused(why: impl Into<String>) -> GatewayError {
    GatewayError::Worker(why.into().into())
}

struct Read {
    sum: String,
    files: BTreeMap<String, Packed>,
}

impl Read {
    async fn from(gateway: &Gateway, repository: &str, skill: &str) -> Result<Self> {
        let found = gateway.with(|core| {
            let view = core.view();
            let state = view.mine::<State>();
            let version = state.known.in_use.get(repository)?.clone();
            let sum = version.skills.get(skill)?.sum.clone();
            Some((sum, (repository.to_owned(), version, state.folder.clone())))
        });
        let (sum, wanted) = found.ok_or_else(|| refused(NOT_THERE))?;
        let its_sum = wanted.1.sum.clone();
        let pack = bring(gateway, wanted).await?;
        let skill = skill.to_owned();
        let files = meh_telemetry::blocking(move || {
            let mut pack = Pack::read(&pack, &its_sum).ok()?;
            pack.skills.remove(&skill)
        });
        let files = files.await.ok().flatten();
        let files = files.ok_or_else(|| refused(NOT_THERE))?;
        Ok(Self { sum, files })
    }

    fn text(&mut self, path: &str) -> Result<String> {
        let file = self.files.remove(path);
        let file = file.ok_or_else(|| refused(format!("it has no {path}")))?;
        as_text(file.content.0).map_err(refused)
    }
}

pub(super) async fn get_skill(
    gateway: Gateway,
    _: Caller,
    asked: GetSkill,
) -> Result<SkillToReview> {
    let mut its = Read::from(&gateway, &asked.repository, &asked.skill).await?;
    let files = its.files.keys().map(|path| FileToReview {
        path: path.clone(),
        ..FileToReview::default()
    });
    let files = files.collect();
    let sheet = its.text(SHEET)?;
    Ok(SkillToReview {
        name: asked.skill,
        about: whole(&sheet).description,
        sum: its.sum,
        files,
        sheet: as_shown(&sheet),
    })
}

pub(super) async fn get_skill_file(
    gateway: Gateway,
    _: Caller,
    asked: GetSkillFile,
) -> Result<SkillFile> {
    let mut its = Read::from(&gateway, &asked.repository, &asked.skill).await?;
    if its.sum != asked.sum {
        return Err(refused(CHANGED_SINCE));
    }
    let text = as_shown(&its.text(&asked.path)?);
    Ok(SkillFile { text })
}
