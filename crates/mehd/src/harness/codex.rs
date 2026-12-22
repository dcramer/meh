mod plan;
mod session;
mod terms;
mod translator;

use super::{
    AlsoTakes, KeyCheck, LiveEnv, LiveHarness, LiveStart, OneShotShop, Probes as ProbesTrait,
    SignOfASignIn, Source, folder_from, given_in,
    model_service::{GetsToItsModels, KeyIn, ModelService, ToTell, Told},
    servers::{self, Known, OwnSettings, address, command, text, texts},
};
use crate::{
    adapter::{
        self, Asks, Inspected, Looks, NotStarted, Reply,
        sessions::{Search, name},
    },
    install::npm::{Package, Setup},
    process::{Process, pipes},
    processes::Environment,
    rpc::{self, Incoming, Peer},
    runner::{ProgramSpec, SignInSpec, StartSession},
    search_path,
};
use axum::http::Method;
use meh_link::{release::Version, shared::McpServer};
use meh_proto::{
    profile::{Account, Harness},
    quota::Reading,
    skills::Skill,
};
use reqwest::Client;
use serde_json::{Value, json};
use session::{Codex, Meh, Options, Session, SessionError};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;

const HOME: &str = "CODEX_HOME";
const OTHER_WAYS_IN: [&str; 2] = ["model_provider", "cli_auth_credentials_store"];

static PACKAGE: Package = Package {
    name: "@openai/codex",
    for_system: |name, version, system| (name.to_owned(), format!("{version}-{system}")),
    program: |folder| {
        let mut systems = std::fs::read_dir(folder.join("vendor")).ok()?.flatten();
        Some(systems.next()?.path().join("bin/codex"))
    },
    setup: Setup {
        scope: "@openai",
        about: "codex/package.json",
        version: "version",
    },
};

const KEY_INSIDE: &str = "MEH_MODELS_KEY";
static MODELS: ModelService = ModelService {
    host: "api.openai.com",
    asks: &[
        (Method::GET, "/v1/models"),
        (Method::GET, "/v1/responses"),
        (Method::POST, "/v1/responses"),
        (Method::POST, "/v1/responses/compact"),
        (Method::POST, "/v1/alpha/search"),
        (Method::POST, "/v1/images/edits"),
        (Method::POST, "/v1/images/generations"),
        (Method::POST, "/v1/memories/trace_summarize"),
    ],
    may_add: &["client_version"],
    key_in: KeyIn::Bearer,
};

fn api_inside() -> String {
    format!("{}/v1", MODELS.over_http())
}

pub struct OnDevice;

impl super::OnDevice for OnDevice {
    fn extension(&self) -> &'static str {
        include_str!("../../../meh-extensions/extensions/codex/plugin.json")
    }

    fn oldest(&self) -> Version {
        Version::new(0, 150, 0)
    }

    fn source(&self) -> Source {
        Source::Npm(&PACKAGE)
    }

    fn model_service(&self) -> Option<&'static ModelService> {
        Some(&MODELS)
    }

    fn gets_to_its_models(&self, account: &Account) -> Option<GetsToItsModels> {
        let told: fn(&ToTell<'_>) -> Told = match account {
            Account::ApiKey { .. } => |_| Told {
                environment: Environment::new(),
                settings: vec![
                    "-c".to_owned(),
                    format!("openai_base_url={}", json!(api_inside())),
                ],
            },
            Account::ChatGpt { .. } => |tells| Told {
                environment: Environment::from([(
                    KEY_INSIDE.to_owned(),
                    tells.placeholder.to_owned(),
                )]),
                settings: plan::settings(
                    &api_inside(),
                    &plan::Token::In(KEY_INSIDE),
                    tells.models_file,
                ),
            },
            Account::Subscription { .. }
            | Account::AgentPlatform { .. }
            | Account::OnDevice { .. } => return None,
        };
        Some(GetsToItsModels::ThroughMeh {
            service: &MODELS,
            told,
        })
    }

    fn models_file(&self, sign_in: &SignInSpec, version: Option<Version>) -> Option<PathBuf> {
        let home = sign_in.plan.as_ref().and(sign_in.home.as_ref())?;
        Some(plan::models_file(home, &named(version)))
    }

    fn home_variable(&self) -> Option<&'static str> {
        Some(HOME)
    }

    fn settings_folder(&self) -> PathBuf {
        folder_from(HOME, ".codex")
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

    fn sign_in(&self, _: Option<&Path>) -> Vec<String> {
        ["login", "--device-auth"].map(str::to_owned).into()
    }

    fn sign_out(&self) -> &'static str {
        "logout"
    }

    fn seems_signed_in(&self) -> bool {
        let folder = self.settings_folder();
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

    fn also_takes(&self) -> Option<AlsoTakes> {
        Some(AlsoTakes::ChatGptPlan)
    }

    fn can_run_as_it_is(&self) -> bool {
        true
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
    let top = config.lines().take_while(|line| !line.starts_with('['));
    let mut names = top.filter_map(|line| Some(line.split_once('=')?.0.trim()));
    names.any(|name| OTHER_WAYS_IN.contains(&name))
}

type Spare = (Process, Peer, mpsc::UnboundedReceiver<Incoming>);

fn named(version: Option<Version>) -> String {
    version.map_or_else(|| "0.0.0".to_owned(), |version| version.to_string())
}

async fn plan_settings(
    codex: &ProgramSpec,
    sign_in: &SignInSpec,
    program: &Path,
    socket: &Path,
    path: Option<&str>,
    checking: bool,
) -> Result<Vec<String>, String> {
    let (Some(of), Some(home)) = (&sign_in.plan, &sign_in.home) else {
        return Ok(vec![]);
    };
    let version = named(codex.version);
    let token = plan::token_command(program, socket, &of.name);
    plan::prepare(&codex.path, &of.api, &token, home, &version, path, checking).await?;
    Ok(plan::settings(
        &of.api,
        &plan::Token::From(&token),
        Some(&plan::models_file(home, &version)),
    ))
}

async fn spare(shop: &OneShotShop, sign_in: &SignInSpec, checking: bool) -> Result<Spare, String> {
    let here = std::env::temp_dir();
    let codex = shop.programs.ready(Harness::Codex)?;
    let codex = ProgramSpec {
        path: codex.path,
        version: codex.version,
    };
    let path = search_path::latest().map(|(_, value)| value);
    let settings = plan_settings(
        &codex,
        sign_in,
        &shop.door.program,
        shop.door.socket(),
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
    let (peer, incoming) = rpc::connect(stdout, stdin, Some(terms::RULES));
    Ok((Process::new(process), peer, incoming))
}

#[derive(Default)]
pub struct Probes;

impl ProbesTrait for Probes {
    fn inspect<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Inspected> {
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

    fn skills<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>> {
        Box::pin(async move {
            let (_process, peer, _incoming) = spare(shop, sign_in, true).await?;
            let read = async {
                session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                session::skills_in(&peer, &looks.folder, &looks.packs).await
            };
            read.await.map_err(|error| error.to_string())
        })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let (_process, peer, incoming) = spare(shop, sign_in, false).await?;
            let asking = async {
                session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                session::ask_once(&peer, incoming, asked).await
            };
            asking.await.map_err(|error| error.to_string())
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        asks: &'a Asks,
    ) -> Reply<'a, adapter::Known> {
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

    fn limits<'a>(
        &'a self,
        _: &'a OneShotShop,
        _: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>> {
        adapter::says_its_limits_as_it_works()
    }

    fn key_check(&self, http: &Client, key: &str) -> KeyCheck {
        KeyCheck {
            company: "OpenAI",
            asked: http
                .get("https://api.openai.com/v1/models")
                .bearer_auth(key),
            refused_with: &[401],
        }
    }
}

struct Vouched {
    by: (PathBuf, Option<Version>),
    settings: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Live {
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

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let meh = Meh {
                program: &env.program,
                environment,
                servers: spec.servers,
            };
            let path = spec.path.as_deref();
            let mut more = self.vouch(&spec.program, &spec.sign_in, &meh, path).await?;
            more.extend(match spec.told.is_nothing() {
                false => spec.told.settings,
                true => {
                    let (program, socket) = (&env.program, &env.agent_socket);
                    plan_settings(&spec.program, &spec.sign_in, program, socket, path, false)
                        .await?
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
            let process = Process::new(process);
            let options = Options {
                folder: spec.folder,
                resume: spec.resume,
                choice: spec.choice,
                config: meh.config(),
                skills: spec.skills,
                on_plan: spec.sign_in.plan.is_some(),
                api_key: spec.sign_in.api_key,
            };
            match Session::start(stdout, stdin, options).await {
                Ok((session, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(Codex { session, process }),
                    outputs,
                }),
                Err(error) => match NotStarted::from(error) {
                    NotStarted::SessionGone => Ok(LiveStart::SessionGone),
                    NotStarted::Because(why) => Ok(LiveStart::Failed(why)),
                },
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{has_another_way_in, settings_file};
    use std::path::Path;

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
