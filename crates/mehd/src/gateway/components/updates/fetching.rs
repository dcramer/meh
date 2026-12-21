use super::{
    State,
    builds::{has_arrived, percent, say_how_much_arrived},
    changed, fleet,
};
use crate::{
    arriving::Arriving,
    aside::aside,
    gateway::{
        Gateway, Result, View,
        base::work::{Did, Every, Job, Next},
    },
    now_ms,
    spare::why_not_written,
    update::Updates as Itself,
};
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
    build::Build,
    release::Version,
};
use std::{collections::BTreeSet, time::Duration};
use tokio::time::Instant;

const LONGEST_FETCH: Duration = Duration::from_secs(4 * 60 * 60);
const WHILE_AN_APP_BRINGS_IT: Duration = Duration::from_secs(60);
const SAYS_EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fetches {
    version: Option<Version>,
    kinds: BTreeSet<String>,
}

fn key() -> Key {
    Key::new(Kind::Builds, "")
}

fn needed(view: &View) -> Fetches {
    let fleet = fleet(view);
    Fetches {
        version: fleet.offered,
        kinds: fleet.fetches().into_iter().map(str::to_owned).collect(),
    }
}

pub fn follow(view: &mut View) {
    let needed = needed(view);
    let had = std::mem::replace(&mut view.mine_mut::<State>().fetches, needed.clone());
    let is_more = had.version != needed.version || !needed.kinds.is_subset(&had.kinds);
    if needed.kinds.is_empty() || !is_more {
        return;
    }
    let job = Job {
        key: key(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: LONGEST_FETCH,
        is_shown: true,
    };
    let rests = had.version == needed.version && is_in_trouble(view);
    view.work(|work| {
        work.want(job, |gateway, _| fetch(gateway));
        if !rests {
            work.again(&key());
        }
    });
}

fn is_in_trouble(view: &View) -> bool {
    let doing = view.index().work.get(&key());
    doing.is_some_and(|doing| doing.trouble.is_some())
}

pub fn try_again(view: &mut View) {
    if is_in_trouble(view) {
        view.work(|work| work.again(&key()));
    }
}

async fn fetch(gateway: Gateway) -> Did {
    let (itself, needed) = gateway.with(|core| {
        let view = core.view();
        (view.mine::<State>().itself.clone(), needed(&view))
    });
    if needed.kinds.is_empty() {
        return Ok(Next::Never);
    }
    let builds = itself.builds().await;
    let builds = builds.map_err(|error| Failure::from(error.to_string()))?;
    let (mut waits, mut trouble) = (false, None);
    for kind in &needed.kinds {
        let fetched = match builds.iter().find(|build| build.file == *kind) {
            Some(build) => fetch_one(&gateway, &itself, build).await,
            None => Err(format!("the release has nothing for {kind}").into()),
        };
        match fetched {
            Ok(is_done) => waits |= !is_done,
            Err(why) => trouble = trouble.or(Some(why)),
        }
    }
    match (trouble, waits) {
        (Some(why), _) => Err(why.into()),
        (None, true) => Ok(Next::At(
            now_ms() + WHILE_AN_APP_BRINGS_IT.as_millis() as u64,
        )),
        (None, false) => Ok(Next::Never),
    }
}

async fn fetch_one(
    gateway: &Gateway,
    itself: &Itself,
    build: &Build,
) -> std::result::Result<bool, Failure> {
    let folder = gateway.with(|core| -> std::result::Result<_, Failure> {
        let mut view = core.view();
        if !needed(&view).kinds.contains(&build.file) {
            return Ok(None);
        }
        fleet(&view).why_not_fetched(build).map_err(Failure::from)?;
        let builds = &mut view.mine_mut::<State>().builds;
        if builds.is_bringing(&build.file) {
            return Ok(None);
        }
        builds.fetches(build.clone());
        Ok(Some(builds.folder.clone()))
    })?;
    let Some(folder) = folder else {
        return Ok(gateway.with(|core| !needed(&core.view()).kinds.contains(&build.file)));
    };
    let fetching = Fetching(gateway, build);
    let arriving = aside(|| Arriving::start(&folder, build.clone()));
    let mut arriving = arriving.map_err(|error| why_not_written(&error))?;
    let mut coming = itself
        .open(build)
        .await
        .map_err(|error| error.to_string())?;
    let mut said: Option<(u8, Instant)> = None;
    let mut is_whole = false;
    while let Some(bytes) = coming.next().await.map_err(|error| error.to_string())? {
        if !fetching.goes_on(itself) {
            return Ok(false);
        }
        if bytes.is_empty() {
            continue;
        }
        is_whole = aside(|| arriving.take(arriving.at(), &bytes))?;
        let done = percent(arriving.at(), build.size);
        if said.is_none_or(|(said, at)| said != done || at.elapsed() >= SAYS_EVERY) {
            say_how_much_arrived(gateway, build, arriving.at());
            said = Some((done, Instant::now()));
        }
    }
    if !is_whole {
        return Err("the download broke off".into());
    }
    let (build, file) = aside(|| arriving.finish())?;
    let arrived: Result<()> = has_arrived(gateway, build, &file).await;
    arrived.map_err(Failure::from)?;
    Ok(true)
}

struct Fetching<'a>(&'a Gateway, &'a Build);

impl Fetching<'_> {
    fn goes_on(&self, itself: &Itself) -> bool {
        let Self(gateway, build) = self;
        let is_wanted =
            || gateway.with(|core| core.view().mine::<State>().builds.is_fetching(build));
        itself.offered() == build.version() && is_wanted()
    }
}

impl Drop for Fetching<'_> {
    fn drop(&mut self) {
        let Self(gateway, build) = self;
        gateway.with(|core| {
            let mut view = core.view();
            if view.mine_mut::<State>().builds.stops_fetching(build) {
                changed(&mut view);
            }
        });
    }
}
