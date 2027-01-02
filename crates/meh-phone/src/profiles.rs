pub mod create;

use crate::usage::windows;
use meh_client::{
    agents::{self, Act},
    billing_options::{self, KeyFrom},
    compose, devices, formatting,
    harness::{BillingKind, agent_icon, limits_seen_elsewhere},
    limits,
    provider_keys::{self, provider_icon},
    sign_ins,
    system::{System, device_icon},
};
use meh_link::{
    api::{Index, agents::Presence, profiles::SignedInAccount},
    habitat::{HabitatKind, is_signed_in_on},
    pairing::DeviceKind,
    placement,
    shared::{Profile, State},
};
use meh_phone_api::{
    AgentChoice, AgentUpdateAction, AgentUpdateBehind, AgentUpdateInfo, BillingOptions, KeyChoice,
    OAuthProviderChoice, PlanChoice, ProfileDevice, ProfileEnvVar, ProfileInfo, ProfileLimits,
    ProviderAgent, SignInMethod,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use serde_json::{Value, json};

const MOST_KEYS_NAMED: usize = 3;

pub fn list(index: &Index) -> Vec<ProfileInfo> {
    let all = provider_keys::listed(&index.state).into_iter();
    let mut all: Vec<_> = all
        .map(|(id, profile)| profile_info(index, id, profile))
        .collect();
    all.sort_by_key(|its| !its.needs_you);
    all
}

pub fn read_only(profile: ProfileInfo) -> ProfileInfo {
    let devices = profile.devices.into_iter().map(|device| ProfileDevice {
        can_sign_in: false,
        ..device
    });
    let agent_update = profile.agent_update.map(|update| AgentUpdateInfo {
        action: None,
        ..update
    });
    ProfileInfo {
        sign_in_button: None,
        can_sign_in_again: false,
        devices: devices.collect(),
        agent_update,
        ..profile
    }
}

pub fn listed_as(state: &State, id: ProfileId) -> ProfileId {
    state.with_the_same_key(id).first().copied().unwrap_or(id)
}

pub fn agent(slug: &str) -> Result<Harness, String> {
    slug.parse::<Harness>().map_err(|error| error.to_string())
}

pub fn or_a_new_one(profile: Option<ProfileId>) -> ProfileId {
    profile.unwrap_or_else(|| ProfileId::made_at(meh_client::now_ms()))
}

pub fn agent_choices(state: &State) -> Vec<AgentChoice> {
    let agents = state.agents_on().map(|harness| AgentChoice {
        harness: harness.slug().to_owned(),
        name: harness.name().to_owned(),
        icon: agent_icon(harness),
        site_name: state.ways(harness).site.map(|site| site.name),
    });
    agents.collect()
}

pub fn billing_options(state: &State) -> BillingOptions {
    let agents: Vec<_> = state.agents_on().collect();
    let plans = billing_options::plans(state, &agents)
        .into_iter()
        .map(|(harness, kind, way)| PlanChoice {
            harness: harness.slug().to_owned(),
            icon: agent_icon(harness),
            method: sign_in_method(kind),
            name: way.name,
            detail: way.detail,
        });
    let oauth_providers = billing_options::oauth_providers(state);
    let oauth_providers = oauth_providers
        .iter()
        .map(|its| oauth_provider_choice(state, its));
    let keys = billing_options::keys(state, &agents);
    BillingOptions {
        plans: plans.collect(),
        oauth_providers: oauth_providers.collect(),
        key_names: (!keys.is_empty()).then(|| billing_options::whose_keys(&keys, MOST_KEYS_NAMED)),
        keys: keys.iter().map(|from| key_choice(state, from)).collect(),
    }
}

fn sign_in_method(kind: BillingKind) -> SignInMethod {
    match kind {
        BillingKind::Subscription => SignInMethod::Subscription,
        BillingKind::Plan => SignInMethod::Plan,
        BillingKind::Key => SignInMethod::Key,
        BillingKind::AgentPlatform => SignInMethod::Cloud,
    }
}

fn provider_agents(agents: &[Harness]) -> Vec<ProviderAgent> {
    let agents = agents.iter().map(|agent| ProviderAgent {
        harness: agent.slug().to_owned(),
        name: agent.name().to_owned(),
        icon: agent_icon(*agent),
    });
    agents.collect()
}

fn oauth_provider_choice(state: &State, its: &provider_keys::Provider) -> OAuthProviderChoice {
    OAuthProviderChoice {
        id: its.id.clone(),
        name: its.name.clone(),
        icon: provider_icon(state, &its.id),
        needs_a_name: its.has_one_already,
        allows_key: its.allows_key,
        says: billing_options::names(&its.agents),
        agents: provider_agents(&its.agents),
    }
}

fn key_choice(state: &State, from: &KeyFrom) -> KeyChoice {
    let (harness, starts, icon, needs_a_name) = match from {
        KeyFrom::Maker(agent, key) => (Some(agent.slug()), &*key.starts, agent_icon(*agent), false),
        KeyFrom::Provider(its) => (None, "", provider_icon(state, &its.id), its.has_one_already),
    };
    KeyChoice {
        id: from.id().to_owned(),
        harness: harness.map(str::to_owned),
        name: from.name().to_owned(),
        title: from.title(),
        icon,
        starts: starts.to_owned(),
        needs_a_name,
        says: billing_options::names(from.agents()),
        agents: provider_agents(from.agents()),
    }
}

pub fn found_accounts(
    state: &State,
    accounts: Vec<SignedInAccount>,
    device_name: &str,
) -> Vec<Value> {
    accounts
        .into_iter()
        .filter(|its| its.profiles.is_empty())
        .map(|its| {
            json!({
                "harness": its.harness.slug(),
                "icon": agent_icon(its.harness),
                "account": its.account,
                "name": formatting::account(state, its.harness, &its.account),
                "detail": format!("Already signed in on {device_name}"),
            })
        })
        .collect()
}

fn profile_info(index: &Index, id: ProfileId, profile: &Profile) -> ProfileInfo {
    let now = meh_client::now_ms();
    let state = &index.state;
    let key = profile.account.provider_key();
    let method = BillingKind::of(&profile.account);
    let devices = match key {
        Some(_) => vec![],
        None => devices_for(index, id, profile, method.is_some()),
    };
    let sign_in_on = signs_in_on(index, &devices, &profile.account);
    let needs = match key {
        Some(key) => provider_keys::why_its_refused(index, key),
        None if index.profile(id, now).needs_sign_in => {
            let refused = sign_ins::key_refused(index, id);
            Some(refused.unwrap_or_else(|| "Not signed in".to_owned()))
        }
        None => None,
    };
    let left = limits::summary(&index.profile(id, now), None, now);
    let account = formatting::pays_with(state, profile);
    let says = match (&needs, left.in_full()) {
        (Some(needs), _) => needs.clone(),
        (None, left) if left.is_empty() => account.clone(),
        (None, left) => left,
    };
    let signed_in = devices.iter().filter(|device| device.signed_in).count();
    let lacks_a_model = key.is_some_and(|key| provider_keys::no_agent_has_a_model(index, key));
    let can_sign_in = key.is_some() || sign_in_on.is_some();
    let icon = match profile.account.provider() {
        Some(provider) => provider_icon(state, provider),
        None => agent_icon(profile.harness),
    };
    let is_its_agents = key.is_none();
    let agent_update = is_its_agents.then(|| agent_update_info(index, profile.harness, now));
    let update_mark = is_its_agents
        .then(|| agents::mark(index, profile.harness, now))
        .flatten();
    let has_update = update_mark.is_some();
    let needs_you = needs.is_some() || lacks_a_model;
    let mark_aloud = match (needs.is_some(), lacks_a_model, update_mark) {
        (true, _, _) => None,
        (false, true, _) => Some(provider_keys::no_model_is_on(state, id)),
        (false, false, Some((_, words))) => Some(words),
        (false, false, None) => None,
    };
    let aloud = profile_aloud(
        &profile.name,
        profile.group.as_deref(),
        &says,
        mark_aloud.as_deref(),
    );
    let env: Vec<_> = state
        .profile_env(id)
        .into_iter()
        .map(|(name, value)| ProfileEnvVar { name, value })
        .collect();
    ProfileInfo {
        id,
        name: profile.name.clone(),
        agent: profile.harness.short_name().to_owned(),
        harness: profile.harness.slug().to_owned(),
        icon,
        account,
        group: profile.group.clone(),
        env,
        is_low: left.is_low && needs.is_none(),
        needs,
        says,
        needs_you,
        lacks_a_model,
        key,
        provider: profile.account.provider().map(str::to_owned),
        same: state.with_the_same_key(id).into_iter().collect(),
        sign_in_button: can_sign_in.then(|| sign_ins::button(&profile.account).to_owned()),
        sign_in_on: sign_in_on.map(|device| device.id),
        sign_in_method: match key {
            Some(_) if profile.account.is_oauth_provider() => Some(SignInMethod::ProviderOauth),
            Some(_) => Some(SignInMethod::Provider),
            None => method.map(sign_in_method),
        },
        is_oauth_provider: profile.account.is_oauth_provider(),
        can_sign_in_again: matches!(profile.account, Account::ChatGpt { .. })
            || profile.account.is_oauth_provider(),
        devices_say: crate::devices::share_of(signed_in, devices.len(), "signed in"),
        devices,
        remove_summary: remove_summary(index, id, profile),
        limits: limits_of(index, id, profile, now),
        agent_update: agent_update.flatten(),
        has_update,
        aloud,
    }
}

fn profile_aloud(name: &str, group: Option<&str>, says: &str, mark: Option<&str>) -> String {
    [Some(name), group, Some(says), mark]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn limits_of(index: &Index, id: ProfileId, profile: &Profile, now: u64) -> Option<ProfileLimits> {
    if profile.account.provider().is_some() || index.state.pays_per_use(profile) {
        return None;
    }
    let windows = windows(&limits::limits(index, id, &[], now));
    let about = match limits_seen_elsewhere(&profile.account) {
        Some(elsewhere) => format!("{} doesn't report remaining usage.", elsewhere.on),
        None => "Shown after the first reply.".to_owned(),
    };
    let note = windows.is_empty().then_some(about);
    Some(ProfileLimits { windows, note })
}

fn agent_update_info(index: &Index, of: Harness, now: u64) -> Option<AgentUpdateInfo> {
    let standing = agents::standing(index, of, now)?;
    let behind = standing.behind.into_iter().map(|its| AgentUpdateBehind {
        device: its.device,
        name: its.name,
        version: its.version,
        words: its.words,
        went_wrong: its.went_wrong,
    });
    Some(AgentUpdateInfo {
        name: of.name().to_owned(),
        title: standing.title,
        checked: standing.checked,
        action: standing.act.map(|act| match act {
            Act::Check => AgentUpdateAction::Check,
            Act::Update => AgentUpdateAction::Update,
        }),
        behind: behind.collect(),
    })
}

pub fn signs_in_where(index: &Index, id: ProfileId) -> Option<DeviceId> {
    let profile = index.state.profiles.get(&id)?;
    if profile.account.provider_key().is_some() {
        return None;
    }
    let has_a_method = BillingKind::of(&profile.account).is_some();
    let devices = devices_for(index, id, profile, has_a_method);
    signs_in_on(index, &devices, &profile.account).map(|device| device.id)
}

fn signs_in_on<'a>(
    index: &Index,
    devices: &'a [ProfileDevice],
    account: &Account,
) -> Option<&'a ProfileDevice> {
    let isnt_yet = devices.iter().find(|device| device.can_sign_in);
    if isnt_yet.is_some() || !account.is_shared() {
        return isnt_yet;
    }
    let is_gateway = |device: &&ProfileDevice| index.state.devices[&device.id].gateway.is_some();
    let online = || {
        devices
            .iter()
            .filter(|device| index.device(device.id).is_online())
    };
    online().find(is_gateway).or_else(|| online().next())
}

fn devices_for(
    index: &Index,
    id: ProfileId,
    profile: &Profile,
    can_method: bool,
) -> Vec<ProfileDevice> {
    let mut devices: Vec<(DeviceId, &meh_link::shared::Device)> = index
        .state
        .devices
        .iter()
        .filter(|(device_id, device)| {
            device.kind == DeviceKind::Computer && placement::could_run(index, **device_id, id)
        })
        .map(|(device_id, device)| (*device_id, device))
        .collect();
    devices.sort_by_key(|(_, device)| device.name.to_lowercase());
    devices
        .into_iter()
        .map(|(device_id, device)| {
            let its = index.device(device_id);
            let online = its.is_online();
            let lacks = index.missing_sign_in_habitat(device_id, id);
            let signed_in = is_signed_in_on(index, lacks, device_id, id);
            let agent = its.agent(profile.harness);
            let is = agent.map(|agent| agent.is).unwrap_or_default();
            let installing = is.is_on_its_way();
            let installed = is == Presence::Here;
            let why = agent.and_then(|agent| agent.why.as_deref());
            let detail = match why {
                _ if !online => devices::in_a_word(its.is).to_owned(),
                _ if signed_in => "Signed in".to_owned(),
                _ if lacks == HabitatKind::Sandbox => "Not signed in for sandboxes".to_owned(),
                _ if installed => "Not signed in".to_owned(),
                _ if installing => "Installing…".to_owned(),
                Some(why) => format!("Not installed yet: {why}"),
                None => "Not installed".to_owned(),
            };
            ProfileDevice {
                id: device_id,
                name: device.name.clone(),
                icon: device_icon(index, device_id, System::of(index, device_id)).to_owned(),
                signed_in,
                can_sign_in: online && !signed_in && !installing && can_method,
                detail,
            }
        })
        .collect()
}

fn remove_summary(index: &Index, id: ProfileId, profile: &Profile) -> String {
    let kept = compose::what_stays(&profile.account);
    format!("{} {kept}", compose::what_removing_does(index, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::WorkerInfo, habitat::SandboxAvailability, keys::DeviceKey, shared::Device,
    };
    use meh_proto::{extension::InstalledExtension, quota::Reading};

    fn listed(index: &Index) -> Vec<Value> {
        list(index).iter().map(|its| json!(its)).collect()
    }

    #[test]
    fn profile_lists_devices_with_sign_in_state() {
        let mut index = Index::default();
        let profile = ProfileId::made_at(1);
        index.state.profiles.insert(
            profile,
            Profile {
                name: "Antigravity".into(),
                harness: Harness::Antigravity,
                account: Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: None,
            },
        );
        let (workstation, laptop) = (DeviceId::made_at(1), DeviceId::made_at(2));
        for (id, name) in [(workstation, "workstation"), (laptop, "MacBookPro")] {
            let key = DeviceKey::generate().public();
            let device = Device::new(name.into(), DeviceKind::Computer, key);
            index.state.devices.insert(id, device);
        }
        let mut ws = WorkerInfo {
            online: true,
            ..Default::default()
        };
        ws.agents.installed = vec!["antigravity".into()];
        ws.agents.profiles.insert(profile);
        index.workers.insert(workstation, ws);
        let mut mac = WorkerInfo {
            online: true,
            ..Default::default()
        };
        mac.agents.installed = vec!["antigravity".into()];
        index.workers.insert(laptop, mac);

        let all = listed(&index);
        assert_eq!(all.len(), 1);
        let devices = all[0]["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["name"], "MacBookPro");
        assert_eq!(devices[0]["signed_in"], false);
        assert_eq!(devices[0]["can_sign_in"], true);
        assert_eq!(devices[1]["name"], "workstation");
        assert_eq!(devices[1]["signed_in"], true);
        assert_eq!(devices[1]["can_sign_in"], false);
        assert_eq!(all[0]["sign_in_on"], devices[0]["id"]);
        assert_eq!(all[0]["devices_say"], "1 of 2 signed in");

        let info = index.workers.get_mut(&workstation).unwrap();
        info.habitats.sandboxes = Some(SandboxAvailability::Ready);
        let its = index.state.profiles.get_mut(&profile).unwrap();
        its.harness = Harness::ClaudeCode;
        index.state.habitat = HabitatKind::Sandbox;
        let there = |index: &Index| listed(index)[0]["devices"][1].clone();
        let lacks = there(&index);
        assert_eq!(lacks["detail"], "Not signed in for sandboxes");
        assert_eq!(lacks["can_sign_in"], true);
        let info = index.workers.get_mut(&workstation).unwrap();
        info.habitats.signed_in_for_sandboxes.insert(profile);
        assert_eq!(there(&index)["detail"], "Signed in");
        index.state.habitat = HabitatKind::Worktree;

        let signs_in_on = |index: &Index| listed(index)[0]["sign_in_on"].clone();
        index.workers.get_mut(&laptop).unwrap().online = false;
        assert_eq!(signs_in_on(&index), Value::Null, "nobody could");
        let its = index.state.profiles.get_mut(&profile).unwrap();
        its.account = Account::ChatGpt {
            id: "acct".into(),
            email: None,
        };
        assert_eq!(signs_in_on(&index), json!(workstation), "any will do");
    }

    #[test]
    fn a_subscriptions_limits_show_once_it_has_replied() {
        let mut index = Index::default();
        let id = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(id, profile);
        let limits = |index: &Index| listed(index)[0]["limits"].clone();
        let before = json!({"windows": [], "note": "Shown after the first reply."});
        assert_eq!(limits(&index), before);
        let says = |index: &Index| {
            let its = &listed(index)[0];
            [&its["says"], &its["is_low"]].map(Clone::clone)
        };
        assert_eq!(says(&index), [json!("Subscription"), json!(false)]);

        let reading = Reading {
            name: None,
            limit: String::new(),
            window: "weekly".into(),
            used_percent: 38.0,
            resets_at_ms: None,
            as_of_ms: meh_client::now_ms(),
        };
        index.quotas.insert(id, vec![reading]);
        let window = json!({
            "name": "Weekly", "left": 62.0, "says_left": "62% left", "low": false, "resets": ""
        });
        assert_eq!(limits(&index), json!({"windows": [window], "note": null}));
        assert_eq!(says(&index), [json!("62% of weekly left"), json!(false)]);
    }

    #[test]
    fn profile_reports_agent_update_standing() {
        use meh_link::api::{AgentVersion, NewestAgent};

        let mut index = Index::default();
        let profile = ProfileId::made_at(1);
        index.state.profiles.insert(
            profile,
            Profile {
                name: "Claude".into(),
                harness: Harness::ClaudeCode,
                account: Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: None,
            },
        );
        let worker = DeviceId::made_at(1);
        let key = DeviceKey::generate().public();
        let device = Device::new("workstation".into(), DeviceKind::Computer, key);
        index.state.devices.insert(worker, device);
        let mut info = WorkerInfo {
            online: true,
            ..Default::default()
        };
        info.agents.versions.insert(
            Harness::ClaudeCode.name().to_owned(),
            AgentVersion {
                version: "2.1.1".into(),
                ..Default::default()
            },
        );
        index.workers.insert(worker, info);
        index.newest_agents.insert(
            Harness::ClaudeCode.name().to_owned(),
            NewestAgent {
                version: "2.2.0".into(),
                as_of_ms: meh_client::now_ms(),
                trouble: None,
                ..Default::default()
            },
        );

        let all = listed(&index);
        assert_eq!(all[0]["has_update"], json!(true));
        assert_eq!(all[0]["needs_you"], json!(true));
        assert_eq!(all[0]["aloud"], json!("Claude, Not signed in"));
        let to_read = read_only(list(&index).swap_remove(0));
        assert_eq!(to_read.sign_in_button, None);
        assert!(!to_read.can_sign_in_again);
        assert!(to_read.devices.iter().all(|device| !device.can_sign_in));
        let update = to_read.agent_update.expect("its version");
        assert_eq!((update.action, update.behind.len()), (None, 1));
        let update = &all[0]["agent_update"];
        assert_eq!(update["name"], "Claude Code");
        assert_eq!(update["title"], "2.2.0 is available");
        assert_eq!(update["action"], "update");
        let behind = update["behind"].as_array().unwrap();
        assert_eq!(behind.len(), 1);
        assert_eq!(behind[0]["name"], "workstation");
        assert_eq!(behind[0]["version"], "2.1.1");

        index
            .workers
            .get_mut(&worker)
            .unwrap()
            .agents
            .profiles
            .insert(profile);
        let all = listed(&index);
        assert_eq!(all[0]["needs_you"], json!(false));
        assert_eq!(
            all[0]["aloud"],
            json!("Claude, Subscription, Claude Code 2.2.0 is available")
        );

        index.state.profiles.get_mut(&profile).unwrap().group = Some("Work".into());
        assert_eq!(
            listed(&index)[0]["aloud"],
            json!("Claude, Work, Subscription, Claude Code 2.2.0 is available")
        );

        index.state.profiles.get_mut(&profile).unwrap().group = None;
        index
            .workers
            .get_mut(&worker)
            .unwrap()
            .agents
            .versions
            .get_mut(Harness::ClaudeCode.name())
            .unwrap()
            .version = "2.2.0".into();
        let all = listed(&index);
        assert_eq!(all[0]["has_update"], json!(false));
        assert_eq!(all[0]["aloud"], json!("Claude, Subscription"));
        assert_eq!(all[0]["agent_update"]["title"], "2.2.0");
        assert_eq!(all[0]["agent_update"]["action"], "check");
        assert_eq!(
            all[0]["agent_update"]["behind"].as_array().unwrap().len(),
            0
        );
    }

    #[test]
    fn profile_aloud_says_when_a_provider_key_needs_models() {
        use meh_proto::id::KeyId;

        let mut index = Index::default();
        let (id, key) = (ProfileId::made_at(1), KeyId::made_at(1));
        let profile = Profile {
            name: "OpenRouter".into(),
            harness: Harness::ClaudeCode,
            account: Account::at_provider("openrouter", key, "sk-or-1234"),
            group: None,
        };
        index.state.add_key(key, vec![(id, profile)]).unwrap();

        let all = listed(&index);
        assert_eq!(all[0]["needs_you"], json!(true));
        assert_eq!(
            all[0]["aloud"],
            json!("OpenRouter, Billed per use, No model selected")
        );
        assert_eq!(all[0]["env"], json!([]));

        index.state.profile_env.insert(
            id,
            [
                ("B_VAR".to_owned(), "two".to_owned()),
                ("A_VAR".to_owned(), "one".to_owned()),
            ]
            .into(),
        );
        let with_env = listed(&index);
        assert_eq!(
            with_env[0]["env"],
            json!([
                {"name": "A_VAR", "value": "one"},
                {"name": "B_VAR", "value": "two"},
            ])
        );
    }

    #[test]
    fn an_added_agent_has_no_page_or_key_of_its_own() {
        let mut state = State::default();
        let kept = InstalledExtension::without_files(&meh_bundle::package("pi"));
        state.extensions.insert("pi".to_owned(), kept);
        let agents = json!(agent_choices(&state));
        let pi = agents
            .as_array()
            .unwrap()
            .iter()
            .find(|its| its["harness"] == "pi")
            .unwrap();
        assert_eq!(
            (&pi["name"], &pi["site_name"]),
            (&json!("Pi"), &Value::Null)
        );
        let keys = json!(billing_options(&state))["keys"].take();
        let keys = keys.as_array().unwrap();
        let whose: Vec<_> = keys.iter().map(|key| key["name"].clone()).collect();
        assert_eq!(whose, ["Anthropic", "OpenAI", "Gemini", "Radius"]);
        let radius = keys.last().unwrap();
        assert_eq!(
            (&radius["id"], &radius["icon"]),
            (&json!("pi"), &json!("radius"))
        );
        assert_eq!(radius["agents"][0]["name"], "Pi");
        assert_eq!(radius["agents"].as_array().unwrap().len(), 1);
    }
}
