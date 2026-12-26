use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::work::{Did, Every, Job, Next},
        components::{notifications, threads},
        shared::trouble::Trouble,
    },
    now_ms,
};
use meh_link::api::work::{Key, Kind};
use std::{
    io,
    time::{Duration, SystemTime},
};

const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
const HOURLY: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);
const REST_MS: u64 = 1000;

pub fn follow(view: &mut View) {
    let job = Job {
        key: Key::new(Kind::Tidying, "what's old"),
        every: Every::always(HOURLY),
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    let clones = Job {
        key: Key::new(Kind::Tidying, "clones"),
        every: Every::always(DAILY),
        ..job.clone()
    };
    view.work(|work| {
        work.want(job, |gateway, _| tidies(gateway));
        work.want(clones, |gateway, _| tidies_clones(gateway));
    });
}

async fn tidies_clones(gateway: Gateway) -> Did {
    let github = gateway.with(|core| core.view().github().clone());
    let tidied = meh_telemetry::blocking(move || github.clones().tidy(SystemTime::now())).await;
    tidied
        .map_err(io::Error::from)
        .flatten()
        .map_err(|error| Trouble::Refused(format!("couldn't tidy the clones: {error}")))?;
    Ok(Next::Usual)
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
