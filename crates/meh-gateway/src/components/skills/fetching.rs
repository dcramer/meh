use super::{
    State, change_one,
    copies::Place,
    from_github::{self, LONGEST_LOOK, Unusable, unsaved},
    is_as_it_says, looking,
    model::{AtGitHub, CHANGED_SINCE, Source},
    name,
    provider::Unhad,
    settle,
};
use crate::{
    Gateway, GatewayError, Keep, Result, View, While,
    base::work::{Asking, Did, Every, Failed, Job, Next},
    now_ms,
    shared::{
        flags,
        repositories::{self, Reader},
        skills_found::flag_of,
    },
};
use meh_daemon_common::packs::{frontmatter::shortened, listed::Version};
use meh_daemon_common::{
    git_credentials::CredentialSource,
    packs::{Saved, copy::Copy},
};
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        mismatches::Mismatch,
    },
    shared::SkillOrigin,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
const HOURLY: Duration = Duration::from_secs(60 * 60);
const LONGEST_TIDY: Duration = Duration::from_secs(60);
const NO_ROOM: &str = "the gateway already keeps 1 GB of skills. Turn one off first";
const NO_ACCOUNT: &str = "git on the gateway's computer can't read it, and GitHub isn't signed in to an account that can";
const NOT_ALL_CAME: &str = "several of its skills couldn't be downloaded";
const NOT_IN_IT: &str = "its repository doesn't have that version any more";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Lacks {
    pub id: String,
    pub is: Version,
    pub mark: String,
}

fn key(from: &SkillOrigin) -> JobKey {
    JobKey::new(JobKind::SkillPacks, from.to_string())
}

fn tidying() -> JobKey {
    JobKey::new(JobKind::SkillPacks, "")
}

pub(super) type HeldUp = BTreeMap<SkillOrigin, String>;

fn cant_send(view: &View, from: &SkillOrigin) -> Option<String> {
    let provider = view.mine::<State>().provider;
    (provider.says)(view, super::whose(from)?)?.cant_send
}

fn lacks_its_account(view: &View, source: &Source) -> Option<String> {
    let lacks_it = source.lacks_its_account(&view.index().github);
    lacks_it.then(|| NO_ACCOUNT.to_owned())
}

pub(super) fn held_up(view: &mut View) -> HeldUp {
    let sources = view.mine::<State>().sources.clone();
    let each = sources.iter().filter_map(|(from, source)| {
        let its_key = key(from);
        let why = cant_send(view, from).or_else(|| lacks_its_account(view, source));
        let why = why.or_else(|| {
            let why = view.work(|work| work.rests_because(&its_key).map(str::to_owned))?;
            Some(match super::whose(from) {
                Some(whose) => (view.mine::<State>().provider.without_secrets)(view, whose, &why),
                None => why,
            })
        });
        Some((from.clone(), shortened(&why?)))
    });
    each.collect()
}

fn lacking(view: &View, from: &SkillOrigin) -> Vec<Lacks> {
    let state = view.mine::<State>();
    let Some(source) = state.sources.get(from) else {
        return vec![];
    };
    if !is_as_it_says(view, from, source) || cant_send(view, from).is_some() {
        return vec![];
    }
    let is_there = |id: &str, is: &Version| {
        let place = Place::approved(from, &is.sum);
        source.given(id) == Some(is) && state.copies.has(&place)
    };
    let lacks = source.wanted().filter(|its| !is_there(its.id, its.is));
    let lacks = lacks.map(|its| Lacks {
        id: its.id.to_owned(),
        is: its.is.clone(),
        mark: its.mark.to_owned(),
    });
    lacks.collect()
}

pub(super) fn follow(view: &mut View) {
    let all: Vec<_> = view.mine::<State>().sources.keys().cloned().collect();
    let lacked = all.into_iter().map(|from| {
        let lacks = lacking(view, &from);
        (from, lacks)
    });
    let lacked: BTreeMap<_, _> = lacked.collect();
    let state = view.mine::<State>();
    let has_unwanted = state.copies.has_unwanted(&state.wanted_places());
    let before = std::mem::replace(&mut view.mine_mut::<State>().lacked, lacked.clone());
    let mut wanted: BTreeSet<_> = lacked.keys().map(key).collect();
    wanted.insert(tidying());
    let now_ms = now_ms();
    view.work(|work| {
        work.keep_only(JobKind::SkillPacks, &wanted);
        for (from, lacks) in &lacked {
            let job = Job {
                key: key(from),
                every: Every::always(HOURLY),
                last_ms: Some(now_ms),
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, fetches);
            if !lacks.is_empty() && before.get(from) != Some(lacks) {
                work.again(&key(from));
            }
        }
        let tidy = Job {
            key: tidying(),
            every: Every::always(DAILY),
            last_ms: Some(now_ms),
            limit: LONGEST_TIDY,
            is_shown: false,
        };
        work.want(tidy, looking::tidies);
        if has_unwanted {
            work.again(&tidying());
        }
    });
}

pub(super) fn now(view: &mut View, from: &SkillOrigin) -> Asking {
    view.work(|work| work.now(&key(from), now_ms()))
}

fn why_of_all(before: Option<Failed>, why: Failed) -> Failed {
    match before {
        Some(before) if before.why != why.why => GatewayError::Worker(NOT_ALL_CAME.into()).into(),
        _ => why,
    }
}

pub(super) async fn fetches(gateway: Gateway, which: String) -> Did {
    let Ok(from) = which.parse::<SkillOrigin>() else {
        return Ok(Next::Never);
    };
    let mut tried: Vec<Lacks> = vec![];
    let mut trouble: Option<Failed> = None;
    loop {
        let next = gateway.with(|core| {
            let lacks = lacking(&core.view(), &from).into_iter();
            lacks.into_iter().find(|its| !tried.contains(its))
        });
        let Some(its) = next else { break };
        tried.push(its.clone());
        let came = match one_we_have(&gateway, &from, &its).await {
            Some(copy) => Ok(copy),
            None => fetch(&gateway, &from, &its).await,
        };
        let done = match came {
            Ok(copy) => approves(&gateway, &from, &its, copy).await,
            Err(Unhad::IsAnother(why)) => gives_up(&gateway, &from, &its, why),
            Err(Unhad::ForNow(why)) => Err(why.into()),
        };
        if let Err(why) = done {
            tracing::warn!(%from, skill = its.id, "exception.message" = %why.why, "couldn't get a skill");
            trouble = Some(why_of_all(trouble, why));
        }
    }
    trouble.map_or(Ok(Next::Usual), Err)
}

pub(super) async fn read(gateway: &Gateway, place: Place) -> Saved<(Copy, Vec<u8>)> {
    let root = gateway.with(|core| {
        let view = core.view();
        let copies = &view.mine::<State>().copies;
        copies.has(&place).then(|| copies.root().to_owned())
    });
    let Some(root) = root else {
        return Saved::Lacks;
    };
    let at = place.clone();
    let read = meh_telemetry::blocking(move || at.read(&root)).await;
    let read = read.unwrap_or(Saved::Lacks);
    if !matches!(read, Saved::AsItWas(_)) {
        gateway.with(|core| core.view().mine_mut::<State>().copies.lost(&place));
    }
    read
}

pub(super) async fn read_approved(
    gateway: &Gateway,
    from: &SkillOrigin,
    is: &Version,
) -> Option<Vec<u8>> {
    match read(gateway, Place::approved(from, &is.sum)).await {
        Saved::AsItWas((_, written)) => return Some(written),
        Saved::Differs => {
            let (from, name) = (from.clone(), Some(is.name.clone()));
            flags::raise_now(gateway, |step| {
                flag_of(step, step.own(), Mismatch::Copy { from, name })
            });
        }
        Saved::Lacks => {}
    }
    gateway.with(|core| super::follow(&mut core.view()));
    None
}

pub(super) async fn to_read(gateway: &Gateway, from: &SkillOrigin, its: Lacks) -> Result<Copy> {
    let place = Place::newest(from, &its.mark, &its.is.sum);
    let key = JobKey::new(JobKind::SkillPacks, format!("{from}#{}", its.is.sum));
    let (on, its_from) = (gateway.clone(), from.clone());
    let fetches = async move { keeps_newest(&on, &its_from, &its).await };
    let coming = gateway.with(|core| {
        core.view()
            .work(|work| work.once(key, LONGEST_LOOK, fetches, now_ms()))
    });
    coming.ends().await?;
    match read(gateway, place).await {
        Saved::AsItWas((copy, _)) => Ok(copy),
        _ => Err(GatewayError::Worker(CHANGED_SINCE.into())),
    }
}

async fn keeps_newest(
    gateway: &Gateway,
    from: &SkillOrigin,
    its: &Lacks,
) -> std::result::Result<(), Failed> {
    let copy = fetch(gateway, from, its).await.map_err(|why| match why {
        Unhad::IsAnother(why) => GatewayError::Worker(why.into()).into(),
        Unhad::ForNow(why) => Failed::from(why),
    })?;
    let root = gateway.with(|core| core.view().mine::<State>().copies.root().to_owned());
    let place = Place::newest(from, &its.mark, &its.is.sum);
    let writing = meh_telemetry::blocking(move || place.write(&root, &copy)?.stays());
    let kept = writing.await.map_err(|error| unsaved(error.into()))?;
    let kept = kept.map_err(unsaved)?;
    gateway.with(|core| core.view().mine_mut::<State>().copies.has_kept(kept));
    Ok(())
}

async fn one_we_have(gateway: &Gateway, from: &SkillOrigin, its: &Lacks) -> Option<Copy> {
    let place = Place::newest(from, &its.mark, &its.is.sum);
    match read(gateway, place).await {
        Saved::AsItWas((copy, _)) => Some(copy),
        _ => None,
    }
}

async fn fetch(
    gateway: &Gateway,
    from: &SkillOrigin,
    its: &Lacks,
) -> std::result::Result<Copy, Unhad> {
    match from {
        SkillOrigin::Connector(whose) => {
            let provider = gateway.with(|core| core.view().mine::<State>().provider);
            (provider.fetch)(gateway.clone(), *whose, its.id.clone(), its.is.clone()).await
        }
        SkillOrigin::Repository(repository) => {
            from_its_commit(gateway, (from, repository), its).await
        }
    }
}

async fn is_still_there(gateway: &Gateway, repository: &str, at: &AtGitHub) -> bool {
    let head = repositories::look(gateway, repository, Reader::Skills, at.last_read()).await;
    head.is_ok_and(|head| head.name.eq_ignore_ascii_case(&at.name))
}

async fn from_its_commit(
    gateway: &Gateway,
    (from, repository): (&SkillOrigin, &str),
    its: &Lacks,
) -> std::result::Result<Copy, Unhad> {
    let is = &its.is;
    let commit = is.commit.as_deref();
    let commit = commit.ok_or_else(|| Unhad::IsAnother(NOT_IN_IT.into()))?;
    let (github, root, at) = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let at = state.sources.get(from).and_then(|its| its.at.clone());
        let at = at.map(|at| {
            let its = (repository, at.name.as_str());
            let known = repositories::source_of(&view, repository, &at.name);
            let source = known.ok().flatten().unwrap_or_else(|| match at.is_private {
                true => repositories::allowed_source(&view, its, CredentialSource::SignIn),
                false => CredentialSource::Anonymous,
            });
            (at, source)
        });
        (view.github().clone(), state.copies.root().to_owned(), at)
    });
    let (at, source) = at.ok_or_else(|| Unhad::IsAnother(NOT_IN_IT.into()))?;
    let from_there = (at.id, &*at.name, source);
    let opened = match from_github::fetch(&github, from_there, repository, commit).await {
        Ok(opened) => opened,
        Err(Unusable::HasNone(_)) => return Err(Unhad::IsAnother(NOT_IN_IT.into())),
        Err(Unusable::AsLongAsItsThis(why)) => return Err(Unhad::IsAnother(why)),
        Err(Unusable::CantSee(_)) if is_still_there(gateway, repository, &at).await => {
            return Err(Unhad::IsAnother(NOT_IN_IT.into()));
        }
        Err(Unusable::ForNow(trouble) | Unusable::CantSee(trouble)) => {
            return Err(Unhad::ForNow(GatewayError::from(trouble).into()));
        }
    };
    let for_now = |why: Failed| Unhad::ForNow(why.why);
    let copy = opened.copies.get(&is.name).cloned();
    let its_sum = opened
        .listed
        .skills
        .get(&is.name)
        .map(|its| its.sum.clone());
    let (_, written) = looking::written(&root, from, &its.mark, opened)
        .await
        .map_err(for_now)?;
    let kept = written.into_iter().map(super::copies::Written::stays);
    let kept = kept.collect::<std::io::Result<Vec<_>>>();
    let kept = kept.map_err(|error| for_now(unsaved(error).into()))?;
    gateway.with(|core| {
        let mut view = core.view();
        let copies = &mut view.mine_mut::<State>().copies;
        kept.into_iter().for_each(|its| copies.has_kept(its));
    });
    let copy = copy.filter(|_| its_sum.as_ref() == Some(&is.sum));
    copy.ok_or_else(|| Unhad::IsAnother(NOT_IN_IT.into()))
}

async fn approves(
    gateway: &Gateway,
    from: &SkillOrigin,
    its: &Lacks,
    copy: Copy,
) -> std::result::Result<(), Failed> {
    let root = gateway.with(|core| core.view().mine::<State>().copies.root().to_owned());
    let place = Place::approved(from, &its.is.sum);
    let writing = meh_telemetry::blocking(move || place.write(&root, &copy));
    let written = writing.await.map_err(|error| unsaved(error.into()))?;
    let written = written.map_err(unsaved)?;
    let is_new = gateway.with(|core| {
        let view = core.view();
        let source = view.mine::<State>().sources.get(from).cloned();
        source.is_some_and(|source| !source.has_had(&its.id, &its.is))
    });
    let has_room = gateway.with(|core| core.view().mine::<State>().copies.has_room_for(&written));
    if is_new && !has_room {
        return gives_up(gateway, from, its, NO_ROOM.into());
    }
    gateway.with(|core| {
        let mut kept = None;
        let own = core.view().own();
        core.save_by(Some(own), While::ItsTheGateway, Keep::ForSure, |step| {
            let mut has_come = false;
            let mut unread = None;
            settle(step, |all| {
                if all.contains_key(from) {
                    change_one(all, from, |source| {
                        let is_unread = source.comes_by_trust(&its.id);
                        has_come = source.has_come(&its.id, &its.is, &its.mark);
                        unread = (has_come && is_unread).then(|| source.clone());
                    });
                }
            })?;
            if let Some(source) = unread {
                let of = name(step.settings(), from, &source);
                let of = of.unwrap_or_else(|| from.to_string());
                let what = &its.is.name;
                step.log(format!("approved {what} from {of} without a review"));
            }
            if has_come {
                kept = Some(written.stays().map_err(unsaved)?);
            }
            Ok(())
        })?;
        if let Some(kept) = kept {
            core.view().mine_mut::<State>().copies.has_kept(kept);
        }
        super::follow(&mut core.view());
        Result::Ok(())
    })?;
    Ok(())
}

fn gives_up(
    gateway: &Gateway,
    from: &SkillOrigin,
    its: &Lacks,
    why: String,
) -> std::result::Result<(), Failed> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            settle(step, |all| {
                if all.contains_key(from) {
                    change_one(all, from, |source| {
                        source.cant_come(&its.id, &its.is, &its.mark, why);
                    });
                }
            })
        })?;
        super::follow(&mut core.view());
        Result::Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_kept_one_skill_isnt_said_of_another() {
        let failed = |why: &str| Failed::from(GatewayError::Worker(why.into()));
        let alike = why_of_all(Some(failed("it's down")), failed("it's down"));
        assert_eq!(alike, failed("it's down"));
        let differ = why_of_all(Some(failed("it's down")), failed("notes.md is refused"));
        assert_eq!(differ, failed(NOT_ALL_CAME));
        assert_eq!(
            why_of_all(Some(differ), failed("it's down")),
            failed(NOT_ALL_CAME)
        );
    }
}
