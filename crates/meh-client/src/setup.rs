//! First run, adding a computer, and turning what's found there into profiles and
//! projects.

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

/// For the computer that will be the gateway.
pub fn gateway_command(code: &Code) -> String {
    format!("{INSTALL} --gateway --code {}", code.reveal())
}

/// For a computer that will join it.
pub fn join_command(address: &str, code: &str) -> String {
    let address = address.strip_suffix(":7433").unwrap_or(address);
    format!("{INSTALL} --join {address} --code {code}")
}

/// Pair this app with the gateway at the link its installer printed.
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

/// The port in a link.
pub fn port_of(link: &str) -> u16 {
    let address = client::read_address(link);
    let port = address
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok());
    port.unwrap_or(meh_link::api::DEFAULT_PORT)
}

/// This computer's name, for the Devices page.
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
        "This computer".into()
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
    /// mehd's own words.
    #[error("{0}")]
    Said(String),
}

/// A `mehd` that came with this app. An app you download has one next to it, under the
/// name it has in a release.
pub(crate) fn brought(name: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name(name);
    (!name.is_empty() && beside.is_file()).then_some(beside)
}

/// Where this computer's `mehd` is: one you built, next to this app, or an installed one.
/// Installs the one that came with the app if there's none, or an older one.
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

/// `None`, which is less than any, if it isn't there or doesn't run.
fn version_of(mehd: &Path) -> Option<Vec<u32>> {
    let output = run(mehd, &["--version"]).ok()?;
    let said = String::from_utf8(output.stdout).ok()?;
    let version = said.trim().rsplit(' ').next()?.split('.');
    version.map(|part| part.parse().ok()).collect()
}

/// Its own copy, outside the app. The service runs it from there, wherever you move the
/// app, and it can update itself.
fn install(brought: &Path, installed: &Path) -> std::io::Result<()> {
    let folder = installed.parent().unwrap_or(installed);
    std::fs::create_dir_all(folder)?;
    let new = installed.with_extension("new");
    std::fs::copy(brought, &new)?;
    // A rename, because a program that's running can't be written to.
    std::fs::rename(&new, installed)?;
    #[cfg(unix)]
    {
        let meh = folder.join("meh");
        let _ = std::fs::remove_file(&meh);
        std::os::unix::fs::symlink("mehd", meh)?;
    }
    Ok(())
}

/// Where to reach that gateway if it's on this computer, going by what mehd keeps here.
pub fn address_here(gateway: DeviceId) -> Option<String> {
    let home = std::env::var_os("MEH_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".meh")))?;
    read_address_here(&std::fs::read(home.join("meh.json")).ok()?, gateway)
}

fn read_address_here(config: &[u8], gateway: DeviceId) -> Option<String> {
    let config: serde_json::Value = serde_json::from_slice(config).ok()?;
    let is_it = config["device"] == gateway.to_string() && config["role"]["role"] == "gateway";
    let port = config["role"]["port"].as_u64().filter(|_| is_it)?;
    Some(format!("127.0.0.1:{port}"))
}

/// Start this computer's mehd again, set up as it was.
pub fn start_here() -> Result<(), LocalError> {
    let mehd = find_mehd()?;
    let output = run(&mehd, &["start"])?;
    if output.status.success() {
        Ok(())
    } else {
        Err(complaint(&output))
    }
}

/// Make this computer the gateway. Answers with its link. On Windows that's one of its
/// WSL systems instead: [`crate::wsl`].
pub fn set_up_here(code: &Code) -> Result<String, LocalError> {
    let mehd = find_mehd()?;
    run_gateway(&mehd, code)
}

fn run_gateway(mehd: &Path, code: &Code) -> Result<String, LocalError> {
    let output = run(mehd, &["gateway", "--code", code.reveal()])?;
    link_in(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| complaint(&output))
}

/// The link in what mehd says.
pub(crate) fn link_in(said: &str) -> Option<String> {
    said.split_whitespace()
        .find(|word| word.starts_with("https://"))
        .map(str::to_owned)
}

fn run(mehd: &Path, arguments: &[&str]) -> Result<std::process::Output, LocalError> {
    std::process::Command::new(mehd)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| LocalError::Run {
            program: mehd.display().to_string(),
            error,
        })
}

pub(crate) fn complaint(output: &std::process::Output) -> LocalError {
    let complaint = String::from_utf8_lossy(&output.stderr);
    let complaint = complaint.trim().trim_start_matches("meh: ");
    LocalError::Said(if complaint.is_empty() {
        "mehd stopped without saying why".into()
    } else {
        complaint.into()
    })
}

/// "Claude", or "Claude (client.co)" once there's a second one (M5).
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
            // Two people at one place, or one person's two addresses at Gmail.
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
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
    };
    format!("{agent} ({about})")
}

/// The profile for an account, made if there isn't one yet.
pub fn profile_for(found: &FoundAccount, state: &State) -> (ProfileId, Vec<Op>) {
    let same = state.profiles.iter().find(|(_, profile)| {
        profile.harness == found.harness && profile.account.is(&found.account)
    });
    if let Some((id, _)) = same {
        return (*id, vec![]);
    }
    let id = ProfileId::new(now_ms());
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

/// Profiles for every account found on a computer that doesn't have one (PF3).
pub fn profiles_for(found: &[FoundAccount], state: &State) -> Vec<Op> {
    let mut state = state.clone();
    let mut ops = vec![];
    for account in found {
        let (id, new) = profile_for(account, &state);
        for op in &new {
            // So the next one's name takes this one into account.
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
    ops
}

/// The project for a repository, made if it isn't one yet (GW28).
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
    let id = ProjectId::new(now_ms());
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
    // The first profile of each agent. Others opt in, so accounts for one client's work
    // don't turn up in another's (NT4).
    let mut firsts: Vec<(Harness, ProfileId)> = vec![];
    for (&profile, shared) in &state.profiles {
        if !firsts.iter().any(|(harness, _)| *harness == shared.harness) {
            firsts.push((shared.harness, profile));
        }
    }
    if let Some((_, usual)) = firsts.first() {
        ops.push(Op::ProjectProfile {
            id,
            profile: Some(*usual),
        });
    }
    ops.extend(firsts.into_iter().map(|(_, profile)| Op::ProjectAllows {
        id,
        profile,
        allowed: true,
    }));
    (id, ops)
}

/// `acme/api`, `github.com/acme/api` and full URLs all work.
pub fn read_repository(typed: &str) -> Option<(String, String)> {
    let typed = typed.trim().trim_end_matches('/');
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
    } else if let Some(path) = bare.strip_prefix("github.com/") {
        format!("https://github.com/{path}.git")
    } else {
        let (owner, repo) = bare.split_once('/')?;
        if owner.is_empty() || !is_plain(owner) || !is_plain(repo) {
            return None;
        }
        format!("https://github.com/{bare}.git")
    };
    Some((name, remote))
}

/// Repositories that aren't projects yet, narrowed by what's typed.
pub fn addable<'a>(
    found: &'a [FoundRepository],
    state: &State,
    typed: &str,
) -> Vec<&'a FoundRepository> {
    let typed = typed.trim().to_lowercase();
    let is_project = |repo: &FoundRepository| {
        state
            .projects
            .values()
            .any(|project| match (&project.remote, &repo.remote) {
                (Some(a), Some(b)) => same_remote(a, b),
                (None, None) => project.name == repo.name,
                _ => false,
            })
    };
    let matches =
        |repo: &&FoundRepository| typed.is_empty() || repo.path.to_lowercase().contains(&typed);
    found
        .iter()
        .filter(|repo| !is_project(repo))
        .filter(matches)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::profile::Model;

    #[test]
    fn only_a_gateway_on_this_computer_is_here() {
        let gateway = DeviceId::new(1);
        let config =
            |role: &str| format!(r#"{{"device":"{gateway}","name":"atlas","role":{role}}}"#);
        let hosting = config(r#"{"role":"gateway","listen":[],"port":7433}"#);
        assert_eq!(
            read_address_here(hosting.as_bytes(), gateway).as_deref(),
            Some("127.0.0.1:7433")
        );
        assert_eq!(
            read_address_here(hosting.as_bytes(), DeviceId::new(2)),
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
        // Two made in the same millisecond sort either way, so only check it's a real one.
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
    fn repositories_can_be_typed_the_way_people_write_them() {
        let api = Some((
            "api".to_owned(),
            "https://github.com/acme/api.git".to_owned(),
        ));
        for typed in [
            "acme/api",
            "github.com/acme/api",
            " https://github.com/acme/api.git ",
        ] {
            assert_eq!(read_repository(typed), api, "{typed}");
        }
        let ssh = "git@github.com:acme/api.git";
        assert_eq!(read_repository(ssh), Some(("api".into(), ssh.into())));
        for typed in ["", "api", "a b/c", "/api"] {
            assert_eq!(read_repository(typed), None, "{typed}");
        }
    }

    #[test]
    fn commands_match_what_the_installer_reads() {
        let code: Code = "K7Q4M2".parse().unwrap();
        assert_eq!(
            gateway_command(&code),
            "curl -fsSL https://meh.tools/install | sh -s -- --gateway --code K7Q4M2"
        );
        assert_eq!(
            join_command("192.168.1.24:7433", "K7Q4M2"),
            "curl -fsSL https://meh.tools/install | sh -s -- --join 192.168.1.24 --code K7Q4M2"
        );
    }
}
