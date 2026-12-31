use super::{
    super::{Agents, guarded, provider_of, was_removed},
    JOB_EVERY, JOB_LIMIT,
    browser::{self, Answered, Attempt, Exchanged},
    commit::{keeps_key, keeps_session},
    device::{
        DEFAULT_DEVICE_EXPIRES_S, DEFAULT_POLL_INTERVAL_S, DevicePoll, MAX_DEVICE_EXPIRES_S,
        MAX_POLL_INTERVAL_S, MAX_SLOW_DOWN_INTERVAL_S, MIN_DEVICE_EXPIRES_S, PollOutcome,
        poll_device_token, request_device_code, resolve_verification_url,
    },
};
use crate::{
    Gateway, Result, Step, View,
    base::work::{Did, Job, Next},
    log_error, now_ms,
    shared::{access::Caller, account::refused, signing_in::NOT_OPEN},
};
use meh_link::{
    api::{
        News,
        background_jobs::{JobKey, JobKind},
        provider_keys::{
            EndProviderSignIn, FinishProviderSignIn, ProviderSignIn, ProviderSignInIs,
            ProviderSignInStarted, StartProviderSignIn,
        },
    },
    scoped_http::ScopedHttpClient,
};
use meh_proto::{
    extension::{OAuthClient, OAuthGrant, OAuthStart, Provider, ProviderOAuth},
    id::DeviceId,
};

const BROWSER_EXPIRES_MS: u64 = 10 * 60 * 1000;
const TERMINAL_TTL_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Debug)]
pub(super) struct ActiveRun {
    pub(super) caller: Caller,
    pub(super) asked: StartProviderSignIn,
    pub(super) provider: Provider,
    pub(super) oauth: ProviderOAuth,
    pub(super) provider_name: String,
    pub(super) flow: Flow,
    pub(super) expires_at_ms: u64,
    pub(super) shown: ProviderSignIn,
}

#[derive(Clone, Debug)]
pub(super) enum Flow {
    DeviceCode(DevicePoll),
    Browser(Attempt),
}

fn flow_job_key(run: u64) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider-flow/{run}"))
}

fn flow_gc_job_key(run: u64) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider-flow-gc/{run}"))
}

pub(super) fn want_flows(view: &mut View) {
    let runs: Vec<u64> = view
        .mine::<Agents>()
        .provider_oauth
        .runs
        .keys()
        .copied()
        .collect();
    let terminal: Vec<(u64, u64)> = view
        .mine::<Agents>()
        .provider_oauth
        .terminal_runs
        .iter()
        .map(|(run, at)| (*run, *at))
        .collect();
    let now = now_ms();
    view.work(|work| {
        for run in runs {
            let job = Job {
                key: flow_job_key(run),
                every: JOB_EVERY,
                last_ms: None,
                limit: JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, goes_on_with_flow);
        }
        for (run, at) in terminal {
            let job = Job {
                key: flow_gc_job_key(run),
                every: JOB_EVERY,
                last_ms: None,
                limit: JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, cleans_terminal_flow);
            work.at(&flow_gc_job_key(run), at, now);
        }
    });
}

async fn cleans_terminal_flow(gateway: Gateway, which: String) -> Did {
    let Some(run_str) = which.strip_prefix("provider-flow-gc/") else {
        return Ok(Next::Never);
    };
    let Ok(run) = run_str.parse::<u64>() else {
        return Ok(Next::Never);
    };
    gateway.with(|core| {
        let mut view = core.view();
        let removed = view
            .mine_mut::<Agents>()
            .provider_oauth
            .terminal_runs
            .remove(&run);
        if removed.is_some() {
            view.show(News::ProviderSignIn { run, is: None });
        }
    });
    Ok(Next::Never)
}

pub fn forget_devices(step: &mut Step, devices: &[DeviceId]) {
    let to_cancel: Vec<u64> = step
        .mine::<Agents>()
        .provider_oauth
        .runs
        .iter()
        .filter(|(_, run)| devices.contains(&run.caller.device()))
        .map(|(id, _)| *id)
        .collect();
    if to_cancel.is_empty() {
        return;
    }
    for run in &to_cancel {
        step.show(News::ProviderSignIn {
            run: *run,
            is: None,
        });
    }
    step.change(move |state: &mut Agents| {
        for run in to_cancel {
            state.provider_oauth.runs.remove(&run);
        }
    });
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartProviderSignIn,
) -> Result<ProviderSignInStarted> {
    let (http, provider, oauth, provider_name) = gateway.with(|core| {
        let view = core.view();
        let settings = &view.index().state;
        let (provider, name) = provider_of(settings, &asked.provider)?;
        let oauth = provider
            .oauth
            .clone()
            .ok_or_else(|| refused(format!("{name} doesn't support browser sign-in")))?;
        if let Some(key) = asked.key {
            let Some((_, existing)) = settings.paid_with(key).next() else {
                return Err(was_removed());
            };
            if existing.account.provider() != Some(&*asked.provider) {
                return Err(refused("that profile belongs to another provider"));
            }
            let gets_a_key = matches!(oauth.grant, OAuthGrant::ApiKey { .. });
            match existing.account.is_oauth_provider() {
                true if gets_a_key => {
                    return Err(refused("this profile uses a sign-in, not an API key"));
                }
                false if !gets_a_key => {
                    return Err(refused("this profile uses an API key, not browser sign-in"));
                }
                _ => {}
            }
        }
        Result::Ok((guarded(&view)?, provider, oauth, name))
    })?;

    let Begun {
        flow,
        url,
        code,
        lasts_ms,
        first_after_ms,
    } = begin(&http, &oauth, asked.redirect.clone(), &provider_name).await?;
    let now = now_ms();
    let expires_at_ms = now.saturating_add(lasts_ms);

    let run = gateway.with(|core| {
        let mut view = core.view();
        let state = &mut view.mine_mut::<Agents>().provider_oauth;
        let run = now.max(state.next_run.saturating_add(1)).max(1);
        state.next_run = run;
        let shown_url = match &flow {
            Flow::DeviceCode(_) => url.clone(),
            Flow::Browser(_) => String::new(),
        };
        let shown = ProviderSignIn {
            run,
            provider: asked.provider.clone(),
            key: asked.key,
            url: shown_url,
            code: code.clone(),
            expires_at_ms,
            is: ProviderSignInIs::Waiting,
        };
        let caller_device = caller.device();
        state.runs.insert(
            run,
            ActiveRun {
                caller,
                asked,
                provider,
                oauth,
                provider_name: provider_name.clone(),
                flow,
                expires_at_ms,
                shown: shown.clone(),
            },
        );
        view.show(News::ProviderSignIn {
            run,
            is: Some(shown),
        });
        want_flows(&mut view);
        let first_at = now.saturating_add(first_after_ms).min(expires_at_ms);
        view.work(|work| {
            work.at(&flow_job_key(run), first_at, now);
        });
        let noted = core.note(
            caller_device,
            &[format!("started signing in to {provider_name}")],
        );
        log_error("couldn't write the audit log", noted);
        run
    });

    Ok(ProviderSignInStarted {
        run,
        url,
        code,
        expires_at_ms,
    })
}

struct Begun {
    flow: Flow,
    url: String,
    code: String,
    lasts_ms: u64,
    first_after_ms: u64,
}

async fn begin(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    redirect: Option<String>,
    provider_name: &str,
) -> Result<Begun> {
    match (&oauth.start, &oauth.grant) {
        (
            OAuthStart::DeviceCode { url: at },
            OAuthGrant::Session {
                client: OAuthClient::Known(client_id),
                ..
            },
        ) => {
            let device = request_device_code(http, oauth, at, client_id).await?;
            let url = resolve_verification_url(at, &device)?;
            let expires_s = device
                .expires_in
                .unwrap_or(DEFAULT_DEVICE_EXPIRES_S)
                .clamp(MIN_DEVICE_EXPIRES_S, MAX_DEVICE_EXPIRES_S);
            let interval_s = device
                .interval
                .unwrap_or(DEFAULT_POLL_INTERVAL_S)
                .clamp(1, MAX_POLL_INTERVAL_S);
            Ok(Begun {
                flow: Flow::DeviceCode(DevicePoll {
                    client_id: client_id.clone(),
                    device_code: device.device_code,
                    interval_s,
                    failures: 0,
                }),
                url,
                code: device.user_code,
                lasts_ms: expires_s * 1000,
                first_after_ms: interval_s * 1000,
            })
        }
        (
            OAuthStart::Browser {
                url: at,
                redirect_param,
            },
            _,
        ) => {
            let at = (&**at, &**redirect_param);
            let (url, attempt) = browser::begin(http, oauth, at, redirect, provider_name).await?;
            Ok(Begun {
                flow: Flow::Browser(attempt),
                url,
                code: String::new(),
                lasts_ms: BROWSER_EXPIRES_MS,
                first_after_ms: BROWSER_EXPIRES_MS,
            })
        }
        (OAuthStart::DeviceCode { .. }, _) => Err(refused(format!(
            "{provider_name} can't sign in with a code"
        ))),
    }
}

pub async fn finish(
    gateway: Gateway,
    caller: Caller,
    FinishProviderSignIn {
        provider,
        run,
        back,
    }: FinishProviderSignIn,
) -> Result<()> {
    let ended = gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let state = &mut view.mine_mut::<Agents>().provider_oauth;
        if state.terminal_runs.contains_key(&run) {
            return Ok(None);
        }
        let is_its = |its: &&mut ActiveRun| {
            its.asked.provider == provider
                && its.caller.device() == caller.device()
                && its.expires_at_ms > now
        };
        let active = state.runs.get_mut(&run).filter(is_its);
        let active = active.ok_or_else(|| refused(NOT_OPEN))?;
        let Flow::Browser(attempt) = &mut active.flow else {
            return Err(refused(NOT_OPEN));
        };
        let name = &active.provider_name;
        match attempt.is_answered_by(&back)? {
            Answered::Again => Ok(None),
            Answered::Denied => Ok(Some(format!("Sign-in was denied in {name}."))),
            Answered::Failed => Ok(Some(format!("{name} couldn't sign you in. Start again."))),
            Answered::Code => {
                active.shown.is = ProviderSignInIs::Checking;
                let shown = active.shown.clone();
                view.show(News::ProviderSignIn {
                    run,
                    is: Some(shown),
                });
                view.work(|work| {
                    let _ = work.now(&flow_job_key(run), now);
                });
                Result::Ok(None)
            }
        }
    })?;
    if let Some(why) = ended {
        update_run_stage(&gateway, run, ProviderSignInIs::Failed { why });
    }
    Ok(())
}

pub async fn end(
    gateway: Gateway,
    _caller: Caller,
    EndProviderSignIn { provider, run }: EndProviderSignIn,
) -> Result<()> {
    gateway.with(|core| {
        let mut view = core.view();
        let removed_active = {
            let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
            let matches = runs
                .get(&run)
                .is_some_and(|its| its.asked.provider == provider);
            matches.then(|| runs.remove(&run)).flatten().is_some()
        };
        let removed_terminal = view
            .mine_mut::<Agents>()
            .provider_oauth
            .terminal_runs
            .remove(&run)
            .is_some();
        if removed_active || removed_terminal {
            view.show(News::ProviderSignIn { run, is: None });
            want_flows(&mut view);
        }
    });
    Ok(())
}

pub(super) fn update_run_stage(gateway: &Gateway, run: u64, is: ProviderSignInIs) -> bool {
    gateway.with(|core| {
        let mut view = core.view();
        let shown = {
            let state = &mut view.mine_mut::<Agents>().provider_oauth;
            let Some(active) = state.runs.get_mut(&run) else {
                return false;
            };
            active.shown.is = is.clone();
            if is.is_over() {
                active.shown.url.clear();
                active.shown.code.clear();
            }
            let shown = active.shown.clone();
            if is.is_over() {
                state.runs.remove(&run);
                state
                    .terminal_runs
                    .insert(run, now_ms().saturating_add(TERMINAL_TTL_MS));
            }
            shown
        };
        view.show(News::ProviderSignIn {
            run,
            is: Some(shown),
        });
        if is.is_over() {
            want_flows(&mut view);
        }
        true
    })
}

async fn goes_on_with_flow(gateway: Gateway, which: String) -> Did {
    let Some(run_str) = which.strip_prefix("provider-flow/") else {
        return Ok(Next::Never);
    };
    let Ok(run) = run_str.parse::<u64>() else {
        return Ok(Next::Never);
    };
    let snapshot = gateway.with(|core| {
        let mut view = core.view();
        let http = guarded(&view).ok()?;
        let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
        let its = runs.get_mut(&run)?;
        let code = match &mut its.flow {
            Flow::Browser(attempt) => attempt.take_code(),
            Flow::DeviceCode(_) => None,
        };
        Some((http, its.clone(), code))
    });
    let Some((http, active, code)) = snapshot else {
        return Ok(Next::Never);
    };
    let is_answered = matches!(&active.flow, Flow::Browser(attempt) if attempt.is_answered());
    if now_ms() >= active.expires_at_ms && !is_answered {
        let why = match active.flow {
            Flow::DeviceCode(_) => "Sign-in code expired. Start again to get a new code.",
            Flow::Browser(_) => "That sign-in took too long. Start again.",
        };
        return fails(&gateway, run, why.into());
    }
    match (&active.flow, code) {
        (Flow::DeviceCode(poll), _) => polls_device_flow(&gateway, &http, run, &active, poll).await,
        (Flow::Browser(attempt), Some(code)) => {
            exchanges_code(&gateway, &http, run, &active, attempt, code).await
        }
        (Flow::Browser(_), None) if is_answered => fails(
            &gateway,
            run,
            match &active.oauth.grant {
                OAuthGrant::Session { .. } => "That sign-in was interrupted. Start again.".into(),
                OAuthGrant::ApiKey { .. } => format!(
                    "That sign-in was interrupted. {} may have made a key that meh doesn't use. \
                     Start again.",
                    active.provider_name
                ),
            },
        ),
        (Flow::Browser(_), None) => Ok(Next::At(active.expires_at_ms)),
    }
}

pub(super) fn fails(gateway: &Gateway, run: u64, why: String) -> Did {
    update_run_stage(gateway, run, ProviderSignInIs::Failed { why });
    Ok(Next::Never)
}

fn polls_again(gateway: &Gateway, run: u64, changes: impl FnOnce(&mut DevicePoll)) -> Did {
    let next_at = gateway.with(|core| {
        let mut view = core.view();
        let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
        let its = runs.get_mut(&run)?;
        let Flow::DeviceCode(poll) = &mut its.flow else {
            return None;
        };
        changes(poll);
        let after = poll.interval_s * 1000;
        Some(now_ms().saturating_add(after).min(its.expires_at_ms))
    });
    Ok(next_at.map_or(Next::Never, Next::At))
}

async fn polls_device_flow(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    poll: &DevicePoll,
) -> Did {
    match poll_device_token(http, &active.oauth, poll).await {
        PollOutcome::Pending => polls_again(gateway, run, |poll| poll.failures = 0),
        PollOutcome::SlowDown => polls_again(gateway, run, |poll| {
            poll.failures = 0;
            poll.interval_s = (poll.interval_s + 5).min(MAX_SLOW_DOWN_INTERVAL_S);
        }),
        PollOutcome::Transient => polls_again(gateway, run, |poll| {
            poll.failures = poll.failures.saturating_add(1);
            poll.interval_s = (poll.interval_s.saturating_mul(1 << poll.failures.min(4)))
                .min(MAX_POLL_INTERVAL_S);
        }),
        PollOutcome::Denied => fails(
            gateway,
            run,
            format!("Sign-in was denied in {}.", active.provider_name),
        ),
        PollOutcome::Expired => fails(
            gateway,
            run,
            "Sign-in code expired. Start again to get a new code.".into(),
        ),
        PollOutcome::Failed(why) => fails(gateway, run, why),
        PollOutcome::Granted(token) => {
            keeps_session(gateway, http, run, active, &poll.client_id, token).await
        }
    }
}

async fn exchanges_code(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    attempt: &Attempt,
    code: String,
) -> Did {
    let name = &active.provider_name;
    match browser::exchange(http, &active.oauth, attempt, code, name).await {
        Ok(Exchanged::Session(token)) => {
            keeps_session(gateway, http, run, active, attempt.client_id(), token).await
        }
        Ok(Exchanged::ApiKey(secret)) => {
            let is = match keeps_key(gateway, run, active, secret).await {
                Ok((profile, key)) => ProviderSignInIs::Done { profile, key },
                Err(err) => ProviderSignInIs::Failed {
                    why: format!(
                        "{err}. {name} made a key that meh doesn't use. You can delete it there."
                    ),
                },
            };
            update_run_stage(gateway, run, is);
            Ok(Next::Never)
        }
        Err(why) => fails(gateway, run, why),
    }
}
