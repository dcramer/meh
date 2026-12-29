use super::{
    State,
    cache::Place,
    fetching::{self, Lacks},
    is_as_it_says,
    model::{CAN_CHANGE, CHANGED_SINCE, NOT_LISTED},
    refused,
};
use crate::{Gateway, Result, View, shared::access::Caller};
use meh_daemon_common::packs::listed::Version;
use meh_daemon_common::{
    mcp::{Hidden, skills::SHEET},
    packs::{Reviewed, Saved, as_text, copy::Copy, not_shown_of, reviewed},
};
use meh_link::{
    api::{
        connector_skills::{Difference, FileToReview, NotShown, SkillFile, SkillToReview},
        skill_sources::{ReadSkill, ReadSkillFile},
    },
    shared::SkillOrigin,
};
use std::{collections::BTreeMap, sync::Arc};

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

fn to_show(view: &View, from: &SkillOrigin, id: &str) -> Result<Shown> {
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

async fn copy_of(gateway: &Gateway, from: &SkillOrigin, id: &str, shown: &Shown) -> Result<Copy> {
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

pub(super) async fn copy_to_request(
    gateway: Gateway,
    (from, id, is, mark): (SkillOrigin, String, Version, String),
) -> Result<Copy> {
    let had = gateway.with(|core| {
        let view = core.view();
        let source = view.mine::<State>().sources.get(&from);
        source.and_then(|its| its.given(&id).cloned())
    });
    copy_of(&gateway, &from, &id, &Shown { is, had, mark }).await
}

async fn not_shown_beside_the_sheet(copy: &Arc<Copy>) -> Result<BTreeMap<String, NotShown>> {
    let copy = copy.clone();
    let look = move || {
        let files = copy.files().iter().filter(|(path, _)| *path != SHEET);
        let files = files.map(|(path, file)| (path.clone(), not_shown_of(&file.content.0)));
        files.collect()
    };
    meh_telemetry::blocking(look)
        .await
        .map_err(|error| refused(error.to_string()))
}

fn files(
    is: &Version,
    had: Option<&Version>,
    not_shown: &BTreeMap<String, NotShown>,
) -> Vec<FileToReview> {
    let since = |path: &String| match had.map(|had| had.files.get(path)) {
        None => Difference::Nothing,
        Some(None) => Difference::New,
        Some(was) if was == is.files.get(path) => Difference::Nothing,
        Some(Some(_)) => Difference::Changed,
    };
    let there = is.files.keys().map(|path| FileToReview {
        path: path.clone(),
        since_last_time: since(path),
        not_shown: not_shown.get(path).copied().unwrap_or_default(),
    });
    let gone = had.into_iter().flat_map(|had| had.files.keys());
    let gone = gone.filter(|path| !is.files.contains_key(*path));
    let gone = gone.map(|path| FileToReview {
        path: path.clone(),
        since_last_time: Difference::Gone,
        not_shown: NotShown::default(),
    });
    there.chain(gone).collect()
}

fn secrets_of(gateway: &Gateway, from: &SkillOrigin) -> Option<Hidden> {
    let whose = super::whose(from)?;
    Some(gateway.with(|core| {
        let view = core.view();
        (view.mine::<State>().provider.secrets)(&view, whose)
    }))
}

async fn review(copy: &Copy, path: &str, secrets: Option<Hidden>) -> Result<Reviewed> {
    let file = copy.files().get(path);
    let file = file.ok_or_else(|| refused(format!("it has no {path}")))?;
    let text = as_text(file.content.0.clone()).map_err(refused)?;
    let look = move || reviewed(&text, secrets.as_ref());
    meh_telemetry::blocking(look)
        .await
        .map_err(|error| refused(error.to_string()))
}

async fn review_all(
    (is, had): (&Version, Option<&Version>),
    copy: Copy,
    secrets: Option<Hidden>,
) -> Result<SkillToReview> {
    let copy = Arc::new(copy);
    let sheet = review(&copy, SHEET, secrets).await?;
    let mut not_shown = not_shown_beside_the_sheet(&copy).await?;
    not_shown.insert(SHEET.to_owned(), sheet.not_shown);
    Ok(SkillToReview {
        about: sheet.about,
        sheet: sheet.text,
        not_shown: sheet.not_shown,
        files: files(is, had, &not_shown),
        name: is.name.clone(),
        sum: is.sum.clone(),
    })
}

async fn review_file(copy: &Copy, path: &str, secrets: Option<Hidden>) -> Result<SkillFile> {
    let shown = review(copy, path, secrets).await?;
    Ok(SkillFile {
        text: shown.text,
        not_shown: shown.not_shown,
    })
}

pub async fn review_requested(
    gateway: &Gateway,
    (from, is): (&SkillOrigin, &Version),
    copy: Copy,
) -> Result<SkillToReview> {
    review_all((is, None), copy, secrets_of(gateway, from)).await
}

pub async fn review_requested_file(
    gateway: &Gateway,
    from: &SkillOrigin,
    copy: &Copy,
    path: &str,
) -> Result<SkillFile> {
    review_file(copy, path, secrets_of(gateway, from)).await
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
    let its = (&shown.is, shown.had.as_ref());
    let reviewed = review_all(its, copy, secrets_of(&gateway, &from)).await?;
    match shows()?.as_now() == shown.as_now() {
        true => Ok(reviewed),
        false => Err(refused(CHANGED_SINCE)),
    }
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
    review_file(&copy, &path, secrets_of(&gateway, &from)).await
}
