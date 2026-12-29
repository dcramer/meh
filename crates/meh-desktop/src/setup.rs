use crate::{
    bundled_builds::BundledBuild,
    cli_output,
    device_role::{self, DeviceRole},
};
use meh_client::{
    client_state::ClientState,
    link::BoxFuture,
    query::{Fresh, Gets, LiveQueries, Query, Shows, Version as OfAnswer},
};
use meh_link::{
    api::{
        Endpoint as _, Index,
        projects::{GetProjectOffers, LookIn, ProjectOffer, ProjectOffers},
    },
    cli_error::{CliError, ErrorReason, ExitCode},
    client::{self, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
    release::Version,
    shared::{State, same_remote},
};
use meh_proto::{id::DeviceId, profile::Account, system::System};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

pub fn is_a_command(typed: &str) -> bool {
    let first = typed.split_whitespace().next();
    first.is_some_and(|first| ["curl", "meh"].contains(&first))
}

pub fn is_only_a_code(typed: &str) -> bool {
    typed.parse::<Code>().is_ok() && typed == typed.to_uppercase()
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
    let paired = client::pair(&client::read_address(link), code, introduction).await?;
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

pub async fn ask_to_be_let_in(
    addresses: Vec<String>,
    code: Code,
    device: DeviceId,
    key: DeviceKey,
    heard: watch::Sender<Option<bool>>,
) -> Result<Paired, ClientError> {
    for address in &addresses {
        if client::can_reach(std::slice::from_ref(address)).await {
            let introduction = introduce(device, &key, own_name());
            let paired =
                client::pair_once_let_in(address, &code, introduction, None, heard).await?;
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
    let named = meh_link::dev_overrides::name()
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
    #[error("{}", on_one_line(&.0.to_string()))]
    Problem(CliError),
    #[error("{0}")]
    Said(String),
}

impl LocalError {
    pub fn reason(&self) -> Option<&ErrorReason> {
        match self {
            Self::Problem(problem) => problem.reason.as_ref(),
            _ => None,
        }
    }

    pub fn why_it_didnt_start(&self) -> String {
        match self.reason() {
            Some(ErrorReason::DidntStart { why: Some(why) }) => why.clone(),
            _ => self.to_string(),
        }
    }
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

fn find_mehd(brings: Option<&Path>) -> Result<PathBuf, LocalError> {
    let named = std::env::var_os("MEHD").map(PathBuf::from);
    if let Some(named) = named.filter(|path| path.is_file()) {
        return Ok(named);
    }
    let home = std::env::home_dir().ok_or(LocalError::Missing)?;
    let installed = home.join(".local/bin/mehd");
    if let Some(brings) = brings
        && !(installed.is_file() && is_set_up(config_here().as_deref()))
        && version_of(&installed) < version_of(brings)
    {
        install(brings, &installed).map_err(|error| LocalError::Install {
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

fn own() -> Option<PathBuf> {
    brought(System::OF_THE_MEHD_HERE.mehd())
}

fn is_set_up(config: Option<&[u8]>) -> bool {
    let config = config.and_then(|it| serde_json::from_slice::<serde_json::Value>(it).ok());
    let role = config.as_ref().and_then(|it| it["role"]["role"].as_str());
    matches!(role, Some("gateway" | "worker"))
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

pub fn join_here(to: &Joining, brings: Option<&BundledBuild>) -> Result<DeviceId, LocalError> {
    let mehd = find_mehd(brings.map(|it| it.path.as_path()))?;
    join_with(&mehd, to, was_removed_from(config_here(), to.gateway))?;
    let device = config_here().and_then(|config| read_worker_here(&config));
    device.ok_or_else(|| LocalError::Said("it joined, but its settings can't be read".into()))
}

fn was_removed_from(config: Option<Vec<u8>>, gateway: DeviceId) -> bool {
    let config = config.and_then(|it| serde_json::from_slice::<serde_json::Value>(&it).ok());
    config.is_some_and(|it| it["role"]["paired"]["gateway"] == gateway.to_string())
}

fn join_with(mehd: &Path, to: &Joining, leaves: bool) -> Result<(), LocalError> {
    let mut last = LocalError::Said("the gateway says it has no address".into());
    for address in &to.addresses {
        let mut arguments = vec!["setup", "join", address, "--code", &to.code, "--json"];
        arguments.extend(leaves.then_some("--leave"));
        let output = run(mehd, &arguments)?;
        if output.status.success() {
            return Ok(());
        }
        last = complaint(&output);
        if !matches!(&last, LocalError::Problem(it) if it.exit == ExitCode::Unreachable) {
            break;
        }
    }
    Err(last)
}

pub fn standing_here() -> Option<DeviceRole> {
    let (_, standing) = device_role::read(&config_here()?)?;
    Some(standing)
}

pub fn start_here() -> Result<(), LocalError> {
    let mehd = find_mehd(own().as_deref())?;
    let output = run(&mehd, &["start", "--json"])?;
    if output.status.success() {
        Ok(())
    } else {
        Err(complaint(&output))
    }
}

pub fn set_up_here(code: &Code, leaves: bool) -> Result<String, LocalError> {
    let mehd = find_mehd(own().as_deref())?;
    run_gateway(&mehd, code, leaves)
}

fn run_gateway(mehd: &Path, code: &Code, leaves: bool) -> Result<String, LocalError> {
    let mut arguments = vec!["setup", "gateway", "--code", code.reveal(), "--json"];
    arguments.extend(leaves.then_some("--leave"));
    let output = run(mehd, &arguments)?;
    cli_output::link(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| complaint(&output))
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
    if let Some(problem) = cli_output::problem(&said) {
        return LocalError::Problem(problem);
    }
    let without_warnings = without_wsls_warnings(&said);
    let complaint = if without_warnings.trim().is_empty() {
        said.trim()
    } else {
        without_warnings.trim()
    };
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

pub fn uses_chatgpt(state: &State) -> bool {
    let is_chatgpt = |account: &Account| matches!(account, Account::ChatGpt { .. });
    state.profiles.values().any(|it| is_chatgpt(&it.account))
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    device: Option<DeviceId>,
    github: Option<String>,
}

#[derive(Clone, PartialEq)]
struct OffersOf {
    from: Sources,
    look: Option<LookIn>,
}

impl Query for OffersOf {
    type Answer = ProjectOffers;

    const NAME: &'static str = GetProjectOffers::NAME;

    const IS_KEPT: bool = false;

    fn key(&self) -> String {
        let Sources { device, github } = &self.from;
        serde_json::to_string(&(device, github, self.look)).unwrap_or_default()
    }

    fn version(&self, index: &Index) -> OfAnswer {
        let device = self.from.device;
        let is_online = device.is_some_and(|device| index.device(device).is_online());
        OfAnswer::newest_of((&index.state.projects, is_online))
    }

    fn ask(
        &self,
        _: &Index,
        gets: Gets<ProjectOffers>,
    ) -> BoxFuture<Result<ProjectOffers, ClientError>> {
        let (device, look) = (self.from.device, self.look);
        Box::pin(async move { gets.ask(GetProjectOffers { device, look }).await })
    }
}

impl Sources {
    fn looks(&self) -> Vec<OffersOf> {
        let there = self.device.map(|_| LookIn::Device);
        let on_github = self.github.as_ref().map(|_| LookIn::GitHub);
        let looks: Vec<_> = there.into_iter().chain(on_github).map(Some).collect();
        let at_once = (!looks.is_empty()).then_some(None);
        let looks = at_once.into_iter().chain(looks);
        let from = self.clone();
        looks
            .map(move |look| OffersOf {
                from: from.clone(),
                look,
            })
            .collect()
    }

    fn has_more_than(&self, before: &Self) -> bool {
        before.device == self.device && before.github.is_none()
    }
}

#[derive(Default)]
pub struct Listing {
    of: Option<Sources>,
    before: Arc<ProjectOffers>,
    shown: LiveQueries<OffersOf>,
}

#[derive(Debug, PartialEq)]
pub struct Listed {
    pub known: Arc<ProjectOffers>,
    pub looking: Option<LookIn>,
    pub troubles: Vec<String>,
}

impl Listing {
    pub fn follow(
        &mut self,
        board: &ClientState,
        device: Option<DeviceId>,
        github: Option<String>,
    ) {
        let of = Sources { device, github };
        let had = self.of.as_ref();
        if had == Some(&of) {
            return;
        }
        self.before = match had.is_some_and(|had| of.has_more_than(had)) {
            true => self.now().known,
            false => Arc::default(),
        };
        self.shown.are(board, of.looks());
        self.of = Some(of);
    }

    pub fn now(&self) -> Listed {
        let shown = self.shown.all().map(|shown| (shown.of().look, shown.now()));
        listed(self.before.clone(), shown.collect())
    }
}

fn listed(
    before: Arc<ProjectOffers>,
    mut shown: Vec<(Option<LookIn>, Shows<ProjectOffers>)>,
) -> Listed {
    shown.sort_by_key(|(look, _)| *look == Some(LookIn::GitHub));
    let here = shown.iter().filter_map(|(_, shows)| shows.here());
    let known = here.fold(before, |known, its| match its.as_of_ms >= known.as_of_ms {
        true => its.clone(),
        false => known,
    });
    let looks = || {
        let looks = shown.iter();
        looks.filter_map(|(look, shows)| Some(((*look)?, shows)))
    };
    let looking = looks().find(|(_, shows)| shows.is() == Fresh::Coming);
    let troubles = looks().filter_map(|(_, shows)| match shows {
        Shows::Here {
            answer,
            is: Fresh::Now | Fresh::AsOf(_),
        } => answer.trouble.clone(),
        _ => shows.why_not(),
    });
    let mut troubles: Vec<_> = troubles.collect();
    troubles.dedup();
    Listed {
        looking: looking.map(|(look, _)| look),
        known,
        troubles,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    Listed(ProjectOffer),
    Clone { name: String, remote: String },
    Folder { name: String, path: String },
}

impl Offer {
    fn remote(&self) -> Option<&str> {
        match self {
            Self::Listed(offer) => offer.remote.as_deref(),
            Self::Clone { remote, .. } => Some(remote),
            Self::Folder { .. } => None,
        }
    }

    pub fn last_used_ms(&self) -> Option<u64> {
        match self {
            Self::Listed(offer) => offer.last_used_ms,
            Self::Clone { .. } | Self::Folder { .. } => None,
        }
    }
}

pub fn offers(listed: &[ProjectOffer], typed: &str) -> Vec<Offer> {
    let typed = typed.trim();
    let is_path = typed.starts_with('/') || typed.starts_with("~/");
    let wanted = read_repository(typed).filter(|_| !is_path);
    let path = typed.trim_end_matches('/');
    let is_at = |it: &ProjectOffer| {
        [&it.path, &it.shown]
            .map(Option::as_deref)
            .contains(&Some(path))
    };
    let is_wanted = |offer: &Offer| match offer {
        Offer::Listed(it) if is_path => is_at(it),
        _ => {
            let both = wanted.as_ref().zip(offer.remote());
            both.is_some_and(|((_, wanted), remote)| same_remote(wanted, remote))
        }
    };
    let part = match is_path {
        true => path.strip_prefix('~').unwrap_or(path),
        false => typed,
    };
    let part = part.to_lowercase();
    let has_it = |it: &ProjectOffer| match &it.path {
        Some(path) => path.to_lowercase().contains(&part),
        None if is_path && !part.is_empty() => false,
        None => it.name.to_lowercase().contains(&part),
    };
    let listed = listed
        .iter()
        .map(|it| (has_it(it), Offer::Listed(it.clone())));
    let listed = listed.filter(|(has_it, offer)| *has_it || is_wanted(offer));
    let mut offers: Vec<_> = listed.map(|(_, offer)| offer).collect();
    offers.sort_by_key(|offer| !is_wanted(offer));
    if offers.first().is_some_and(is_wanted) {
        return offers;
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    if is_path && !["", "~"].contains(&name) {
        let (name, path) = (name.to_owned(), path.to_owned());
        offers.insert(0, Offer::Folder { name, path });
    }
    if let Some((name, remote)) = wanted {
        offers.push(Offer::Clone { name, remote });
    }
    offers
}

pub fn name_of(owner_and_name: &str) -> String {
    let name = owner_and_name.rsplit('/').next();
    name.unwrap_or(owner_and_name).to_owned()
}

pub fn owner_and_name(remote: &str) -> String {
    let plain = remote.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = plain.rsplit(['/', ':']);
    match (parts.next(), parts.next()) {
        (Some(name), Some(owner)) if !owner.is_empty() => format!("{owner}/{name}"),
        _ => plain.to_owned(),
    }
}

pub fn folder_of(shown: &str) -> &str {
    match shown.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((folder, _)) => folder,
        None => shown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Profile;
    use meh_proto::{id::ProfileId, profile::Harness};

    #[test]
    fn only_the_first_chatgpt_plan_needs_explaining() {
        let plan = Account::ChatGpt {
            id: "one".into(),
            email: None,
        };
        let mut state = State::default();
        assert!(!uses_chatgpt(&state));
        for (at, account, uses) in [(1, Account::on_device("apiKey"), false), (2, plan, true)] {
            let profile = Profile {
                name: "Codex".into(),
                harness: Harness::Codex,
                account,
                group: None,
            };
            state.profiles.insert(ProfileId::made_at(at), profile);
            assert_eq!(uses_chatgpt(&state), uses);
        }
    }

    #[test]
    #[cfg(unix)]
    fn this_computer_joins_at_the_first_address_that_answers() {
        let folder = meh_testing::TestDir::new();
        let mehd = folder.join("mehd");
        let does = r#"#!/bin/sh
echo "$*" >> "${0%/*}/asked"
case $* in *far*) echo '{"error":{"exit":"unreachable","text":"it is far"}}' >&2; exit 4 ;; esac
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
        assert_eq!(refused.to_string(), "it is far");
        assert_eq!(
            std::fs::read_to_string(folder.join("asked")).unwrap(),
            "setup join far:1 --code K7Q4M2 --json\nsetup join atlas:7433 --code K7Q4M2 --json\nsetup join far:1 --code K7Q4M2 --json --leave\n"
        );
        let config =
            format!(r#"{{"role":{{"role":"worker","paired":{{"gateway":"{gateway}"}}}}}}"#);
        assert!(was_removed_from(Some(config.into_bytes()), gateway));
        assert!(!was_removed_from(None, gateway));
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

    fn folder_at(path: &str, remote: Option<&str>) -> ProjectOffer {
        ProjectOffer {
            name: path.rsplit('/').next().unwrap().into(),
            remote: remote.map(str::to_owned),
            path: Some(path.into()),
            shown: Some(path.replacen("/home/dana", "~", 1)),
            last_used_ms: None,
        }
    }

    fn on_github(name: &str) -> ProjectOffer {
        ProjectOffer {
            name: format!("acme/{name}"),
            remote: Some(format!("https://github.com/acme/{name}.git")),
            path: None,
            shown: None,
            last_used_ms: None,
        }
    }

    fn clone_of(owner: &str, name: &str) -> Offer {
        Offer::Clone {
            name: name.into(),
            remote: format!("https://github.com/{owner}/{name}.git"),
        }
    }

    fn folder(name: &str, path: &str) -> Offer {
        let (name, path) = (name.into(), path.into());
        Offer::Folder { name, path }
    }

    #[test]
    fn one_box_finds_a_repository_clones_one_and_takes_a_folder() {
        let api = folder_at("/home/dana/src/api", Some("git@github.com:acme/api.git"));
        let docs = folder_at("/home/dana/src/docs", None);
        let listed = [api.clone(), docs.clone()];
        let offers = |typed: &str| super::offers(&listed, typed);
        let (has_api, has_docs) = (Offer::Listed(api), Offer::Listed(docs));
        let only_api = std::slice::from_ref(&has_api);

        assert_eq!(offers(""), [has_api.clone(), has_docs.clone()]);
        assert_eq!(offers("DOC"), std::slice::from_ref(&has_docs));
        assert_eq!(offers("nothing"), []);
        assert_eq!(offers("acme/web"), [clone_of("acme", "web")]);
        let web = "https://github.com/acme/web";
        assert_eq!(offers(web), [clone_of("acme", "web")]);
        let there = offers("https://github.com/acme/api");
        assert_eq!(there, only_api, "it's already there");
        assert_eq!(offers("src/docs"), [has_docs, clone_of("src", "docs")]);
        assert_eq!(offers("/home/dana/src/api/"), only_api);
        assert_eq!(offers("~/src/api/"), only_api);
        assert_eq!(offers("/srv/web/"), [folder("web", "/srv/web")]);
        assert_eq!(offers("~/work/web"), [folder("web", "~/work/web")]);
        assert_eq!(offers("/"), offers(""));
    }

    #[test]
    fn what_was_typed_is_first_and_the_rest_stays_in_order() {
        let api = folder_at("/home/dana/src/api", Some("git@github.com:acme/api"));
        let listed = [on_github("api-client"), api, on_github("web")];
        let offers = |typed: &str| super::offers(&listed, typed);
        let [client, api, web] = listed.clone().map(Offer::Listed);
        assert_eq!(offers(""), [client.clone(), api.clone(), web.clone()]);
        assert_eq!(offers("api"), [client.clone(), api.clone()]);
        assert_eq!(offers("acme/api"), [api.clone(), client]);
        assert_eq!(offers("https://github.com/acme/web"), [web]);
        assert_eq!(offers("~/src/api"), [api]);
    }

    #[test]
    fn each_source_is_shown_as_it_answers_and_its_trouble_stays() {
        let said = |offers: &[ProjectOffer], as_of_ms, trouble: Option<&str>| {
            let answer = Arc::new(ProjectOffers {
                offers: offers.to_vec(),
                as_of_ms,
                trouble: trouble.map(str::to_owned),
                ..ProjectOffers::default()
            });
            let is = Fresh::Now;
            Shows::Here { answer, is }
        };
        let coming = || Shows::NotYet { is_slow: false };
        let not = |why: &str| Shows::Not { why: why.into() };
        let now = |at_once, device, github| {
            let all = [
                (None, at_once),
                (Some(LookIn::GitHub), github),
                (Some(LookIn::Device), device),
            ];
            let its = listed(Arc::default(), all.into());
            (its.known.offers.len(), its.looking, its.troubles)
        };
        let both = [folder_at("/srv/api", None), on_github("web")];
        let (device, github) = (Some(LookIn::Device), Some(LookIn::GitHub));
        for (shown, expected) in [
            (now(not("old"), coming(), coming()), (0, device, vec![])),
            (
                now(said(&[], 1, None), said(&both, 2, None), coming()),
                (2, github, vec![]),
            ),
            (
                now(said(&both, 2, None), said(&[], 1, None), coming()),
                (2, github, vec![]),
            ),
            (
                now(coming(), said(&both, 2, None), not("no answer")),
                (2, None, vec!["no answer".to_owned()]),
            ),
            (
                now(
                    coming(),
                    said(&both, 2, Some("It's off")),
                    said(&both, 3, None),
                ),
                (2, None, vec!["It's off".to_owned()]),
            ),
            (
                now(not("away"), not("away"), not("away")),
                (0, None, vec!["away".to_owned()]),
            ),
        ] {
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn somebody_elses_repos_are_never_asked_for_as_yours() {
        let device = Some(DeviceId::made_at(1));
        let of = |github: Option<&str>| Sources {
            device,
            github: github.map(str::to_owned),
        };
        let keys = |of: &Sources| of.looks().iter().map(Query::key).collect::<Vec<_>>();
        let (dana, bob) = (keys(&of(Some("dana"))), keys(&of(Some("bob"))));
        assert_eq!((dana.len(), bob.len()), (3, 3));
        assert!(dana.iter().all(|key| !bob.contains(key)));
        assert!(of(Some("dana")).has_more_than(&of(None)));
        assert!(!of(Some("bob")).has_more_than(&of(Some("dana"))));
        let nowhere = Sources {
            device: None,
            github: None,
        };
        assert!(nowhere.looks().is_empty());
    }

    #[test]
    fn a_path_can_be_typed_whatever_else_has_its_name() {
        let listed = [
            folder_at("/home/bob/src/api", None),
            folder_at("/home/dana/Documents/api-old", None),
        ];
        for typed in [
            "~/src/api",
            "~/api",
            "~/Documents/api",
            "/home/dana/api",
            "/srv/api/",
        ] {
            let first = offers(&listed, typed).remove(0);
            assert_eq!(first, folder("api", typed.trim_end_matches('/')));
        }
    }

    #[test]
    fn places_are_said_the_way_people_say_them() {
        for (path, folder) in [
            ("~/src/api", "~/src"),
            ("~/api", "~"),
            ("/home/bob/src/api", "/home/bob/src"),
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
    fn an_app_finds_what_it_carries_beside_it_or_in_a_macs_resources() {
        let folder = meh_testing::TestDir::new();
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
    }

    #[test]
    fn a_command_a_link_and_a_host_are_told_apart() {
        assert!(is_a_command("curl -fsSk https://192.168.1.24:7432 | sh"));
        assert!(!is_a_command("https://192.168.1.24:7433#K7Q4M2"));
        assert!(is_only_a_code("K7Q4M2"));
        assert!(!is_only_a_code("server"), "it's a name too");
        assert!(is_an_address("https://192.168.1.24:7433#K7Q4M2"));
        assert!(is_an_address("192.168.1.24:7433"));
        assert!(is_an_address("meh://pair/192.168.1.24:7433/#K7Q4M2"));
        assert!(!is_an_address("you@192.168.1.24"));
        assert!(!is_an_address("fd7a::24"));
    }
}
