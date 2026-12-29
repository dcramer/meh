mod commanded;
mod commands;
pub(crate) mod devices;
mod logs;
mod manual;
mod out;
mod plumbing;
mod reach;
mod sending;
mod service;
mod setup;
mod standing;
mod updates;

pub use commands::{Cli, Command, Listen, Run, Service};
pub use reach::with_itself;
pub use setup::join;

use crate::{
    cli_error::{CliError, Result},
    runner::server::{Part, RunnerArgs},
};
use clap::{Parser, error::ErrorKind};
use out::Out;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::ExitCode,
};

const INTERRUPTED: i32 = 130;

pub enum Begin {
    Service(Run),
    Runner(RunnerArgs),
    Done(ExitCode),
}

pub fn begin(args: Vec<OsString>) -> Begin {
    let program = args.first().map(Path::new).and_then(Path::file_stem);
    let is_meh = program.is_some_and(|name| name == "meh");
    if args.len() < 2 && (!is_meh || is_started_by_launchd_under_its_old_name()) {
        return Begin::Service(Run::default());
    }
    if let Some(runner) = read_runner(&args) {
        return Begin::Runner(runner);
    }
    let out = Out::new(args.iter().any(|arg| arg == "--json"), is_meh);
    let ended = if let Some(command) = plumbing::read(&args) {
        plumbing::run(command)
    } else if is_meh {
        match Cli::try_parse_from(&args) {
            Ok(cli) => dispatch(cli.command, out),
            Err(error) => out.not_run(&error),
        }
    } else {
        match Service::try_parse_from(&args) {
            Ok(service) => return Begin::Service(service.run),
            Err(error) if is_command(&args[1], &error) => Err(no_commands()),
            Err(error) => out.not_run(&error),
        }
    };
    Begin::Done(match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => out.problem(&problem),
    })
}

fn read_runner(args: &[OsString]) -> Option<RunnerArgs> {
    if args.get(1).and_then(|arg| arg.to_str()) != Some("runner") {
        return None;
    }
    let mut home = None;
    let mut id = None;
    let mut program = None;
    let mut door = None;
    let mut part = Part::Runs;
    let mut i = 2;
    while i < args.len() {
        match args[i].to_str() {
            Some("--home") if i + 1 < args.len() => {
                home = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            Some("--id") if i + 1 < args.len() => {
                id = Some(args[i + 1].to_string_lossy().into_owned());
                i += 2;
            }
            Some("--program") if i + 1 < args.len() => {
                program = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            Some("--door") if i + 1 < args.len() => {
                door = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            Some("--detach") => {
                part = Part::Starts;
                i += 1;
            }
            Some("--collect") => {
                part = Part::Collects;
                i += 1;
            }
            Some("--room") => {
                part = Part::HoldsRoom;
                i += 1;
            }
            Some("--on-stdin") => {
                part = Part::RunsOnStdin;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(RunnerArgs {
        home: home?,
        id: id?,
        program: program?,
        door,
        part,
    })
}

fn is_command(first: &OsStr, error: &clap::Error) -> bool {
    let is_flag = first.as_encoded_bytes().starts_with(b"-");
    error.kind() == ErrorKind::UnknownArgument && !is_flag
}

fn no_commands() -> CliError {
    CliError::usage("mehd takes no commands. Everything you type is meh").hint("meh --help")
}

fn is_started_by_launchd_under_its_old_name() -> bool {
    let label = std::env::var("XPC_SERVICE_NAME");
    let is_ours = label.is_ok_and(|label| label == crate::service::LABEL);
    is_ours && std::os::unix::process::parent_id() == 1
}

fn dispatch(command: Option<Command>, out: Out) -> Result<()> {
    runtime()?.block_on(perform(command, out))
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.enable_all().build()
}

async fn perform(command: Option<Command>, out: Out) -> Result<()> {
    match command {
        None => standing::show(out).await,
        Some(Command::Device { what }) => devices::run(what, out).await,
        Some(Command::Status) => standing::status(out).await,
        Some(Command::Doctor { device, report }) => {
            tokio::select! {
                done = devices::doctor(device.as_deref(), report, out) => done,
                _ = tokio::signal::ctrl_c() => std::process::exit(INTERRUPTED),
            }
        }
        Some(Command::Logs { follow, lines }) => logs::show(follow, lines, out).await,
        Some(Command::Update {
            device,
            all,
            check,
            from,
        }) => {
            if let Some(from) = from {
                return sending::send(&from, out).await;
            }
            let wanted = match (device, all) {
                (Some(device), _) => updates::Whose::Named(device),
                (None, true) => updates::Whose::All,
                (None, false) => updates::Whose::Own,
            };
            updates::run(wanted, check, out).await
        }
        Some(Command::Start | Command::Restart) => service::start(out).await,
        Some(Command::Stop) => service::stop(out),
        Some(Command::Audit { limit }) => logs::audit(limit, out).await,
        Some(Command::Setup { what: None }) => help(&["setup".to_owned()], out),
        Some(Command::Setup { what: Some(what) }) => setup::run(what, out).await,
        Some(Command::Help { topic }) => help(&topic, out),
    }
}

fn help(topic: &[String], out: Out) -> Result<()> {
    let words = topic.iter().map(String::as_str);
    let args = std::iter::once("meh").chain(words).chain(["--help"]);
    match Cli::try_parse_from(args) {
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            out.say(error.to_string().trim_end());
            Ok(())
        }
        _ => {
            let text = format!("meh has no command called {}", topic.join(" "));
            Err(CliError::usage(text).hint("meh --help"))
        }
    }
}

fn confirm(question: &str, yes: bool) -> Result<bool> {
    use std::io::{IsTerminal, stdin};
    if yes {
        return Ok(true);
    }
    if !stdin().is_terminal() {
        let why = "this needs a yes, and there's no terminal to ask in";
        return Err(CliError::usage(why).hint("the same command with --yes"));
    }
    eprint!("{question}. Continue? [y/N] ");
    let mut answer = String::new();
    stdin().read_line(&mut answer)?;
    let is_yes = matches!(answer.trim().to_lowercase().as_str(), "y" | "yes");
    if !is_yes {
        eprintln!("Nothing changed.");
    }
    Ok(is_yes)
}
