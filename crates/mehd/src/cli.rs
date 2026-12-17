mod commands;
mod completions;
mod devices;
mod follow;
mod lists;
mod logs;
mod manual;
mod out;
mod plumbing;
mod reach;
mod setup;
mod standing;
mod start;
mod threads;
mod updates;

pub use commands::{Cli, Command, Run, Service};
pub use setup::join;

use crate::problem::{Problem, Result};
use clap::{Parser, error::ErrorKind};
use out::Out;
use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::ExitCode,
};

pub enum Begin {
    Service(Run),
    Done(ExitCode),
}

pub fn begin(args: Vec<OsString>) -> Begin {
    let program = args.first().map(Path::new).and_then(Path::file_stem);
    let is_meh = program.is_some_and(|name| name == "meh");
    if let Some(code) = completions::answer(&args) {
        return Begin::Done(code);
    }
    if args.len() < 2 && (!is_meh || is_started_by_launchd_under_its_old_name()) {
        return Begin::Service(Run::default());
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

fn is_command(first: &OsStr, error: &clap::Error) -> bool {
    let is_flag = first.as_encoded_bytes().starts_with(b"-");
    error.kind() == ErrorKind::UnknownArgument && !is_flag
}

fn no_commands() -> Problem {
    Problem::usage("mehd takes no commands. Everything you type is meh").hint("meh --help")
}

fn is_started_by_launchd_under_its_old_name() -> bool {
    let label = std::env::var("XPC_SERVICE_NAME");
    let is_ours = label.is_ok_and(|label| label == crate::service::LABEL);
    is_ours && std::os::unix::process::parent_id() == 1
}

fn dispatch(command: Option<Command>, out: Out) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(perform(command, out))
}

async fn perform(command: Option<Command>, out: Out) -> Result<()> {
    match command {
        None => standing::show(out).await,
        Some(Command::Thread { what }) => threads::run(what, out).await,
        Some(Command::Project { .. }) => lists::projects(out).await,
        Some(Command::Profile { .. }) => lists::profiles(out).await,
        Some(Command::Connector { .. }) => lists::connectors(out).await,
        Some(Command::Device { what }) => devices::run(what, out).await,
        Some(Command::Status) => standing::status(out).await,
        Some(Command::Doctor { device, report }) => {
            devices::doctor(device.as_deref(), report, out).await
        }
        Some(Command::Logs { follow, lines }) => logs::show(follow, lines, out).await,
        Some(Command::Update {
            device,
            all,
            check,
            yes,
            from,
        }) => {
            if let Some(from) = from {
                return updates::send(device.as_deref(), &from, out).await;
            }
            let wanted = match (device, all) {
                (Some(device), _) => updates::Whose::Named(device),
                (None, true) => updates::Whose::All,
                (None, false) => updates::Whose::Own,
            };
            updates::run(wanted, check, yes, out).await
        }
        Some(Command::Start | Command::Restart) => setup::start(out).await,
        Some(Command::Stop) => setup::stop(out),
        Some(Command::Audit { limit }) => logs::audit(limit, out).await,
        Some(Command::Setup { what: None }) => help(&["setup".to_owned()], out),
        Some(Command::Setup { what: Some(what) }) => setup::run(what, out).await,
        Some(Command::Completions { shell }) => completions::print(&shell),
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
            Err(Problem::usage(text).hint("meh --help"))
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
        return Err(Problem::usage(why).hint("the same command with --yes"));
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

fn text_or_input(text: String) -> Result<String> {
    if text != "-" {
        return Ok(text);
    }
    Ok(std::io::read_to_string(std::io::stdin())?)
}
