mod param_allowlist;
mod plan;
pub mod session;
pub mod translator;

use axum::http::Method;
use meh_harness::{
    AdditionalAccountKind, Asks, Inspected, KeyCheck, LiveEnv, LiveHarness, LiveStart, Native,
    Probes as ProbesTrait, ProgramSpec, Reply, Setup, Shop, SignInSpec, SignOfASignIn,
    StartSession, folder_from, folder_within, given_in,
    model_service::{GetsToItsModels, KeyIn, ModelService, ToTell, Told},
    process::{Process, pipes},
    processes::Environment,
    rpc::{self, Incoming, Peer},
    servers::{self, Known, OwnSettings, address, command, text, texts},
    sessions::{Files, Search, name},
};
use meh_link::{release::Version, shared::McpServer};
use meh_proto::{
    extension::{Api, Provider},
    profile::{Account, Harness},
    quota::Reading,
};
use plan::{Token, Whose};
use reqwest::header::AUTHORIZATION;
use serde_json::{Value, json};
use session::{Codex, Meh, Options, Session, SessionError};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    process::{ChildStdin, ChildStdout},
    sync::mpsc,
    time::timeout,
};

const FORGETS_WITHIN: Duration = Duration::from_secs(30);

pub const AGENT: Native = Native {
    of: Harness::Codex,
    on_device: || Box::new(OnDevice),
    accounts: || Box::new(Accounts),
    probes: || Arc::new(Probes),
    live: || Box::new(Live::default()),
};

const HOME: &str = "CODEX_HOME";
const OTHER_WAYS_IN: [&str; 2] = ["model_provider", "cli_auth_credentials_store"];

const AMONG_PACKAGES: Setup = Setup {
    scope: "@openai",
    about: "codex/package.json",
    version: "version",
};

const KEY_INSIDE: &str = "MEH_MODELS_KEY";
const ITS_API: &str = "api.openai.com";
const ASKS: [(Method, &str); 8] = [
    (Method::GET, "/v1/models"),
    (Method::GET, "/v1/responses"),
    (Method::POST, "/v1/responses"),
    (Method::POST, "/v1/responses/compact"),
    (Method::POST, "/v1/alpha/search"),
    (Method::POST, "/v1/images/edits"),
    (Method::POST, "/v1/images/generations"),
    (Method::POST, "/v1/memories/trace_summarize"),
];

fn api_at(address: &str) -> String {
    format!("{address}/v1")
}

fn through_the_door(whose: &Whose, api: &str, tells: &ToTell<'_>) -> Told {
    let key = (KEY_INSIDE.to_owned(), tells.placeholder.to_owned());
    Told {
        environment: Environment::from([key]),
        settings: plan::settings(
            whose,
            api,
            &Token::In(KEY_INSIDE),
            tells.models_file,
            tells.headers,
        ),
    }
}

const ASKS_A_PROVIDER: [(Method, &str); 1] = [(Method::POST, "/responses")];

pub struct OnDevice;

impl meh_harness::OnDevice for OnDevice {
    fn among_packages(&self) -> Option<Setup> {
        Some(AMONG_PACKAGES)
    }

    fn gets_to_its_models(
        &self,
        account: &Account,
        provider: Option<&Provider>,
    ) -> Option<GetsToItsModels> {
        if let Account::Provider { .. } = account {
            let place = provider?.apis.get(&Api::Responses)?;
            return Some(GetsToItsModels::ThroughMeh {
                service: ModelService::of_a_provider(place, &ASKS_A_PROVIDER, &[]),
                told: |tells| through_the_door(&Whose::AProviders, tells.address, tells),
            });
        }
        let told: fn(&ToTell<'_>) -> Told = match account {
            Account::ApiKey { .. } => |tells| Told {
                environment: Environment::new(),
                settings: vec![
                    "-c".to_owned(),
                    format!("openai_base_url={}", json!(api_at(tells.address))),
                ],
            },
            Account::ChatGpt { .. } => {
                |tells| through_the_door(&Whose::ThePlans, &api_at(tells.address), tells)
            }
            Account::Provider { .. }
            | Account::Subscription { .. }
            | Account::AgentPlatform { .. }
            | Account::OnDevice { .. } => return None,
        };
        Some(GetsToItsModels::ThroughMeh {
            service: ModelService::of_its_maker(ITS_API, &ASKS, &["client_version"], KeyIn::Bearer),
            told,
        })
    }

    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf> {
        Some(accounts.join("codex"))
    }

    fn folder_in_a_project(&self) -> Option<&'static str> {
        Some(".codex")
    }

    fn own_settings(&self, user: &Path, own: Option<&Path>) -> Option<OwnSettings> {
        Some(OwnSettings {
            file: settings_file(user, own.map(Path::to_owned).or_else(|| given_in(HOME))),
            read: known_servers,
        })
    }

    fn plugins_in(&self, folder: &Path) -> Vec<String> {
        let its = std::fs::read_to_string(folder.join("config.toml")).unwrap_or_default();
        let its: Value = toml::from_str(&its).unwrap_or_default();
        servers::plugins(&its["plugins"], |its| its["enabled"] != false)
    }

    fn additional_account(&self) -> Option<AdditionalAccountKind> {
        Some(AdditionalAccountKind::ChatGptPlan)
    }

    fn denied_home_paths(&self) -> &'static [&'static str] {
        &[".codex/auth.json", ".codex/config.toml"]
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf> {
        let its = |path: &PathBuf| {
            let name = name(path);
            name.starts_with("rollout-") && name.contains(session)
        };
        let years = search.inside(&folder.join("sessions"));
        let days = years
            .iter()
            .flat_map(|year| search.inside(year))
            .flat_map(|month| search.inside(&month));
        let archived = folder.join("archived_sessions");
        days.chain([archived])
            .flat_map(|day| search.inside(&day))
            .filter(its)
            .collect()
    }
}

pub struct Accounts;

impl meh_harness::Accounts for Accounts {
    fn home_variable(&self) -> Option<String> {
        Some(HOME.to_owned())
    }

    fn settings_folder(&self) -> PathBuf {
        folder_from(HOME, ".codex")
    }

    fn sign_in(&self, _: Option<&Path>) -> Vec<String> {
        ["login", "--device-auth"].map(str::to_owned).into()
    }

    fn sign_out(&self, _: Option<&Path>) -> Vec<String> {
        vec!["logout".to_owned()]
    }

    fn seems_signed_in(&self, home: &Path) -> bool {
        let folder = folder_within(home, HOME, ".codex");
        let config = std::fs::read_to_string(folder.join("config.toml")).unwrap_or_default();
        has_another_way_in(&config)
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let folder = own.map_or_else(|| self.settings_folder(), Path::to_owned);
        SignOfASignIn {
            is_kept: folder.join("auth.json").is_file(),
            account: None,
        }
    }

    fn can_run_as_it_is(&self) -> bool {
        true
    }
}

fn settings_file(user: &Path, folder: Option<PathBuf>) -> PathBuf {
    folder
        .unwrap_or_else(|| user.join(".codex"))
        .join("config.toml")
}

fn known_servers(settings: &str) -> Known {
    let settings: Value = toml::from_str(settings).unwrap_or_default();
    Known {
        servers: servers::all(&settings["mcp_servers"], read_server),
        in_folders: servers::folders(&settings)
            .map(|(folder, _)| (folder, vec![]))
            .collect(),
    }
}

fn read_server(entry: &Value) -> Option<(McpServer, BTreeMap<String, String>)> {
    if entry["enabled"] == false {
        return None;
    }
    let Some(url) = text(entry, "url") else {
        return command(entry);
    };
    let named = texts(&entry["env_http_headers"]);
    let token = text(entry, "bearer_token_env_var");
    let token = token.map(|name| ("Authorization".to_owned(), name));
    let unknown = named.into_iter().chain(token).collect();
    Some(address(url, texts(&entry["http_headers"]), unknown))
}

fn has_another_way_in(config: &str) -> bool {
    let config: Value = toml::from_str(config).unwrap_or_default();
    OTHER_WAYS_IN.iter().any(|name| !config[name].is_null())
}

type Spare = (Process, Peer, mpsc::UnboundedReceiver<Incoming>);

fn named(version: Option<Version>) -> String {
    version.map_or_else(
        || plan::UNKNOWN_VERSION.to_owned(),
        |version| version.to_string(),
    )
}

async fn prepare_models_file(
    codex: &ProgramSpec,
    sign_in: &SignInSpec,
    program: &Path,
    socket: &Path,
    path: Option<&str>,
    checking: bool,
) -> Result<Option<PathBuf>, String> {
    if sign_in.plan.is_none() && sign_in.provider.is_none() {
        return Ok(None);
    }
    let home = sign_in
        .home
        .as_deref()
        .ok_or_else(|| "Codex has no folder to keep its models in".to_owned())?;
    let version = named(codex.version);
    match (&sign_in.plan, &sign_in.provider) {
        (Some(of), _) => {
            let token = plan::token_command(program, socket, &of.name);
            plan::prepare(&codex.path, &of.api, &token, home, &version, path, checking).await?;
        }
        (None, Some(_)) => {
            plan::prepare_for_a_provider(&codex.path, home, &version, path).await?;
        }
        (None, None) => return Ok(None),
    }
    Ok(Some(plan::models_file(home, &version)))
}

async fn service_settings(
    codex: &ProgramSpec,
    sign_in: &SignInSpec,
    program: &Path,
    socket: &Path,
    path: Option<&str>,
    checking: bool,
) -> Result<Vec<String>, String> {
    let Some(models) = prepare_models_file(codex, sign_in, program, socket, path, checking).await?
    else {
        return Ok(vec![]);
    };
    let none = BTreeMap::new();
    let headers = sign_in.provider.as_ref().map_or(&none, |its| &its.headers);
    let (whose, api, token) = match (&sign_in.plan, &sign_in.provider) {
        (Some(of), _) => (
            Whose::ThePlans,
            &of.api,
            plan::token_command(program, socket, &of.name),
        ),
        (None, Some(of)) => (
            Whose::AProviders,
            &of.api,
            plan::token_command(program, socket, &of.lent_as),
        ),
        (None, None) => return Ok(vec![]),
    };
    Ok(plan::settings(
        &whose,
        api,
        &Token::From(&token),
        Some(&models),
        headers,
    ))
}

async fn spare(shop: &dyn Shop, sign_in: &SignInSpec, checking: bool) -> Result<Spare, String> {
    let here = std::env::temp_dir();
    let program = shop.ready(Harness::Codex)?;
    let codex = ProgramSpec {
        path: program.path.clone(),
        version: program.version,
    };
    let path = shop.path();
    let door = shop.door();
    let settings = service_settings(
        &codex,
        sign_in,
        door.program,
        door.socket,
        path.as_deref(),
        checking,
    )
    .await?;
    let mut process = session::spawn(
        &codex.path,
        sign_in,
        &here,
        None,
        &settings,
        path.as_deref(),
    )
    .map_err(|e| format!("couldn't start Codex: {e}"))?;
    let (stdout, stdin) = pipes(&mut process)?;
    let (peer, incoming) = rpc::connect(stdout, stdin, Some(param_allowlist::RULES));
    Ok((Process::of(&program, process), peer, incoming))
}

pub struct Probes;

impl ProbesTrait for Probes {
    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async move {
            let (_process, peer, _incoming) = spare(shop, sign_in, true).await?;
            let read = async {
                session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                let account = session::account(&peer, sign_in).await?;
                Ok::<_, SessionError>((account, session::models(&peer).await?))
            };
            read.await.map_err(|error| error.to_string())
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
            let (_process, peer, incoming) = spare(shop, sign_in, false).await?;
            let asking = async {
                session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                let model = sign_in.provider.as_ref().map(|_| model);
                session::ask_once(&peer, incoming, asked, model).await
            };
            asking.await.map_err(|error| error.to_string())
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, meh_harness::Known> {
        Box::pin(async move {
            let (process, peer, _incoming) = spare(shop, sign_in, true).await?;
            let asked = async {
                session::initialize(&peer, None).await?;
                session::what_it_heard(&peer, asks).await
            };
            let known = asked.await.map_err(|error| error.to_string());
            process.end().await;
            known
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

    fn forget<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
        sessions: &'a [String],
    ) -> Reply<'a, Option<Vec<String>>> {
        Box::pin(async move {
            let program = shop.ready(Harness::Codex)?;
            let without_a_key = SignInSpec {
                api_key: None,
                ..sign_in.clone()
            };
            let mut process = session::spawn(
                &program.path,
                &without_a_key,
                &std::env::temp_dir(),
                None,
                &[],
                shop.path().as_deref(),
            )
            .map_err(|error| format!("couldn't start Codex: {error}"))?;
            let (stdout, stdin) = pipes(&mut process)?;
            let (peer, _incoming) = rpc::connect(stdout, stdin, Some(param_allowlist::RULES));
            let process = Process::of(&program, process);
            let forgets = async {
                timeout(FORGETS_WITHIN, session::initialize(&peer, None)).await??;
                let mut gone = vec![];
                for session in sessions {
                    match timeout(FORGETS_WITHIN, session::forget(&peer, session)).await {
                        Ok(Ok(())) => gone.push(session.clone()),
                        Ok(Err(error)) => {
                            tracing::warn!("exception.message" = %error, "Codex keeps a session");
                        }
                        Err(_) => tracing::warn!("Codex took too long to delete a session"),
                    }
                }
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(gone)
            };
            let gone = forgets.await.map_err(|error| error.to_string());
            process.end().await;
            Ok(Some(gone?))
        })
    }

    fn prepare_models<'a>(
        &'a self,
        shop: &'a dyn Shop,
        program: &'a ProgramSpec,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<PathBuf>> {
        Box::pin(async move {
            let door = shop.door();
            let path = shop.path();
            prepare_models_file(
                program,
                sign_in,
                door.program,
                door.socket,
                path.as_deref(),
                false,
            )
            .await
        })
    }

    fn stop(&self) -> meh_harness::Work<()> {
        meh_harness::leaves_nothing_running()
    }

    fn key_check(&self, key: &str) -> Option<KeyCheck> {
        Some(KeyCheck {
            company: "OpenAI",
            url: "https://api.openai.com/v1/models",
            headers: vec![(AUTHORIZATION, format!("Bearer {key}"))],
            refused_with: &[401],
        })
    }
}

struct Vouched {
    by: (PathBuf, Option<Version>),
    settings: Vec<String>,
}

#[derive(Default)]
pub struct Live {
    vouched: tokio::sync::Mutex<Option<Vouched>>,
}

impl Live {
    async fn vouch(
        &self,
        codex: &ProgramSpec,
        sign_in: &SignInSpec,
        meh: &Meh<'_>,
        path: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let mut vouched = self.vouched.lock().await;
        let by = (codex.path.clone(), codex.version);
        if let Some(vouched) = vouched.as_ref().filter(|vouched| vouched.by == by) {
            return Ok(vouched.settings.clone());
        }
        let settings = session::vouch(&codex.path, sign_in, meh, path).await;
        let settings = settings.map_err(|e| format!("couldn't start Codex: {e}"))?;
        *vouched = Some(Vouched {
            by,
            settings: settings.clone(),
        });
        Ok(settings)
    }
}

pub struct Started {
    pub process: Process,
    pub stdout: ChildStdout,
    pub stdin: ChildStdin,
    pub options: Options,
}

impl Live {
    pub async fn start_process(
        &self,
        env: &LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Result<Started, String> {
        let meh = Meh {
            program: &env.program,
            environment,
            servers: spec.servers,
        };
        let path = spec.path.as_deref();
        let mut more = self.vouch(&spec.program, &spec.sign_in, &meh, path).await?;
        more.extend(match spec.told.settings.is_empty() {
            false => spec.told.settings,
            true => {
                let (program, socket) = (&env.program, &env.agent_socket);
                service_settings(&spec.program, &spec.sign_in, program, socket, path, false).await?
            }
        });
        if let (Some(_), Some(path)) = (&spec.commands, path) {
            more.extend(session::keeps_the_path(path));
        }
        let mut process = session::spawn(
            &spec.program.path,
            &spec.sign_in,
            &spec.folder,
            Some(&meh),
            &more,
            path,
        )
        .map_err(|e| format!("couldn't start Codex: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        Ok(Started {
            process: Process::new(process),
            stdout,
            stdin,
            options: Options {
                folder: spec.folder,
                resume: spec.resume,
                choice: spec.choice,
                config: meh.config(),
                skills: spec.skills,
                on_plan: spec.sign_in.plan.is_some(),
                api_key: spec.sign_in.api_key,
            },
        })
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
            let Started {
                process,
                stdout,
                stdin,
                options,
            } = self.start_process(env, spec, environment).await?;
            match Session::start(stdout, stdin, options).await {
                Ok((session, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(Codex { session, process }),
                    outputs,
                }),
                Err(SessionError::Gone) => Ok(LiveStart::SessionGone),
                Err(error) => Err(error.to_string()),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::stub_shop::OneProgram;

    #[tokio::test]
    async fn its_program_is_in_use_for_as_long_as_its_asked() {
        let folder = meh_testing::TestDir::new();
        meh_testing::write_stub_script(&folder, "codex", "exec sleep 60");
        let shop = OneProgram::at(folder.join("codex"));
        let spare = spare(&shop, &SignInSpec::default(), true).await.unwrap();
        assert!(shop.is_in_use());
        spare.0.end().await;
        assert!(!shop.is_in_use());
    }

    #[test]
    fn its_settings_are_where_its_variable_says() {
        let user = Path::new("/home/dana");
        let usual = settings_file(user, None);
        assert_eq!(usual, Path::new("/home/dana/.codex/config.toml"));
        let moved = settings_file(user, Some("/work/codex".into()));
        assert_eq!(moved, Path::new("/work/codex/config.toml"));
    }

    #[test]
    fn one_thats_set_up_without_its_own_sign_in_is_noticed() {
        let codex = has_another_way_in;
        assert!(codex("model = \"gpt\"\nmodel_provider = \"azure\"\n"));
        assert!(codex("cli_auth_credentials_store = \"keyring\"\n"));
        assert!(!codex(
            "model = \"gpt\"\n[profiles.work]\nmodel_provider = \"azure\"\n"
        ));
        assert!(!codex(""));
    }
}
