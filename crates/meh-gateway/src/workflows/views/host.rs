use super::{artifact_host::InArtifact, settings_host::InSettings};
use crate::{
    Gateway, GatewayError, Result,
    components::{
        artifacts,
        extensions::{self, AccountCacheAccess},
    },
    shared::{
        access::Asker,
        account,
        api::{tells, where_it_runs},
    },
};
use meh_artifact_bundle::{BundleOptions, BundleTarget, bundle_standalone};
use meh_extensions::{Ask, CacheBudget, OfAccount, OfArtifact, Say, ThreadInList};
use meh_link::{
    api::{extensions::ReadAccount, gateway_rpc, thread_rpc, views::mark_of},
    rpc::read,
};
use meh_proto::{
    artifact::validate_rel_path,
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
const MAX_ARTIFACT_READ_BYTES: usize = 256 * 1024;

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
    pub listed: Vec<ThreadInList>,
    pub signed_in: Option<SignedIn>,
    pub cache_access: Option<AccountCacheAccess>,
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
                let Some(expected) = self.cache_access.clone() else {
                    let why = match self.signed_in {
                        Some(_) => "sign in again",
                        None => "sign in first",
                    };
                    return Err(why.to_owned());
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
        match ask {
            OfArtifact::ArtifactSave { keep } => match &self.clicks {
                Clicks::InArtifact(its) => its.save(keep),
                _ => Err(ONLY_A_CLICK.to_owned()),
            },
            OfArtifact::ArtifactFiles => self
                .gateway
                .with(|core| {
                    core.view().read(|db| {
                        Ok((|| -> Result<Value> {
                            let summary = artifacts::load_summary(db, artifact)?;
                            let version =
                                artifacts::load_version(db, artifact, summary.latest_version)?;
                            let listed: Vec<_> = version
                                .files
                                .iter()
                                .map(|(path, meta)| {
                                    json!({
                                        "path": path,
                                        "mime": meta.mime,
                                        "bytes": meta.bytes,
                                    })
                                })
                                .collect();
                            Ok(json!(listed))
                        })())
                    })?
                })
                .map_err(|err| err.to_string()),
            OfArtifact::ArtifactRead { path } => {
                let clean = validate_rel_path(&path)?;
                let blobs = self
                    .gateway
                    .with(|core| core.view().mine::<artifacts::State>().blobs().clone());
                let _gc = blobs.hold_gc();
                self.gateway
                    .with(|core| {
                        let view = core.view();
                        view.read(|db| {
                            Ok((|| -> Result<Value> {
                                let summary = artifacts::load_summary(db, artifact)?;
                                let version =
                                    artifacts::load_version(db, artifact, summary.latest_version)?;
                                let meta = version.files.get(&clean).ok_or_else(|| {
                                    account::refused(format!("{clean} isn't there"))
                                })?;
                                if meta.bytes as usize > MAX_ARTIFACT_READ_BYTES {
                                    return Ok(json!({ "too_big": true }));
                                }
                                let raw = blobs.get(&meta.hash)?.ok_or_else(|| {
                                    account::refused(format!("{clean} isn't there"))
                                })?;
                                match String::from_utf8(raw) {
                                    Ok(text) => Ok(json!({ "text": text })),
                                    Err(_) => Ok(json!({ "not_text": true })),
                                }
                            })())
                        })?
                    })
                    .map_err(|err| err.to_string())
            }
            OfArtifact::ArtifactState => self
                .gateway
                .with(|core| {
                    core.view()
                        .read(|db| Ok(artifacts::load_state(db, artifact).map(|(_, _, s)| s)))?
                })
                .map_err(|err| err.to_string()),
            OfArtifact::ArtifactBundle { include_state } => {
                const MAX_BUNDLES_PER_CALL: usize = 4;
                if self.bundles.lock().unwrap().len() >= MAX_BUNDLES_PER_CALL {
                    return Err(format!(
                        "an action can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                    ));
                }
                let gateway = self.gateway.clone();
                let bundled = meh_telemetry::blocking(move || -> std::result::Result<_, String> {
                    let blobs =
                        gateway.with(|core| core.view().mine::<artifacts::State>().blobs().clone());
                    let _gc = blobs.hold_gc();
                    let loaded = gateway.with(|core| {
                        let view = core.view();
                        view.read(|db| {
                            Ok((|| -> Result<_> {
                                let summary = artifacts::load_summary(db, artifact)?;
                                let version =
                                    artifacts::load_version(db, artifact, summary.latest_version)?;
                                let state = if include_state {
                                    Some(artifacts::load_state(db, artifact)?.2)
                                } else {
                                    None
                                };
                                Ok((summary, version, state))
                            })())
                        })?
                    });
                    let (summary, version, state) = loaded.map_err(|err| err.to_string())?;
                    let mut files = BTreeMap::new();
                    for (path, meta) in &version.files {
                        let raw = blobs
                            .get(&meta.hash)
                            .map_err(|err| err.to_string())?
                            .ok_or_else(|| format!("blob missing for {path}"))?;
                        files.insert(path.clone(), raw);
                    }
                    bundle_standalone(&BundleOptions {
                        summary: &summary,
                        files: &files,
                        include_state: state.as_ref(),
                        target: BundleTarget::Public,
                    })
                })
                .await
                .map_err(|err| err.to_string())??;
                let mut cache = self.bundles.lock().unwrap();
                if cache.len() >= MAX_BUNDLES_PER_CALL {
                    return Err(format!(
                        "an action can bundle at most {MAX_BUNDLES_PER_CALL} artifacts per call"
                    ));
                }
                let handle = format!("bundle-{}", cache.len() + 1);
                cache.insert(handle.clone(), bundled.html.into_bytes());
                Ok(json!({
                    "handle": handle,
                    "bytes": bundled.bytes,
                    "sha256": bundled.sha256,
                    "warnings": bundled.warnings,
                }))
            }
        }
    }
}
