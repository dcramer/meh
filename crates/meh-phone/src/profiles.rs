use meh_client::{
    agents::{self, Act, Behind},
    compose, devices,
    harness::{By, about, agent_icon},
    paying::KeyFrom,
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

const CALLBACK_PATH: &str = "/auth/callback";
const CALLBACK_DONE: &str = "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'>\
<title>meh</title><body style='font:16px system-ui;max-width:30em;margin:20vh auto;padding:0 1em'>\
<p>That's all meh needed. Go back to it, and close this tab.";

pub fn list(index: &Index) -> Vec<Value> {
    let mut profiles: Vec<_> = index.state.profiles_on().collect();
    profiles.sort_by_key(|(_, profile)| profile.name.to_lowercase());
    profiles
        .into_iter()
        .map(|(id, profile)| profile_view(index, *id, profile))
        .collect()
}

pub fn groups(index: &Index) -> Vec<String> {
    place::groups(&index.state).into_iter().collect()
}

pub fn agent_choices(state: &State) -> Vec<Value> {
    state
        .agents_on()
        .map(|harness| {
            let info = about(harness);
            let ways: Vec<Value> = info
                .ways
                .iter()
                .map(|way| {
                    json!({
                        "by": by_name(way.by),
                        "name": way.name,
                        "detail": way.detail,
                    })
                })
                .collect();
            json!({
                "harness": harness.slug(),
                "name": harness.name(),
                "short_name": harness.short_name(),
                "icon": agent_icon(harness),
                "key_title": KeyFrom::Maker(harness).title(),
                "key_placeholder": info.key.starts,
                "site_name": info.site.name,
                "ways": ways,
            })
        })
        .collect()
}

pub fn found_accounts(accounts: Vec<SignedInAccount>, device_name: &str) -> Vec<Value> {
    accounts
        .into_iter()
        .filter(|its| its.profiles.is_empty())
        .map(|its| {
            json!({
                "harness": its.harness.slug(),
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
    let method = By::of(&profile.account);
    let devices = devices_for(index, id, profile, method.is_some());
    let sign_in_on = signs_in_on(index, &devices, &profile.account);
    let needs = match sign_in_on {
        Some(device) if !profile.account.is_shared() => format!("Needs sign-in on {}", device.name),
        _ => "Needs sign-in".to_owned(),
    };
    let needs_sign_in = index.profile(id, now).needs_sign_in;
    let limits_about = if profile.account.pays_per_use() {
        None
    } else if let Some(elsewhere) = meh_client::harness::limits_seen_elsewhere(&profile.account) {
        Some(format!("{} doesn't tell meh what's left.", elsewhere.on))
    } else {
        Some("Shown after its first reply.".to_owned())
    };
    let agent_update = agent_update_view(index, profile.harness, now);
    let has_update = agents::mark(index, profile.harness, now).is_some();
    json!({
        "id": id,
        "name": profile.name,
        "agent": profile.harness.short_name(),
        "harness": profile.harness.slug(),
        "icon": agent_icon(profile.harness),
        "account": words::pays_with(&index.state, profile),
        "group": profile.group,
        "needs": needs_sign_in.then_some(needs),
        "sign_in_on": sign_in_on.map(|device| device.id),
        "is_shared": profile.account.is_shared(),
        "can_sign_in_again": matches!(profile.account, Account::ChatGpt { .. }),
        "sign_in_method": method.map(by_name),
        "devices": devices,
        "remove_summary": remove_summary(index, id, profile),
        "limits_about": limits_about,
        "agent_update": agent_update,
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
    let harness = profile.harness;
    let is_last = !index
        .state
        .profiles
        .iter()
        .any(|(other, its)| *other != id && its.harness == harness);
    let agent = if is_last && compose::is_anywhere(index, harness) {
        format!(
            " It's your last profile for {}, so meh removes its copy of that too.",
            harness.name()
        )
    } else {
        String::new()
    };
    format!("Threads that use it can't go any further.{agent} {kept}")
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
}
