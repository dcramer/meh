use super::{KeyCheck, Runs, Shop, SignOfASignIn, Source, Starting};
use crate::{
    adapter::{
        Inspected, Looks, NotSignedIn, NotStarted, Reply, Running, SignIn,
        acp::SIGN_IN_NEEDED,
        acp_session::{self, Antigravity, Meh, Options, Session, SessionError},
        sessions::{self, Search, starts_with},
        skills::in_packs,
        terms,
    },
    process::{Process, pipes},
    rpc::{self, Incoming, Peer, RpcError},
};
use meh_link::release::Version;
use meh_proto::{profile::Harness, skills::Skill};
use reqwest::Client;
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;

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
        acp_session::remove_hooks(&self.settings_folder())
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

type Spare = (Process, Peer, mpsc::UnboundedReceiver<Incoming>);

fn spare(shop: &Shop, sign_in: &SignIn) -> Result<Spare, String> {
    let here = std::env::temp_dir();
    let program = shop.programs.ready(HARNESS)?;
    let mut process = acp_session::spawn(&program, sign_in, &here, None)
        .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
    let (stdout, stdin) = pipes(&mut process)?;
    let (peer, incoming) = rpc::connect(stdout, stdin, Some(terms::ANTIGRAVITY));
    Ok((Process::new(process), peer, incoming))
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
            let hooked = acp_session::install_hooks(&sign_in.settings_folder(HARNESS));
            hooked.map_err(|e| format!("couldn't add meh's hooks to Antigravity: {e}"))?;
            let meh = Meh {
                program: &shop.door.program,
                environment,
                servers: shop.host.servers(launch.thread),
            };
            let mut process = acp_session::spawn(&program, &sign_in, &launch.folder, Some(&meh))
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
            let (process, peer, _incoming) = spare(shop, sign_in)?;
            let read = async {
                acp_session::initialize(&peer, sign_in).await?;
                acp_session::inspect(&peer, sign_in).await
            };
            let (account, models, session) = read.await.map_err(|error| error.to_string())?;
            process.end().await;
            if let Some(session) = session {
                sessions::forget(HARNESS, &sign_in.settings_folder(HARNESS), &session);
            }
            Ok((account, models))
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
            let (process, peer, incoming) = spare(shop, sign_in)?;
            let asking = async {
                acp_session::initialize(&peer, sign_in).await?;
                acp_session::ask_once(&peer, incoming, asked).await
            };
            let (said, session) = asking.await.map_err(|error| error.to_string())?;
            process.end().await;
            sessions::forget(HARNESS, &sign_in.settings_folder(HARNESS), &session);
            Ok(said)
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
