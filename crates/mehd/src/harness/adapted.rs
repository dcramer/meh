mod accounts;
mod door;
mod limits;
mod on_device;
pub mod probe;
mod probes;
pub mod protocol;
mod session;
mod who;

use super::{LiveEnv, LiveStart};
use crate::{
    internet::Internet,
    ports::Block,
    process::{Process, pipes},
    processes::Environment,
    rpc,
    runner::{AdapterSpec, ProviderSpec, SignInSpec, StartSession},
};
pub use accounts::Accounts;
use door::Door;
use meh_harness::Program;
use meh_proto::profile::Account;
pub use on_device::OnDevice;
use probe::Probe;
pub use probes::Probes;
use protocol::{KEYS_ONLY, Open, Pays, Provider, Server, Start};
use session::{Adapted, NoStart, Paid, Session};
use std::{path::Path, process::Stdio};
use tokio::process::{ChildStdin, ChildStdout, Command};

const FOR: &str = "MEH_FOR";

fn servers(meh: &Path, others: &[String], environment: &Environment) -> Vec<Server> {
    let one = |name: &str, args: &[&str]| Server {
        name: name.to_owned(),
        command: meh.to_owned(),
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        environment: environment.clone().into_iter().collect(),
    };
    let others = others.iter().map(|name| one(name, &["mcp", name]));
    [one("meh", &["mcp"])].into_iter().chain(others).collect()
}

async fn opens(
    its: ProviderSpec,
    internet: Internet,
    in_a_sandbox: bool,
) -> Result<(Door, Provider), String> {
    let (id, name, models) = (its.id.clone(), its.name.clone(), its.offers.clone());
    let apis = its.apis.clone();
    let failed = |error: std::io::Error| format!("couldn't lead to {name}: {error}");
    let block = match in_a_sandbox {
        true => Block::of_this_sandbox().map_err(failed)?,
        false => None,
    };
    let door = Door::open(its, internet, block).await.map_err(failed)?;
    let provider = Provider {
        id,
        name,
        apis: door.leads_to(&apis),
        word: door.word().to_owned(),
        models,
    };
    Ok((door, provider))
}

fn pays(sign_in: &SignInSpec, adapter: &AdapterSpec) -> Option<Pays> {
    if sign_in.provider.is_some() || adapter.protocol <= KEYS_ONLY {
        return None;
    }
    Some(match (sign_in.as_it_is, &sign_in.who) {
        (true, Some(Account::OnDevice { way })) => Pays::AsItIs {
            way: Some(way.clone()),
            on_a_plan: sign_in.on_plan,
        },
        (true, _) => Pays::AsItIs {
            way: None,
            on_a_plan: sign_in.on_plan,
        },
        (false, _) => Pays::SignIn,
    })
}

struct Runs {
    process: Process,
    stdout: ChildStdout,
    stdin: ChildStdin,
    door: Option<Door>,
    provider: Option<Provider>,
}

async fn runs(
    adapter: &AdapterSpec,
    provider: Option<&ProviderSpec>,
    internet: Internet,
    asked_for: &str,
    folder: &Path,
    environment: &Environment,
) -> Result<Runs, String> {
    let name = &adapter.name;
    let (door, provider) = match provider.cloned() {
        Some(provider) => {
            let (door, provider) = opens(provider, internet, adapter.in_a_sandbox).await?;
            (Some(door), Some(provider))
        }
        None => (None, None),
    };
    let failed = |error: std::io::Error| format!("couldn't start {name}'s adapter: {error}");
    let mut process = Command::new(&adapter.command)
        .args(&adapter.args)
        .envs(environment)
        .env(FOR, asked_for)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    rpc::log_errors(name, &mut process);
    let (stdout, stdin) = pipes(&mut process)?;
    Ok(Runs {
        process: Process::new(process),
        stdout,
        stdin,
        door,
        provider,
    })
}

pub(crate) async fn start(
    env: &LiveEnv,
    internet: Internet,
    adapter: AdapterSpec,
    spec: StartSession,
    environment: Environment,
) -> Result<LiveStart, String> {
    let internet = match adapter.in_a_sandbox {
        true => Internet::through_a_sandboxes_door(),
        false => internet,
    };
    let provider = spec.sign_in.provider.as_ref();
    let folder = &spec.folder;
    let its = runs(
        &adapter,
        provider,
        internet,
        "session",
        folder,
        &environment,
    )
    .await?;
    let pays = pays(&spec.sign_in, &adapter);
    let paid = Paid {
        by: pays.is_some().then(|| spec.sign_in.clone()),
        adapter: adapter.clone(),
    };
    let start = Start {
        protocol: adapter.protocol.max(KEYS_ONLY),
        program: spec.program.path,
        folder: spec.folder,
        keeps_in: adapter.keeps_in,
        session: spec.resume,
        choice: (&spec.choice).into(),
        provider: its.provider,
        pays,
        servers: servers(&env.program, &spec.servers, &environment),
        skills: spec.skills,
    };
    let (host, thread) = (env.host.clone(), spec.thread);
    let may_go_on = Box::new(move || host.finished_a_step(thread));
    let started = Session::start(paid, its.stdout, its.stdin, &start, may_go_on).await;
    Ok(match started {
        Ok((session, outputs)) => LiveStart::Started {
            agent: Box::new(Adapted {
                session,
                process: its.process,
                _door: its.door,
            }),
            outputs,
        },
        Err(NoStart::NotSignedIn) => LiveStart::NotSignedIn,
        Err(NoStart::SessionGone) => LiveStart::SessionGone,
        Err(NoStart::Because(why)) => LiveStart::Failed(why),
    })
}

pub struct Probing {
    pub probe: Probe,
    process: Process,
    _door: Option<Door>,
    _program: Program,
}

impl Probing {
    pub async fn begin(
        adapter: &AdapterSpec,
        sign_in: Option<&SignInSpec>,
        program: Program,
        internet: Internet,
        environment: &Environment,
    ) -> Result<Self, String> {
        let folder = std::env::temp_dir();
        let provider = sign_in.and_then(|its| its.provider.as_ref());
        let its = runs(adapter, provider, internet, "probe", &folder, environment).await?;
        let open = Open {
            protocol: adapter.protocol.max(KEYS_ONLY),
            program: program.path.clone(),
            keeps_in: adapter.keeps_in.clone(),
            provider: its.provider,
            pays: sign_in.and_then(|its| pays(its, adapter)),
        };
        let probe = Probe::open(adapter, its.stdout, its.stdin, &open).await?;
        Ok(Self {
            probe,
            process: its.process,
            _door: its.door,
            _program: program,
        })
    }

    pub async fn end(self) {
        self.process.end().await;
    }
}
