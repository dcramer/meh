use crate::{
    gateway::{
        Gateway, View,
        base::work::{Did, Every, Job, Next},
        components::updates,
    },
    now_ms,
};
use meh_link::{
    answer::Failure,
    api::work::{Key, Kind},
    shared::Telemetry,
};
use std::{collections::BTreeSet, time::Duration};

const HOURLY: Duration = Duration::from_secs(60 * 60);
const LONGEST: Duration = Duration::from_secs(60);
const UNTIL_IT_HEARS_MS: u64 = 60 * 1000;

fn key() -> Key {
    Key::new(Kind::InstallCount, "this one")
}

pub fn follow(view: &mut View) {
    let is_off = view.index().state.telemetry() == Telemetry::Off;
    let job = Job {
        key: key(),
        every: Every {
            open: Some(HOURLY),
            closed: Some(HOURLY),
        },
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| match is_off {
        true => work.keep_only(Kind::InstallCount, &BTreeSet::new()),
        false => work.want(job, |gateway, _| counts(gateway)),
    });
}

async fn counts(gateway: Gateway) -> Did {
    let (has_heard, install) = gateway.with(|core| {
        let view = core.view();
        (
            updates::has_heard_the_notice(&view),
            view.index().state.install,
        )
    });
    if !has_heard {
        return Ok(Next::At(now_ms() + UNTIL_IT_HEARS_MS));
    }
    if let Some(install) = install {
        let counted = meh_telemetry::count(install).await;
        counted.map_err(Failure::from)?;
    }
    Ok(Next::Usual)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{base::work::End, bench::Bench};
    use meh_link::api::settings::Change;

    #[test]
    fn an_install_is_counted_at_the_start_and_every_hour_until_someone_turns_it_off() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let is_counted = |now_ms| {
            let mut core = gateway.core();
            core.view().work(|work| {
                let begun = work.begin(gateway, now_ms);
                let is_counted = begun.iter().any(|begun| begun.key == key());
                if is_counted {
                    work.ended(&key(), End::Did(Ok(Next::Usual)), now_ms);
                }
                is_counted
            })
        };
        let to = |level| Change::Telemetry { level };
        let hour = HOURLY.as_millis() as u64;
        assert!(is_counted(1));
        assert!(!is_counted(hour));
        assert!(is_counted(hour + 1));
        gateway.set(to(Telemetry::Off)).unwrap();
        assert!(!is_counted(3 * hour));
        gateway.set(to(Telemetry::Basic)).unwrap();
        assert!(is_counted(3 * hour));
        gateway.set(to(Telemetry::Diagnostics)).unwrap();
        assert!(is_counted(4 * hour));
    }

    #[test]
    fn what_you_share_is_the_same_after_a_restart() {
        let bench = Bench::new();
        for level in [Telemetry::Off, Telemetry::Basic, Telemetry::Diagnostics] {
            bench.gateway.set(Change::Telemetry { level }).unwrap();
            let (state, _) = bench.after_a_restart();
            assert_eq!(state.telemetry(), level);
        }
    }

    #[test]
    fn an_update_that_may_go_back_isnt_counted_yet() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let is_counted = || {
            let mut core = gateway.core();
            let begun = core.view().work(|work| work.begin(gateway, 1));
            begun.iter().any(|begun| begun.key == key())
        };
        let trial = gateway.holds_what_cant_go_back();
        assert!(!is_counted());
        drop(trial);
        assert!(is_counted());
    }
}
