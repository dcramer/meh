use super::{
    super::quotas::{forget as forget_quotas, quota_is},
    Agents, Asking, LONGEST, ask, asking, is_its_secret,
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::work::{Did, Every, Job, Next},
    now_ms,
    shared::{account::refused, threads::Turned},
};
use jiff::Timestamp;
use meh_link::{
    api::{
        News,
        background_jobs::{JobKey, JobKind},
    },
    shared::State as Settings,
};
use meh_proto::{
    extension::{InstalledExtension, Limits},
    id::{KeyId, ProfileId},
    quota::{Reading, window_minutes},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MINUTE_MS: u64 = 60 * 1000;
const ANY_MODEL: &str = "all";
const EVERY: Every = Every {
    open: Some(Duration::from_secs(60 * 60)),
    closed: None,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in super::super) struct Asked {
    pub last_ms: Option<u64>,
    again_ms: Option<u64>,
}

pub(in super::super) type LastAsked = BTreeMap<KeyId, Asked>;

fn job(key: KeyId) -> JobKey {
    JobKey::new(JobKind::ProviderLimits, key.to_string())
}

fn has_limits(settings: &Settings, key: KeyId) -> bool {
    let its = settings.paid_with(key).next();
    let id = its.and_then(|(_, its)| its.account.provider());
    let id = id.filter(|id| settings.has_on(id));
    let kept = id.and_then(|id| settings.extensions.get(id));
    let provider = kept.and_then(InstalledExtension::provider);
    provider.is_some_and(|provider| provider.limits.is_some())
}

pub(super) fn follow(view: &mut View) {
    let settings = &view.index().state;
    let keys = settings.keys.keys().copied();
    let keys: Vec<_> = keys.filter(|key| has_limits(settings, *key)).collect();
    let quotas = &view.index().quotas;
    let known = |key: &KeyId| {
        let mut its = settings.paid_with(*key);
        its.find_map(|(id, _)| quotas.get(id).filter(|its| !its.is_empty()))
    };
    let shares = keys.iter().flat_map(|key| {
        let readings = known(key);
        let its = settings.paid_with(*key);
        let lacking = its.filter(|(id, _)| quotas.get(id).is_none_or(Vec::is_empty));
        lacking.filter_map(move |(id, _)| Some((*id, readings?.clone())))
    });
    let shares: Vec<_> = shares.collect();
    let wanted = keys.iter().map(|key| {
        let as_of = known(key).into_iter().flatten().map(|its| its.as_of_ms);
        (*key, as_of.max())
    });
    let wanted: Vec<_> = wanted.collect();
    let jobs = keys.iter().map(|key| job(*key)).collect();
    view.work(|work| {
        work.keep_only(JobKind::ProviderLimits, &jobs);
        for (key, last_ms) in wanted {
            let wants = Job {
                key: job(key),
                every: EVERY,
                last_ms,
                limit: LONGEST,
                is_shown: false,
            };
            work.want(wants, move |gateway, _| look(gateway, key));
        }
    });
    for (profile, readings) in shares {
        view.show(News::Quota { profile, readings });
    }
}

pub fn threads_changed(view: &mut View, all: &[Turned]) {
    let ended = all.iter().filter(|its| {
        let was_running = its.before.as_ref().is_some_and(|its| its.status.is_running);
        was_running && !its.now.status.is_running
    });
    let settings = &view.index().state;
    let keys = ended.filter_map(|its| {
        let profile = settings.profiles.get(&its.now.summary.profile)?;
        profile.account.provider_key()
    });
    let keys: BTreeSet<_> = keys.filter(|key| has_limits(settings, *key)).collect();
    let now = now_ms();
    for key in keys {
        let asked = &mut view.mine_mut::<Agents>().limits_asked;
        let asked = asked.entry(key).or_default();
        let at = asked.last_ms.map_or(now, |last| now.max(last + MINUTE_MS));
        asked.again_ms = Some(at);
        view.work(|work| work.at(&job(key), at, now));
    }
}

pub(super) fn is_replaced(step: &mut Step, key: KeyId) -> Result<()> {
    let its = step.settings().paid_with(key);
    let its: Vec<ProfileId> = its.map(|(id, _)| *id).collect();
    forget_quotas(step, &its)?;
    for profile in its {
        if step.index().quotas.contains_key(&profile) {
            let readings = vec![];
            step.show(News::Quota { profile, readings });
        }
    }
    Ok(())
}

pub(super) fn asks_again(view: &mut View, key: KeyId) {
    view.work(|work| work.again(&job(key)));
}

pub(super) async fn look(gateway: Gateway, key: KeyId) -> Did {
    let asking = gateway.with(|core| {
        let mut view = core.view();
        let asked = &mut view.mine_mut::<Agents>().limits_asked;
        let now = Asked {
            last_ms: Some(now_ms()),
            again_ms: None,
        };
        asked.insert(key, now);
        asking(&view, key)
    })?;
    let Asking {
        http,
        provider,
        name,
        mut secret,
        is_oauth,
    } = asking;
    let Some(limits) = &provider.limits else {
        return Ok(Next::Never);
    };
    let (mut status, mut json) = ask(&http, &limits.place, &secret).await?;
    if status == reqwest::StatusCode::UNAUTHORIZED && is_oauth {
        let mark = meh_daemon_common::secrets::mark_of(&secret);
        secret = super::oauth::refresh_single_flight(gateway.clone(), key, Some(&mark)).await?;
        (status, json) = ask(&http, &limits.place, &secret).await?;
    }
    if !status.is_success() {
        return Err(refused(format!("{name} returned an error ({})", status.as_u16())).into());
    }
    let readings = read(limits, &json, now_ms());
    if readings.is_empty() {
        return Err(refused(format!("{name} didn't report remaining usage")).into());
    }
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            is_read(step, key, &secret, &readings)
        })?;
        let view = core.view();
        let asked = view.mine::<Agents>().limits_asked.get(&key);
        let again_ms = asked.and_then(|asked| asked.again_ms);
        Ok(again_ms.map_or(Next::Usual, Next::At))
    })
}

fn is_read(step: &mut Step, key: KeyId, secret: &str, readings: &[Reading]) -> Result<()> {
    if !is_its_secret(step, key, secret) || !has_limits(step.settings(), key) {
        return Ok(());
    }
    let its = step.settings().paid_with(key);
    let its: Vec<ProfileId> = its.map(|(id, _)| *id).collect();
    its.into_iter()
        .try_for_each(|profile| quota_is(step, profile, readings.to_vec()))
}

fn read(limits: &Limits, answer: &Value, as_of_ms: u64) -> Vec<Reading> {
    let windows = limits.windows.iter().filter_map(|(window, at)| {
        let its = answer.pointer(at)?;
        let used = its.pointer(&limits.used)?;
        let used = used.as_f64().or_else(|| used.as_str()?.parse().ok())?;
        Some(Reading {
            limit: ANY_MODEL.to_owned(),
            name: None,
            window: window.clone(),
            used_percent: used.is_finite().then_some(used)?.clamp(0.0, 100.0),
            resets_at_ms: its.pointer(&limits.resets).and_then(at_ms),
            as_of_ms,
        })
    });
    let mut windows: Vec<_> = windows.collect();
    windows.sort_by_key(|its| window_minutes(&its.window).unwrap_or(u64::MAX));
    windows
}

fn at_ms(said: &Value) -> Option<u64> {
    let at: Timestamp = said.as_str()?.parse().ok()?;
    at.as_millisecond().try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_window_is_read_where_the_provider_says_and_left_out_if_it_isnt_there() {
        let limits: Limits = serde_json::from_value(json!({
            "url": "https://acme.dev/usage",
            "windows": {"5-hour": "/usage/rolling", "week": "/usage/weekly", "month": "/usage/monthly", "day": "/usage/none"},
            "used": "/percent",
            "resets": "/resetsAt",
        }))
        .unwrap();
        let answer = json!({"usage": {
            "rolling": {"percent": 12.5, "resetsAt": "2026-12-22T18:00:00.000Z"},
            "weekly": {"percent": "140", "resetsAt": null},
            "monthly": {"percent": 3},
        }});
        let read = read(&limits, &answer, 7);
        let said = read.iter().map(|its| {
            assert!(its.is_general() && its.as_of_ms == 7);
            (&*its.window, its.used_percent, its.resets_at_ms)
        });
        let expected = [
            ("5-hour", 12.5, Some(1_797_962_400_000)),
            ("week", 100.0, None),
            ("month", 3.0, None),
        ];
        assert_eq!(said.collect::<Vec<_>>(), expected);
    }
}
