use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::work::{Did, Every, Job, Next},
        components::{notifications, threads},
    },
    now_ms,
};
use meh_link::api::work::{Key, Kind};
use std::time::Duration;

const HOURLY: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);
const REST_MS: u64 = 1000;

pub fn follow(view: &mut View) {
    let job = Job {
        key: Key::new(Kind::Tidying, "what's old"),
        every: Every {
            open: Some(HOURLY),
            closed: Some(HOURLY),
        },
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, |gateway, _| tidies(gateway)));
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
