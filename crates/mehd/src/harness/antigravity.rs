mod limits;
mod session;
mod terms;
mod translator;

use super::{
    AlsoTakes, KeyCheck, LiveEnv, LiveHarness, LiveStart, OneShotShop, Probes as ProbesTrait,
    SignOfASignIn, Source,
};
use crate::{
    adapter::{
        Asks, Inspected, Known, Looks, NotStarted, Reply,
        sessions::{self, Search, starts_with},
        settings_folder,
        skills::in_packs,
    },
    process::{Process, pipes},
    processes::Environment,
    rpc::{self, Incoming, Peer, RpcError},
    runner::{SignInSpec, StartSession},
    search_path,
};
use meh_link::release::Version;
use meh_proto::{profile::Harness, quota::Reading, skills::Skill};
use reqwest::Client;
use session::{Antigravity, Made, Meh, Options, Session, SessionError};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;
use translator::SIGN_IN_NEEDED;

const HARNESS: Harness = Harness::Antigravity;
const ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE: Version = Version::new(1, 5, 28);

pub struct OnDevice;

impl super::OnDevice for OnDevice {
    fn oldest(&self) -> Version {
        ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE
    }

    fn source(&self) -> Source {
        Source::Google
    }

    fn home_variable(&self) -> Option<&'static str> {
        None
    }

    fn settings_folder(&self) -> PathBuf {
        crate::home::home_folder().join(".gemini")
    }

    fn clean_settings(&self) -> io::Result<()> {
        session::remove_hooks(&self.settings_folder())
    }

    fn sign_in(&self) -> &'static [&'static str] {
        &["acp", "--login"]
    }

    fn sign_out(&self) -> &'static str {
        "logout"
    }

    fn seems_signed_in(&self) -> bool {
        self.settings_folder().join("antigravity-cli").is_dir()
    }

    fn sign_of_a_sign_in(&self, own: Option<&Path>) -> SignOfASignIn {
        let folder = own.map_or_else(|| self.settings_folder(), Path::to_owned);
        let cli = folder.join("antigravity-cli");
        let is_kept = cli.join("antigravity-oauth-token").is_file()
            || cli.join("jetski_state.pbtxt").is_file();
        SignOfASignIn {
            is_kept,
            account: None,
        }
    }

    fn also_takes(&self) -> Option<AlsoTakes> {
        Some(AlsoTakes::CloudProject)
    }

    fn can_run_as_it_is(&self) -> bool {
        false
    }

    fn has_one_account_a_device(&self) -> bool {
        true
    }

    fn records(&self, search: &Search, folder: &Path, session: &str) -> Vec<PathBuf> {
        let kinds = ["conversations", "brain"];
        let kinds = kinds.map(|kind| folder.join("antigravity-cli").join(kind));
        let all = kinds.iter().flat_map(|kind| search.inside(kind));
        all.filter(|path| starts_with(path, session)).collect()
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
        shop: &OneShotShop,
        sign_in: &SignInSpec,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Incoming>), String> {
        let here = std::env::temp_dir();
        let program = shop.programs.ready(HARNESS)?;
        let path = search_path::latest().map(|(_, value)| value);
        let mut process = session::spawn(&program.path, sign_in, &here, None, path.as_deref())
            .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        let (peer, incoming) = rpc::connect(stdout, stdin, Some(terms::RULES));
        let spare = Self {
            process: Some(Process::new(process)),
            peer,
            settings: settings_folder(HARNESS, sign_in),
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
            if let Some(session) = session {
                sessions::forget(HARNESS, &settings, &session);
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

#[derive(Default)]
pub struct Probes;

impl ProbesTrait for Probes {
    fn inspect<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Inspected> {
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

    fn skills<'a>(
        &'a self,
        _: &'a OneShotShop,
        _: &'a SignInSpec,
        looks: &'a Looks,
    ) -> Reply<'a, Vec<Skill>> {
        Box::pin(async { Ok(in_packs(&looks.packs)) })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
        asked: &'a str,
    ) -> Reply<'a, String> {
        Box::pin(async move {
            let (mut spare, incoming) = Spare::start(shop, sign_in)?;
            let asking = async {
                session::initialize(&spare.peer, sign_in).await?;
                session::ask_once(&spare.peer, incoming, asked, &spare.session).await
            };
            let said = asking.await.map_err(|error| error.to_string());
            spare.leaves_nothing().await;
            said
        })
    }

    fn what_it_heard<'a>(
        &'a self,
        _: &'a OneShotShop,
        _: &'a SignInSpec,
        _: &'a Asks,
    ) -> Reply<'a, Known> {
        Box::pin(async { Err("Antigravity can't say what it heard".to_owned()) })
    }

    fn limits<'a>(
        &'a self,
        shop: &'a OneShotShop,
        sign_in: &'a SignInSpec,
    ) -> Reply<'a, Option<Vec<Reading>>> {
        Box::pin(async move {
            if !limits::has_any(sign_in) {
                return Ok(None);
            }
            let program = shop.programs.ready(HARNESS)?;
            limits::ask(&program.path).await.map(Some)
        })
    }

    fn key_check(&self, http: &Client, key: &str) -> KeyCheck {
        KeyCheck {
            company: "Google",
            asked: http
                .get("https://generativelanguage.googleapis.com/v1beta/models")
                .header("x-goog-api-key", key),
            refused_with: &[400, 401, 403],
        }
    }
}

#[derive(Default)]
pub(crate) struct Live;

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let hooked = session::install_hooks(&settings_folder(HARNESS, &spec.sign_in));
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
            };
            match Session::start(stdout, stdin, options).await {
                Ok((session, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(Antigravity { session, process }),
                    outputs,
                }),
                Err(SessionError::Rpc(RpcError::Refused(SIGN_IN_NEEDED, ..))) => {
                    Ok(LiveStart::NotSignedIn)
                }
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
    use super::*;
    use tokio::{io::duplex, process::Command};

    const SESSION: &str = "ec33ebf9-0cba-4100-8142-c61503f6c587";

    #[tokio::test]
    async fn a_session_nobody_asked_for_is_gone_even_when_the_answer_never_came() {
        let settings = meh_testing::Folder::new();
        let kept = settings.join("antigravity-cli/conversations");
        std::fs::create_dir_all(&kept).unwrap();
        let file = kept.join(format!("{SESSION}.db"));
        std::fs::write(&file, "").unwrap();
        let process = Command::new("sleep").arg("60").process_group(0).spawn();
        let (ours, _theirs) = duplex(64);
        let (reader, writer) = tokio::io::split(ours);
        let spare = Spare {
            process: Some(Process::new(process.unwrap())),
            peer: rpc::connect(reader, writer, Some(terms::RULES)).0,
            settings: settings.to_path_buf(),
            session: SESSION.to_owned().into(),
        };
        drop(spare);
        meh_testing::until(async || file.exists(), |is_there| !is_there).await;
    }

    #[test]
    fn sign_of_a_sign_in_notices_token_or_state_file() {
        use crate::harness::OnDevice as _;
        let folder = meh_testing::Folder::new();
        let cli = folder.join("antigravity-cli");
        std::fs::create_dir_all(&cli).unwrap();
        assert!(!OnDevice.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
        let token = cli.join("antigravity-oauth-token");
        std::fs::write(&token, "token").unwrap();
        assert!(OnDevice.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
        std::fs::remove_file(&token).unwrap();
        assert!(!OnDevice.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
        std::fs::write(cli.join("jetski_state.pbtxt"), "state").unwrap();
        assert!(OnDevice.sign_of_a_sign_in(Some(folder.as_path())).is_kept);
    }
}
