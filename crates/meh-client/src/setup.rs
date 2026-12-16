use crate::now_ms;
use meh_link::{
    api::{FoundAccount, FoundRepository},
    client::{self, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    shared::{Op, State, same_remote},
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::path::{Path, PathBuf};

const INSTALL: &str = "curl -fsSL https://meh.tools/install | sh -s --";

pub fn gateway_command(code: &Code) -> String {
    format!("{INSTALL} --gateway --code {}", code.reveal())
}

pub fn is_a_command(typed: &str) -> bool {
    let first = typed.split_whitespace().next();
    first.is_some_and(|first| ["curl", "meh"].contains(&first))
}

pub fn join_command(address: &str, code: &str) -> String {
    let address = address.strip_suffix(":7433").unwrap_or(address);
    format!("{INSTALL} --join {address} --code {code}")
}

pub async fn pair(
    link: &str,
    code: &Code,
    device: DeviceId,
    key: &DeviceKey,
    name: String,
) -> Result<Paired, ClientError> {
    let introduction = Introduction {
        id: device,
        key: key.public(),
        name,
        kind: DeviceKind::App,
    };
    let paired = client::pair(&client::read_address(link), code, false, introduction).await?;
    Ok(paired.0)
}

pub fn port_of(link: &str) -> u16 {
    let address = client::read_address(link);
    let port = address
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok());
    port.unwrap_or(meh_link::api::DEFAULT_PORT)
}

pub fn own_name() -> String {
    let named = ["/etc/hostname", "/proc/sys/kernel/hostname"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok());
    let named = named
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
    let beside = std::env::current_exe().ok()?.with_file_name(name);
    (!name.is_empty() && beside.is_file()).then_some(beside)
}

fn find_mehd() -> Result<PathBuf, LocalError> {
    let named = std::env::var_os("MEHD").map(PathBuf::from);
    let built = named.or_else(|| brought("mehd"));
    if let Some(built) = built.filter(|path| path.is_file()) {
        return Ok(built);
    }
    let home = std::env::home_dir().ok_or(LocalError::Missing)?;
    let installed = home.join(".local/bin/mehd");
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let chip = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    if let Some(brought) = brought(&format!("mehd-{system}-{chip}"))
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

fn version_of(mehd: &Path) -> Option<Vec<u32>> {
    let output = run(mehd, &["--version"]).ok()?;
    let said = String::from_utf8(output.stdout).ok()?;
    let version = said.trim().rsplit(' ').next()?.split('.');
    version.map(|part| part.parse().ok()).collect()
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

pub fn start_here() -> Result<(), LocalError> {
    let mehd = find_mehd()?;
    let output = run(&mehd, &["start"])?;
    if output.status.success() {
        Ok(())
    } else {
        Err(complaint(&output))
    }
}

pub fn set_up_here(code: &Code) -> Result<String, LocalError> {
    let mehd = find_mehd()?;
    run_gateway(&mehd, code)
}

fn run_gateway(mehd: &Path, code: &Code) -> Result<String, LocalError> {
    let output = run(mehd, &["setup", "gateway", "--code", code.reveal()])?;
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
    let complaint = String::from_utf8_lossy(&output.stderr);
    let complaint = complaint.trim();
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

fn on_one_line(complaint: &str) -> String {
    let lines = complaint
        .lines()
        .map(|line| line.trim().trim_end_matches('.'));
    let lines: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
    lines.join(". ")
}

pub fn name_for(harness: Harness, account: &Account, state: &State) -> String {
    let agent = crate::words::agent(harness);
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
    };
    format!("{agent} ({about})")
}

pub fn profile_for(found: &FoundAccount, state: &State) -> (ProfileId, Vec<Op>) {
    let same = state.profiles.iter().find(|(_, profile)| {
        profile.harness == found.harness && profile.account.is(&found.account)
    });
    if let Some((id, _)) = same {
        return (*id, vec![]);
    }
    let id = ProfileId::made_at(now_ms());
    let mut ops = vec![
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
    if let Some(model) = found.models.iter().find(|model| model.is_default) {
        let choice = ModelChoice {
            model: model.id.clone(),
            effort: model.default_effort.clone(),
        };
        ops.push(Op::ProfileChoice {
            id,
            choice: Some(choice),
        });
    }
    (id, ops)
}

pub fn profiles_for(found: &[FoundAccount], state: &State) -> Vec<Op> {
    profiles_and_state_for(found, state).0
}

pub fn first_profiles_for(found: &[FoundAccount], state: &State) -> Vec<Op> {
    let (mut ops, state) = profiles_and_state_for(found, state);
    for (id, project) in &state.projects {
        let has = |harness| {
            let its = |profile| state.profiles.get(profile).map(|its| its.harness);
            project.allowed.iter().any(|id| its(id) == Some(harness))
        };
        let mut firsts = one_per_agent(&state);
        firsts.retain(|(harness, _)| !has(*harness));
        ops.extend(allow(*id, &firsts, project.profile.is_none()));
    }
    ops
}

fn profiles_and_state_for(found: &[FoundAccount], state: &State) -> (Vec<Op>, State) {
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
                    choice: None,
                    runs_on: None,
                };
                state.profiles.insert(id, profile);
            }
        }
        ops.extend(new);
    }
    (ops, state)
}

fn one_per_agent(state: &State) -> Vec<(Harness, ProfileId)> {
    let mut firsts: Vec<(Harness, ProfileId)> = vec![];
    for (&profile, shared) in &state.profiles {
        if !firsts.iter().any(|(harness, _)| *harness == shared.harness) {
            firsts.push((shared.harness, profile));
        }
    }
    firsts
}

fn allow(id: ProjectId, firsts: &[(Harness, ProfileId)], needs_usual: bool) -> Vec<Op> {
    let usual = firsts.first().filter(|_| needs_usual);
    let usual = usual.map(|(_, usual)| Op::ProjectProfile {
        id,
        profile: Some(*usual),
    });
    let allowed = firsts.iter().map(|(_, profile)| Op::ProjectAllows {
        id,
        profile: *profile,
        allowed: true,
    });
    usual.into_iter().chain(allowed).collect()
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
    }
    ops.extend(allow(id, &one_per_agent(state), true));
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
    use meh_proto::profile::Model;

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
            needs: None,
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
                        choice: None,
                        runs_on: None,
                    };
                    state.profiles.insert(id, profile);
                }
                Op::ProfileName { id, name } => state.profiles.get_mut(&id).unwrap().name = name,
                Op::ProfileChoice { id, choice } => {
                    state.profiles.get_mut(&id).unwrap().choice = choice
                }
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
        assert!(
            state
                .profiles
                .values()
                .all(|p| p.choice.as_ref().unwrap().model == "opus")
        );
        assert_eq!(profiles_for(&found, &state), [], "matched, not duplicated");
    }

    #[test]
    fn a_new_project_allows_one_profile_per_agent() {
        let mut state = State::default();
        let ops = profiles_for(&[person("dana@acme.dev"), person("dana@client.co")], &state);
        apply(&mut state, &ops);
        let first = *state
            .profiles
            .iter()
            .find(|(_, p)| p.name == "Claude")
            .unwrap()
            .0;
        let (id, ops) = project_for("api", Some("git@github.com:acme/api.git"), &state);
        let allowed: Vec<_> = ops
            .iter()
            .filter(|op| matches!(op, Op::ProjectAllows { .. }))
            .collect();
        assert_eq!(allowed.len(), 1);
        assert!(state.profiles.contains_key(&first));
        let project = meh_link::shared::Project {
            remote: Some("https://github.com/acme/api".into()),
            ..Default::default()
        };
        state.projects.insert(id, project);
        assert_eq!(
            project_for("api", Some("git@github.com:acme/api.git"), &state),
            (id, vec![])
        );
    }

    #[test]
    fn an_account_found_after_the_first_project_is_let_into_it() {
        let state = State::default();
        let (id, ops) = project_for("api", None, &state);
        assert_eq!(ops.len(), 1, "nobody's known to be signed in yet");
        let mut state = state;
        state.projects.insert(id, Default::default());

        let found = [person("dana@acme.dev"), person("dana@client.co")];
        let ops = first_profiles_for(&found, &state);
        let usual: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::ProjectProfile { profile, .. } => *profile,
                _ => None,
            })
            .collect();
        let allowed: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::ProjectAllows { profile, .. } => Some(*profile),
                _ => None,
            })
            .collect();
        assert_eq!((usual.len(), &usual), (1, &allowed));

        let first = profiles_for(&found[..1], &state);
        apply(&mut state, &first);
        let claude = *state.profiles.keys().next().unwrap();
        let project = state.projects.get_mut(&id).unwrap();
        (project.profile, project.allowed) = (Some(claude), [claude].into());
        let codex = FoundAccount {
            harness: Harness::Codex,
            ..person("dana@acme.dev")
        };
        let ops = first_profiles_for(&[codex], &state);
        let lets_in = |op: &&Op| matches!(op, Op::ProjectAllows { .. });
        assert_eq!(ops.iter().filter(lets_in).count(), 1, "one for each agent");
        let sets_usual = |op: &Op| matches!(op, Op::ProjectProfile { .. });
        assert!(!ops.iter().any(sets_usual), "the usual one stays");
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
        assert_eq!(on_one_line(said), read);
    }

    #[test]
    fn commands_match_what_the_installer_reads() {
        let code: Code = "K7Q4M2".parse().unwrap();
        assert_eq!(
            gateway_command(&code),
            "curl -fsSL https://meh.tools/install | sh -s -- --gateway --code K7Q4M2"
        );
        assert!(is_a_command(&gateway_command(&code)));
        assert!(!is_a_command("https://192.168.1.24:7433#K7Q4M2"));
        assert_eq!(
            join_command("192.168.1.24:7433", "K7Q4M2"),
            "curl -fsSL https://meh.tools/install | sh -s -- --join 192.168.1.24 --code K7Q4M2"
        );
    }
}
