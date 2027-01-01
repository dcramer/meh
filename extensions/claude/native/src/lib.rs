mod background;
mod provider;
mod session;
mod translator;
mod workflow;

use self::session::Sidecar;
use axum::http::Method;
use meh_harness::{
    Asks, Inspected, KeyCheck, LiveEnv, LiveHarness, LiveStart, Native, NotStarted,
    Probes as ProbesTrait, Reply, Setup, Shop, SignInSpec, SignOfASignIn, StartSession, Work,
    folder_from, folder_within, given_in,
    model_service::{GetsToItsModels, KeyIn, ModelService, Told},
    processes::Environment,
    servers::{self, Known, OwnSettings},
    sessions::{Files, Search, name, starts_with},
    shell,
};
use meh_proto::{
    extension::{Agent, Api, Provider},
    profile::{Account, Harness, Organization},
    quota::Reading,
};
use reqwest::header::HeaderName;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::Mutex;

pub const AGENT: Native = Native {
    of: Harness::ClaudeCode,
    on_device: || Box::new(OnDevice),
    accounts: || Box::new(Accounts),
    probes: || Arc::new(Probes::default()),
    live: || Box::new(Live::default()),
};

const HOME: &str = "CLAUDE_CONFIG_DIR";
const BEFORE_EACH_COMMAND: &str = "CLAUDE_ENV_FILE";
const ONE_SHOT_IDLE: Duration = Duration::from_secs(15);
const BY_SESSION: [&str; 5] = ["file-history", "session-env", "tasks", "todos", "debug"];
const CONNECTS_WITH: [&str; 9] = [
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "NODE_EXTRA_CA_CERTS",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "CLAUDE_CODE_CLIENT_CERT",
    "CLAUDE_CODE_CLIENT_KEY",
    "CLAUDE_CODE_CLIENT_KEY_PASSPHRASE",
];
const PLAN_TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";
const OTHER_WAYS_IN: [&str; 12] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
    PLAN_TOKEN,
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_GATEWAY",
];

const AMONG_PACKAGES: Setup = Setup {
    scope: "@anthropic-ai",
    about: "claude-agent-sdk/package.json",
    version: "claudeCodeVersion",
};

const ITS_API: &str = "api.anthropic.com";
const KEEPS_ITS_SIGN_IN_IN: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";
const ASKS: [(Method, &str); 2] = [
    (Method::POST, "/v1/messages"),
    (Method::POST, "/v1/messages/count_tokens"),
];

fn its_sign_in() -> &'static str {
    let its = Agent::built_in(Harness::ClaudeCode);
    let file = its.and_then(Agent::file_for_sandboxes);
    file.expect("its manifest says which file its sign-in is")
}

fn whose_in(own: Option<&Path>) -> Value {
    whose(&own.map_or_else(|| folder_from(HOME, ""), Path::to_owned))
}

fn plan_of(about: &Value) -> Account {
    let text = |key: &str| about[key].as_str().map(str::to_owned);
    Account::Subscription {
        email: text("emailAddress"),
        plan: None,
        organization: text("organizationUuid").map(|id| Organization {
            id,
            name: text("organizationName").unwrap_or_default(),
        }),
    }
}

fn with_its_organization(mut account: Account, about: &Value) -> Account {
    let kept = plan_of(about);
    let is_its = account.has_the_email_of(&kept);
    if let Account::Subscription { organization, .. } = &mut account
        && is_its
    {
        *organization = kept.organization().cloned();
    }
    account
}

fn whose(folder: &Path) -> Value {
    let about = std::fs::read(folder.join(".claude.json")).unwrap_or_default();
    let mut about: Value = serde_json::from_slice(&about).unwrap_or_default();
    about["oauthAccount"].take()
}

pub struct OnDevice;

impl meh_harness::OnDevice for OnDevice {
    fn among_packages(&self) -> Option<Setup> {
        Some(AMONG_PACKAGES)
    }

    fn reserved_server_names(&self) -> &'static [&'static str] {
        &[
            "anthropic_skills",
            "claude_ai",
            "claude_artifacts",
            "claude_browser",
            "claude_in_chrome",
            "claude_preview",
            "computer_use",
            "widgets",
            "workspace",
        ]
    }

    fn needs_sidecar(&self) -> bool {
        true
    }

    fn tool_meta(
        &self,
        loading: meh_harness::ToolLoading,
    ) -> Option<serde_json::Map<String, Value>> {
        match loading {
            meh_harness::ToolLoading::Eager => Some(serde_json::Map::from_iter([(
                "anthropic/alwaysLoad".to_owned(),
                Value::Bool(true),
            )])),
            meh_harness::ToolLoading::Default => None,
        }
    }

    fn gets_to_its_models(
        &self,
        account: &Account,
        provider: Option<&Provider>,
    ) -> Option<GetsToItsModels> {
        match account {
            Account::Subscription { .. } => Some(GetsToItsModels::Itself {
                file: its_sign_in().to_owned(),
                told_in: Some(KEEPS_ITS_SIGN_IN_IN),
            }),
            Account::ApiKey { .. } => Some(GetsToItsModels::ThroughMeh {
                service: ModelService::of_its_maker(
                    ITS_API,
                    &ASKS,
                    &["beta"],
                    KeyIn::Header("x-api-key"),
                ),
                told: |tells| Told {
                    environment: Environment::from([
                        ("ANTHROPIC_BASE_URL".to_owned(), tells.address.to_owned()),
                        ("ANTHROPIC_API_KEY".to_owned(), tells.placeholder.to_owned()),
                    ]),
                    settings: vec![],
                },
            }),
            Account::Provider { .. } => Some(GetsToItsModels::ThroughMeh {
                service: ModelService::of_a_provider(
                    provider?.apis.get(&Api::Messages)?,
                    &ASKS,
                    &["beta"],
                ),
                told: |_| Told::default(),
            }),
            Account::ChatGpt { .. } | Account::AgentPlatform { .. } | Account::OnDevice { .. } => {
                None
            }
        }
    }

    fn temporary_variable(&self) -> Option<&'static str> {
        Some("CLAUDE_CODE_TMPDIR")
    }

    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf> {
        Some(accounts.join("claude"))
    }

    fn folder_in_a_project(&self) -> Option<&'static str> {
        Some(".claude")
    }

    fn skills_in_a_project(&self) -> &'static str {
        ".claude/skills"
    }

    fn instructions_in_a_project(&self) -> Option<&'static str> {
        Some("CLAUDE.md")
    }

    fn reads_shared_instructions(&self) -> bool {
        false
    }

    fn own_settings(&self, user: &Path, own: Option<&Path>) -> Option<OwnSettings> {
        Some(OwnSettings {
            file: settings_file(user, own.map(Path::to_owned).or_else(|| given_in(HOME))),
            read: known_servers,
        })
    }

    fn plugins_in(&self, folder: &Path) -> Vec<String> {
        let files = ["settings.json", "settings.local.json"].into_iter();
        let all = files.flat_map(|file| {
            let its = std::fs::read(folder.join(file)).unwrap_or_default();
            let its: Value = serde_json::from_slice(&its).unwrap_or_default();
            servers::plugins(&its["enabledPlugins"], |its| its == true)
        });
        all.collect()
    }

    fn shows_plans_with(&self) -> Option<&'static str> {
        Some("CronList")
    }

    fn memories(&self, search: &Search, folder: &Path, of_repositories_in: &Path) -> Vec<PathBuf> {
        let inside = format!("{}-", as_a_name(of_repositories_in));
        let all = search.inside(&folder.join("projects"));
        let its = all.into_iter().filter(|at| name(at).starts_with(&inside));
        let its = its.map(|at| at.join("memory"));
        its.filter(|at| !search.inside(at).is_empty()).collect()
    }

    fn denied_home_paths(&self) -> &'static [&'static str] {
        &[
            ".claude/.credentials.json",
            ".claude/settings.json",
            ".claude/settings.local.json",
        ]
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf> {
        let projects = search.inside(&folder.join("projects"));
        let all = projects.iter().flat_map(|project| search.inside(project));
        all.filter(|path| starts_with(path, session)).collect()
    }

    fn leftovers(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf> {
        let own = BY_SESSION.map(|kind| search.inside(&folder.join(kind)));
        let own = own.into_iter().flatten();
        let own = own.filter(|path| starts_with(path, session));
        let unsent = search.inside(&folder.join("telemetry"));
        let unsent = unsent.into_iter();
        own.chain(unsent.filter(|path| name(path).contains(session)))
            .collect()
    }
}

pub struct Accounts;

impl meh_harness::Accounts for Accounts {
    fn home_variable(&self) -> Option<String> {
        Some(HOME.to_owned())
    }

    fn settings_folder(&self) -> PathBuf {
        folder_from(HOME, ".claude")
    }

    fn sign_in(&self, _: Option<&Path>) -> Vec<String> {
        ["auth", "login"].map(str::to_owned).into()
    }

    fn connects_with(&self, settings_from: &Path) -> Environment {
        let settings = std::fs::read(settings_from.join("settings.json")).unwrap_or_default();
        let settings: Value = serde_json::from_slice(&settings).unwrap_or_default();
        let set = CONNECTS_WITH
            .iter()
            .flat_map(|name| [name.to_string(), name.to_lowercase()]);
        set.filter_map(|name| Some((name.clone(), settings["env"][&*name].as_str()?.to_owned())))
            .collect()
    }

    fn sign_out(&self, _: Option<&Path>) -> Vec<String> {
        ["auth", "logout"].map(str::to_owned).into()
    }

    fn seems_signed_in(&self, home: &Path) -> bool {
        let settings = folder_within(home, HOME, ".claude").join("settings.json");
        let settings = std::fs::read(settings).unwrap_or_default();
        has_another_way_in(&settings, |name| std::env::var(name).ok())
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let folder = own.map_or_else(|| self.settings_folder(), Path::to_owned);
        let about = whose_in(own);
        let ids = ["accountUuid", "organizationUuid"].map(|id| about[id].as_str());
        let ids: Vec<_> = ids.into_iter().flatten().collect();
        let is_in_the_keychain = cfg!(target_os = "macos") && !ids.is_empty();
        SignOfASignIn {
            is_kept: is_in_the_keychain || folder.join(its_sign_in()).is_file(),
            account: (!ids.is_empty()).then(|| ids.join("/")),
        }
    }

    fn signed_in_as(&self, folder: &Path) -> Option<Account> {
        Some(plan_of(&whose(folder)))
    }

    fn can_run_as_it_is(&self) -> bool {
        true
    }
}

fn as_a_name(folder: &Path) -> String {
    let really = folder.canonicalize();
    let path = really.as_deref().unwrap_or(folder).to_string_lossy();
    path.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
}

fn settings_file(user: &Path, folder: Option<PathBuf>) -> PathBuf {
    folder
        .unwrap_or_else(|| user.to_owned())
        .join(".claude.json")
}

fn known_servers(settings: &str) -> Known {
    let settings: Value = serde_json::from_str(settings).unwrap_or_default();
    Known {
        servers: servers::all_in_json(&settings),
        in_folders: servers::folders(&settings)
            .map(|(folder, its)| (folder, servers::all_in_json(its)))
            .collect(),
    }
}

fn has_another_way_in(settings: &[u8], shell: impl Fn(&str) -> Option<String>) -> bool {
    let settings: Value = serde_json::from_slice(settings).unwrap_or_default();
    let is_set = |name: &str| {
        let in_settings = settings["env"][name].as_str().map(str::to_owned);
        in_settings
            .or_else(|| shell(name))
            .is_some_and(|value| !["", "0", "false"].contains(&value.as_str()))
    };
    settings["apiKeyHelper"].is_string() || OTHER_WAYS_IN.iter().any(|name| is_set(name))
}

#[derive(Default)]
struct IdleSidecar {
    sidecar: Option<Arc<Sidecar>>,
    active: usize,
    generation: u64,
}

struct SidecarLease {
    sidecar: Arc<Sidecar>,
    slot: Weak<Mutex<IdleSidecar>>,
}

impl Drop for SidecarLease {
    fn drop(&mut self) {
        let Some(slot) = self.slot.upgrade() else {
            return;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let generation = {
                    let mut idle = slot.lock().await;
                    idle.active = idle.active.saturating_sub(1);
                    if idle.active > 0 {
                        return;
                    }
                    idle.generation
                };
                let weak = Arc::downgrade(&slot);
                drop(slot);
                tokio::time::sleep(ONE_SHOT_IDLE).await;
                let Some(slot) = weak.upgrade() else {
                    return;
                };
                let stale = {
                    let mut idle = slot.lock().await;
                    if idle.active == 0 && idle.generation == generation {
                        idle.sidecar.take()
                    } else {
                        None
                    }
                };
                if let Some(sidecar) = stale {
                    sidecar.stop().await;
                }
            });
        }
    }
}

#[derive(Default)]
pub struct Probes {
    sidecar: Arc<Mutex<IdleSidecar>>,
}

impl Probes {
    async fn lease(&self, shop: &dyn Shop) -> Result<SidecarLease, String> {
        let mut idle = self.sidecar.lock().await;
        let sidecar = match idle.sidecar.as_ref().filter(|s| !s.is_closed()) {
            Some(sidecar) => sidecar.clone(),
            None => {
                let its = shop.sidecar();
                let launched =
                    Sidecar::launch(&its.node, &its.script, None, shop.path().as_deref());
                let sidecar = launched.map_err(|e| format!("couldn't start Claude Code: {e}"))?;
                idle.sidecar.insert(Arc::new(sidecar)).clone()
            }
        };
        idle.active += 1;
        idle.generation += 1;
        Ok(SidecarLease {
            sidecar,
            slot: Arc::downgrade(&self.sidecar),
        })
    }
}

impl ProbesTrait for Probes {
    fn stop(&self) -> Work<()> {
        let its = self.sidecar.clone();
        Box::pin(async move {
            let sidecar = its.lock().await.sidecar.take();
            if let Some(sidecar) = sidecar {
                sidecar.stop().await;
            }
        })
    }

    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async move {
            let lease = self.lease(shop).await?;
            let claude = shop.ready(Harness::ClaudeCode)?;
            let asked = lease
                .sidecar
                .inspect(&claude.path, sign_in, shop.path().as_deref())
                .await;
            let (account, models) = asked.map_err(|error| error.to_string())?;
            let about = whose_in(sign_in.home.as_deref());
            let account = account.map(|its| with_its_organization(its, &about));
            Ok((account, models))
        })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        model: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let lease = self.lease(shop).await?;
            let claude = shop.ready(Harness::ClaudeCode)?;
            let session = meh_harness::new_uuid();
            let mut cleanup = ForgetAskSession {
                folder: sign_in.folder(&Accounts),
                session: Some(session.clone()),
            };
            let said = lease
                .sidecar
                .ask(
                    &claude.path,
                    sign_in,
                    model,
                    asked,
                    &session,
                    shop.path().as_deref(),
                )
                .await;
            cleanup.clean_now();
            said
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, meh_harness::Known> {
        Box::pin(async move {
            let lease = self.lease(shop).await?;
            let asked = lease.sidecar.what_it_heard(sign_in, asks).await;
            asked.map_err(|error| error.to_string())
        })
    }

    fn limits<'a>(&'a self, _: &'a dyn Shop, _: &'a SignInSpec) -> Reply<'a, Option<Vec<Reading>>> {
        meh_harness::says_its_limits_as_it_works()
    }

    fn files_of<'a>(
        &'a self,
        _: &'a dyn Shop,
        _: &'a SignInSpec,
        _: &'a str,
    ) -> Reply<'a, Option<Files>> {
        meh_harness::its_files_are_known()
    }

    fn key_check(&self, key: &str) -> Option<KeyCheck> {
        Some(KeyCheck {
            company: "Anthropic",
            url: "https://api.anthropic.com/v1/models",
            headers: vec![
                (HeaderName::from_static("x-api-key"), key.to_owned()),
                (
                    HeaderName::from_static("anthropic-version"),
                    "2023-06-01".to_owned(),
                ),
            ],
            refused_with: &[401],
        })
    }
}

struct ForgetAskSession {
    folder: PathBuf,
    session: Option<String>,
}

impl ForgetAskSession {
    fn clean_now(&mut self) {
        if let Some(session) = self.session.take() {
            forget_ask_session(&self.folder, &session);
        }
    }
}

impl Drop for ForgetAskSession {
    fn drop(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        let folder = self.folder.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                forget_ask_session(&folder, &session);
            });
        } else {
            forget_ask_session(&folder, &session);
        }
    }
}

fn forget_ask_session(folder: &Path, session: &str) {
    let parents: Vec<PathBuf> =
        meh_harness::OnDevice::records(&OnDevice, &Search::default(), folder, session)
            .into_iter()
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .collect();
    let _ = meh_harness::sessions::forget(&OnDevice, folder, session);
    for parent in parents {
        let _ = std::fs::remove_dir(parent);
    }
}

#[derive(Default)]
pub struct Live {
    sidecars: Mutex<HashMap<(PathBuf, PathBuf), Arc<Sidecar>>>,
}

impl Live {
    async fn sidecar(
        &self,
        node: &Path,
        script: &Path,
        env: &LiveEnv,
        path: Option<&str>,
    ) -> Result<Arc<Sidecar>, String> {
        let mut slots = self.sidecars.lock().await;
        slots.retain(|_, sidecar| !sidecar.is_closed());
        let key = (node.to_path_buf(), script.to_path_buf());
        if let Some(sidecar) = slots.get(&key) {
            return Ok(sidecar.clone());
        }
        let sidecar = Sidecar::launch(node, script, Some(env.host.clone()), path)
            .map_err(|e| format!("couldn't start Claude Code: {e}"))?;
        let sidecar = Arc::new(sidecar);
        slots.insert(key, sidecar.clone());
        Ok(sidecar)
    }
}

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let mut environment = environment;
            if let Some(commands) = &spec.commands {
                let first = shell::puts_it_first(commands).display().to_string();
                environment.insert(BEFORE_EACH_COMMAND.to_owned(), first);
            }
            let Some(sidecar_spec) = &spec.sidecar else {
                return Err("Claude Code needs its sidecar".to_owned());
            };
            let sidecar = self
                .sidecar(
                    &sidecar_spec.node,
                    &sidecar_spec.script,
                    env,
                    spec.path.as_deref(),
                )
                .await?;
            match sidecar.start(spec, &environment, &env.program).await {
                Ok((claude, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(claude),
                    outputs,
                }),
                Err(NotStarted::SessionGone) => Ok(LiveStart::SessionGone),
                Err(NotStarted::Because(error)) => Err(error),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{OTHER_WAYS_IN, has_another_way_in, settings_file};
    use meh_proto::profile::{Account, AuthMethods, Harness};

    #[test]
    fn a_plan_has_the_organization_claude_code_keeps_for_its_address() {
        let about = serde_json::json!({
            "accountUuid": "a", "emailAddress": "Dana@acme.dev",
            "organizationUuid": "o", "organizationName": "Acme",
        });
        let organization_of = |email: &str| {
            let account = Account::Subscription {
                email: Some(email.into()),
                plan: Some("team".into()),
                organization: None,
            };
            let its = super::with_its_organization(account, &about);
            its.organization()
                .map(|its| (its.id.clone(), its.name.clone()))
        };
        assert_eq!(
            organization_of("dana@acme.dev"),
            Some(("o".into(), "Acme".into()))
        );
        assert_eq!(organization_of("sam@acme.dev"), None, "it kept another's");
    }
    use meh_harness::Accounts as _;
    use std::{
        collections::{BTreeMap, BTreeSet},
        path::Path,
    };

    #[test]
    fn the_sidecar_keeps_every_other_way_in_out() {
        let sidecar = include_str!("../../../../agents/claude.mjs");
        let list = sidecar.split_once("const OTHER_WAYS_TO_PAY = [").unwrap().1;
        let list = list.split_once(']').unwrap().0;
        let kept_out: BTreeSet<_> = list.split('\'').skip(1).step_by(2).collect();
        let token = super::PLAN_TOKEN;
        let ways = AuthMethods::as_built(Harness::ClaudeCode).unwrap();
        assert!(!ways.pays_per_use(&Account::on_device(token)));
        assert!(sidecar.contains(&format!("env.{token} = ''")));
        let ways = OTHER_WAYS_IN.into_iter().filter(|way| *way != token);
        assert_eq!(kept_out, ways.collect());
    }

    #[test]
    fn its_settings_are_where_its_variable_says() {
        let user = Path::new("/home/dana");
        let usual = settings_file(user, None);
        assert_eq!(usual, Path::new("/home/dana/.claude.json"));
        let moved = settings_file(user, Some("/work/claude".into()));
        assert_eq!(moved, Path::new("/work/claude/.claude.json"));
    }

    #[test]
    fn someone_signs_in_over_the_connection_they_set_up() {
        let folder = meh_testing::TestDir::new();
        let set = |name: &str| ((name.to_owned()), format!("its {name}"));
        let theirs: BTreeMap<_, _> = ["https_proxy", "NODE_EXTRA_CA_CERTS"].map(set).into();
        let mut env = theirs.clone();
        env.extend([set("ANTHROPIC_API_KEY"), set("AWS_PROFILE")]);
        let settings = serde_json::json!({ "env": env }).to_string();
        std::fs::write(folder.join("settings.json"), settings).unwrap();
        assert_eq!(super::Accounts.connects_with(&folder), theirs);
        let sidecar = include_str!("../../../../agents/claude.mjs");
        for name in super::CONNECTS_WITH {
            assert!(sidecar.contains(&format!("'{name}'")), "{name}");
        }
    }

    #[test]
    fn one_thats_set_up_without_its_own_sign_in_is_noticed() {
        let claude = |settings: &str, shell: Option<(&str, &str)>| {
            has_another_way_in(settings.as_bytes(), |name| {
                shell
                    .filter(|(set, _)| *set == name)
                    .map(|(_, value)| value.to_owned())
            })
        };
        assert!(claude(r#"{"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}"#, None));
        assert!(claude(r#"{"apiKeyHelper": "vault read claude"}"#, None));
        assert!(claude("", Some(("CLAUDE_CODE_USE_VERTEX", "1"))));
        assert!(!claude("", Some(("CLAUDE_CODE_USE_VERTEX", "0"))));
        assert!(!claude(r#"{"env": {"EDITOR": "vim"}}"#, None));
    }

    #[test]
    fn forget_ask_session_removes_session_and_empty_project_dir() {
        let folder = meh_testing::TestDir::new();
        let session = "11111111-2222-3333-4444-555555555555";
        let project = folder.join("projects/-tmp-meh-claude-ask-abc");
        std::fs::create_dir_all(&project).unwrap();
        let record = project.join(format!("{session}.jsonl"));
        std::fs::write(&record, "{}\n").unwrap();

        super::forget_ask_session(&folder, session);
        assert!(!record.exists());
        assert!(!project.exists());
    }
}
