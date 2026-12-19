mod session;
mod terms;
mod translator;

use super::{AlsoTakes, KeyCheck, Runs, Shop, SignOfASignIn, Source, Starting};
use crate::{
    adapter::{
        Asks, Inspected, Known, Looks, NotSignedIn, NotStarted, Reply, Running, SignIn,
        sessions::{self, Search, starts_with},
        skills::in_packs,
    },
    process::{Process, pipes},
    rpc::{self, Incoming, Peer, RpcError},
};
use meh_link::release::Version;
use meh_proto::{profile::Harness, skills::Skill};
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

    fn sign_of_a_sign_in(&self, _: Option<&Path>) -> SignOfASignIn {
        SignOfASignIn::default()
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

#[derive(Default)]
pub struct Runner;

struct Spare {
    process: Option<Process>,
    peer: Peer,
    settings: PathBuf,
    session: Made,
}

impl Spare {
    fn start(
        shop: &Shop,
        sign_in: &SignIn,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Incoming>), String> {
        let here = std::env::temp_dir();
        let program = shop.programs.ready(HARNESS)?;
        let mut process = session::spawn(&program, sign_in, &here, None)
            .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
        let (stdout, stdin) = pipes(&mut process)?;
        let (peer, incoming) = rpc::connect(stdout, stdin, Some(terms::RULES));
        let spare = Self {
            process: Some(Process::new(process)),
            peer,
            settings: sign_in.settings_folder(HARNESS),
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

impl Runs for Runner {
    fn start<'a>(&'a self, shop: &'a Shop, starting: Starting) -> Reply<'a, Running, NotStarted> {
        Box::pin(async move {
            let Starting {
                launch,
                sign_in,
                program,
                environment,
            } = starting;
            let hooked = session::install_hooks(&sign_in.settings_folder(HARNESS));
            hooked.map_err(|e| format!("couldn't add meh's hooks to Antigravity: {e}"))?;
            let meh = Meh {
                program: &shop.door.program,
                environment,
                servers: shop.host.servers(launch.thread),
            };
            let mut process = session::spawn(&program, &sign_in, &launch.folder, Some(&meh))
                .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
            let (stdout, stdin) = pipes(&mut process)?;
            let process = Process::new(process);
            let options = Options {
                folder: launch.folder,
                resume: launch.resume,
                choice: launch.choice,
                servers: meh.mcp_servers(),
                skills: shop.host.skills(launch.thread).await,
                sign_in,
            };
            match Session::start(stdout, stdin, options).await {
                Ok((session, outputs)) => {
                    Ok((Box::new(Antigravity { session, process }) as _, outputs))
                }
                Err(SessionError::Rpc(RpcError::Refused(SIGN_IN_NEEDED, ..))) => {
                    Ok(NotSignedIn::running())
                }
                Err(error) => Err(error.into()),
            }
        })
    }

    fn inspect<'a>(&'a self, shop: &'a Shop, sign_in: &'a SignIn) -> Reply<'a, Inspected> {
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

    fn skills<'a>(&'a self, _: &'a Shop, _: &'a SignIn, looks: &'a Looks) -> Reply<'a, Vec<Skill>> {
        Box::pin(async { Ok(in_packs(&looks.packs)) })
    }

    fn answer_once<'a>(
        &'a self,
        shop: &'a Shop,
        sign_in: &'a SignIn,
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

    fn what_it_heard<'a>(&'a self, _: &'a Shop, _: &'a SignIn, _: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async { Err("Antigravity can't say what it heard".to_owned()) })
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::duplex, process::Command};

    const SESSION: &str = "ec33ebf9-0cba-4100-8142-c61503f6c587";

    #[tokio::test]
    async fn a_session_nobody_asked_for_is_gone_even_when_the_answer_never_came() {
        let settings = std::env::temp_dir().join(format!("meh-agy-{:x}", rand::random::<u64>()));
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
            settings: settings.clone(),
            session: SESSION.to_owned().into(),
        };
        drop(spare);
        meh_testing::until(async || file.exists(), |is_there| !is_there).await;
        std::fs::remove_dir_all(settings).unwrap();
    }
}
