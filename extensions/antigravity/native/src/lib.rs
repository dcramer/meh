mod limits;
mod param_allowlist;
mod session;
mod translator;

use meh_harness::{
    Accounts as AccountsTrait, AdditionalAccountKind, Asks, Inspected, KeyCheck, Known, LiveEnv,
    LiveHarness, LiveStart, Native, NotStarted, OnDevice as OnDeviceTrait, Probes as ProbesTrait,
    Reply, Shop, SignInSpec, SignOfASignIn, Source, StartSession, ToolLoading,
    process::{Process, pipes},
    processes::Environment,
    rpc::{self, Incoming, Peer, RpcError},
    sessions::{self, Files, Search, starts_with},
};
use meh_link::release::Version;
use meh_proto::{profile::Harness, quota::Reading};
use reqwest::header::HeaderName;
use serde_json::{Map, Value};
use session::{Antigravity, Made, Meh, Options, Session, SessionError};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;
use translator::SIGN_IN_NEEDED;

pub const AGENT: Native = Native {
    of: Harness::Antigravity,
    on_device: || Box::new(OnDevice),
    accounts: || Box::new(Accounts),
    probes: || Arc::new(Probes),
    live: || Box::new(Live),
};

const HARNESS: Harness = Harness::Antigravity;
const FOLDER: &str = ".gemini";
const ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE: Version = Version::new(1, 5, 28);

pub struct OnDevice;

impl OnDeviceTrait for OnDevice {
    fn source(&self) -> Source {
        Source::Google {
            oldest: ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE,
        }
    }

    fn tool_meta(&self, loading: ToolLoading) -> Option<Map<String, Value>> {
        match loading {
            ToolLoading::Eager => Some(Map::from_iter([(
                "antigravity/alwaysLoad".to_owned(),
                Value::Bool(true),
            )])),
            ToolLoading::Default => None,
        }
    }

    fn shows_server_instructions(&self) -> bool {
        false
    }

    fn instructions_in_a_project(&self) -> Option<&'static str> {
        Some("GEMINI.md")
    }

    fn folder_of_mehs_own(&self, accounts: &Path) -> Option<PathBuf> {
        Some(accounts.join("antigravity").join(FOLDER))
    }

    fn clean_settings(&self) -> io::Result<()> {
        session::remove_hooks(&Accounts.settings_folder())
    }

    fn additional_account(&self) -> Option<AdditionalAccountKind> {
        Some(AdditionalAccountKind::CloudProject)
    }

    fn denied_home_paths(&self) -> &'static [&'static str] {
        &[
            ".gemini/antigravity-cli/antigravity-oauth-token",
            ".gemini/antigravity-cli/antigravity-oauth-token-unified",
            ".gemini/antigravity-cli/jetski_state.pbtxt",
            ".gemini/antigravity-cli/conversations",
            ".gemini/oauth_creds.json",
        ]
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf> {
        let kinds = ["conversations", "brain"];
        let kinds = kinds.map(|kind| folder.join("antigravity-cli").join(kind));
        let all = kinds.iter().flat_map(|kind| search.inside(kind));
        all.filter(|path| starts_with(path, session)).collect()
    }
}

fn has_token_file(folder: &Path) -> bool {
    let cli = folder.join("antigravity-cli");
    cli.join("antigravity-oauth-token").is_file()
        || cli.join("antigravity-oauth-token-unified").is_file()
}

pub struct Accounts;

impl AccountsTrait for Accounts {
    fn home_variable(&self) -> Option<String> {
        None
    }

    fn settings_folder(&self) -> PathBuf {
        meh_harness::home_folder().join(FOLDER)
    }

    fn home_for_a_command(&self, folder: &Path) -> Option<(String, PathBuf)> {
        let is_kept_by_the_system = cfg!(target_os = "macos") || !has_token_file(folder);
        let home = folder.ends_with(FOLDER).then(|| folder.parent())??;
        (!is_kept_by_the_system).then(|| ("HOME".to_owned(), home.to_owned()))
    }

    fn sign_in(&self, folder: Option<&Path>) -> Vec<String> {
        let folder = folder.map(|folder| folder.display().to_string());
        let folder = folder.map(|folder| ["--gemini-dir".to_owned(), folder]);
        let asks = ["acp", "--login"].map(str::to_owned);
        asks.into_iter()
            .chain(folder.into_iter().flatten())
            .collect()
    }

    fn sign_out(&self, _: Option<&Path>) -> Vec<String> {
        vec!["logout".to_owned()]
    }

    fn seems_signed_in(&self, _: &Path) -> bool {
        false
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let folder = own.map_or_else(|| self.settings_folder(), Path::to_owned);
        let is_kept =
            has_token_file(&folder) || folder.join("antigravity-cli/jetski_state.pbtxt").is_file();
        SignOfASignIn {
            is_kept,
            account: None,
        }
    }

    fn can_run_as_it_is(&self) -> bool {
        false
    }

    fn has_one_account_a_device(&self) -> bool {
        true
    }
}

struct Spare {
    process: Option<Process>,
    peer: Peer,
    settings: PathBuf,
    session: Made,
}

impl Spare {
    fn start(
        shop: &dyn Shop,
        sign_in: &SignInSpec,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Incoming>), String> {
        let here = std::env::temp_dir();
        let program = shop.ready(HARNESS)?;
        let path = shop.path();
        let mut process = session::spawn(&program.path, sign_in, &here, None, path.as_deref())
            .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        let (peer, incoming) = rpc::connect(stdout, stdin, Some(param_allowlist::RULES));
        let spare = Self {
            process: Some(Process::of(&program, process)),
            peer,
            settings: sign_in.folder(&Accounts),
            session: Made::new(),
        };
        Ok((spare, incoming))
    }

    fn leaves_nothing(&mut self) -> impl Future<Output = ()> + Send + use<> {
        let process = self.process.take();
        let (settings, session) = (self.settings.clone(), self.session.take());
        async move {
            if let Some(process) = process {
                process.end().await;
            }
            if let Some(session) = session
                && let Err(error) = sessions::forget(&OnDevice, &settings, &session)
            {
                tracing::warn!("exception.message" = %error, "couldn't delete a session that was just to ask");
            }
        }
    }
}

impl Drop for Spare {
    fn drop(&mut self) {
        if self.process.is_some()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(self.leaves_nothing());
        }
    }
}

pub struct Probes;

impl ProbesTrait for Probes {
    fn inspect<'a>(&'a self, shop: &'a dyn Shop, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async move {
            let (mut spare, _incoming) = Spare::start(shop, sign_in)?;
            let read = async {
                session::initialize(&spare.peer, sign_in).await?;
                session::inspect(&spare.peer, sign_in, &spare.session).await
            };
            let found = read.await.map_err(|error| error.to_string());
            spare.leaves_nothing().await;
            found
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
            let (mut spare, incoming) = Spare::start(shop, sign_in)?;
            let asking = async {
                session::initialize(&spare.peer, sign_in).await?;
                session::ask_once(&spare.peer, incoming, asked, model, &spare.session).await
            };
            let said = asking.await.map_err(|error| error.to_string());
            spare.leaves_nothing().await;
            said
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        _: &'a dyn Shop,
        _: &'a SignInSpec,
        _: &'a Asks,
    ) -> Reply<'a, Known> {
        Box::pin(async { Err("Antigravity can't say what it heard".to_owned()) })
    }

    fn limits<'a>(
        &'a self,
        shop: &'a dyn Shop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>> {
        Box::pin(async move {
            let Some(folder) = limits::folder(sign_in) else {
                return Ok(None);
            };
            let home = Accounts.home_for_a_command(folder);
            let program = shop.ready(HARNESS)?;
            limits::ask(&program.path, home, shop.path())
                .await
                .map(Some)
        })
    }

    fn files_of<'a>(
        &'a self,
        _: &'a dyn Shop,
        _: &'a SignInSpec,
        _: &'a str,
    ) -> Reply<'a, Option<Files>> {
        meh_harness::its_files_are_known()
    }

    fn stop(&self) -> meh_harness::Work<()> {
        meh_harness::leaves_nothing_running()
    }

    fn key_check(&self, key: &str) -> Option<KeyCheck> {
        Some(KeyCheck {
            company: "Google",
            url: "https://generativelanguage.googleapis.com/v1beta/models",
            headers: vec![(HeaderName::from_static("x-goog-api-key"), key.to_owned())],
            refused_with: &[400, 401, 403],
        })
    }
}

pub struct Live;

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let hooked = session::install_hooks(&spec.sign_in.folder(&Accounts));
            hooked.map_err(|e| format!("couldn't add meh's hooks to Antigravity: {e}"))?;
            let meh = Meh {
                program: &env.program,
                environment,
                servers: spec.servers,
            };
            let mut process = session::spawn(
                &spec.program.path,
                &spec.sign_in,
                &spec.folder,
                Some(&meh),
                spec.path.as_deref(),
            )
            .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
            let (stdout, stdin) = pipes(&mut process)?;
            let process = Process::new(process);
            let options = Options {
                folder: spec.folder,
                resume: spec.resume,
                choice: spec.choice,
                servers: meh.mcp_servers(),
                skills: spec.skills,
                sign_in: spec.sign_in,
                cost_baseline: spec.counted.all.cost_micros,
            };
            match Session::start(stdout, stdin, options).await {
                Ok((session, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(Antigravity {
                        session,
                        process,
                        helpers: env.program.clone(),
                    }),
                    outputs,
                }),
                Err(SessionError::Rpc(RpcError::Refused(SIGN_IN_NEEDED, ..))) => {
                    Ok(LiveStart::NotSignedIn)
                }
                Err(error) => match NotStarted::from(error) {
                    NotStarted::SessionGone => Ok(LiveStart::SessionGone),
                    NotStarted::Because(why) => Err(why),
                },
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_harness::stub_shop::OneProgram;
    use tokio::{io::duplex, process::Command};

    const SESSION: &str = "ec33ebf9-0cba-4100-8142-c61503f6c587";

    #[tokio::test]
    async fn its_program_is_in_use_for_as_long_as_its_asked() {
        let folder = meh_testing::TestDir::new();
        meh_testing::write_stub_script(&folder, "antigravity", "exec sleep 60");
        let shop = OneProgram::at(folder.join("antigravity"));
        let sign_in = SignInSpec {
            home: Some(folder.join("account")),
            ..SignInSpec::default()
        };
        let (mut spare, _incoming) = Spare::start(&shop, &sign_in).unwrap();
        assert!(shop.is_in_use());
        spare.leaves_nothing().await;
        assert!(!shop.is_in_use());
    }

    #[tokio::test]
    async fn a_session_nobody_asked_for_is_gone_even_when_the_answer_never_came() {
        let settings = meh_testing::TestDir::new();
        let kept = settings.join("antigravity-cli/conversations");
        std::fs::create_dir_all(&kept).unwrap();
        let file = kept.join(format!("{SESSION}.db"));
        std::fs::write(&file, "").unwrap();
        let process = Command::new("sleep").arg("60").process_group(0).spawn();
        let (ours, _theirs) = duplex(64);
        let (reader, writer) = tokio::io::split(ours);
        let spare = Spare {
            process: Some(Process::new(process.unwrap())),
            peer: rpc::connect(reader, writer, Some(param_allowlist::RULES)).0,
            settings: settings.to_path_buf(),
            session: SESSION.to_owned().into(),
        };
        drop(spare);
        meh_testing::until(async || file.exists(), |is_there| !is_there).await;
    }

    #[test]
    fn signing_in_goes_to_the_folder_it_runs_in() {
        let folder = OnDevice.folder_of_mehs_own(Path::new("/accounts")).unwrap();
        assert_eq!(
            Accounts.sign_in(Some(&folder)),
            [
                "acp",
                "--login",
                "--gemini-dir",
                "/accounts/antigravity/.gemini"
            ]
        );
    }

    #[test]
    fn artifact_folders_declares_antigravity_brain() {
        assert_eq!(
            meh_proto::extension::Agent::built_in(Harness::Antigravity)
                .unwrap()
                .artifact_folders(),
            ["antigravity-cli/brain"]
        );
    }

    #[test]
    fn sign_of_a_sign_in_notices_token_or_state_file() {
        let folder = meh_testing::TestDir::new();
        let cli = folder.join("antigravity-cli");
        std::fs::create_dir_all(&cli).unwrap();
        assert!(!Accounts.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
        for name in [
            "antigravity-oauth-token",
            "antigravity-oauth-token-unified",
            "jetski_state.pbtxt",
        ] {
            let file = cli.join(name);
            std::fs::write(&file, "kept").unwrap();
            assert!(Accounts.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
            std::fs::remove_file(&file).unwrap();
            assert!(!Accounts.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
        }
    }

    #[test]
    fn home_for_a_command_only_sets_home_when_folder_has_its_own_token() {
        let root = meh_testing::TestDir::new();
        let home = root.join("antigravity");
        let folder = home.join(FOLDER);
        let cli = folder.join("antigravity-cli");
        std::fs::create_dir_all(&cli).unwrap();
        assert_eq!(Accounts.home_for_a_command(&folder), None);
        std::fs::write(cli.join("jetski_state.pbtxt"), "state").unwrap();
        assert_eq!(Accounts.home_for_a_command(&folder), None);
        for name in ["antigravity-oauth-token", "antigravity-oauth-token-unified"] {
            let token = cli.join(name);
            std::fs::write(&token, "token").unwrap();
            if cfg!(target_os = "macos") {
                assert_eq!(Accounts.home_for_a_command(&folder), None);
            } else {
                assert_eq!(
                    Accounts.home_for_a_command(&folder),
                    Some(("HOME".to_owned(), home.clone()))
                );
            }
            std::fs::remove_file(&token).unwrap();
        }
    }
}
