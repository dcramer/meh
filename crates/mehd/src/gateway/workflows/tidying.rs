use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        base::work::{Did, Every, Job, Next},
        components::{extensions, notifications, skills, threads},
        shared::{error::Error, repositories},
    },
    now_ms,
};
use meh_link::api::work::{Key, Kind};
use std::{
    collections::BTreeSet,
    io,
    time::{Duration, SystemTime},
};

const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
const HOURLY: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);
const REST_MS: u64 = 1000;
const IN_USE_REST_MS: u64 = 5000;

fn clones() -> Key {
    Key::new(Kind::Tidying, "clones")
}

pub fn follow_repositories(view: &mut View) {
    if repositories::has_removed(view) {
        view.work(|work| work.again(&clones()));
    }
}

pub fn follow(view: &mut View) {
    repositories::has_removed(view);
    let job = Job {
        key: Key::new(Kind::Tidying, "what's old"),
        every: Every::always(HOURLY),
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    let clones_job = Job {
        key: clones(),
        every: Every::always(DAILY),
        ..job.clone()
    };
    view.work(|work| {
        work.want(job, |gateway, _| tidies(gateway));
        work.want(clones_job, |gateway, _| tidies_clones(gateway));
    });
}

fn ids_in_use(view: &View) -> Result<BTreeSet<u64>> {
    let mut ids = repositories::known_ids(view)?;
    ids.extend(extensions::repository_ids(view));
    ids.extend(skills::repository_ids(view));
    Ok(ids)
}

fn is_listed(gateway: &Gateway, id: u64) -> bool {
    gateway.with(|core| {
        let view = core.view();
        view.has_unread_extensions() || ids_in_use(&view).map_or(true, |ids| ids.contains(&id))
    })
}

pub async fn tidies_clones(gateway: Gateway) -> Did {
    let tidies = move || {
        let github = gateway.with(|core| core.view().github().clone());
        let removed = github
            .clones()
            .remove_unlisted(|id| is_listed(&gateway, id));
        github.clones().tidy(SystemTime::now()).and(removed)
    };
    let tidied = meh_telemetry::blocking(tidies).await;
    let is_one_in_use = tidied
        .map_err(io::Error::from)
        .flatten()
        .map_err(|error| Error::Refused(format!("couldn't tidy the clones: {error}")))?;
    Ok(match is_one_in_use {
        true => Next::At(now_ms() + IN_USE_REST_MS),
        false => Next::Usual,
    })
}

pub async fn tidies(gateway: Gateway) -> Did {
    let has_more = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            notifications::drop_old(step)?;
            threads::drop_old_trails(step)
        })
    })?;
    Ok(match has_more {
        true => Next::At(now_ms() + REST_MS),
        false => Next::Usual,
    })
}
