mod account_parser;
mod accounts;
#[cfg(test)]
mod acp_bridge_tests;
mod checks;
mod credential_proxy;
mod limits;
mod on_device;
pub mod probe;
mod probes;
pub mod protocol;
mod session;

use super::{LiveEnv, LiveStart};
use crate::{
    habitat::sandbox::restrict_macos_keychain_lookups,
    process::{Process, ProcessTracker},
    processes::Environment,
    rpc,
    runner::{AdapterSpec, ProviderSpec, SignInSpec, StartSession},
};
pub use accounts::Accounts;
pub(crate) use credential_proxy::{Door, TokenLookup};
use meh_daemon_common::{internet::Internet, ports::Block};
use meh_harness::Program;
use meh_proto::profile::Account;
pub use on_device::OnDevice;
use probe::Probe;
pub use probes::Probes;
use protocol::{Before, KEYS_ONLY, Open, Pays, Provider, Server, Start};
pub use session::Ends;
use session::{Adapted, NoStart, Paid, Session};
use std::{path::Path, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{ChildStdin, ChildStdout, Command},
};

const FOR: &str = "MEH_FOR";

fn servers(meh: &Path, others: &[String], environment: &Environment) -> Vec<Server> {
    let one = |name: &str, args: &[&str]| Server {
        name: name.to_owned(),
        command: meh.to_owned(),
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        environment: environment.clone().into_iter().collect(),
    };
    let others = others.iter().map(|name| one(name, &["mcp", name]));
    [one(meh_link::servers::MEH, &["mcp"])]
        .into_iter()
        .chain(others)
        .collect()
}

async fn opens(
    its: ProviderSpec,
    internet: Internet,
    in_a_sandbox: bool,
    lookup: Option<TokenLookup>,
) -> Result<(Door, Provider), String> {
    let (id, name, models) = (its.id.clone(), its.name.clone(), its.offers.clone());
    let apis = its.apis.clone();
    let failed = |error: std::io::Error| format!("couldn't lead to {name}: {error}");
    let block = match in_a_sandbox {
        true => Block::of_this_sandbox().map_err(failed)?,
        false => None,
    };
    let live_lookup = if in_a_sandbox || its.delivery == meh_harness::ProviderDelivery::SandboxProxy
    {
        None
    } else {
        lookup
    };
    let door = Door::open_live(its, internet, block, live_lookup)
        .await
        .map_err(failed)?;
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
    if !sign_in.as_it_is {
        let folder = sign_in.kept_in.clone();
        return Some(Pays::SignedIn { folder });
    }
    let way = match &sign_in.who {
        Some(Account::OnDevice { way }) => Some(way.clone()),
        _ => None,
    };
    let on_a_plan = sign_in.on_plan;
    Some(Pays::Local { way, on_a_plan })
}

struct Runs {
    process: Process,
    stdout: ChildStdout,
    stdin: ChildStdin,
    door: Option<Door>,
    provider: Option<Provider>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "it carries the launch and its tracker"
)]
async fn runs(
    adapter: &AdapterSpec,
    provider: Option<&ProviderSpec>,
    internet: Internet,
    asked_for: &str,
    folder: &Path,
    environment: &Environment,
    lookup: Option<TokenLookup>,
    processes: &ProcessTracker,
) -> Result<Runs, String> {
    let name = &adapter.name;
    let (door, provider) = match provider.cloned() {
        Some(provider) => {
            let (door, provider) = opens(provider, internet, adapter.in_a_sandbox, lookup).await?;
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
    let process = Process::new(process);
    processes.track(&process);
    let (stdout, stdin) = process.pipes()?;
    Ok(Runs {
        process,
        stdout,
        stdin,
        door,
        provider,
    })
}

pub(crate) async fn start(
    env: &LiveEnv,
    adapter: AdapterSpec,
    spec: StartSession,
    environment: Environment,
    lookup: Option<TokenLookup>,
) -> Result<LiveStart, String> {
    let internet = match adapter.in_a_sandbox {
        true => Internet::through_sandbox_proxy(),
        false => Internet::usual(),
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
        lookup,
        &env.processes,
    )
    .await?;
    let process = Arc::new(its.process);
    let line = Line {
        reader: its.stdout,
        writer: its.stdin,
        ends: Box::new(move || {
            let process = process.clone();
            Box::pin(async move {
                process.end().await;
            })
        }),
    };
    let leads = its.door.zip(its.provider);
    speaks(env, adapter, spec, line, leads, &environment).await
}

pub struct Line<R, W> {
    pub reader: R,
    pub writer: W,
    pub ends: Ends,
}

pub async fn speaks(
    env: &LiveEnv,
    adapter: AdapterSpec,
    spec: StartSession,
    line: Line<impl AsyncRead + Unpin + Send + 'static, impl AsyncWrite + Unpin + Send + 'static>,
    leads: Option<(Door, Provider)>,
    environment: &Environment,
) -> Result<LiveStart, String> {
    let (door, provider) = leads.unzip();
    let pays = pays(&spec.sign_in, &adapter);
    let paid = Paid {
        by: pays.is_some().then(|| spec.sign_in.clone()),
        adapter: adapter.clone(),
    };
    let knows_more = adapter.protocol > KEYS_ONLY;
    let before = knows_more.then_some(Before {
        used: spec.counted,
        plans_nothing: spec.has_no_plans,
    });
    let start = Start {
        protocol: adapter.protocol.max(KEYS_ONLY),
        program: spec.program.path,
        folder: spec.folder,
        keeps_in: adapter.keeps_in,
        session: spec.resume.clone(),
        choice: (&spec.choice).into(),
        provider,
        pays,
        servers: servers(&env.program, &spec.servers, environment),
        skills: spec.skills,
        title: spec.title.filter(|_| knows_more),
        before: before.filter(|_| spec.resume.is_some()),
    };
    let (host, thread) = (env.host.clone(), spec.thread);
    let may_go_on = Box::new(move || host.finished_a_step(thread));
    let started = Session::start(paid, line.reader, line.writer, &start, may_go_on).await;
    if started.is_err() {
        (line.ends)().await;
    }
    match started {
        Ok((session, outputs)) => Ok(LiveStart::Started {
            agent: Box::new(Adapted {
                session,
                ends: line.ends,
                _door: door,
            }),
            outputs,
        }),
        Err(NoStart::NotSignedIn) => Ok(LiveStart::NotSignedIn),
        Err(NoStart::SessionGone) => Ok(LiveStart::SessionGone),
        Err(NoStart::Because(why)) => Err(why),
    }
}

fn away(adapter: &AdapterSpec) -> Result<AdapterSpec, String> {
    let command = adapter.command.display().to_string();
    let all = [command].into_iter().chain(adapter.args.iter().cloned());
    let mut all = restrict_macos_keychain_lookups(all.collect()).into_iter();
    let command = all.next().ok_or("its adapter has no command")?;
    Ok(AdapterSpec {
        command: command.into(),
        args: all.collect(),
        ..adapter.clone()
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
        let looks_at_one = sign_in.is_some_and(|its| its.kept_in.is_some());
        let apart = looks_at_one.then(|| away(adapter)).transpose()?;
        let adapter = apart.as_ref().unwrap_or(adapter);
        let provider = sign_in.and_then(|its| its.provider.as_ref());
        let its = runs(
            adapter,
            provider,
            internet,
            "probe",
            &folder,
            environment,
            None,
            &Default::default(),
        )
        .await?;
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
