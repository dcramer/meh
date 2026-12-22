use crate::keys;
use meh_client::{
    agents::{self, Act, Behind},
    compose, devices,
    harness::{By, about, agent_icon},
    paying::{self, KeyFrom},
    provider_keys, sign_ins,
    system::{System, device_icon},
    words,
};
use meh_link::{
    api::{Index, agents::Presence, profiles::SignedInAccount},
    habitat::{HabitatKind, is_signed_in_on},
    pairing::DeviceKind,
    place,
    shared::{Profile, State},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::io;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const PROVIDER: &str = "provider";
const CALLBACK_PATH: &str = "/auth/callback";
const CALLBACK_DONE: &str = "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'>\
<title>meh</title><body style='font:16px system-ui;max-width:30em;margin:20vh auto;padding:0 1em'>\
<p>That's all meh needed. Go back to it, and close this tab.";

pub fn list(index: &Index) -> Vec<Value> {
    let all = provider_keys::listed(&index.state).into_iter();
    all.map(|(id, profile)| profile_view(index, id, profile))
        .collect()
}

pub fn listed_as(state: &State, id: ProfileId) -> ProfileId {
    state.with_the_same_key(id).first().copied().unwrap_or(id)
}

pub fn groups(index: &Index) -> Vec<String> {
    place::groups(&index.state).into_iter().collect()
}

pub fn agent_choices(state: &State) -> Vec<Value> {
    let agents = state.agents_on().map(|harness| {
        json!({
            "harness": harness.slug(),
            "name": harness.name(),
            "icon": agent_icon(harness),
            "site_name": about(harness).site.map(|site| site.name),
        })
    });
    agents.collect()
}

pub fn ways_to_pay(state: &State) -> Value {
    let agents: Vec<_> = state.agents_on().collect();
    let plans = paying::plans(&agents).into_iter().map(|(harness, way)| {
        json!({
            "harness": harness.slug(),
            "icon": agent_icon(harness),
            "by": by_name(way.by),
            "name": way.name,
            "detail": way.detail,
        })
    });
    let keys = paying::keys(state, &agents);
    json!({
        "plans": plans.collect::<Vec<_>>(),
        "whose_keys": (!keys.is_empty()).then(|| paying::whose_keys(&keys)),
        "keys": keys.iter().map(|from| key_from(state, from)).collect::<Vec<_>>(),
    })
}

fn key_from(state: &State, from: &KeyFrom) -> Value {
    let (harness, starts, icon, needs_a_name) = match from {
        KeyFrom::Maker(agent) => (
            Some(agent.slug()),
            about(*agent).key.as_ref().map_or("", |key| key.starts),
            agent_icon(*agent),
            false,
        ),
        KeyFrom::Provider(its) => (None, "", keys::icon(state, &its.id), its.has_one_already),
    };
    let agents = from.agents().iter().map(
        |agent| json!({"harness": agent.slug(), "name": agent.name(), "icon": agent_icon(*agent)}),
    );
    json!({
        "id": from.id(),
        "harness": harness,
        "name": from.name(),
        "title": from.title(),
        "icon": icon,
        "starts": starts,
        "needs_a_name": needs_a_name,
        "says": paying::names(from.agents()),
        "agents": agents.collect::<Vec<_>>(),
    })
}

pub fn found_accounts(accounts: Vec<SignedInAccount>, device_name: &str) -> Vec<Value> {
    accounts
        .into_iter()
        .filter(|its| its.profiles.is_empty())
        .map(|its| {
            json!({
                "harness": its.harness.slug(),
                "icon": agent_icon(its.harness),
                "account": its.account,
                "name": words::account(its.harness, &its.account),
                "detail": format!("Already signed in on {device_name}"),
            })
        })
        .collect()
}

fn by_name(by: By) -> &'static str {
    match by {
        By::Subscription => "subscription",
        By::Plan => "plan",
        By::Key => "key",
        By::AgentPlatform => "cloud",
    }
}

fn profile_view(index: &Index, id: ProfileId, profile: &Profile) -> Value {
    let now = meh_client::now_ms();
    let state = &index.state;
    let key = profile.account.provider_key();
    let method = By::of(&profile.account);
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
    let can_sign_in = key.is_some() || sign_in_on.is_some();
    let icon = match profile.account.provider() {
        Some(provider) => keys::icon(state, provider),
        None => agent_icon(profile.harness),
    };
    let limits_about = if profile.account.pays_per_use() {
        None
    } else if let Some(elsewhere) = meh_client::harness::limits_seen_elsewhere(&profile.account) {
        Some(format!("{} doesn't tell meh what's left.", elsewhere.on))
    } else {
        Some("Shown after its first reply.".to_owned())
    };
    let is_its_agents = key.is_none();
    let agent_update = is_its_agents.then(|| agent_update_view(index, profile.harness, now));
    let has_update = is_its_agents && agents::mark(index, profile.harness, now).is_some();
    json!({
        "id": id,
        "name": profile.name,
        "agent": profile.harness.short_name(),
        "harness": profile.harness.slug(),
        "icon": icon,
        "key": key,
        "provider": profile.account.provider(),
        "same": state.with_the_same_key(id),
        "account": words::pays_with(&index.state, profile),
        "group": profile.group,
        "needs": needs,
        "sign_in_button": can_sign_in.then(|| sign_ins::button(&profile.account)),
        "sign_in_on": sign_in_on.map(|device| device.id),
        "is_shared": profile.account.is_shared(),
        "can_sign_in_again": matches!(profile.account, Account::ChatGpt { .. }),
        "sign_in_method": match key {
            Some(_) => Some(PROVIDER),
            None => method.map(by_name),
        },
        "devices": devices,
        "remove_summary": remove_summary(index, id, profile),
        "limits_about": limits_about,
        "agent_update": agent_update.flatten(),
        "has_update": has_update,
    })
}

fn agent_update_view(index: &Index, of: Harness, now: u64) -> Option<Value> {
    let standing = agents::standing(index, of, now)?;
    let act = standing.act.map(|act| match act {
        Act::Check => "check",
        Act::Update => "update",
    });
    let behind: Vec<Value> = standing
        .behind
        .into_iter()
        .map(
            |Behind {
                 device,
                 name,
                 version,
                 words,
                 went_wrong,
                 ..
             }| {
                json!({
                    "device": device,
                    "name": name,
                    "version": version,
                    "words": words,
                    "went_wrong": went_wrong,
                })
            },
        )
        .collect();
    Some(json!({
        "name": of.name(),
        "title": standing.title,
        "checked": standing.checked,
        "act": act,
        "behind": behind,
    }))
}

#[derive(Serialize)]
struct ItsDevice {
    id: DeviceId,
    name: String,
    icon: &'static str,
    signed_in: bool,
    can_sign_in: bool,
    detail: String,
}

pub fn signs_in_where(index: &Index, id: ProfileId) -> Option<DeviceId> {
    let profile = index.state.profiles.get(&id)?;
    if profile.account.provider_key().is_some() {
        return None;
    }
    let has_a_method = By::of(&profile.account).is_some();
    let devices = devices_for(index, id, profile, has_a_method);
    signs_in_on(index, &devices, &profile.account).map(|device| device.id)
}

fn signs_in_on<'a>(
    index: &Index,
    devices: &'a [ItsDevice],
    account: &Account,
) -> Option<&'a ItsDevice> {
    let isnt_yet = devices.iter().find(|device| device.can_sign_in);
    if isnt_yet.is_some() || !account.is_shared() {
        return isnt_yet;
    }
    let is_gateway = |device: &&ItsDevice| index.state.devices[&device.id].gateway.is_some();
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
) -> Vec<ItsDevice> {
    let mut devices: Vec<(DeviceId, &meh_link::shared::Device)> = index
        .state
        .devices
        .iter()
        .filter(|(device_id, device)| {
            device.kind == DeviceKind::Computer && place::could_run(index, **device_id, id)
        })
        .map(|(device_id, device)| (*device_id, device))
        .collect();
    devices.sort_by_key(|(_, device)| device.name.to_lowercase());
    devices
        .into_iter()
        .map(|(device_id, device)| {
            let its = index.device(device_id);
            let online = its.is_online();
            let signed_in = is_signed_in_on(index, HabitatKind::Worktree, device_id, id);
            let agent = its.agent(profile.harness);
            let is = agent.map(|agent| agent.is).unwrap_or_default();
            let installing = is.is_on_its_way();
            let installed = is == Presence::Here;
            let why = agent.and_then(|agent| agent.why.as_deref());
            let detail = match why {
                _ if !online => devices::in_a_word(its.is).to_owned(),
                _ if signed_in => "Signed in".to_owned(),
                _ if installed => "Not signed in".to_owned(),
                _ if installing => "Installing…".to_owned(),
                Some(why) => format!("Not installed yet: {why}"),
                None => "Not installed".to_owned(),
            };
            ItsDevice {
                id: device_id,
                name: device.name.clone(),
                icon: device_icon(index, device_id, System::of(index, device_id)),
                signed_in,
                can_sign_in: online && !signed_in && !installing && can_method,
                detail,
            }
        })
        .collect()
}

fn remove_summary(index: &Index, id: ProfileId, profile: &Profile) -> String {
    let kept = match profile.account {
        Account::ChatGpt { .. } => "Your gateway signs out of ChatGPT.",
        Account::ApiKey { .. } | Account::Provider { .. } => {
            "Your gateway deletes its copy of the key."
        }
        Account::AgentPlatform { .. } => "Google Cloud stays signed in on your devices.",
        Account::OnDevice { .. } => "Nothing changes on your devices.",
        Account::Subscription { .. } => "The account stays signed in on your devices.",
    };
    format!("{} {kept}", compose::what_removing_does(index, id))
}

pub struct Door {
    listener: TcpListener,
    address: String,
}

impl Door {
    pub async fn open() -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = format!("http://{}", listener.local_addr()?);
        Ok(Self { listener, address })
    }

    pub fn redirect(&self) -> String {
        format!("{}{CALLBACK_PATH}", self.address)
    }

    pub async fn wait(self) -> io::Result<String> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            let limit = std::time::Duration::from_secs(5);
            if let Ok(Ok(Some(target))) = tokio::time::timeout(limit, answer(stream)).await {
                return Ok(format!("{}{target}", self.address));
            }
        }
    }
}

async fn answer(mut stream: TcpStream) -> io::Result<Option<String>> {
    let (reader, mut writer) = stream.split();
    let mut line = String::new();
    BufReader::new(reader.take(32 * 1024))
        .read_line(&mut line)
        .await?;
    let target = line
        .strip_prefix("GET ")
        .and_then(|rest| rest.split(' ').next());
    let target = target.filter(|target| target.starts_with(&format!("{CALLBACK_PATH}?")));
    let (status, page) = if target.is_some() {
        ("200 OK", CALLBACK_DONE)
    } else {
        ("404 Not Found", "")
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\
         referrer-policy: no-referrer\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    writer.write_all(reply.as_bytes()).await?;
    writer.shutdown().await?;
    Ok(target.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{api::WorkerInfo, keys::DeviceKey, shared::Device};
    use meh_proto::extension::{Kept, Package};
    use std::collections::BTreeSet;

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
            index.state.devices.insert(
                id,
                Device {
                    name: name.into(),
                    kind: DeviceKind::Computer,
                    key: DeviceKey::generate().public(),
                    gateway: None,
                    tags: BTreeSet::new(),
                    group: None,
                    no_threads: false,
                    most_turns: None,
                    habitat: None,
                    concerns: Default::default(),
                    suspended: None,
                },
            );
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

        let all = list(&index);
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

        let signs_in_on = |index: &Index| list(index)[0]["sign_in_on"].clone();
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
        index.state.devices.insert(
            worker,
            Device {
                name: "workstation".into(),
                kind: DeviceKind::Computer,
                key: DeviceKey::generate().public(),
                gateway: None,
                tags: BTreeSet::new(),
                group: None,
                no_threads: false,
                most_turns: None,
                habitat: None,
                concerns: Default::default(),
                suspended: None,
            },
        );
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

        let all = list(&index);
        assert_eq!(all[0]["has_update"], json!(true));
        let update = &all[0]["agent_update"];
        assert_eq!(update["name"], "Claude Code");
        assert_eq!(update["title"], "2.2.0 is out");
        assert_eq!(update["act"], "update");
        let behind = update["behind"].as_array().unwrap();
        assert_eq!(behind.len(), 1);
        assert_eq!(behind[0]["name"], "workstation");
        assert_eq!(behind[0]["version"], "2.1.1");

        index
            .workers
            .get_mut(&worker)
            .unwrap()
            .agents
            .versions
            .get_mut(Harness::ClaudeCode.name())
            .unwrap()
            .version = "2.2.0".into();
        let all = list(&index);
        assert_eq!(all[0]["has_update"], json!(false));
        assert_eq!(all[0]["agent_update"]["title"], "2.2.0");
        assert_eq!(all[0]["agent_update"]["act"], "check");
        assert_eq!(
            all[0]["agent_update"]["behind"].as_array().unwrap().len(),
            0
        );
    }

    #[test]
    fn an_added_agent_has_no_page_or_key_of_its_own() {
        let manifest = include_str!("../../meh-extensions/extensions/pi/plugin.json");
        let package = Package::new(manifest.to_owned(), "");
        let mut state = State::default();
        let kept = Kept::without_files(&package);
        state.extensions.insert("pi".to_owned(), kept);
        let agents = agent_choices(&state);
        let pi = agents.iter().find(|its| its["harness"] == "pi").unwrap();
        assert_eq!(
            (&pi["name"], &pi["site_name"]),
            (&json!("Pi"), &Value::Null)
        );
        let keys = ways_to_pay(&state)["keys"].take();
        let keys = keys.as_array().unwrap().iter();
        let whose: Vec<_> = keys.map(|key| key["name"].clone()).collect();
        assert_eq!(whose, ["Anthropic", "OpenAI", "Gemini"]);
    }
}
