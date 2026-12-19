use super::{KeyCheck, Runs, Shop, SignOfASignIn, Source, Starting, folder_from};
use crate::{
    adapter::{
        Inspected, Looks, NotStarted, Reply, Running, SignIn,
        codex_session::{self, Codex, Meh, Options, Session, SessionError},
        plan,
        sessions::{Search, name},
        terms,
    },
    install::{
        Program,
        npm::{Package, Setup},
    },
    process::{Process, pipes},
    rpc::{self, Incoming, Peer},
};
use meh_link::release::Version;
use meh_proto::{profile::Harness, skills::Skill};
use reqwest::Client;
use std::path::{Path, PathBuf};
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

pub struct OnDevice;

impl super::OnDevice for OnDevice {
    fn oldest(&self) -> Version {
        Version::new(0, 150, 0)
    }

    fn source(&self) -> Source {
        Source::Npm(&PACKAGE)
    }

    fn home_variable(&self) -> Option<&'static str> {
        Some(HOME)
    }

    fn settings_folder(&self) -> PathBuf {
        folder_from(HOME, ".codex")
    }

    fn sign_in(&self) -> &'static [&'static str] {
        &["login", "--device-auth"]
    }

    fn sign_out(&self) -> &'static str {
        "logout"
    }

    fn seems_signed_in(&self) -> bool {
        let folder = self.settings_folder();
        let config = std::fs::read_to_string(folder.join("config.toml")).unwrap_or_default();
        folder.join("auth.json").is_file() || has_another_way_in(&config)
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

fn has_another_way_in(config: &str) -> bool {
    let top = config.lines().take_while(|line| !line.starts_with('['));
    let mut names = top.filter_map(|line| Some(line.split_once('=')?.0.trim()));
    names.any(|name| OTHER_WAYS_IN.contains(&name))
}

struct Vouched {
    by: (PathBuf, Option<Version>),
    settings: Vec<String>,
}

#[derive(Default)]
pub struct Runner {
    vouched: tokio::sync::Mutex<Option<Vouched>>,
}

type Spare = (Process, Peer, mpsc::UnboundedReceiver<Incoming>);

async fn spare(shop: &Shop, sign_in: &SignIn, checking: bool) -> Result<Spare, String> {
    let here = std::env::temp_dir();
    let codex = shop.programs.ready(Harness::Codex)?;
    let settings = plan_settings(&codex, sign_in, checking).await?;
    let mut process = codex_session::spawn(&codex.path, sign_in, &here, None, &settings)
        .map_err(|e| format!("couldn't start Codex: {e}"))?;
    let (stdout, stdin) = pipes(&mut process)?;
    let (peer, incoming) = rpc::connect(stdout, stdin, Some(terms::CODEX));
    Ok((Process::new(process), peer, incoming))
}

async fn plan_settings(
    codex: &Program,
    sign_in: &SignIn,
    checking: bool,
) -> Result<Vec<String>, String> {
    let (Some(of), Some(home)) = (&sign_in.plan, &sign_in.home) else {
        return Ok(vec![]);
    };
    let version = codex.version.map(|version| version.to_string());
    let version = version.unwrap_or_else(|| "0.0.0".to_owned());
    plan::prepare(&codex.path, &version, sign_in, checking).await?;
    Ok(plan::settings(of, Some(&plan::models_file(home, &version))))
}

impl Runner {
    async fn vouch(
        &self,
        codex: &Program,
        sign_in: &SignIn,
        meh: &Meh<'_>,
    ) -> Result<Vec<String>, String> {
        let mut vouched = self.vouched.lock().await;
        let by = (codex.path.clone(), codex.version);
        if let Some(vouched) = vouched.as_ref().filter(|vouched| vouched.by == by) {
            return Ok(vouched.settings.clone());
        }
        let settings = codex_session::vouch(&codex.path, sign_in, meh).await;
        let settings = settings.map_err(|e| format!("couldn't start Codex: {e}"))?;
        *vouched = Some(Vouched {
            by,
            settings: settings.clone(),
        });
        Ok(settings)
    }
}

impl Runs for Runner {
    fn start<'a>(&'a self, shop: &'a Shop, starting: Starting) -> Reply<'a, Running, NotStarted> {
        Box::pin(async move {
            let Starting {
                launch,
                sign_in,
                program,
                environment,
            } = starting;
            let meh = Meh {
                program: &shop.door.program,
                environment,
                servers: shop.host.servers(launch.thread),
            };
            let codex = &program.path;
            let mut more = self.vouch(&program, &sign_in, &meh).await?;
            more.extend(plan_settings(&program, &sign_in, false).await?);
            let mut process =
                codex_session::spawn(codex, &sign_in, &launch.folder, Some(&meh), &more)
                    .map_err(|e| format!("couldn't start Codex: {e}"))?;
            let (stdout, stdin) = pipes(&mut process)?;
            let process = Process::new(process);
            let options = Options {
                folder: launch.folder,
                resume: launch.resume,
                choice: launch.choice,
                config: meh.config(),
                skills: shop.host.skills(launch.thread).await,
                on_plan: sign_in.plan.is_some(),
                api_key: sign_in.api_key,
            };
            let (session, outputs) = Session::start(stdout, stdin, options).await?;
            Ok((Box::new(Codex { session, process }) as _, outputs))
        })
    }

    fn inspect<'a>(&'a self, shop: &'a Shop, sign_in: &'a SignIn) -> Reply<'a, Inspected> {
        Box::pin(async move {
            let (_process, peer, _incoming) = spare(shop, sign_in, true).await?;
            let read = async {
                codex_session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                let account = codex_session::account(&peer, sign_in).await?;
                Ok::<_, SessionError>((account, codex_session::models(&peer).await?))
            };
            read.await.map_err(|error| error.to_string())
        })
    }

    fn skills<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>> {
        Box::pin(async move {
            let (_process, peer, _incoming) = spare(shop, sign_in, true).await?;
            let read = async {
                codex_session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                codex_session::skills_in(&peer, &looks.folder, &looks.packs).await
            };
            read.await.map_err(|error| error.to_string())
        })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let (_process, peer, incoming) = spare(shop, sign_in, false).await?;
            let asking = async {
                codex_session::initialize(&peer, sign_in.api_key.as_deref()).await?;
                codex_session::ask_once(&peer, incoming, asked).await
            };
            asking.await.map_err(|error| error.to_string())
        })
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

#[cfg(test)]
mod tests {
    use super::has_another_way_in;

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
