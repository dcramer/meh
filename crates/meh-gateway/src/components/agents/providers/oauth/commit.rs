use super::{
    super::{
        super::profiles, Agents, KEY_REJECTED, List, NewKey, add_if, job, limits, lists, name_for,
        now_lists, provider_of, takes, was_removed,
    },
    follow,
    http::{TokenReply, clamp_expires_ms, fetch_identity},
    refresh::reschedule_refresh,
    revocation::{release_pending_end, save_pending_end},
    session::{ProviderSession, Tokens, secret_id},
    sign_in::{ActiveRun, fails, update_run_stage},
};
use crate::{
    Gateway, Keep, Result, Step,
    base::{
        secrets::{EndingId, Given},
        work::{Did, Next},
    },
    now_ms,
    shared::account::{changed_meanwhile, refused},
};
use meh_link::{
    api::{
        Hidden, Scope,
        provider_keys::{ProviderSignInIs, StartProviderSignIn},
    },
    scoped_http::ScopedHttpClient,
};
use meh_proto::{
    extension::{OAuthGrant, OAuthStart},
    id::{KeyId, ProfileId},
    profile::{Account, ProviderAccount},
};

pub(super) async fn keeps_key(
    gateway: &Gateway,
    run: u64,
    active: &ActiveRun,
    secret: Hidden,
) -> Result<(ProfileId, KeyId)> {
    let asked = &active.asked;
    let id = match asked.key {
        Some(key) => gateway.with(|core| {
            let view = core.view();
            let its = view.index().state.paid_with(key).next();
            its.map(|(id, _)| *id).ok_or_else(was_removed)
        })?,
        None => asked.profile,
    };
    let new = NewKey {
        provider: asked.provider.clone(),
        secret,
        name: asked.name.clone(),
        agents: asked.agents.clone(),
    };
    let key = asked.key;
    let is_wanted = move |step: &mut Step| {
        if !step.mine::<Agents>().provider_oauth.runs.contains_key(&run) {
            return Err(refused("sign-in was cancelled"));
        }
        let its = step.settings().profiles.get(&id);
        match its.and_then(|its| its.account.provider_key()) == key
            && its.is_some() == key.is_some()
        {
            true => Ok(()),
            false => Err(changed_meanwhile()),
        }
    };
    let group = asked.group.clone();
    let caller = active.caller.clone();
    let id = add_if(gateway.clone(), caller, (id, group), new, is_wanted).await?;
    let key = gateway.with(|core| {
        let view = core.view();
        let its = view.index().state.profiles.get(&id);
        its.and_then(|its| its.account.provider_key())
    });
    Ok((id, key.ok_or_else(was_removed)?))
}

fn session_for(
    active: &ActiveRun,
    client_id: &str,
    identity: ProviderAccount,
    tokens: Tokens,
) -> ProviderSession {
    let device_authorization = match &active.oauth.start {
        OAuthStart::DeviceCode { url } => url.clone(),
        OAuthStart::Browser { .. } => String::new(),
    };
    let revocation_endpoint = match &active.oauth.grant {
        OAuthGrant::Session { revocation, .. } => revocation.clone(),
        OAuthGrant::ApiKey { .. } => None,
    };
    ProviderSession {
        provider: active.asked.provider.clone(),
        device_authorization,
        token_endpoint: active.oauth.token.clone(),
        revocation_endpoint,
        client_id: client_id.to_owned(),
        body: active.oauth.body,
        identity,
        tokens: Some(tokens),
    }
}

pub(super) async fn keeps_session(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    client_id: &str,
    token: TokenReply,
) -> Did {
    let lasts_ms = clamp_expires_ms(token.expires_in);
    let tokens = Tokens {
        access: token.access_token,
        refresh: token.refresh_token.filter(|r| !r.trim().is_empty()),
        ends_ms: now_ms().saturating_add(lasts_ms),
        lasts_ms,
    };
    let nobody = ProviderAccount {
        subject: String::new(),
        account_id: None,
        label: None,
        workspace: None,
    };
    let session = session_for(active, client_id, nobody, tokens);
    let pending_end = save_pending_end(gateway, &session);

    if !update_run_stage(gateway, run, ProviderSignInIs::Checking) {
        release_pending_end(gateway, http, pending_end, &session).await;
        return Ok(Next::Never);
    }
    let ending_id = pending_end.as_ref().map(|grant| grant.id);
    match complete_session(gateway, http, run, active, session.clone(), ending_id).await {
        Ok((profile, key)) => {
            update_run_stage(gateway, run, ProviderSignInIs::Done { profile, key });
            Ok(Next::Never)
        }
        Err(err) => {
            release_pending_end(gateway, http, pending_end, &session).await;
            fails(gateway, run, err.to_string())
        }
    }
}

async fn complete_session(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    mut session: ProviderSession,
    pending_end: Option<EndingId>,
) -> Result<(ProfileId, KeyId)> {
    let name = &active.provider_name;
    let access = match &session.tokens {
        Some(tokens) => tokens.access.clone(),
        None => return Err(refused("provider returned invalid sign-in credentials")),
    };
    let identity = active.oauth.identity();
    let identity = identity.ok_or_else(|| refused("invalid identity endpoint"))?;
    session.identity = fetch_identity(http, identity, &access, name).await?;
    takes(http, &active.provider, name, &access)
        .await
        .map_err(|err| {
            let msg = err.to_string();
            if msg.contains(KEY_REJECTED) {
                refused(format!(
                    "{name} didn't accept this sign-in. Make sure your account has an active plan."
                ))
            } else {
                err
            }
        })?;
    let list = lists(http, &active.provider, name, &access).await.ok();
    let has_list = list.is_some();

    let caller = gateway.admits_again(&active.caller, &[Scope::Manage])?;
    let (profile, key) = gateway.with(|core| {
        let view = core.view();
        let still_active = view.mine::<Agents>().provider_oauth.runs.contains_key(&run);
        if !still_active {
            return Err(refused("sign-in was cancelled"));
        }
        let res = core.act(&caller, Keep::ForSure, |step| {
            let (current_provider, _) = provider_of(step.settings(), &active.asked.provider)?;
            if current_provider != active.provider {
                return Err(changed_meanwhile());
            }
            commit_session(step, &active.asked, &session, list, pending_end)
        })?;
        let mut view = core.view();
        if !has_list {
            view.work(|work| work.again(&job(res.1)));
        }
        limits::asks_again(&mut view, res.1);
        follow(&mut view);
        reschedule_refresh(&mut view, res.1);
        Result::Ok(res)
    })?;
    Ok((profile, key))
}

fn session_has_different_credential(old: &ProviderSession, new: &ProviderSession) -> bool {
    let Some(old_tokens) = old.tokens.as_ref() else {
        return false;
    };
    let old_refresh = old_tokens.refresh.as_deref().filter(|r| !r.is_empty());
    let new_refresh = new
        .tokens
        .as_ref()
        .and_then(|t| t.refresh.as_deref())
        .filter(|r| !r.is_empty());
    if let Some(old_r) = old_refresh {
        return Some(old_r) != new_refresh;
    }
    let new_access = new.tokens.as_ref().map(|t| t.access.as_str());
    !old_tokens.access.is_empty() && Some(old_tokens.access.as_str()) != new_access
}

fn commit_session(
    step: &mut Step,
    asked: &StartProviderSignIn,
    session: &ProviderSession,
    list: Option<List>,
    pending_end: Option<EndingId>,
) -> Result<(ProfileId, KeyId)> {
    let extension = &asked.provider;
    let identity = &session.identity;

    if let Some(existing_key) = asked.key {
        let existing_profile = step
            .settings()
            .paid_with(existing_key)
            .next()
            .map(|(id, p)| (*id, p.clone()))
            .ok_or_else(was_removed)?;
        if existing_profile.1.account.provider() != Some(extension.as_str()) {
            return Err(refused("that profile belongs to another provider"));
        }
        let Some(prev_account) = existing_profile.1.account.provider_account() else {
            return Err(refused("this profile uses an API key, not browser sign-in"));
        };
        if prev_account.subject != identity.subject
            || prev_account.account_id != identity.account_id
        {
            return Err(profiles::is_another(
                &existing_profile.1,
                &Account::at_provider_oauth(extension, existing_key, identity.clone()),
            ));
        }
        let id = secret_id(existing_key);
        let stored_raw = step.secrets().get(&id).map(|kept| kept.reveal().to_owned());
        let unsaved_raw = step
            .mine::<Agents>()
            .provider_oauth
            .unsaved
            .get(&existing_key)
            .map(|u| u.is.reveal().to_owned());
        if let Some(old_raw) = stored_raw.as_deref()
            && let Some(old_session) = ProviderSession::read(old_raw)
            && session_has_different_credential(&old_session, session)
        {
            step.secrets().must_end(&id, old_raw.to_owned());
        }
        if let Some(unsaved_raw) = unsaved_raw
            && stored_raw.as_deref() != Some(unsaved_raw.as_str())
            && let Some(unsaved_session) = ProviderSession::read(&unsaved_raw)
            && session_has_different_credential(&unsaved_session, session)
        {
            step.secrets().must_end(&id, unsaved_raw);
        }
        let updated_account = Account::at_provider_oauth(extension, existing_key, identity.clone());
        step.edit(|state| {
            state.replace_key(existing_key, &updated_account);
            Ok(())
        })?;
        step.secrets()
            .set(&id, session.kept(), Some(Given::ByYou))?;
        if let Some(ending_id) = pending_end {
            step.secrets().has_ended(ending_id);
        }
        step.change(move |state: &mut Agents| {
            state.provider_oauth.unsaved.remove(&existing_key);
            state.credits.remove(&existing_key);
        });
        if list.is_some() {
            now_lists(step, existing_key, list)?;
        }
        let name = step.settings().key_name(existing_key);
        step.log(format!("signed in to {name} again"));
        return Ok((existing_profile.0, existing_key));
    }

    if step.is_gone(asked.profile) || step.settings().profiles.contains_key(&asked.profile) {
        return Err(changed_meanwhile());
    }
    let duplicate = step.settings().profiles.iter().find_map(|(_, p)| {
        let Account::Provider {
            key,
            provider,
            account: Some(existing),
            ..
        } = &p.account
        else {
            return None;
        };
        (provider == extension
            && existing.subject == identity.subject
            && existing.account_id == identity.account_id)
            .then_some(*key)
    });
    if let Some(existing_key) = duplicate {
        let name = step.settings().key_name(existing_key);
        return Err(refused(format!("you have this account already, as {name}")));
    }

    let settings = step.settings();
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
    let account = Account::at_provider_oauth(extension, key, identity.clone());
    let called = asked
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    let name = called.unwrap_or_else(|| name_for(settings, *first, &account));
    let ids = std::iter::once(asked.profile)
        .chain(std::iter::repeat_with(|| ProfileId::made_at(now_ms())));
    let profile = |harness| meh_link::shared::Profile {
        name: name.clone(),
        harness,
        account: account.clone(),
        group: asked.group.clone(),
    };
    let all = ids.zip(agents.into_iter().map(profile)).collect();
    step.edit(|state| Ok(state.add_key(key, all)?))?;
    step.secrets()
        .set(&secret_id(key), session.kept(), Some(Given::ByYou))?;
    if let Some(ending_id) = pending_end {
        step.secrets().has_ended(ending_id);
    }
    now_lists(step, key, list)?;
    step.log(format!("added profile {name}"));
    Ok((asked.profile, key))
}
