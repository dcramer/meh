mod catalog;
mod credit;
mod families;
mod limits;
pub(super) mod oauth;
#[cfg(test)]
mod tests;

use super::{
    State as Agents, cleaned,
    profiles::{name_for, was_removed},
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::{
        Tx,
        db::Stored,
        secrets::{self, Given, Secret, SecretId},
        stored_values::{self, ValueKind},
        work::{Did, Every, Job, Next},
    },
    now_ms,
    shared::{
        access::Caller,
        account::{changed_meanwhile, refused, whole},
        sign_ins,
    },
};
use meh_link::{
    api::{
        Hidden, Index, News, Scope,
        agents::{ModelsOf, ModelsSaid, Offered},
        background_jobs::{JobKey, JobKind},
        provider_keys::{GetKeysModels, KeysModel, KeysModels, ListedModel},
    },
    scoped_http::{OriginBoundClient, ScopedHttpClient},
    shared::{Profile, State as Settings},
};
use meh_proto::{
    extension::{Api, InstalledExtension, OfferedModel, Place, Provider},
    id::{KeyId, ProfileId},
    profile::{Account, Harness, Model},
};
use reqwest::{
    StatusCode,
    header::{ACCEPT, HeaderName},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::time::timeout;
use url::Url;

const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
const EVERY: Every = Every::always(DAILY);
const FRESH_MS: u64 = 10 * 60 * 1000;
const LONGEST: Duration = Duration::from_secs(30);
const LARGEST: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct List {
    models: Vec<ListedModel>,
    as_of_ms: u64,
}

pub(super) type Lists = BTreeMap<KeyId, List>;

pub(super) use credit::{Credits, get_credit};
pub(super) use limits::LastAsked;
pub use limits::threads_changed;
pub use oauth::token_to_lend;
pub(super) use oauth::{
    OAuthState, end as end_oauth, finish as finish_oauth, follow as follow_oauth, forget_devices,
    keep_unsaved, renew_now, start as start_oauth,
};

pub(super) fn load(tx: &Tx) -> Stored<Lists> {
    stored_values::load_all(tx, ValueKind::ProviderModels)
}

struct Asking {
    http: ScopedHttpClient,
    provider: Provider,
    name: String,
    secret: String,
    is_oauth: bool,
}

fn job(key: KeyId) -> JobKey {
    JobKey::new(JobKind::ProviderModels, key.to_string())
}

fn provider_of(settings: &Settings, id: &str) -> Result<(Provider, String)> {
    let name = settings.provider_name(id);
    let kept = settings.extensions.get(id);
    let provider = kept.and_then(InstalledExtension::provider);
    let provider = provider.ok_or_else(|| refused(format!("{name} has no models")))?;
    match settings.has_on(id) {
        true => Ok((provider, name)),
        false => {
            let its = settings.extension_name(id);
            Err(refused(format!("{its} was removed")))
        }
    }
}

fn guarded(view: &View) -> Result<ScopedHttpClient> {
    sign_ins::guarded(view).map_err(refused)
}

fn asking(view: &View, key: KeyId) -> Result<Asking> {
    let settings = &view.index().state;
    let its = settings.paid_with(key).next();
    let (_, profile) = its.ok_or_else(|| refused("that key was removed"))?;
    let id = profile
        .account
        .provider()
        .ok_or_else(|| refused("that key was removed"))?;
    let (provider, name) = provider_of(settings, id)?;
    let is_oauth = profile.account.is_oauth_provider();
    let secret = if is_oauth {
        oauth::current_access(view, key)
            .map(|(access, _)| access)
            .ok_or_else(|| refused(format!("{name} wants you to sign in again")))?
    } else {
        view.secrets()
            .get(&SecretId::Provider { key })
            .ok_or_else(|| refused(format!("{name} has no key")))?
            .reveal()
            .to_owned()
    };
    Ok(Asking {
        http: guarded(view)?,
        provider,
        name,
        secret,
        is_oauth,
    })
}

fn keyed(http: &ScopedHttpClient, place: &Place, secret: &str) -> Option<(Url, OriginBoundClient)> {
    let at = Url::parse(place.url()).ok()?;
    let headers = place.headers_with(secret);
    let headers = headers.map(|(name, value)| Some((name.parse::<HeaderName>().ok()?, value)));
    let headers: Vec<_> = headers.collect::<Option<_>>()?;
    let keyed = http.with(&at, headers).ok()?;
    Some((at, keyed))
}

async fn ask(http: &ScopedHttpClient, place: &Place, secret: &str) -> Result<(StatusCode, Value)> {
    let host = place.host();
    let keyed = keyed(http, place, secret);
    let (at, keyed) = keyed.ok_or_else(|| refused("that isn't a key"))?;
    let asked = async {
        let asks = http.client().get(at).header(ACCEPT, "application/json");
        let answer = keyed.sends(asks).await;
        let answer = answer.map_err(|error| {
            tracing::warn!("exception.message" = %error.without_url(), "couldn't ask a provider");
            refused(format!("couldn't reach {host}"))
        })?;
        let status = answer.status();
        if !status.is_success() {
            return Ok((status, Value::Null));
        }
        let mut room = LARGEST;
        let bytes = whole(answer, host, &mut room, LARGEST).await?;
        let json = serde_json::from_slice(&bytes);
        let json = json.map_err(|_| refused(format!("{host} answered with something else")))?;
        Ok((status, json))
    };
    let answer = timeout(LONGEST, asked).await;
    answer.unwrap_or_else(|_| Err(refused(format!("{host} took too long"))))
}

async fn takes(
    http: &ScopedHttpClient,
    provider: &Provider,
    name: &str,
    secret: &str,
) -> Result<()> {
    let (status, _) = ask(http, &provider.check, secret).await?;
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            Err(refused(format!("{name} doesn't take that key")))
        }
        status if status.is_success() => Ok(()),
        status => Err(refused(format!("{name} answered {}", status.as_u16()))),
    }
}

pub(super) struct NewKey {
    pub provider: String,
    pub secret: Hidden,
    pub name: Option<String>,
    pub agents: BTreeSet<Harness>,
}

pub(super) async fn add(
    gateway: Gateway,
    caller: Caller,
    place: (ProfileId, Option<String>),
    new: NewKey,
) -> Result<ProfileId> {
    add_if(gateway, caller, place, new, |_| Ok(())).await
}

async fn add_if(
    gateway: Gateway,
    caller: Caller,
    (id, group): (ProfileId, Option<String>),
    NewKey {
        provider: extension,
        secret: Hidden(secret),
        name: called,
        agents,
    }: NewKey,
    is_wanted: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<ProfileId> {
    let secret = secret.trim().to_owned();
    let (http, provider, name, held) = gateway.with(|core| {
        let view = core.view();
        let settings = &view.index().state;
        let (provider, name) = provider_of(settings, &extension)?;
        if !provider.allows_key() {
            return Err(refused(format!("{name} signs in through the browser")));
        }
        if settings
            .profiles
            .get(&id)
            .is_some_and(|p| p.account.is_oauth_provider())
        {
            return Err(refused(
                "this account signs in through the browser, not an API key",
            ));
        }
        let held = held_by(settings, id, |its| view.secrets().as_kept(its));
        Result::Ok((guarded(&view)?, provider, name, held))
    })?;
    takes(&http, &provider, &name, &secret).await?;
    let list = lists(&http, &provider, &name, &secret).await.ok();
    let has_a_list = list.is_some();
    let caller = gateway.admits_again(&caller, &[Scope::Manage])?;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            is_wanted(step)?;
            if provider_of(step.settings(), &extension)?.0 != provider {
                return Err(changed_meanwhile());
            }
            let asked = Asked {
                id,
                held,
                group,
                called,
                agents,
                list,
            };
            is_there(step, asked, &extension, &Secret::new(secret))
        })?;
        let mut view = core.view();
        let its = view.index().state.profiles.get(&id);
        if let Some(key) = its.and_then(|its| its.account.provider_key()) {
            if !has_a_list {
                view.work(|work| work.again(&job(key)));
            }
            limits::asks_again(&mut view, key);
        }
        Ok(id)
    })
}

struct Asked {
    id: ProfileId,
    held: Option<Held>,
    group: Option<String>,
    called: Option<String>,
    agents: BTreeSet<Harness>,
    list: Option<List>,
}

type Held = (KeyId, Option<secrets::Kept>);

fn held_by<'a>(
    settings: &Settings,
    id: ProfileId,
    kept: impl FnOnce(&SecretId) -> Option<&'a secrets::Kept>,
) -> Option<Held> {
    let key = settings.profiles.get(&id)?.account.provider_key()?;
    Some((key, kept(&SecretId::Provider { key }).cloned()))
}

fn is_there(step: &mut Step, asked: Asked, extension: &str, secret: &Secret) -> Result<ProfileId> {
    let id = asked.id;
    if step.is_gone(id) {
        return Err(was_removed());
    }
    if let Some(key) = with_that_secret(step, extension, secret) {
        let settings = step.settings();
        if settings.paid_with(key).any(|(its, _)| *its == id) {
            return Ok(id);
        }
        let name = settings.key_name(key);
        return Err(refused(format!("you have this key already, as {name}")));
    }
    let settings = step.settings().clone();
    let secrets = step.secrets();
    if held_by(&settings, id, |its| secrets.as_kept(its)) != asked.held {
        return Err(changed_meanwhile());
    }
    let settings = step.settings();
    if let Some(its) = settings.profiles.get(&id) {
        if its.account.is_oauth_provider() {
            return Err(refused(
                "this account signs in through the browser, not an API key",
            ));
        }
        let before = its.account.provider_key();
        let is_its = its.account.provider() == Some(extension);
        let before = before.filter(|_| is_its);
        let key = before.ok_or_else(|| refused("another profile has that ID"))?;
        return replaced(step, key, extension, secret, asked.list).map(|()| id);
    }
    let agents: Vec<_> = settings
        .agents()
        .filter(|agent| settings.may_use(*agent, extension))
        .filter(|agent| asked.agents.is_empty() || asked.agents.contains(agent))
        .collect();
    let Some(first) = agents.first() else {
        let name = settings.provider_name(extension);
        return Err(refused(format!("no agent can use {name} yet")));
    };
    let key = KeyId::made_at(step.now_ms());
    let account = Account::at_provider(extension, key, secret.reveal());
    let called = asked.called.map(|name| name.trim().to_owned());
    let called = called.filter(|name| !name.is_empty());
    let name = called.unwrap_or_else(|| name_for(settings, *first, &account));
    let ids = std::iter::once(id).chain(std::iter::repeat_with(|| ProfileId::made_at(now_ms())));
    let profile = |harness| Profile {
        name: name.clone(),
        harness,
        account: account.clone(),
        group: asked.group.clone(),
    };
    let all = ids.zip(agents.into_iter().map(profile)).collect();
    step.edit(|state| Ok(state.add_key(key, all)?))?;
    let value = secret.reveal().to_owned();
    let its = SecretId::Provider { key };
    step.secrets().set(&its, value, Some(Given::ByYou))?;
    now_lists(step, key, asked.list)?;
    step.log(format!("added profile {name}"));
    Ok(id)
}

fn replaced(
    step: &mut Step,
    key: KeyId,
    extension: &str,
    secret: &Secret,
    list: Option<List>,
) -> Result<()> {
    let account = Account::at_provider(extension, key, secret.reveal());
    step.edit(|state| {
        state.replace_key(key, &account);
        Ok(())
    })?;
    let value = secret.reveal().to_owned();
    let its = SecretId::Provider { key };
    step.secrets().set(&its, value, Some(Given::ByYou))?;
    let name = step.settings().key_name(key);
    step.change(move |state: &mut Agents| {
        state.credits.remove(&key);
    });
    now_lists(step, key, list)?;
    limits::is_replaced(step, key)?;
    step.log(format!("replaced the key of {name}"));
    Ok(())
}

fn with_that_secret(step: &mut Step, extension: &str, secret: &Secret) -> Option<KeyId> {
    let profiles = step.settings().profiles.values();
    let its = profiles.filter(|its| its.account.provider() == Some(extension));
    let mut keys: BTreeSet<_> = its.filter_map(|its| its.account.provider_key()).collect();
    let secrets = step.secrets();
    keys.retain(|key| secrets.get(&SecretId::Provider { key: *key }) == Some(secret));
    keys.pop_first()
}

pub(super) fn follow(view: &mut View) {
    let settings = &view.index().state;
    let is_on = |key: &KeyId| {
        let its = settings.paid_with(*key).next();
        let provider = its.and_then(|(_, its)| its.account.provider());
        provider.is_some_and(|provider| settings.has_on(provider))
    };
    let lists = &view.mine::<Agents>().lists;
    let keys = settings.keys.keys().copied().filter(is_on);
    let last_ms = |key| lists.get(&key).map(|list| list.as_of_ms);
    let wanted: Vec<_> = keys.map(|key| (key, last_ms(key))).collect();
    let jobs = wanted.iter().map(|(key, _)| job(*key)).collect();
    view.work(|work| {
        work.keep_only(JobKind::ProviderModels, &jobs);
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
    limits::follow(view);
}

async fn lists_with_status(
    http: &ScopedHttpClient,
    provider: &Provider,
    name: &str,
    secret: &str,
) -> std::result::Result<List, (StatusCode, crate::GatewayError)> {
    let (status, json) = ask(http, &provider.models, secret)
        .await
        .map_err(|err| (StatusCode::BAD_GATEWAY, err))?;
    if !status.is_success() {
        return Err((
            status,
            refused(format!("{name} answered {}", status.as_u16())),
        ));
    }
    let as_of_ms = now_ms();
    let models = catalog::read(provider, &json, as_of_ms);
    match models.is_empty() {
        true => Err((status, refused(format!("{name} listed no models")))),
        false => Ok(List { models, as_of_ms }),
    }
}

async fn lists(
    http: &ScopedHttpClient,
    provider: &Provider,
    name: &str,
    secret: &str,
) -> Result<List> {
    lists_with_status(http, provider, name, secret)
        .await
        .map_err(|(_, err)| err)
}

async fn look(gateway: Gateway, key: KeyId) -> Did {
    let Asking {
        http,
        provider,
        name,
        mut secret,
        is_oauth,
    } = gateway.with(|core| asking(&core.view(), key))?;
    let list = match lists_with_status(&http, &provider, &name, &secret).await {
        Ok(list) => list,
        Err((StatusCode::UNAUTHORIZED, _)) if is_oauth => {
            let mark = meh_daemon_common::secrets::mark_of(&secret);
            secret = oauth::refresh_single_flight(gateway.clone(), key, Some(&mark)).await?;
            lists(&http, &provider, &name, &secret).await?
        }
        Err((_, err)) => return Err(err.into()),
    };
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            is_listed(step, key, &secret, list)
        })
    })?;
    Ok(Next::Usual)
}

fn is_its_secret(step: &mut Step, key: KeyId, secret: &str) -> bool {
    if !step.settings().keys.contains_key(&key) {
        return false;
    }
    if oauth::is_oauth_key(step.settings(), key) {
        return oauth::secret_matches(step, key, secret);
    }
    let is = step.secrets().get(&SecretId::Provider { key });
    is.is_some_and(|is| is.reveal() == secret)
}

fn is_listed(step: &mut Step, key: KeyId, secret: &str, list: List) -> Result<()> {
    match is_its_secret(step, key, secret) {
        true => now_lists(step, key, Some(list)),
        false => Ok(()),
    }
}

fn now_lists(step: &mut Step, key: KeyId, list: Option<List>) -> Result<()> {
    stored_values::set(step.tx(), ValueKind::ProviderModels, &key, list.as_ref())?;
    let settings = step.settings();
    let its = settings.paid_with(key);
    let its = its.map(|(id, its)| (*id, turned_on(settings, list.as_ref(), key, its)));
    let its: Vec<_> = its.collect();
    for (profile, models) in its {
        if step.index().models.get(&profile) != models.as_ref() {
            step.show(News::Models { profile, models });
        }
    }
    step.change(move |state: &mut Agents| {
        match list {
            Some(list) => state.lists.insert(key, list),
            None => state.lists.remove(&key),
        };
    });
    step.is_followed_anyway();
    Ok(())
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let (settings, unread) = (step.settings(), step.unread_keys());
    let its = step.mine::<Agents>();
    let known = its
        .lists
        .keys()
        .chain(its.credits.keys())
        .chain(its.limits_asked.keys())
        .chain(its.provider_oauth.unsaved_keys());
    let known: BTreeSet<_> = known.copied().collect();
    let gone = known
        .into_iter()
        .filter(|key| !settings.keys.contains_key(key) && !unread.contains(key));
    let gone: Vec<_> = gone.collect();
    for key in &gone {
        stored_values::set(step.tx(), ValueKind::ProviderModels, key, None::<&List>)?;
    }
    if !gone.is_empty() {
        oauth::forget_keys(step, &gone);
        step.change(move |state: &mut Agents| {
            state.lists.retain(|key, _| !gone.contains(key));
            state.credits.retain(|key, _| !gone.contains(key));
            state.limits_asked.retain(|key, _| !gone.contains(key));
        });
    }
    Ok(())
}

pub(super) fn offered(index: &Index, lists: &Lists) -> BTreeMap<ProfileId, Option<ModelsOf>> {
    let settings = &index.state;
    let all = settings.profiles.iter().filter_map(|(id, its)| {
        let key = its.account.provider_key()?;
        Some((*id, turned_on(settings, lists.get(&key), key, its)))
    });
    all.collect()
}

pub fn details(view: &View, key: KeyId, knows: u32) -> Vec<OfferedModel> {
    let on = view.index().state.keys.get(&key).map(|its| &its.models);
    let list = view.mine::<Agents>().lists.get(&key);
    let Some((on, list)) = on.zip(list) else {
        return vec![];
    };
    let known = |apis: &BTreeSet<Api>| -> BTreeSet<Api> {
        let all = apis.iter().copied();
        all.filter(|api| api.is_known_to(knows)).collect()
    };
    let models = list.models.iter().filter(|its| on.contains(&its.id));
    let models = models.map(|its| OfferedModel {
        id: its.id.clone(),
        name: its.name.clone(),
        apis: known(&its.apis),
        efforts: its.efforts.clone(),
        always_thinks: its.always_thinks,
        context: its.context,
        longest_answer: its.longest_answer,
        sees_images: its.sees_images,
        maker: its.maker.clone(),
    });
    models.collect()
}

fn turned_on(
    settings: &Settings,
    list: Option<&List>,
    key: KeyId,
    its: &Profile,
) -> Option<ModelsOf> {
    let on = &settings.keys.get(&key)?.models;
    let agent = settings.extensions.get(its.harness.slug())?;
    let models = list?.models.iter();
    let models = models.filter(|its| on.contains(&its.id) && runs(agent, its));
    let models = models.map(|its| Model {
        id: its.id.clone(),
        name: its.name.clone(),
        description: its.description.clone(),
        efforts: its.efforts.clone(),
        default_effort: its.default_effort.clone(),
        is_default: false,
        is_older: false,
    });
    let said = ModelsSaid {
        agent: String::new(),
        models: models.collect(),
    };
    let all = cleaned(said)?.models.into_iter().map(|model| Offered {
        model,
        only_on: None,
    });
    Some(ModelsOf {
        said_by: BTreeSet::new(),
        all: all.collect(),
    })
}

fn that_may_use(settings: &Settings, key: KeyId) -> BTreeSet<Harness> {
    let its = settings.paid_with(key);
    let on = its.filter(|(id, _)| settings.is_on(**id));
    let on: BTreeSet<_> = on.map(|(_, its)| its.harness).collect();
    match on.is_empty() {
        true => settings.agents().collect(),
        false => on,
    }
}

fn runs(agent: &InstalledExtension, model: &ListedModel) -> bool {
    agent.runs(&model.apis, model.maker.as_deref())
}

pub(super) async fn get_models(
    gateway: Gateway,
    _: Caller,
    GetKeysModels { key, agent }: GetKeysModels,
) -> Result<KeysModels> {
    let looks = gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        asking(&view, key)?;
        let list = view.mine::<Agents>().lists.get(&key);
        let is_fresh = list.is_some_and(|list| now.abs_diff(list.as_of_ms) < FRESH_MS);
        let looks = (!is_fresh).then(|| view.work(|work| work.now(&job(key), now)));
        Result::Ok(looks)
    })?;
    let trouble = match looks {
        Some(looks) => looks.ends().await.err().map(|why| why.words),
        None => None,
    };
    Ok(gateway.with(|core| {
        let view = core.view();
        let settings = &view.index().state;
        let list = view.mine::<Agents>().lists.get(&key);
        let models = list.into_iter().flat_map(|list| &list.models);
        let only = agent.map(|agent| BTreeSet::from([agent]));
        let agents = only.unwrap_or_else(|| that_may_use(settings, key));
        let models = models.filter_map(|its| {
            let run_it = agents.iter().copied().filter(|agent| {
                let agent = settings.extensions.get(agent.slug());
                agent.is_some_and(|agent| runs(agent, its))
            });
            let run_it: BTreeSet<_> = run_it.collect();
            let known_to_older_apps = run_it.iter().copied();
            let known_to_older_apps =
                known_to_older_apps.filter(|agent| Harness::IN_MEH.contains(agent));
            (!run_it.is_empty()).then(|| KeysModel {
                is: ListedModel {
                    apis: BTreeSet::new(),
                    ..its.clone()
                },
                agents: known_to_older_apps.collect(),
                is_older: false,
            })
        });
        KeysModels {
            families: families::of(models),
            as_of_ms: list.map(|list| list.as_of_ms).unwrap_or_default(),
            trouble,
        }
    }))
}
