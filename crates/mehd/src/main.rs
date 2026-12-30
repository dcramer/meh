#[cfg(all(target_os = "linux", target_env = "musl"))]
mod allocator;

use meh_daemon_common::{
    config::{self, Config},
    home::is_because_another_runs,
    ports,
    update::{
        self,
        rollback::{self, Trial},
    },
};
use meh_link::release::{Version, unsupported_os_message};
use mehd::{
    cli::{self, Begin, Run},
    daemon::Daemon,
    gateway_transfer::{self, move_out},
    harness::LiveHarnesses,
    log::Log,
    open_files,
    runner::{
        collector,
        server::{self, Part, RunnerArgs},
    },
    search_path, service,
};
use std::{process::ExitCode, time::Duration};
use tokio::signal::unix::{SignalKind, signal};

const BEFORE_STARTING_AGAIN: Duration = Duration::from_secs(2);

fn main() -> ExitCode {
    if let Some(why) = unsupported_os_message() {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    open_files::lets_a_mac_open_enough();
    let begin = cli::begin(std::env::args_os().collect());
    let asked = match begin {
        Begin::Service(asked) => asked,
        Begin::Runner(args) => {
            return match run_a_runner(args) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("mehd runner: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Begin::Done(code) => return code,
    };
    collector::collect_what_has_ended();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("mehd: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(asked)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mehd: {error}");
            if !is_because_another_runs(&*error) {
                let _ = config::home().keep_failure(&error.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

fn run_a_runner(args: RunnerArgs) -> Result<ExitCode, Box<dyn std::error::Error + Send + Sync>> {
    match args.part {
        Part::Starts => println!("{}", collector::start(&args)?),
        Part::Collects => collector::collect(&args)?,
        Part::SuperviseSandbox => collector::supervise_sandbox(&args)?,
        Part::Runs | Part::RunsOnStdin => {
            let mut runtime = tokio::runtime::Builder::new_multi_thread();
            let runtime = runtime.enable_all().build()?;
            let leaves = runtime.block_on(server::run(args, LiveHarnesses::default()))?;
            return Ok(leaves.exit_code().into());
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn run(run: Run) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (mut terminate, mut interrupt) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    let own = std::env::current_exe()?.canonicalize()?;
    service::not_as_root()?;
    ports::take_what_was_handed_on()?;
    let home = config::home();
    let only_one = home.claim().await?;
    rollback::finish_rollback(&home)?;
    let trial = Trial::resume(&home);
    let started = Config::load(&home);
    let holds = started.as_ref().map_or(Ok(()), Config::hold_its_port);
    let log = Log::of(&home);
    log.swap_when_full();
    let telemetry = meh_telemetry::start_logging_to("mehd", log);
    tracing::info!("starting");
    if let Err(error) = holds {
        tracing::warn!("exception.message" = %error, "couldn't take its port yet");
    }
    let go_back = |did: &str| {
        let trial = trial.as_ref()?;
        only_one.is_forgotten();
        Some(update::roll_back(trial, &home, &own, did))
    };
    let close_and_go_back = |did: &str| {
        let _is_on_trial = trial.as_ref()?;
        Some(update::restart_to_roll_back(&own, did))
    };
    let told = update::rollback_reason();
    if let Some(did) = told.or_else(|| trial.as_ref().and_then(Trial::is_hopeless))
        && let Some(error) = go_back(&did)
    {
        return Err(error.into());
    }
    let mut config = match started {
        Ok(config) => config,
        Err(error) => {
            let did = format!("couldn't start: {error}");
            return Err(go_back(&did).unwrap_or(error).into());
        }
    };
    if run.gateway {
        config.become_gateway(&home, cli::Listen::named(&run.listen)?)?;
    }
    if let Some(address) = &run.join {
        cli::join(&home, &mut config, address, run.code.as_ref()).await?;
    }
    search_path::ask_with(own.clone());
    let start = tokio::spawn(Daemon::start(home.clone()));
    let started = start.await.unwrap_or_else(|_| Err("it crashed".into()));
    ports::close_unused();
    let daemon = match started {
        Ok(daemon) => daemon,
        Err(error) => {
            if let Some(error) = close_and_go_back(&format!("couldn't start: {error}")) {
                return Err(error.into());
            }
            meh_telemetry::report!(error, "couldn't start");
            if move_out::roll_back(&home) || gateway_transfer::roll_back(&home).await {
                drop(telemetry);
                return Err(update::restart(&own).into());
            }
            return Err(error);
        }
    };
    if let (Some(gateway), Some(code)) = (&daemon.gateway, run.code) {
        gateway.offer(code);
    }
    let _ = home.forget_failure();
    only_one.is_ready();
    tracing::info!("ready");
    meh_telemetry::event("start mehd").tell();
    let updates = update::can_replace(&own);
    enum Next {
        Stop,
        Update(Version),
        Again,
        GoBack(String),
        Broken,
    }
    let next = tokio::select! {
        biased;
        () = daemon.broken() => Next::Broken,
        _ = terminate.recv() => Next::Stop,
        _ = interrupt.recv() => Next::Stop,
        version = daemon.updated(&own), if updates => Next::Update(version),
        () = gateway_transfer::restart_requested() => Next::Again,
        did = daemon.proven(trial.as_ref()) => Next::GoBack(did),
    };
    let next = match next {
        Next::Update(version) => tokio::select! {
            biased;
            _ = terminate.recv() => Next::Stop,
            _ = interrupt.recv() => Next::Stop,
            () = daemon.finishes_sign_ins() => Next::Update(version),
        },
        next => next,
    };
    tracing::info!("stopping");
    meh_telemetry::event(match &next {
        Next::Update(_) => "update mehd",
        _ => "stop mehd",
    })
    .with(
        "error.type",
        matches!(next, Next::Broken).then_some("crashed"),
    )
    .tell();
    let _begins_nothing = match next {
        Next::Broken | Next::Again => {
            daemon.stop().await;
            None
        }
        Next::Update(_) | Next::GoBack(_) => Some(daemon.stop_once_signed_in(true).await),
        Next::Stop => Some(daemon.stop_once_signed_in(false).await),
    };
    if !matches!(next, Next::Broken) {
        daemon.finishes_answers().await;
    }
    if let (Next::Stop | Next::Again, Some(trial)) = (&next, &trial) {
        trial.was_stopped(&home);
    }
    match next {
        Next::Update(version) => {
            tracing::info!("starting again as {version}");
            drop(telemetry);
            Err(update::restart(&own).into())
        }
        Next::Again => {
            drop(telemetry);
            Err(gateway_transfer::restart(&own).into())
        }
        Next::Broken => {
            tracing::error!("starting again, because a crash left something locked");
            drop(telemetry);
            tokio::select! {
                _ = terminate.recv() => Ok(()),
                _ = interrupt.recv() => Ok(()),
                () = tokio::time::sleep(BEFORE_STARTING_AGAIN) => Err(update::restart(&own).into()),
            }
        }
        Next::GoBack(did) => match close_and_go_back(&did) {
            Some(error) => Err(error.into()),
            None => Ok(()),
        },
        Next::Stop => {
            ports::stop_listening();
            Ok(())
        }
    }
}
