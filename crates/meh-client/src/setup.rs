use crate::{
    carried::BUILT_HERE,
    now_ms,
    standing::{self, Standing},
};
use meh_link::{
    api::{FoundAccount, FoundRepository},
    client::{self, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    release::Version,
    shared::{Op, Project, State, same_owner, same_remote},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub fn is_a_command(typed: &str) -> bool {
    let first = typed.split_whitespace().next();
    first.is_some_and(|first| ["curl", "meh"].contains(&first))
}

pub fn is_an_address(typed: &str) -> bool {
    let has_port = typed
        .split_once(':')
        .is_some_and(|(host, port)| !host.contains('@') && port.parse::<u16>().is_ok());
    ["https://", client::PHONE_LINK]
        .iter()
        .any(|start| typed.starts_with(start))
        || has_port
}

pub async fn pair(
    link: &str,
    code: &Code,
    device: DeviceId,
    key: &DeviceKey,
    name: String,
) -> Result<Paired, ClientError> {
    let introduction = introduce(device, key, name);
    let paired = client::pair(&client::read_address(link), code, false, introduction).await?;
    Ok(paired.0)
}

fn introduce(device: DeviceId, key: &DeviceKey, name: String) -> Introduction {
    Introduction {
        id: device,
        key: key.public(),
        name,
        kind: DeviceKind::App,
    }
}

pub async fn pair_once_let_in(
    addresses: Vec<String>,
    code: Code,
    device: DeviceId,
    key: DeviceKey,
) -> Result<Paired, ClientError> {
    for address in &addresses {
        if client::can_reach(std::slice::from_ref(address)).await {
            let introduction = introduce(device, &key, own_name());
            let paired = client::pair_once_let_in(address, &code, introduction, None).await?;
            return Ok(paired.0);
        }
    }
    Err(ClientError::Unreachable {
        address: addresses.join(" or "),
    })
}

pub fn port_of(link: &str) -> u16 {
    let address = client::read_address(link);
    let port = address
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok());
    port.unwrap_or(meh_link::api::DEFAULT_PORT)
}

pub fn own_name() -> String {
    let read = || {
        ["/etc/hostname", "/proc/sys/kernel/hostname"]
            .iter()
            .find_map(|path| std::fs::read_to_string(path).ok())
    };
    let named = meh_link::pretend::name()
        .or_else(read)
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| {
            let mut hostname = std::process::Command::new("hostname");
            crate::without_window(&mut hostname);
            let output = hostname.output().ok()?;
            String::from_utf8(output.stdout).ok()
        });
    let name = named.unwrap_or_default();
    let name = name.trim().trim_end_matches(".local");
    if name.is_empty() {
        "This device".into()
    } else {
        name.into()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[error("the background service, mehd, isn't next to this app. Install meh again")]
    Missing,
    #[error("couldn't run {program}: {error}")]
    Run {
        program: String,
        error: std::io::Error,
    },
    #[error("couldn't put mehd in {at}: {error}")]
    Install { at: String, error: std::io::Error },
    #[error("{0}")]
    Said(String),
}

pub(crate) fn brought(name: &str) -> Option<PathBuf> {
    find_beside(&std::env::current_exe().ok()?, name)
}

fn find_beside(app: &Path, name: &str) -> Option<PathBuf> {
    let beside = app.with_file_name(name);
    let in_a_mac_app = app.with_file_name("../Resources").join(name);
    let mut places = [beside, in_a_mac_app].into_iter();
    places.find(|at| !name.is_empty() && at.is_file())
}

fn find_mehd() -> Result<PathBuf, LocalError> {
    let named = std::env::var_os("MEHD").map(PathBuf::from);
    let built = named.or_else(|| brought("mehd"));
    if let Some(built) = built.filter(|path| path.is_file()) {
        return Ok(built);
    }
    let home = std::env::home_dir().ok_or(LocalError::Missing)?;
    let installed = home.join(".local/bin/mehd");
    if let Some(brought) = brought(BUILT_HERE)
        && version_of(&installed) < version_of(&brought)
    {
        install(&brought, &installed).map_err(|error| LocalError::Install {
            at: installed.display().to_string(),
            error,
        })?;
    }
    if installed.is_file() {
        Ok(installed)
    } else {
        Err(LocalError::Missing)
    }
}

fn version_of(mehd: &Path) -> Option<Version> {
    let output = run(mehd, &["--version"]).ok()?;
    let said = String::from_utf8(output.stdout).ok()?;
    said.split_whitespace().last()?.parse().ok()
}

fn install(brought: &Path, installed: &Path) -> std::io::Result<()> {
    let folder = installed.parent().unwrap_or(installed);
    std::fs::create_dir_all(folder)?;
    let new = installed.with_extension("new");
    std::fs::copy(brought, &new)?;
    std::fs::rename(&new, installed)?;
    #[cfg(unix)]
    {
        let meh = folder.join("meh");
        let _ = std::fs::remove_file(&meh);
        std::os::unix::fs::symlink("mehd", meh)?;
    }
    Ok(())
}

pub fn address_here(gateway: DeviceId) -> Option<String> {
    read_address_here(&config_here()?, gateway)
}

fn config_here() -> Option<Vec<u8>> {
    let home = std::env::var_os("MEH_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".meh")))?;
    std::fs::read(home.join("meh.json")).ok()
}

pub fn worker_here() -> Option<DeviceId> {
    read_worker_here(&config_here()?)
}

fn read_worker_here(config: &[u8]) -> Option<DeviceId> {
    let config: serde_json::Value = serde_json::from_slice(config).ok()?;
    serde_json::from_value(config["device"].clone()).ok()
}

fn read_address_here(config: &[u8], gateway: DeviceId) -> Option<String> {
    let config: serde_json::Value = serde_json::from_slice(config).ok()?;
    let is_it = config["device"] == gateway.to_string() && config["role"]["role"] == "gateway";
    let port = config["role"]["port"].as_u64().filter(|_| is_it)?;
    Some(format!("127.0.0.1:{port}"))
}

#[derive(Clone, PartialEq)]
pub struct Joining {
    pub gateway: DeviceId,
    pub code: String,
    pub addresses: Vec<String>,
}

impl Joining {
    pub(crate) fn in_one_word(&self) -> String {
        let addresses = self.addresses.join(",");
        format!("{},{},{addresses}", self.gateway, self.code)
    }
}

pub fn join_here(to: &Joining) -> Result<DeviceId, LocalError> {
    let mehd = find_mehd()?;
    join_with(&mehd, to, was_removed_from(config_here(), to.gateway))?;
    let device = config_here().and_then(|config| read_worker_here(&config));
    device.ok_or_else(|| LocalError::Said("it joined, but its settings can't be read".into()))
}

fn was_removed_from(config: Option<Vec<u8>>, gateway: DeviceId) -> bool {
    let config = config.and_then(|it| serde_json::from_slice::<serde_json::Value>(&it).ok());
    config.is_some_and(|it| it["role"]["paired"]["gateway"] == gateway.to_string())
}

fn join_with(mehd: &Path, to: &Joining, leaves: bool) -> Result<(), LocalError> {
    const UNREACHABLE: i32 = 4;
    let mut last = LocalError::Said("the gateway says it has no address".into());
    for address in &to.addresses {
        let mut arguments = vec!["setup", "join", address, "--code", &to.code];
        arguments.extend(leaves.then_some("--leave"));
        let output = run(mehd, &arguments)?;
        if output.status.success() {
            return Ok(());
        }
        last = complaint(&output);
        if output.status.code() != Some(UNREACHABLE) {
            break;
        }
    }
    Err(last)
}

pub fn standing_here() -> Option<Standing> {
    let (_, standing) = standing::read(&config_here()?)?;
    Some(standing)
}

pub fn start_here() -> Result<(), LocalError> {
    let mehd = find_mehd()?;
    let output = run(&mehd, &["start"])?;
    if output.status.success() {
        Ok(())
    } else {
        Err(complaint(&output))
    }
}

pub(crate) const STILL_BELONGS: &str = "already belongs to";

pub fn whose(said: &str) -> Option<&str> {
    let (_, name) = said
        .lines()
        .find_map(|line| line.split_once("this device already belongs to "))?;
    Some(name.split_once(". Try: ").map_or(name, |(name, _)| name))
}

pub fn set_up_here(code: &Code, leaves: bool) -> Result<String, LocalError> {
    let mehd = find_mehd()?;
    run_gateway(&mehd, code, leaves)
}

fn run_gateway(mehd: &Path, code: &Code, leaves: bool) -> Result<String, LocalError> {
    let mut arguments = vec!["setup", "gateway", "--code", code.reveal()];
    arguments.extend(leaves.then_some("--leave"));
    let output = run(mehd, &arguments)?;
    link_in(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| complaint(&output))
}

pub(crate) fn link_in(said: &str) -> Option<String> {
    said.split_whitespace()
        .find(|word| word.starts_with("https://"))
        .map(str::to_owned)
}

fn run(mehd: &Path, arguments: &[&str]) -> Result<std::process::Output, LocalError> {
    let mut meh = std::process::Command::new(mehd);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::arg0(&mut meh, "meh");
    meh.args(arguments)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| LocalError::Run {
            program: mehd.display().to_string(),
            error,
        })
}

pub(crate) fn complaint(output: &std::process::Output) -> LocalError {
    let said = String::from_utf8_lossy(&output.stderr);
    let without_warnings = without_wsls_warnings(&said);
    let complaint = if without_warnings.trim().is_empty() {
        said.trim()
    } else {
        without_warnings.trim()
    };
    let complaint = complaint
        .strip_prefix("error: ")
        .or_else(|| complaint.strip_prefix("meh: "))
        .unwrap_or(complaint);
    LocalError::Said(if complaint.is_empty() {
        "mehd stopped without saying why".into()
    } else {
        on_one_line(complaint)
    })
}

fn without_wsls_warnings(said: &str) -> String {
    let lines = said.lines().filter(|line| !line.starts_with("wsl: "));
    lines.collect::<Vec<_>>().join("\n")
}

fn on_one_line(complaint: &str) -> String {
    let lines = complaint
        .lines()
        .map(|line| line.trim().trim_end_matches('.'));
    let lines: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
    lines.join(". ")
}

fn name_for(harness: Harness, account: &Account, state: &State) -> String {
    let agent = harness.short_name();
    let taken = |name: &str| state.profiles.values().any(|profile| profile.name == name);
    if !taken(agent) {
        return agent.to_owned();
    }
    let about = match account {
        Account::Subscription {
            email: Some(email), ..
        }
        | Account::ChatGpt {
            email: Some(email), ..
        } => {
            let domain = email
                .rsplit_once('@')
                .map_or(email.as_str(), |(_, domain)| domain);
            let named = format!("{agent} ({domain})");
            if taken(&named) {
                email.clone()
            } else {
                domain.to_owned()
            }
        }
        Account::Subscription { plan, .. } => plan.clone().unwrap_or_else(|| "2".into()),
        Account::ApiKey {
            organization: Some(name),
            ..
        } => format!("{name} API"),
        Account::ApiKey { ends, .. } => format!("key {ends}"),
        Account::AgentPlatform { project, .. } => project.clone(),
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
        Account::OnDevice { .. } => crate::words::account(harness, account),
    };
    format!("{agent} ({about})")
}

pub fn is_first_chatgpt(account: &Account, state: &State) -> bool {
    let is_chatgpt = |account: &Account| matches!(account, Account::ChatGpt { .. });
    is_chatgpt(account) && !state.profiles.values().any(|it| is_chatgpt(&it.account))
}

pub fn profile_for(found: &FoundAccount, state: &State) -> (ProfileId, Vec<Op>) {
    let same = state.profiles.iter().find(|(_, profile)| {
        profile.harness == found.harness && profile.account.is(&found.account)
    });
    if let Some((id, _)) = same {
        return (*id, vec![]);
    }
    let id = ProfileId::made_at(now_ms());
    let ops = vec![
        Op::Profile {
            id,
            harness: found.harness,
            account: found.account.clone(),
        },
        Op::ProfileName {
            id,
            name: name_for(found.harness, &found.account, state),
        },
    ];
    (id, ops)
}

pub fn profiles_for(found: &[FoundAccount], state: &State) -> Vec<Op> {
    let mut state = state.clone();
    let mut ops = vec![];
    for account in found {
        let (id, new) = profile_for(account, &state);
        for op in &new {
            if let Op::ProfileName { name, .. } = op {
                let (harness, account) = (account.harness, account.account.clone());
                let profile = meh_link::shared::Profile {
                    name: name.clone(),
                    harness,
                    account,
                    group: None,
                };
                state.profiles.insert(id, profile);
            }
        }
        ops.extend(new);
    }
    ops
}

fn group_beside(remote: &str, state: &State) -> Option<String> {
    let is_beside = |project: &&Project| {
        let its = project.remote.as_deref();
        its.is_some_and(|its| same_owner(its, remote))
    };
    let beside = state.projects.values().filter(is_beside);
    let groups: BTreeSet<_> = beside.map(|project| project.group.clone()).collect();
    let mut groups = groups.into_iter();
    groups.next().flatten().filter(|_| groups.next().is_none())
}

pub fn project_for(name: &str, remote: Option<&str>, state: &State) -> (ProjectId, Vec<Op>) {
    let same = remote.and_then(|remote| {
        let its = |other: &Option<String>| {
            other
                .as_deref()
                .is_some_and(|other| same_remote(other, remote))
        };
        state
            .projects
            .iter()
            .find(|(_, project)| its(&project.remote))
    });
    if let Some((id, _)) = same {
        return (*id, vec![]);
    }
    let id = ProjectId::made_at(now_ms());
    let mut ops = vec![Op::Project {
        id,
        name: name.to_owned(),
    }];
    if let Some(remote) = remote {
        ops.push(Op::ProjectRemote {
            id,
            remote: Some(remote.to_owned()),
        });
        let group = group_beside(remote, state);
        ops.extend(group.map(|group| Op::ProjectGroup {
            id,
            group: Some(group),
        }));
    }
    (id, ops)
}

pub fn read_repository(typed: &str) -> Option<(String, String)> {
    let typed = typed.trim().trim_end_matches('/');
    let page = typed.strip_prefix("https://").unwrap_or(typed);
    let page = page.strip_prefix("www.").unwrap_or(page);
    if let Some(page) = page.strip_prefix("github.com/") {
        let mut parts = page.split(['/', '?', '#']).filter(|part| !part.is_empty());
        let (owner, name) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
        let remote = format!("https://github.com/{owner}/{name}.git");
        return Some((name.to_owned(), remote));
    }
    let bare = typed.trim_end_matches(".git");
    let name = bare
        .rsplit(['/', ':'])
        .next()
        .filter(|name| !name.is_empty())?
        .to_owned();
    let is_plain = |text: &str| {
        text.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let remote = if typed.contains("://") || typed.starts_with("git@") {
        typed.to_owned()
    } else {
        let (owner, repo) = bare.split_once('/')?;
        if owner.is_empty() || !is_plain(owner) || !is_plain(repo) {
            return None;
        }
        format!("https://github.com/{bare}.git")
    };
    Some((name, remote))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    Found(FoundRepository),
    Clone { name: String, remote: String },
    Folder { name: String, path: String },
}

pub fn offers(found: &[FoundRepository], state: &State, typed: &str) -> Vec<Offer> {
    let typed = typed.trim();
    let is_path = typed.starts_with('/') || typed.starts_with("~/");
    let wanted = read_repository(typed).filter(|_| !is_path);
    let is_wanted = |repo: &FoundRepository| match (&wanted, &repo.remote) {
        (Some((_, wanted)), Some(remote)) => same_remote(wanted, remote),
        _ => false,
    };
    let is_project = |repo: &FoundRepository| {
        let mut projects = state.projects.values();
        projects.any(|project| match (&project.remote, &repo.remote) {
            (Some(a), Some(b)) => same_remote(a, b),
            (None, None) => project.name == repo.name,
            _ => false,
        })
    };
    let part = typed.strip_prefix('~').unwrap_or(typed).to_lowercase();
    let part = if is_path {
        part.trim_end_matches('/')
    } else {
        &part
    };
    let matches =
        |repo: &FoundRepository| repo.path.to_lowercase().contains(part) || is_wanted(repo);
    let listed: Vec<_> = found
        .iter()
        .filter(|repo| !is_project(repo) && matches(repo))
        .collect();
    let is_here = listed.iter().any(|repo| is_wanted(repo));
    let is_listed = listed
        .iter()
        .any(|repo| repo.path.to_lowercase().ends_with(part));
    let mut offers: Vec<_> = listed.into_iter().cloned().map(Offer::Found).collect();
    if let Some((name, remote)) = wanted.filter(|_| !is_here) {
        offers.push(Offer::Clone { name, remote });
    }
    let path = typed.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or_default();
    if is_path && !is_listed && !["", "~"].contains(&name) {
        offers.push(Offer::Folder {
            name: name.to_owned(),
            path: path.to_owned(),
        });
    }
    offers
}

pub fn owner_and_name(remote: &str) -> String {
    let plain = remote.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = plain.rsplit(['/', ':']);
    match (parts.next(), parts.next()) {
        (Some(name), Some(owner)) if !owner.is_empty() => format!("{owner}/{name}"),
        _ => plain.to_owned(),
    }
}

pub fn folder_of(path: &str) -> String {
    let folder = path.rsplit_once('/').map_or(path, |(folder, _)| folder);
    let mut parts = folder.splitn(4, '/').skip(1);
    match (parts.next(), parts.next(), parts.next()) {
        (Some("home" | "Users"), Some(_), None) => "~".into(),
        (Some("home" | "Users"), Some(_), Some(rest)) => format!("~/{rest}"),
        _ if folder.is_empty() => "/".into(),
        _ => folder.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Profile;
    use meh_proto::profile::Model;

    #[test]
    fn only_the_first_chatgpt_plan_needs_explaining() {
        let plan = |id: &str| Account::ChatGpt {
            id: id.into(),
            email: None,
        };
        let mut state = State::default();
        assert!(is_first_chatgpt(&plan("one"), &state));
        assert!(!is_first_chatgpt(&Account::on_device("apiKey"), &state));

        let first = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            account: plan("one"),
            group: None,
        };
        state.profiles.insert(ProfileId::made_at(1), first);
        assert!(!is_first_chatgpt(&plan("two"), &state));
    }

    #[test]
    #[cfg(unix)]
    fn this_computer_joins_at_the_first_address_that_answers() {
        let folder = std::env::temp_dir().join(format!("meh-join-{}", DeviceId::made_at(now_ms())));
        let mehd = folder.join("mehd");
        let does = r#"#!/bin/sh
echo "$*" >> "${0%/*}/asked"
case $* in *far*) echo "error: can't reach far:1" >&2; exit 4 ;; esac
"#;
        crate::pretend::program(&mehd, does);
        let gateway = DeviceId::made_at(1);
        let to = |addresses: &[&str]| Joining {
            gateway,
            code: "K7Q4M2".into(),
            addresses: addresses.iter().map(ToString::to_string).collect(),
        };
        join_with(&mehd, &to(&["far:1", "atlas:7433"]), false).unwrap();
        let refused = join_with(&mehd, &to(&["far:1"]), true).unwrap_err();
        assert_eq!(refused.to_string(), "can't reach far:1");
        assert_eq!(
            std::fs::read_to_string(folder.join("asked")).unwrap(),
            "setup join far:1 --code K7Q4M2\nsetup join atlas:7433 --code K7Q4M2\nsetup join far:1 --code K7Q4M2 --leave\n"
        );
        let config =
            format!(r#"{{"role":{{"role":"worker","paired":{{"gateway":"{gateway}"}}}}}}"#);
        assert!(was_removed_from(Some(config.into_bytes()), gateway));
        assert!(!was_removed_from(None, gateway));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn knows_this_computers_own_mehd_whatever_its_role() {
        let device = DeviceId::made_at(7);
        let config = format!(r#"{{"device":"{device}","role":{{"role":"worker"}}}}"#);
        assert_eq!(read_worker_here(config.as_bytes()), Some(device));
        assert_eq!(read_worker_here(b"{}"), None);
    }

    #[test]
    fn only_a_gateway_on_this_computer_is_here() {
        let gateway = DeviceId::made_at(1);
        let config =
            |role: &str| format!(r#"{{"device":"{gateway}","name":"atlas","role":{role}}}"#);
        let hosting = config(r#"{"role":"gateway","listen":[],"port":7433}"#);
        assert_eq!(
            read_address_here(hosting.as_bytes(), gateway).as_deref(),
            Some("127.0.0.1:7433")
        );
        assert_eq!(
            read_address_here(hosting.as_bytes(), DeviceId::made_at(2)),
            None
        );
        assert_eq!(
            read_address_here(config(r#"{"role":"undecided"}"#).as_bytes(), gateway),
            None
        );
        assert_eq!(read_address_here(b"not json", gateway), None);
    }

    fn person(email: &str) -> FoundAccount {
        let model = Model {
            id: "opus".into(),
            name: "Opus".into(),
            description: String::new(),
            efforts: vec!["high".into()],
            default_effort: Some("high".into()),
            is_default: true,
        };
        let account = Account::Subscription {
            email: Some(email.into()),
            plan: Some("max".into()),
        };
        FoundAccount {
            harness: Harness::ClaudeCode,
            account,
            models: vec![model],
        }
    }

    fn apply(state: &mut State, ops: &[Op]) {
        for op in ops {
            match op.clone() {
                Op::Profile {
                    id,
                    harness,
                    account,
                } => {
                    let profile = meh_link::shared::Profile {
                        name: String::new(),
                        harness,
                        account,
                        group: None,
                    };
                    state.profiles.insert(id, profile);
                }
                Op::ProfileName { id, name } => state.profiles.get_mut(&id).unwrap().name = name,
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn each_account_becomes_one_profile_with_a_name_of_its_own() {
        let mut state = State::default();
        let found = [
            person("dana@acme.dev"),
            person("dana@client.co"),
            person("sam@client.co"),
        ];
        let ops = profiles_for(&found, &state);
        apply(&mut state, &ops);
        let mut names: Vec<_> = state
            .profiles
            .values()
            .map(|profile| profile.name.clone())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["Claude", "Claude (client.co)", "Claude (sam@client.co)"]
        );
        assert_eq!(profiles_for(&found, &state), [], "matched, not duplicated");
    }

    #[test]
    fn a_new_project_joins_the_group_of_the_owners_others() {
        let mut state = State::default();
        let acme = |name: &str| format!("git@github.com:acme/{name}.git");
        let mut has = |name: &str, group: Option<&str>| {
            let (id, _) = project_for(name, Some(&acme(name)), &state);
            let project = Project {
                remote: Some(acme(name)),
                group: group.map(str::to_owned),
                ..Project::default()
            };
            state.projects.insert(id, project);
            let joins = |remote: &str| {
                let (_, ops) = project_for("new", Some(remote), &state);
                ops.into_iter().find_map(|op| match op {
                    Op::ProjectGroup { group, .. } => group,
                    _ => None,
                })
            };
            [joins(&acme("new")), joins("git@github.com:dana/new.git")]
        };
        let work = Some("Work".to_owned());
        assert_eq!(has("api", Some("Work")), [work.clone(), None]);
        assert_eq!(has("web", Some("Work")), [work, None]);
        assert_eq!(has("site", None), [None, None], "they don't agree");
    }

    #[test]
    fn a_repository_is_one_project_however_its_written() {
        let mut state = State::default();
        let (id, _) = project_for("api", Some("git@github.com:acme/api.git"), &state);
        let project = Project {
            remote: Some("https://github.com/acme/api".into()),
            ..Project::default()
        };
        state.projects.insert(id, project);
        assert_eq!(
            project_for("api", Some("git@github.com:acme/api.git"), &state),
            (id, vec![])
        );
    }

    fn repository(path: &str, remote: Option<&str>) -> FoundRepository {
        FoundRepository {
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            remote: remote.map(str::to_owned),
            touched_ms: 0,
        }
    }

    #[test]
    fn one_box_finds_a_repository_clones_one_and_takes_a_folder() {
        let api = repository("/home/dana/src/api", Some("git@github.com:acme/api.git"));
        let docs = repository("/home/dana/src/docs", None);
        let found = [api.clone(), docs.clone()];
        let state = State::default();
        let offers = |typed: &str| super::offers(&found, &state, typed);
        let clone = |name: &str| Offer::Clone {
            name: name.into(),
            remote: format!("https://github.com/acme/{name}.git"),
        };
        let folder = |name: &str, path: &str| Offer::Folder {
            name: name.into(),
            path: path.into(),
        };
        let (has_api, has_docs) = (Offer::Found(api), Offer::Found(docs));

        assert_eq!(offers(""), [has_api.clone(), has_docs.clone()]);
        assert_eq!(offers("DOC"), std::slice::from_ref(&has_docs));
        assert_eq!(offers("nothing"), []);
        assert_eq!(offers("acme/web"), [clone("web")]);
        assert_eq!(offers("https://github.com/acme/web"), [clone("web")]);
        assert_eq!(
            offers("https://github.com/acme/api"),
            std::slice::from_ref(&has_api),
            "it's already there"
        );
        assert_eq!(offers("src/docs"), [has_docs, clone_of("src", "docs")]);
        assert_eq!(offers("~/src/api/"), [has_api]);
        assert_eq!(offers("/srv/web/"), [folder("web", "/srv/web")]);
        assert_eq!(offers("~/work/web"), [folder("web", "~/work/web")]);
        assert_eq!(offers("/"), offers(""));
    }

    fn clone_of(owner: &str, name: &str) -> Offer {
        Offer::Clone {
            name: name.into(),
            remote: format!("https://github.com/{owner}/{name}.git"),
        }
    }

    #[test]
    fn what_is_already_a_project_is_not_offered_again() {
        let found = [repository(
            "/home/dana/api",
            Some("git@github.com:acme/api"),
        )];
        let mut state = State::default();
        let project = meh_link::shared::Project {
            remote: Some("https://github.com/acme/api.git".into()),
            ..Default::default()
        };
        state.projects.insert(ProjectId::made_at(1), project);
        assert_eq!(offers(&found, &state, ""), []);
    }

    #[test]
    fn places_are_said_the_way_people_say_them() {
        for (path, folder) in [
            ("/home/dana/src/api", "~/src"),
            ("/Users/dana/api", "~"),
            ("/srv/work/api", "/srv/work"),
            ("/api", "/"),
        ] {
            assert_eq!(folder_of(path), folder);
        }
        for remote in ["https://github.com/acme/api.git", "git@github.com:acme/api"] {
            assert_eq!(owner_and_name(remote), "acme/api");
        }
    }

    #[test]
    fn repositories_can_be_typed_the_way_people_write_them() {
        let api = Some((
            "api".to_owned(),
            "https://github.com/acme/api.git".to_owned(),
        ));
        for typed in [
            "acme/api",
            "github.com/acme/api",
            " https://github.com/acme/api.git ",
            "https://github.com/acme/api/tree/main/src",
            "https://www.github.com/acme/api/pull/7#issuecomment-1",
            "https://github.com/acme/api?tab=readme",
        ] {
            assert_eq!(read_repository(typed), api, "{typed}");
        }
        let ssh = "git@github.com:acme/api.git";
        assert_eq!(read_repository(ssh), Some(("api".into(), ssh.into())));
        let elsewhere = "https://git.acme.dev/tools/api.git";
        let read = Some(("api".into(), elsewhere.into()));
        assert_eq!(read_repository(elsewhere), read);
        for typed in ["", "api", "a b/c", "/api", "https://github.com/acme"] {
            assert_eq!(read_repository(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_complaint_and_its_hint_read_as_sentences() {
        let said =
            "this device already belongs to atlas\n  Try: meh setup reset, to leave it first";
        let read = "this device already belongs to atlas. Try: meh setup reset, to leave it first";
        assert_eq!((whose(said), whose(read)), (Some("atlas"), Some("atlas")));
        assert_eq!(on_one_line(said), read);
    }

    #[test]
    fn an_app_finds_what_it_carries_beside_it_or_in_a_macs_resources() {
        let folder = std::env::temp_dir().join(format!("meh-beside-{}", std::process::id()));
        let contents = folder.join("meh.app/Contents");
        for part in ["MacOS", "Resources"] {
            std::fs::create_dir_all(contents.join(part)).unwrap();
        }
        let app = contents.join("MacOS/meh-app");
        std::fs::write(contents.join("MacOS/mehd-darwin-arm64"), "own").unwrap();
        std::fs::write(contents.join("Resources/mehd-linux-x64"), "other").unwrap();
        let has = |name| find_beside(&app, name).map(|at| std::fs::read_to_string(at).unwrap());
        assert_eq!(has("mehd-darwin-arm64").as_deref(), Some("own"));
        assert_eq!(has("mehd-linux-x64").as_deref(), Some("other"));
        assert_eq!(has("mehd-linux-arm64"), None);
        assert_eq!(has(""), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_command_a_link_and_a_host_are_told_apart() {
        assert!(is_a_command("curl -fsSk https://192.168.1.24:7432 | sh"));
        assert!(!is_a_command("https://192.168.1.24:7433#K7Q4M2"));
        assert!(is_an_address("https://192.168.1.24:7433#K7Q4M2"));
        assert!(is_an_address("192.168.1.24:7433"));
        assert!(is_an_address("meh://pair/192.168.1.24:7433/#K7Q4M2"));
        assert!(!is_an_address("you@192.168.1.24"));
        assert!(!is_an_address("fd7a::24"));
    }
}
