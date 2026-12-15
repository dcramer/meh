//! One program: `mehd` runs in the background, `meh` is what people and agents type.

use clap::Parser;
use meh_telemetry::Environment;
use mehd::{
    cli::{self, Cli, Run},
    config::{self, Config},
    daemon::Daemon,
    moving, service, update,
};
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(command) = cli.command {
        // It may start the daemon, which reads the environment itself.
        return cli::run(command);
    }
    // SAFETY: nothing else is running yet.
    let environment = unsafe { Environment::take() };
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
    match runtime.block_on(run(cli.run, environment)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mehd: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(
    run: Run,
    environment: Environment,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Asked for first, so stopping it while it starts works too.
    let (mut terminate, mut interrupt) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    // Asked before anything replaces it, because after that Linux calls it deleted.
    let own = std::env::current_exe()?;
    service::not_as_root()?;
    let home = config::home();
    let mut config = Config::load(&home)?;
    let telemetry = meh_telemetry::start("mehd", &environment, config.sentry_dsn.as_deref());
    if run.gateway {
        config.become_gateway(&home, run.listen)?;
    }
    if let Some(address) = &run.join {
        cli::join(&home, &mut config, address, run.code.as_ref()).await?;
    }
    let daemon = match Daemon::start(home.clone()).await {
        Ok(daemon) => daemon,
        Err(error) => {
            tracing::error!("exception.message" = %error, "couldn't start");
            if moving::give_up(&home).await {
                drop(telemetry);
                return Err(update::start_over(&own, &environment).into());
            }
            return Err(error);
        }
    };
    if let (Some(gateway), Some(code)) = (&daemon.gateway, run.code) {
        gateway.offer(code);
    }
    tracing::info!("ready");
    let updates = update::can_replace(&own);
    enum Next {
        Stop,
        Update(update::Ready),
        Again,
    }
    let next = tokio::select! {
        _ = terminate.recv() => Next::Stop,
        _ = interrupt.recv() => Next::Stop,
        ready = daemon.updated(), if updates => Next::Update(ready),
        () = moving::start_again() => Next::Again,
    };
    tracing::info!("stopping");
    daemon.stop().await;
    match next {
        Next::Update(ready) => {
            tracing::info!("starting again as {}", ready.version);
            // This process turns into the new one, so nothing after this would be sent.
            drop(telemetry);
            Err(update::become_new(&ready, &own, &environment).into())
        }
        Next::Again => {
            drop(telemetry);
            Err(update::start_over(&own, &environment).into())
        }
        Next::Stop => Ok(()),
    }
}
