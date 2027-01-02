use super::{State, alerts::is_in_space, set_push, settle_alerts};
use crate::{
    Gateway, Keep, View, While,
    base::work::{Did, Every, Failed, Job, Next},
    now_ms,
    shared::sign_ins,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::{
    api::{
        Index, News, Why,
        background_jobs::{JobKey, JobKind},
        notifications::PushRegistration,
        sign_ins::SignInTo,
    },
    keys::{DeviceKey, Purpose},
    push::{PushAlert, canonical_push_body, seal_alert},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{DeviceId, ThreadId};
use reqwest::redirect::Policy;
use serde_json::json;
use std::{fmt, time::Duration};

const DEFAULT_RELAY: &str = "https://meh.tools/api/push";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const POST_TIMEOUT: Duration = Duration::from_secs(10);
const JOB_LIMIT: Duration = Duration::from_secs(60);
const ALERT_TTL_S: u64 = 24 * 60 * 60;
const CLEAR_TTL_S: u64 = 60 * 60;
const MAX_PENDING: usize = 256;

#[derive(Clone, Debug)]
pub(super) struct Http(reqwest::Client);

impl Default for Http {
    fn default() -> Self {
        let client = meh_link::tls::internet()
            .user_agent("meh")
            .redirect(Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(POST_TIMEOUT)
            .build();
        Self(client.expect("the client's settings are fixed"))
    }
}

impl PartialEq for Http {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Default)]
pub(super) struct Signer(Option<DeviceKey>);

impl From<DeviceKey> for Signer {
    fn from(key: DeviceKey) -> Self {
        Self(Some(key))
    }
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Signer")
    }
}

impl PartialEq for Signer {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PendingPush {
    pub device: DeviceId,
    pub threads: Vec<ThreadId>,
    pub alert: Option<PushAlert>,
    pub collapse_id: String,
}

impl PendingPush {
    fn besides_its_badge(&self) -> Option<PushAlert> {
        let alert = self.alert.clone()?;
        Some(PushAlert { badge: 0, ..alert })
    }
}

fn job_key() -> JobKey {
    JobKey::new(JobKind::Push, "")
}

fn clear_key(device: DeviceId, collapse_id: &str) -> String {
    format!("clear/{device}/{collapse_id}")
}

fn relay_url() -> String {
    std::env::var("MEH_PUSH_RELAY")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_RELAY.to_owned())
}

fn safe_collapse(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect()
}

fn is_shown(index: &Index, thread: ThreadId, knows_spaces: bool) -> bool {
    knows_spaces || !is_in_space(index, thread)
}

fn badge(index: &Index, knows_spaces: bool) -> u32 {
    let unread = index.notifications.unread.iter();
    unread
        .filter(|(thread, item)| item.what.needs_you() && is_shown(index, **thread, knows_spaces))
        .count() as u32
}

pub fn build_push_alert(
    index: &Index,
    news: &News,
    knows_spaces: bool,
) -> Option<(Vec<ThreadId>, String, PushAlert)> {
    let badge = badge(index, knows_spaces);
    match news {
        News::Alert {
            thread,
            why,
            text,
            threads,
        } => {
            let all = if threads.is_empty() {
                vec![*thread]
            } else {
                threads.clone()
            };
            if !all.iter().all(|id| is_shown(index, *id, knows_spaces)) {
                return None;
            }
            let listed = (all.len() == 1)
                .then(|| index.threads.get(thread))
                .flatten();
            let title = listed.map(|it| it.summary.title.clone());
            let asks_permission = index.waiting_permission(*thread).is_some();
            let (question, choices) = match (why, listed) {
                (Why::NeedsYou, Some(it)) if !asks_permission => (
                    it.summary.question.map(|id| id.to_string()),
                    it.summary.choices.clone(),
                ),
                _ => (None, vec![]),
            };
            let why_word = match why {
                Why::NeedsYou => "needs_you",
                Why::Failed => "failed",
                Why::Finished => "finished",
            };
            let collapse_id = safe_collapse(&thread.to_string());
            let alert = PushAlert {
                thread: thread.to_string(),
                why: why_word.to_owned(),
                title,
                text: text.clone(),
                threads: all.iter().map(ToString::to_string).collect(),
                question,
                choices,
                badge,
                sign_in: None,
                device: None,
            };
            Some((all, collapse_id, alert))
        }
        News::SignInAlert { to } => {
            let id = json!(to).to_string();
            let label = match to {
                SignInTo::Profile { profile, .. } => index
                    .state
                    .profiles
                    .get(profile)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "your profile".to_owned()),
                SignInTo::Connector { connector } => sign_ins::name(&index.state, *connector)
                    .unwrap_or_else(|_| "your connector".to_owned()),
            };
            let collapse_id = safe_collapse(&format!("sign-in-{id}"));
            let alert = PushAlert {
                thread: collapse_id.clone(),
                why: "sign_in".to_owned(),
                title: Some(format!("Sign in to {label}")),
                text: "Open meh to sign in.".to_owned(),
                threads: vec![],
                question: None,
                choices: vec![],
                badge,
                sign_in: Some(id),
                device: None,
            };
            Some((vec![], collapse_id, alert))
        }
        News::DeviceAlert { device, about } => {
            let name = index.state.device_name(*device);
            let (title, text) = match about {
                meh_link::trust_alert::TrustAlert::Joined => (
                    format!("{name} joined"),
                    "If you don't recognize the device, remove it in Settings.".to_owned(),
                ),
                meh_link::trust_alert::TrustAlert::CopiedKey => (
                    format!("{name} has a duplicate key"),
                    "Two devices are using the same key. Block the device in Settings.".to_owned(),
                ),
                meh_link::trust_alert::TrustAlert::Outdated => (
                    format!("{name} needs an update"),
                    "It can't start threads until it's updated.".to_owned(),
                ),
                meh_link::trust_alert::TrustAlert::Unknown => (
                    format!("{name} needs attention"),
                    "Open meh to see why.".to_owned(),
                ),
            };
            let collapse_id = safe_collapse(&format!("device-{device}-{}", about.name()));
            let alert = PushAlert {
                thread: collapse_id.clone(),
                why: "needs_you".to_owned(),
                title: Some(title),
                text,
                threads: vec![],
                question: None,
                choices: vec![],
                badge,
                sign_in: None,
                device: Some(device.to_string()),
            };
            Some((vec![], collapse_id, alert))
        }
        _ => None,
    }
}

pub fn enqueue(view: &mut View, device: DeviceId, news: &News) {
    if view.index().state.no_push_relay {
        return;
    }
    let registration = view.mine::<State>().push.get(&device);
    let knows_spaces = registration.is_some_and(|its| its.knows_spaces);
    let Some((threads, collapse_id, alert)) = build_push_alert(view.index(), news, knows_spaces)
    else {
        return;
    };
    let outdated = clear_key(device, &collapse_id);
    view.mine_mut::<State>().pending_pushes.remove(&outdated);
    let key = format!("alert/{device}/{collapse_id}");
    let item = PendingPush {
        device,
        threads,
        alert: Some(alert),
        collapse_id,
    };
    insert_and_wake(view, key, item);
}

pub fn enqueue_clear(view: &mut View, thread: ThreadId) {
    if view.index().state.no_push_relay {
        return;
    }
    let collapse_id = safe_collapse(&thread.to_string());
    let devices: Vec<DeviceId> = view
        .mine::<State>()
        .push
        .keys()
        .copied()
        .filter(|id| !view.devices().is_open_app(*id))
        .collect();
    for device in devices {
        let key = clear_key(device, &collapse_id);
        let item = PendingPush {
            device,
            threads: vec![],
            alert: None,
            collapse_id: collapse_id.clone(),
        };
        insert_and_wake(view, key, item);
    }
}

fn insert_and_wake(view: &mut View, key: String, item: PendingPush) {
    let state = view.mine_mut::<State>();
    if state.pending_pushes.len() >= MAX_PENDING
        && !state.pending_pushes.contains_key(&key)
        && let Some(oldest) = state.pending_pushes.keys().next().cloned()
    {
        state.pending_pushes.remove(&oldest);
    }
    let is_new = item.alert.is_some()
        && state
            .pending_pushes
            .get(&key)
            .is_none_or(|was| was.besides_its_badge() != item.besides_its_badge());
    state.pending_pushes.insert(key, item);
    let wanted = job_key();
    view.work(|work| {
        let job = Job {
            key: wanted.clone(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: JOB_LIMIT,
            is_shown: false,
        };
        work.want(job, |gateway, _| send(gateway));
        match is_new {
            true => work.again(&wanted),
            false => work.there_is_more(&wanted),
        }
    });
}

enum Attempt {
    Sent,
    Drop,
    Unregistered,
    Retry(String),
}

async fn post_one(
    client: &reqwest::Client,
    key: &DeviceKey,
    url: &str,
    reg: &PushRegistration,
    item: &PendingPush,
) -> Attempt {
    let sealed = match &item.alert {
        None => String::new(),
        Some(alert) => match seal_alert(key, reg.key, alert.clone()) {
            Ok(sealed) => sealed,
            Err(_) => return Attempt::Drop,
        },
    };
    let silent = item.alert.is_none();
    let now_s = now_ms() / 1000;
    let sent = now_s as i64;
    let ttl = if silent { CLEAR_TTL_S } else { ALERT_TTL_S };
    let until = now_s.saturating_add(ttl);
    let body = canonical_push_body(sent, &reg.token, &item.collapse_id, until, silent, &sealed);
    let signature = URL_SAFE_NO_PAD.encode(key.sign(Purpose::Push, body.as_bytes()));
    let payload = json!({
        "token": reg.token,
        "pass": reg.pass,
        "sealed": sealed,
        "thread": item.collapse_id,
        "until": until,
        "silent": silent,
        "sent": sent,
        "signature": signature,
    });
    let endpoint = format!("{}/v1/push", url.trim_end_matches('/'));
    let response = match client.post(&endpoint).json(&payload).send().await {
        Ok(response) => response,
        Err(error) => return Attempt::Retry(error.to_string()),
    };
    let status = response.status().as_u16();
    let body_text = response.text().await.unwrap_or_default();
    match status {
        200 => Attempt::Sent,
        401 | 403 | 410 => {
            tracing::warn!(status, body = %body_text, "push relay rejected registration");
            Attempt::Unregistered
        }
        400 | 413 => {
            tracing::warn!(status, body = %body_text, "push relay refused payload");
            Attempt::Drop
        }
        _ => {
            tracing::warn!(status, body = %body_text, "push relay temporary error");
            Attempt::Retry(format!("push relay returned {status}"))
        }
    }
}

pub(super) async fn send(gateway: Gateway) -> Did {
    let url = relay_url();
    send_to(gateway, &url).await
}

async fn send_to(gateway: Gateway, url: &str) -> Did {
    let batch = gateway.with(|core| {
        let mut view = core.view();
        if view.index().state.no_push_relay {
            view.mine_mut::<State>().pending_pushes.clear();
            return None;
        }
        let state = view.mine::<State>();
        let items: Vec<(String, PendingPush)> = state
            .pending_pushes
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let client = state.http.0.clone();
        let signer = state.key.0.clone()?;
        Some((client, signer, items))
    });
    let Some((client, signer, items)) = batch else {
        return Ok(Next::Usual);
    };
    let mut retry_error: Option<String> = None;

    for (key, mut item) in items {
        let reg = gateway.with(|core| {
            let mut view = core.view();
            if view.index().state.no_push_relay || view.devices().is_open_app(item.device) {
                view.mine_mut::<State>().pending_pushes.remove(&key);
                return None;
            }
            let state = view.mine::<State>();
            let Some(reg) = state.push.get(&item.device) else {
                view.mine_mut::<State>().pending_pushes.remove(&key);
                return None;
            };
            if !item.threads.is_empty() {
                let visible = item
                    .threads
                    .iter()
                    .all(|id| is_shown(view.index(), *id, reg.knows_spaces));
                let still_pending = item
                    .threads
                    .iter()
                    .any(|thread| state.unread.get(thread).is_some_and(|row| !row.rang));
                if !visible || !still_pending {
                    view.mine_mut::<State>().pending_pushes.remove(&key);
                    return None;
                }
            }
            if let Some(alert) = &mut item.alert {
                alert.badge = badge(view.index(), reg.knows_spaces);
            }
            Some(reg.clone())
        });
        let Some(reg) = reg else {
            continue;
        };

        match post_one(&client, &signer, url, &reg, &item).await {
            did @ (Attempt::Sent | Attempt::Drop) => {
                if matches!(did, Attempt::Sent) {
                    tracing::info!(device = %item.device, silent = item.alert.is_none(), "delivered push via relay");
                }
                let threads = item.threads.clone();
                let key_to_drop = key.clone();
                let saved = gateway.with(|core| {
                    core.save(While::ItsTheGateway, Keep::Soon, |step| {
                        settle_alerts(step, &threads)?;
                        step.change(move |state: &mut State| {
                            state.pending_pushes.remove(&key_to_drop);
                        });
                        Ok(())
                    })
                });
                if let Err(error) = saved {
                    meh_telemetry::report!(error, "couldn't save that a push rang");
                }
            }
            Attempt::Unregistered => {
                tracing::info!(device = %item.device, "dropped dead push registration");
                let device = item.device;
                let key_to_drop = key.clone();
                let _ = gateway.with(|core| {
                    core.save(While::ItsTheGateway, Keep::Soon, |step| {
                        set_push(step, device, None)?;
                        step.change(move |state: &mut State| {
                            state.pending_pushes.remove(&key_to_drop);
                        });
                        Ok(())
                    })
                });
            }
            Attempt::Retry(why) => {
                if item.alert.is_none() {
                    gateway.with(|core| {
                        core.view().mine_mut::<State>().pending_pushes.remove(&key);
                    });
                } else {
                    retry_error.get_or_insert(why);
                }
            }
        }
    }

    match retry_error {
        Some(why) => Err(Failed::from(RpcError::new(RpcErrorKind::Other, why))),
        None => Ok(Next::Usual),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::work::{End, Work},
        components::notifications::{
            due_alerts, permission_changed, pick_alert_target, register_push,
        },
        test_harness::{Bench, joins, with_a_thread},
    };
    use axum::{Json, Router, http::StatusCode, routing::post};
    use meh_link::{
        api::{
            Listed, Report, Scope,
            notifications::{PushRegistration, RegisterPush},
            permissions::PermissionState,
            settings::Change,
        },
        pairing::DeviceKind,
        push::PushKeyPair,
    };
    use meh_proto::extension::{ExtensionId, InstalledExtension, Package};
    use meh_proto::{
        event::{Event, EventKind},
        id::{ConnectorId, PermissionId, ProfileId, ProjectId, QuestionId, SpaceId},
    };
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    async fn mock_relay(
        status: Arc<Mutex<StatusCode>>,
        seen: Arc<Mutex<Vec<Value>>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new().route(
            "/v1/push",
            post(move |Json(body): Json<Value>| {
                let status = status.clone();
                let seen = seen.clone();
                async move {
                    seen.lock().unwrap().push(body);
                    let code = *status.lock().unwrap();
                    (code, Json(json!({"ok": code == StatusCode::OK})))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), task)
    }

    struct Asking {
        phone: DeviceId,
        thread: ThreadId,
        question: QuestionId,
        phone_keys: PushKeyPair,
        token: String,
    }

    impl Asking {
        async fn on(bench: &Bench) -> Self {
            let (worker, link, thread) = with_a_thread(bench);
            let phone = joins(&bench.gateway, 44, "iPhone", DeviceKind::Phone);

            let phone_keys = PushKeyPair::generate();
            let token = "a".repeat(64);
            let caller = bench.gateway.lets_in(phone, &[Scope::Read]).unwrap();
            register_push(
                bench.gateway.clone(),
                caller,
                RegisterPush {
                    push: Some(PushRegistration {
                        token: token.clone(),
                        pass: "signed.pass".into(),
                        key: phone_keys.public(),
                        sandbox: true,
                        knows_spaces: false,
                    }),
                },
            )
            .await
            .unwrap();

            let question = QuestionId::made_at(9);
            let listed = bench.gateway.index().threads.remove(&thread).unwrap();
            let mut summary = listed.summary;
            summary.note_what_shows();
            summary
                .apply(&Event {
                    seq: summary.seq + 1,
                    at_ms: now_ms(),
                    kind: EventKind::Asked {
                        id: question,
                        question: "Ship the push relay?".into(),
                        choices: vec!["Yes".into(), "No".into()],
                        pick: None,
                        blocks: false,
                        offer: None,
                    },
                })
                .unwrap();
            bench
                .gateway
                .report(
                    worker,
                    link,
                    vec![Report::Thread {
                        thread,
                        target: ProjectId::made_at(1).into(),
                        summary: Box::new(summary),
                    }],
                )
                .unwrap();
            Self {
                phone,
                thread,
                question,
                phone_keys,
                token,
            }
        }
    }

    fn begins(bench: &Bench, at_ms: u64) -> bool {
        let mut core = bench.gateway.core();
        let begun = core.view().work(|work| work.begin(&bench.gateway, at_ms));
        begun.iter().any(|begun| begun.key == job_key())
    }

    #[tokio::test]
    async fn one_that_fails_waits_longer_each_time_but_a_new_one_goes_at_once() {
        let bench = Bench::new();
        let asking = Asking::on(&bench).await;
        let status = Arc::new(Mutex::new(StatusCode::TOO_MANY_REQUESTS));
        let (url, server) = mock_relay(status, Arc::default()).await;
        let mut now = now_ms();
        bench.gateway.tick(now);
        assert!(begins(&bench, now));
        for minutes in [1, 2, 4] {
            let did = send_to(bench.gateway.clone(), &url).await;
            let ends = |work: &mut Work<Gateway>| work.ended(&job_key(), End::Did(did), now);
            bench.gateway.core().view().work(ends);
            let until = now + minutes * 60_000;
            for at in [now + 5_000, until - 1] {
                bench.gateway.tick(at);
                assert!(!begins(&bench, at), "it still waits {minutes} min");
            }
            now = until;
            bench.gateway.tick(now);
            assert!(begins(&bench, now));
        }
        let did = send_to(bench.gateway.clone(), &url).await;
        let ends = |work: &mut Work<Gateway>| work.ended(&job_key(), End::Did(did), now);
        bench.gateway.core().view().work(ends);
        assert!(!begins(&bench, now));
        let other = ThreadId::made_at(77);
        {
            let mut core = bench.gateway.core();
            let mut view = core.view();
            enqueue_clear(&mut view, other);
            enqueue_clear(&mut view, asking.thread);
            for waiting in view.mine_mut::<State>().pending_pushes.values_mut() {
                let badges = waiting.alert.iter_mut().map(|alert| &mut alert.badge);
                badges.for_each(|badge| *badge += 1);
            }
        }
        bench.gateway.tick(now);
        assert!(!begins(&bench, now), "a clear or a badge wakes nothing");
        {
            let mut core = bench.gateway.core();
            let view = core.view();
            let waiting = &view.mine::<State>().pending_pushes;
            let clears = waiting.values().filter(|it| it.alert.is_none());
            let clears: Vec<_> = clears.map(|it| it.collapse_id.clone()).collect();
            let what = "a clear never follows a later alert";
            assert_eq!(clears, [other.to_string()], "{what}");
        }
        let connector = ConnectorId::made_at(1);
        let to = SignInTo::Connector {
            connector: connector.into(),
        };
        let news = News::SignInAlert { to };
        enqueue(&mut bench.gateway.core().view(), asking.phone, &news);
        assert!(begins(&bench, now));
        server.abort();
    }

    #[tokio::test]
    async fn one_the_relay_refuses_isnt_sent_again_but_one_it_never_saw_is() {
        let bench = Bench::new();
        let _asking = Asking::on(&bench).await;
        let status = Arc::new(Mutex::new(StatusCode::NOT_FOUND));
        let seen = Arc::new(Mutex::new(vec![]));
        let (url, server) = mock_relay(status.clone(), seen.clone()).await;
        bench.gateway.tick(now_ms());
        assert!(send_to(bench.gateway.clone(), &url).await.is_err());
        *status.lock().unwrap() = StatusCode::BAD_REQUEST;
        for _ in 0..2 {
            bench.gateway.tick(now_ms());
            assert!(send_to(bench.gateway.clone(), &url).await.is_ok());
        }
        assert_eq!(seen.lock().unwrap().len(), 2);
        server.abort();
    }

    #[tokio::test]
    async fn older_phone_without_knows_spaces_omits_space_pushes_and_their_badge_count() {
        let bench = Bench::new();
        let asking = Asking::on(&bench).await;
        let gateway = &bench.gateway;
        let thread = ThreadId::made_at(22);
        let mut listed = gateway.index().threads[&asking.thread].clone();
        listed.target = SpaceId::made_at(1).into();
        gateway.with(|core| {
            let mut view = core.view();
            let push = &mut view.mine_mut::<State>().push;
            push.get_mut(&asking.phone).unwrap().knows_spaces = false;
            view.show(News::Thread {
                thread,
                listed: Box::new(listed),
            });
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                permission_changed(
                    step,
                    thread,
                    PermissionId::made_at(1),
                    Some("Allow?".into()),
                    None,
                )
            })
            .unwrap();
        });
        gateway.tick(now_ms());
        let index = gateway.index();
        assert_eq!(badge(&index, true), 2);
        assert_eq!(badge(&index, false), 1);
        let pending = || gateway.core().view().mine::<State>().pending_pushes.len();
        assert_eq!(pending(), 1);
        let seen = Arc::new(Mutex::new(vec![]));
        let (url, server) = mock_relay(Arc::new(Mutex::new(StatusCode::OK)), seen.clone()).await;
        send_to(gateway.clone(), &url).await.unwrap();
        server.abort();
        assert_eq!(pending(), 0);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let sealed = seen[0]["sealed"].as_str().unwrap();
        let plain = asking
            .phone_keys
            .open(gateway.key().public(), sealed)
            .unwrap();
        let alert: PushAlert = serde_json::from_slice(&plain).unwrap();
        assert_eq!(alert.thread, asking.thread.to_string());
        assert_eq!(alert.badge, 1);
    }

    #[tokio::test]
    async fn gateway_seals_signs_delivers_and_handles_retry_and_dead_tokens() {
        let bench = Bench::new();
        let Asking {
            thread,
            question: question_id,
            phone_keys,
            token,
            ..
        } = Asking::on(&bench).await;

        let status = Arc::new(Mutex::new(StatusCode::INTERNAL_SERVER_ERROR));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (url, server) = mock_relay(status.clone(), seen.clone()).await;

        bench.gateway.tick(now_ms());
        assert!(send_to(bench.gateway.clone(), &url).await.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(
            due_alerts(&bench.gateway.core().view(), now_ms())
                .pushes
                .len(),
            1,
            "500 must not mark the row as rung"
        );

        *status.lock().unwrap() = StatusCode::OK;
        assert!(send_to(bench.gateway.clone(), &url).await.is_ok());
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert!(
            due_alerts(&bench.gateway.core().view(), now_ms())
                .pushes
                .is_empty(),
            "200 marks the row as rung"
        );

        let sent_body = seen.lock().unwrap()[1].clone();
        assert_eq!(sent_body["token"], token);
        assert_eq!(sent_body["pass"], "signed.pass");
        assert_eq!(sent_body["silent"], false);
        let canonical = canonical_push_body(
            sent_body["sent"].as_i64().unwrap(),
            &token,
            sent_body["thread"].as_str().unwrap(),
            sent_body["until"].as_u64().unwrap(),
            false,
            sent_body["sealed"].as_str().unwrap(),
        );
        let sig = URL_SAFE_NO_PAD
            .decode(sent_body["signature"].as_str().unwrap())
            .unwrap();
        bench
            .gateway
            .key()
            .public()
            .verify(Purpose::Push, canonical.as_bytes(), &sig)
            .expect("relay signature must verify with gateway key");

        let plain = phone_keys
            .open(
                bench.gateway.key().public(),
                sent_body["sealed"].as_str().unwrap(),
            )
            .expect("phone must decrypt authenticated sealed payload");
        let alert: PushAlert = serde_json::from_slice(&plain).unwrap();
        assert_eq!(alert.thread, thread.to_string());
        assert_eq!(alert.why, "needs_you");
        assert_eq!(alert.text, "Ship the push relay?");
        assert_eq!(alert.choices, vec!["Yes", "No"]);
        assert_eq!(alert.question, Some(question_id.to_string()));
        assert_eq!(alert.badge, 1);

        *status.lock().unwrap() = StatusCode::GONE;
        enqueue_clear(&mut bench.gateway.core().view(), thread);
        assert!(send_to(bench.gateway.clone(), &url).await.is_ok());
        assert_eq!(seen.lock().unwrap()[2]["silent"], true);
        assert_eq!(
            pick_alert_target(
                &bench.gateway.core().view(),
                now_ms(),
                crate::components::notifications::AlertKind::NeedsYou,
            ),
            None,
            "410 removes dead push token"
        );

        bench.gateway.set(Change::PushRelay { on: false }).unwrap();
        enqueue_clear(&mut bench.gateway.core().view(), thread);
        assert!(send_to(bench.gateway.clone(), &url).await.is_ok());
        assert_eq!(seen.lock().unwrap().len(), 3, "air-gap sends nothing");

        server.abort();
    }

    #[test]
    fn a_permission_request_offers_no_answers_of_a_question_thats_open_too() {
        let mut index = Index::default();
        let (thread, permission) = (ThreadId::made_at(1), PermissionId::made_at(1));
        let mut summary = meh_testing::thread_summary("Fix it", ProfileId::made_at(1), 0);
        summary.question = Some(QuestionId::made_at(1));
        summary.choices = vec!["Yes".to_owned(), "No".to_owned()];
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        let listed = Box::new(listed);
        index.apply(News::Thread { thread, listed });
        let words = "Claude needs your permission: Add Postgres";
        let news = News::Alert {
            thread,
            why: Why::NeedsYou,
            text: words.to_owned(),
            threads: vec![],
        };
        let alert = |index: &Index| build_push_alert(index, &news, true).unwrap().2;
        assert_eq!(alert(&index).choices, ["Yes", "No"]);
        for (state, choices) in [
            (PermissionState::Waiting, 0),
            (PermissionState::Approved, 2),
        ] {
            let request = json!({"thread": thread, "state": state, "scopes": ["admin"],
                "format": 1, "title": "Add Postgres"});
            let request = Some(serde_json::from_value(request).unwrap());
            index.apply(News::Permission {
                permission,
                request,
            });
            let alert = alert(&index);
            assert_eq!(alert.text, words);
            assert_eq!(alert.choices.len(), choices);
            assert_eq!(alert.question.is_some(), choices > 0);
        }
    }

    #[test]
    fn an_extension_that_needs_a_sign_in_is_called_by_its_name() {
        let mut index = Index::default();
        let kept = json!({"extensions": {"tools.meh": {"api": 11, "name": "GitHub"}}});
        let kept = InstalledExtension::without_files(&Package::new(kept.to_string(), ""));
        index.state.extensions.insert("github".to_owned(), kept);
        let id: ExtensionId = "github".parse().unwrap();
        let to = SignInTo::Connector {
            connector: id.into(),
        };
        let (.., alert) = build_push_alert(&index, &News::SignInAlert { to }, true).unwrap();
        assert_eq!(alert.title.as_deref(), Some("Sign in to GitHub"));
    }
}
