use super::{
    State,
    copies::Place,
    fetching::{self, Lacks},
    is_as_it_says,
    model::{CAN_CHANGE, CHANGED_SINCE, NOT_LISTED},
};
use crate::packs::listed::Version;
use crate::{
    gateway::{Gateway, GatewayError, Result, View, shared::access::Caller},
    mcp::skills::SHEET,
    packs::{Saved, about::whole, as_shown, as_text, copy::Copy},
};
use meh_link::{
    api::{
        connector_skills::{Difference, FileToReview, SkillFile, SkillToReview},
        skill_sources::{ReadSkill, ReadSkillFile},
    },
    shared::SkillsFrom,
};

fn refused(why: impl Into<String>) -> GatewayError {
    GatewayError::Worker(why.into().into())
}

struct Shown {
    is: Version,
    had: Option<Version>,
    mark: String,
}

impl Shown {
    fn as_now(&self) -> (&Version, &str) {
        (&self.is, &self.mark)
    }
}

fn to_show(view: &View, from: &SkillsFrom, id: &str) -> Result<Shown> {
    let source = view.mine::<State>().sources.get(from);
    let source = source.ok_or_else(|| refused(NOT_LISTED))?;
    let given = source.given(id).cloned();
    let now = source.now(id).cloned();
    let is = now.or_else(|| given.clone());
    let is = is.filter(|_| is_as_it_says(view, from, source));
    let is = is.ok_or_else(|| refused(NOT_LISTED))?;
    match is.sum.is_empty() {
        true => Err(refused(CAN_CHANGE)),
        false => Ok(Shown {
            is,
            had: given,
            mark: source.mark.clone(),
        }),
    }
}

async fn copy_of(gateway: &Gateway, from: &SkillsFrom, id: &str, shown: &Shown) -> Result<Copy> {
    let Shown { is, had, mark } = shown;
    let is_given = had.as_ref().is_some_and(|had| had.sum == is.sum);
    let approved = is_given.then(|| Place::approved(from, &is.sum));
    let newest = Place::newest(from, mark, &is.sum);
    for place in approved.into_iter().chain([newest]) {
        if let Saved::AsItWas((copy, _)) = fetching::read(gateway, place).await {
            return Ok(copy);
        }
    }
    let its = Lacks {
        id: id.to_owned(),
        is: is.clone(),
        mark: mark.clone(),
    };
    fetching::to_read(gateway, from, its).await
}

fn files(is: &Version, had: Option<&Version>) -> Vec<FileToReview> {
    let since = |path: &String| match had.map(|had| had.files.get(path)) {
        None => Difference::Nothing,
        Some(None) => Difference::New,
        Some(was) if was == is.files.get(path) => Difference::Nothing,
        Some(Some(_)) => Difference::Changed,
    };
    let there = is.files.keys().map(|path| FileToReview {
        path: path.clone(),
        since_last_time: since(path),
    });
    let gone = had.into_iter().flat_map(|had| had.files.keys());
    let gone = gone.filter(|path| !is.files.contains_key(*path));
    let gone = gone.map(|path| FileToReview {
        path: path.clone(),
        since_last_time: Difference::Gone,
    });
    there.chain(gone).collect()
}

fn text(gateway: &Gateway, from: &SkillsFrom, copy: &Copy, path: &str) -> Result<String> {
    let file = copy.files().get(path);
    let file = file.ok_or_else(|| refused(format!("it has no {path}")))?;
    let text = as_text(file.content.0.clone()).map_err(refused)?;
    Ok(match super::whose(from) {
        Some(whose) => gateway.with(|core| {
            let view = core.view();
            (view.mine::<State>().provider.without_secrets)(&view, whose, &text)
        }),
        None => text,
    })
}

pub(super) async fn read_skill(
    gateway: Gateway,
    _: Caller,
    asked: ReadSkill,
) -> Result<SkillToReview> {
    let ReadSkill { from, id } = asked;
    let shows = || gateway.with(|core| to_show(&core.view(), &from, &id));
    let shown = shows()?;
    let copy = copy_of(&gateway, &from, &id, &shown).await?;
    let Shown { is, had, mark } = shown;
    if shows()?.as_now() != (&is, &*mark) {
        return Err(refused(CHANGED_SINCE));
    }
    let sheet = text(&gateway, &from, &copy, SHEET)?;
    Ok(SkillToReview {
        about: whole(&sheet).description,
        sheet: as_shown(&sheet),
        files: files(&is, had.as_ref()),
        name: is.name,
        sum: is.sum,
    })
}

pub(super) async fn read_skill_file(
    gateway: Gateway,
    _: Caller,
    asked: ReadSkillFile,
) -> Result<SkillFile> {
    let ReadSkillFile {
        from,
        id,
        sum,
        path,
    } = asked;
    let shows = || gateway.with(|core| to_show(&core.view(), &from, &id));
    let shown = shows()?;
    let copy = copy_of(&gateway, &from, &id, &shown).await?;
    if shown.is.sum != sum || shows()?.as_now() != shown.as_now() {
        return Err(refused(CHANGED_SINCE));
    }
    let text = as_shown(&text(&gateway, &from, &copy, &path)?);
    Ok(SkillFile { text })
}
