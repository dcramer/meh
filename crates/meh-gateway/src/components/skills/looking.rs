use super::{
    State, change_one, copies,
    copies::{Place, Written},
    from_github::{self, LONGEST_LOOK, Opened, Unusable, unsaved},
    model::{self, AtGitHub, WITH_ITS_ACCOUNT},
    settle, whose,
};
use crate::{
    Gateway, Keep, Result, View, While,
    base::work::{Did, Every, Failed, Job, Next, Then},
    now_ms,
    shared::repositories::{self, Head, Reader},
};
use meh_daemon_common::packs::listed::Listed;
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    shared::{SkillOrigin, ToolOwner},
};
use std::{path::PathBuf, time::Duration};

const OPEN: Duration = Duration::from_secs(5 * 60);
const CLOSED: Duration = Duration::from_secs(60 * 60);

pub(super) fn key(from: &SkillOrigin) -> JobKey {
    JobKey::new(JobKind::Skills, from.to_string())
}

fn is_signed_in(view: &View) -> bool {
    view.index().github.is_signed_in()
}

fn of_github(view: &View) -> Vec<Job> {
    let every = Every {
        open: Some(if is_signed_in(view) { OPEN } else { CLOSED }),
        closed: Some(CLOSED),
    };
    let sources = &view.mine::<State>().sources;
    let jobs = view.index().state.skills.keys().map(|repository| {
        let from = SkillOrigin::Repository(repository.clone());
        let at = sources.get(&from).and_then(|its| its.at.as_ref());
        Job {
            key: key(&from),
            every,
            last_ms: at.filter(|at| at.refused.is_none()).map(|at| at.looked_ms),
            limit: LONGEST_LOOK,
            is_shown: true,
        }
    });
    jobs.collect()
}

fn of_connectors(view: &mut View) -> (Vec<Job>, Vec<JobKey>) {
    let provider = view.mine::<State>().provider;
    let (mut jobs, mut changed) = (vec![], vec![]);
    let mut said = std::mem::take(&mut view.mine_mut::<State>().said);
    let all = (provider.all)(view);
    said.retain(|from, _| whose(from).is_some_and(|its| all.contains(&its)));
    for whose in all {
        let from = SkillOrigin::Connector(whose);
        let Some(says) = (provider.says)(view, whose) else {
            continue;
        };
        let key = key(&from);
        if said.get(&from) != Some(&says) {
            said.insert(from, says);
            changed.push(key.clone());
        }
        jobs.push(Job {
            key,
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST_LOOK,
            is_shown: false,
        });
    }
    view.mine_mut::<State>().said = said;
    (jobs, changed)
}

pub(super) fn follow(view: &mut View) {
    let mut jobs = of_github(view);
    let (connectors, changed) = of_connectors(view);
    jobs.extend(connectors);
    let wanted = jobs.iter().map(|job| job.key.clone()).collect();
    view.work(|work| {
        work.keep_only(JobKind::Skills, &wanted);
        for job in jobs {
            work.want(job, look);
        }
        changed.iter().for_each(|key| work.again(key));
    });
}

pub(super) fn all_of_github_again(view: &mut View) {
    let all = view.index().state.skills.keys();
    let all: Vec<_> = all
        .map(|its| key(&SkillOrigin::Repository(its.clone())))
        .collect();
    view.work(|work| all.iter().for_each(|key| work.again(key)));
}

pub async fn look(gateway: Gateway, which: String) -> Did {
    match which.parse() {
        Ok(SkillOrigin::Connector(whose)) => {
            follows_a_connector(&gateway, whose)?;
            Ok(Next::Never)
        }
        Ok(SkillOrigin::Repository(repository)) => asks_github(&gateway, repository).await,
        Err(_) => Ok(Next::Never),
    }
}

pub fn follows_a_connector(gateway: &Gateway, whose: ToolOwner) -> Result<()> {
    let from = SkillOrigin::Connector(whose);
    gateway.with(|core| {
        let provider = core.view().mine::<State>().provider;
        let Some(says) = (provider.says)(&core.view(), whose) else {
            return Ok(());
        };
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            settle(step, |all| {
                change_one(all, &from, |source| {
                    source.leads_to(says.leads_to);
                    let Some(mark) = says.mark else {
                        source.was_from(WITH_ITS_ACCOUNT);
                        return;
                    };
                    source.was_from(&mark);
                    source.is_now_from(mark);
                    if let Some(listed) = says.listed {
                        source.lists((*listed).clone());
                    }
                });
            })
        })?;
        super::follow(&mut core.view());
        Ok(())
    })
}

struct Known {
    at: Option<AtGitHub>,
    root: PathBuf,
    has_its_copies: bool,
}

fn known(gateway: &Gateway, from: &SkillOrigin, mark: &str) -> Known {
    gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let source = state.sources.get(from);
        let listed = source.filter(|its| its.mark == mark);
        let listed = listed.and_then(|its| its.listed.as_ref());
        let is_kept = |sum: &str| state.copies.has(&Place::newest(from, mark, sum));
        Known {
            at: source.and_then(|its| its.at.clone()),
            root: state.copies.root().to_owned(),
            has_its_copies: listed.is_some_and(|its| {
                let mut all = its.skills.values();
                !its.skills.is_empty() && all.all(|its| is_kept(&its.sum))
            }),
        }
    })
}

async fn asks_github(gateway: &Gateway, repository: String) -> Did {
    let github = gateway.with(|core| core.view().github().clone());
    let from = SkillOrigin::Repository(repository.clone());
    let last_read = gateway.with(|core| {
        let view = core.view();
        let source = view.mine::<State>().sources.get(&from);
        let at = source.and_then(|its| its.at.as_ref());
        at.map(AtGitHub::last_read).unwrap_or_default()
    });
    let head = repositories::look(gateway, &repository, Reader::Skills, last_read).await?;
    let looked_ms = head.looked_ms;
    let signed_in = gateway.with(|core| core.view().index().github.clone());
    let mark = model::mark(head.id, head.needs_sign_in(), &signed_in);
    let mark = mark.ok_or_else(|| github.why_not())?;
    let Known {
        at,
        root,
        has_its_copies,
    } = known(gateway, &from, &mark);
    let same = at.filter(|at| at.id == head.id && at.commit == head.commit);
    let refused = same.as_ref().and_then(|at| at.refused.clone());
    if let Some(why) = refused {
        return Err(as_long_as_its_this(why, looked_ms));
    }
    let (found, why) = match same.is_some() && has_its_copies {
        true => (None, None),
        false => {
            let at = (head.id, &*head.name, head.source);
            match from_github::fetch(&github, at, &repository, &head.commit).await {
                Ok(opened) => (Some(written(&root, &from, &mark, opened).await?), None),
                Err(Unusable::HasNone(why)) => (Some(Found::default()), Some(why)),
                Err(Unusable::AsLongAsItsThis(why)) => (None, Some(why)),
                Err(Unusable::ForNow(trouble) | Unusable::CantSee(trouble)) => {
                    return Err(trouble.into());
                }
            }
        }
    };
    has_looked(gateway, &from, mark, head, found, why.clone())?;
    match why {
        Some(why) => Err(as_long_as_its_this(why, looked_ms)),
        None => Ok(Next::UsualSince(looked_ms)),
    }
}

fn as_long_as_its_this(why: String, looked_ms: u64) -> Failed {
    Failed {
        why: why.into(),
        then: Then::Next(Next::UsualSince(looked_ms)),
    }
}

type Found = (Listed, Vec<Written>);

fn has_looked(
    gateway: &Gateway,
    from: &SkillOrigin,
    mark: String,
    head: Head,
    found: Option<Found>,
    refused: Option<String>,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let now = model::mark(head.id, head.needs_sign_in(), &view.index().github);
        if now.as_ref() != Some(&mark) {
            core.view().work(|work| work.again(&key(from)));
            return Ok(());
        }
        let mut kept = vec![];
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let at = AtGitHub {
                id: head.id,
                is_private: head.needs_sign_in(),
                name: head.name,
                commit: head.commit,
                looked_ms: head.looked_ms,
                refused,
            };
            let listed = found.map(|(listed, copies)| {
                let copies = copies.into_iter().map(Written::stays);
                let copies = copies.collect::<std::io::Result<Vec<_>>>();
                copies.map(|copies| (listed, copies)).map_err(unsaved)
            });
            let listed = listed.transpose()?.map(|(listed, copies)| {
                kept = copies;
                listed
            });
            settle(step, |all| {
                change_one(all, from, |source| {
                    source.leads_to(at.id.to_string());
                    source.was_from(if at.is_private {
                        WITH_ITS_ACCOUNT
                    } else {
                        &mark
                    });
                    source.at = Some(at);
                    source.is_now_from(mark);
                    match listed {
                        Some(mut listed) => {
                            listed.gone = source.not_in(&listed);
                            source.lists(listed);
                        }
                        None => source.settles(),
                    }
                });
            })
        })?;
        let mut view = core.view();
        let copies = &mut view.mine_mut::<State>().copies;
        kept.into_iter().for_each(|its| copies.has_kept(its));
        super::follow(&mut core.view());
        Ok(())
    })
}

pub(super) async fn written(
    root: &std::path::Path,
    from: &SkillOrigin,
    mark: &str,
    opened: Opened,
) -> std::result::Result<Found, Failed> {
    let (root, from, mark) = (root.to_owned(), from.clone(), mark.to_owned());
    let Opened { listed, copies } = opened;
    let writing = meh_telemetry::blocking(move || {
        let each = listed.skills.iter().filter_map(|(id, version)| {
            let place = Place::newest(&from, &mark, &version.sum);
            Some(place.write(&root, copies.get(id)?))
        });
        let written = each.collect::<std::io::Result<Vec<_>>>();
        written.map(|written| (listed, written))
    });
    let written = writing.await.map_err(|error| unsaved(error.into()))?;
    Ok(written.map_err(unsaved)?)
}

pub(super) fn now(view: &mut View, from: &SkillOrigin) -> crate::base::work::Asking {
    view.work(|work| work.now(&key(from), now_ms()))
}

pub(super) async fn tidies(gateway: Gateway, _: String) -> Did {
    let gone = gateway.with(|core| {
        let mut view = core.view();
        let wanted = view.mine::<State>().wanted_places();
        view.mine_mut::<State>().copies.leaves(&wanted)
    });
    let tidied = meh_telemetry::blocking(move || copies::tidy(&gone));
    let tidied = tidied.await.map_err(|error| unsaved(error.into()))?;
    tidied.map_err(unsaved)?;
    Ok(Next::Usual)
}
