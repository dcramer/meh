use super::{
    State, changed, channel_of, fleet,
    handing::Lacking,
    sets::{percent, takes_list, was_fetched},
    show,
};
use crate::{
    Gateway, View,
    base::work::{Did, Every, Job, Next},
};
use meh_daemon_common::{
    blocking_mutex::block_in_place, disk_reserve::describe_write_error,
    incoming_file::IncomingBuild, update::Updater,
};
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    build::Build,
    release::Version,
    rpc::RpcError,
};
use std::time::Duration;
use tokio::time::Instant;

const LONGEST_FETCH: Duration = Duration::from_secs(4 * 60 * 60);
const SAYS_EVERY: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fetches {
    version: Option<Version>,
    lacking: Lacking,
}

fn key() -> JobKey {
    JobKey::new(JobKind::Builds, "")
}

fn needed(view: &View) -> Fetches {
    let fleet = fleet(view);
    Fetches {
        lacking: fleet.lacking(),
        version: fleet.offered.map(|offer| offer.version),
    }
}

pub fn follow(view: &mut View) {
    let needed = needed(view);
    let had = std::mem::replace(&mut view.mine_mut::<State>().fetches, needed.clone());
    let (has, had_then) = (&needed.lacking, &had.lacking);
    let is_new = (has.list && !had_then.list) || !has.files.is_subset(&had_then.files);
    let is_more = had.version != needed.version || is_new;
    if *has == Lacking::default() || !is_more {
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

fn why_not(error: impl ToString) -> RpcError {
    RpcError::from(error.to_string())
}

async fn fetch(gateway: Gateway) -> Did {
    let itself = gateway.with(|core| core.view().mine::<State>().itself.clone());
    let lacks = || gateway.with(|core| needed(&core.view()).lacking);
    if lacks().list {
        let channel = gateway.with(|core| channel_of(&core.view().index().state));
        if let Some((of, set)) = itself.list_on(channel).await.map_err(why_not)? {
            takes_list(&gateway, of, set).map_err(RpcError::from)?;
        }
    }
    let mut trouble = None;
    for file in lacks().files {
        if let Err(why) = fetch_one(&gateway, &itself, &file).await {
            trouble = trouble.or(Some(why));
        }
    }
    match trouble {
        Some(why) => Err(why.into()),
        None => Ok(Next::Never),
    }
}

async fn fetch_one(
    gateway: &Gateway,
    itself: &Updater,
    file: &str,
) -> std::result::Result<(), RpcError> {
    let begun = gateway.with(|core| {
        let mut view = core.view();
        let build = fleet(&view).lacks(file)?;
        let sets = &mut view.mine_mut::<State>().sets;
        sets.fetches(Some((&build, 0)));
        Some((build, sets.folder.clone()))
    });
    let Some((build, folder)) = begun else {
        return Ok(());
    };
    let fetching = Fetching(gateway, &build);
    let incoming = block_in_place(|| IncomingBuild::start(&folder, build.clone()));
    let mut incoming = incoming.map_err(|error| describe_write_error(&error))?;
    let mut coming = itself.open(&build).await.map_err(why_not)?;
    let mut said: Option<(u8, Instant)> = None;
    let mut is_whole = false;
    while let Some(bytes) = coming.next().await.map_err(why_not)? {
        if !fetching.goes_on() {
            return Ok(());
        }
        if bytes.is_empty() {
            continue;
        }
        is_whole = block_in_place(|| incoming.write_chunk(incoming.offset(), &bytes))?;
        let done = percent(incoming.offset(), build.size);
        if said.is_none_or(|(said, at)| said != done || at.elapsed() >= SAYS_EVERY) {
            gateway.with(|core| {
                let mut view = core.view();
                let sets = &mut view.mine_mut::<State>().sets;
                sets.fetches(Some((&build, done)));
                show(&mut view);
            });
            said = Some((done, Instant::now()));
        }
    }
    if !is_whole {
        return Err("the download broke off".into());
    }
    let (build, file) = block_in_place(|| incoming.finish())?;
    was_fetched(gateway, &build, &file)
        .await
        .map_err(RpcError::from)
}

struct Fetching<'a>(&'a Gateway, &'a Build);

impl Fetching<'_> {
    fn goes_on(&self) -> bool {
        let Self(gateway, build) = self;
        gateway.with(|core| {
            let view = core.view();
            let lacks = fleet(&view).lacks(&build.file);
            let is_it = lacks.is_some_and(|lacks| lacks.sum == build.sum);
            is_it && view.mine::<State>().sets.is_fetching(build)
        })
    }
}

impl Drop for Fetching<'_> {
    fn drop(&mut self) {
        let Self(gateway, _) = self;
        gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<State>().sets.fetches(None);
            changed(&mut view);
        });
    }
}
