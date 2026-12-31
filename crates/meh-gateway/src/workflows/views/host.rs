use super::{artifact_host::InArtifact, settings_host::InSettings};
use crate::{
    Gateway, GatewayError, Result,
    components::extensions::{self, AccountCacheAccess, OwnCache},
    now_ms,
    shared::{
        access::{Asker, RequestedBy},
        account,
        api::{tells, where_it_runs},
    },
    workflows::artifacts::snapshot::{
        PinnedArtifactSnapshot, answer_snapshot_read, load_pinned_snapshot,
    },
};
use meh_extensions::{Ask, CacheBudget, MemoryCache, OfAccount, OfArtifact, Say, ThreadInList};
use meh_link::{
    api::{extensions::ReadAccount, gateway_rpc, thread_rpc, views::mark_of},
    rpc::read,
};
use meh_proto::{
    extension::ExtensionId,
    folder::{Found, Look, Seen, Watched},
    id::{ArtifactId, ThreadId},
    ui::html_page::NO_USER_ACTIVATION,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const ONLY_A_CLICK: &str = "only a click can do that";
const LOOKS_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub extension: ExtensionId,
    pub drawn_for: String,
}

pub enum Clicks {
    None,
    InPanel {
        said: Arc<Mutex<Vec<Say>>>,
        user_activation: bool,
    },
    InSettings(Arc<InSettings>),
    InArtifact(Arc<InArtifact>),
}

#[derive(Default)]
pub struct Trail {
    pub watched: Vec<Watched>,
    pub read: Vec<String>,
    pub is_gone: bool,
    pub lost: Option<GatewayError>,
}

impl Trail {
    fn saw(&mut self, look: Look, stamp: String) {
        match self.watched.iter().find(|it| it.look == look) {
            None => self.watched.push(Watched { look, stamp }),
            Some(first) if first.stamp == stamp => {}
            Some(_) => self.read.push(stamp),
        }
    }
}

pub fn is_lost(error: &GatewayError) -> bool {
    error.is_off() || matches!(error, GatewayError::TooSlow(_))
}

pub async fn asks_folder(
    gateway: &Gateway,
    asker: &Asker,
    thread: ThreadId,
    look: Look,
) -> Result<Seen> {
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let what = gateway_rpc::Thread::new(thread, thread_rpc::LookInFolder { look }).into();
    let told = tells(gateway, asker, device, what, LOOKS_WITHIN);
    Ok(read::<thread_rpc::LookInFolder>(told.await?)?)
}

pub struct Host {
    pub gateway: Gateway,
    pub asker: Option<Asker>,
    pub thread: Option<ThreadId>,
    pub artifact: Option<ArtifactId>,
    pub artifact_pin: Option<(u64, u64)>,
    pub extension: String,
    pub artifact_snapshot: tokio::sync::OnceCell<PinnedArtifactSnapshot>,
    pub listed: Vec<ThreadInList>,
    pub signed_in: Option<SignedIn>,
    pub cache_access: Option<AccountCacheAccess>,
    pub own_cache: OwnCache,
    pub trial_cache: Option<Mutex<MemoryCache>>,
    pub cache_budget: Arc<Mutex<CacheBudget>>,
    pub trail: Mutex<Trail>,
    pub bundles: Mutex<BTreeMap<String, Vec<u8>>>,
    pub clicks: Clicks,
}

impl Host {
    pub async fn answer(&self, ask: Ask) -> std::result::Result<Value, String> {
        match ask {
            Ask::Look(look) => {
                let seen = self.looks(look.clone()).await;
                let seen = seen.map_err(|error| self.lost(error))?;
                let mut trail = self.trail.lock().unwrap();
                trail.saw(look, seen.stamp);
                trail.is_gone |= matches!(seen.found, Found::Gone);
                seen.found.answer()
            }
            Ask::List(_) => Ok(json!(self.listed)),
            Ask::Account(OfAccount::Get {
                url,
                max_pages,
                most_requests,
                within_ms,
            }) => {
                let SignedIn {
                    extension,
                    drawn_for,
                } = self.signed_in.clone().ok_or("sign in first")?;
                let asked = ReadAccount {
                    extension,
                    drawn_for,
                    url,
                    most_requests,
                    within_ms,
                    max_pages,
                };
                let answer = account::read(&self.gateway, asked).await;
                let answer = answer.map(|answer| json!(answer));
                let answer = answer.map_err(|error| error.to_string());
                self.trail.lock().unwrap().read.push(mark_of(&answer));
                answer
            }
            Ask::Say(say) => match &self.clicks {
                Clicks::InPanel {
                    user_activation: false,
                    ..
                } if say.reaches_an_agent() => Err(NO_USER_ACTIVATION.to_owned()),
                Clicks::InPanel { said, .. } => {
                    said.lock().unwrap().push(say);
                    Ok(Value::Null)
                }
                Clicks::None | Clicks::InSettings(_) | Clicks::InArtifact(_) => {
                    Err(ONLY_A_CLICK.to_owned())
                }
            },
            Ask::Account(OfAccount::Post { url, body }) => match &self.clicks {
                Clicks::InSettings(its) => its.posts(url, body).await,
                Clicks::None | Clicks::InPanel { .. } | Clicks::InArtifact(_) => {
                    Err(ONLY_A_CLICK.to_owned())
                }
            },
            Ask::Account(OfAccount::SendThreadsTo { to }) => match &self.clicks {
                Clicks::InSettings(its) => its.sends_threads_to(to).await,
                Clicks::None | Clicks::InPanel { .. } | Clicks::InArtifact(_) => {
                    Err(ONLY_A_CLICK.to_owned())
                }
            },
            Ask::Artifact(ask) => self.in_artifact(ask).await,
            Ask::Http(ask) => match &self.clicks {
                Clicks::InArtifact(its) => its.http(ask, &self.bundles).await,
                Clicks::None | Clicks::InPanel { .. } | Clicks::InSettings(_) => {
                    Err(ONLY_A_CLICK.to_owned())
                }
            },
            Ask::Cache(ask) => {
                if let Some(cache) = &self.trial_cache {
                    let mut budget = self.cache_budget.lock().unwrap();
                    return cache.lock().unwrap().run(&ask, Some(&mut budget), now_ms());
                }
                let Some(expected) = self.cache_access.clone() else {
                    let answer = self.own_cache.run(ask).await;
                    self.trail.lock().unwrap().read.push(mark_of(&answer));
                    return answer;
                };
                let cache = self
                    .gateway
                    .with(|core| {
                        let view = core.view();
                        extensions::validate_account_cache_access(&view, &expected)?;
                        Result::Ok(extensions::cache(&view))
                    })
                    .map_err(|error| error.to_string())?;
                let budget = Arc::clone(&self.cache_budget);
                let namespace = expected.namespace();
                let answer = meh_telemetry::blocking(move || {
                    let mut budget = budget.lock().unwrap();
                    cache.run(&namespace, &ask, &mut budget)
                })
                .await
                .map_err(|error| error.to_string())
                .and_then(|res| res);
                self.trail.lock().unwrap().read.push(mark_of(&answer));
                answer
            }
        }
    }

    fn lost(&self, error: GatewayError) -> String {
        let says = error.to_string();
        if is_lost(&error) {
            self.trail.lock().unwrap().lost = Some(error);
        }
        says
    }

    async fn looks(&self, look: Look) -> Result<Seen> {
        let thread = self
            .thread
            .ok_or_else(|| account::refused("a page has no files"))?;
        let asker = self
            .asker
            .as_ref()
            .ok_or_else(|| account::refused("a page has no files"))?;
        asks_folder(&self.gateway, asker, thread, look).await
    }

    pub fn left(&self) -> Trail {
        std::mem::take(&mut self.trail.lock().unwrap())
    }

    async fn in_artifact(&self, ask: OfArtifact) -> std::result::Result<Value, String> {
        let artifact = self
            .artifact
            .ok_or_else(|| "this view has no artifact".to_owned())?;
        if let OfArtifact::ArtifactSave { keep } = ask {
            return match &self.clicks {
                Clicks::InArtifact(its) => its.save(keep),
                _ => Err(ONLY_A_CLICK.to_owned()),
            };
        }
        let snapshot = self
            .artifact_snapshot
            .get_or_try_init(|| async {
                let caller = RequestedBy(self.asker.as_ref().map(Asker::device));
                let (expected_version, expected_gen) = match self.artifact_pin {
                    Some((v, g)) => (Some(v), Some(g)),
                    None => (None, None),
                };
                load_pinned_snapshot(
                    &self.gateway,
                    caller,
                    artifact,
                    expected_version,
                    expected_gen,
                    true,
                    &self.extension,
                )
                .await
                .map_err(|err| err.to_string())
            })
            .await?;
        answer_snapshot_read(snapshot, &self.bundles, ask)
    }
}
