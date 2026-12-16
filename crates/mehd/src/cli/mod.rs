mod commands;
mod completions;
mod computers;
mod follow;
mod inside;
mod lists;
mod logs;
mod manual;
mod old;
mod out;
mod plumbing;
mod reach;
mod setup;
mod standing;
mod start;
mod threads;
mod updates;

pub use commands::{Cli, Command, Run};
pub use setup::join;

use crate::problem::{Problem, Result};
use clap::{CommandFactory, FromArgMatches, error::ErrorKind};
use inside::Inside;
use out::Out;
use std::{ffi::OsString, path::Path, process::ExitCode};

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
    let args = old::modern(args);
    let ended = match plumbing::read(&args) {
        Some(command) => plumbing::run(command),
        None => match Inside::here() {
            Some(inside) if !is_run(&args) => inside.run(&args[1..], out),
            _ => match read(&args, is_meh) {
                Ok(Cli {
                    command: None, run, ..
                }) if run.is_given() => return Begin::Service(run),
                Ok(cli) => dispatch(cli.command, out),
                Err(error) => out.not_run(&error),
            },
        },
    };
    Begin::Done(match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => out.problem(&problem),
    })
}

fn is_started_by_launchd_under_its_old_name() -> bool {
    let label = std::env::var("XPC_SERVICE_NAME");
    let is_ours = label.is_ok_and(|label| label == crate::service::LABEL);
    is_ours && std::os::unix::process::parent_id() == 1
}

fn is_run(args: &[OsString]) -> bool {
    let first = args.get(1).and_then(|arg| arg.to_str());
    first.is_some_and(|first| {
        let name = first.split('=').next().unwrap_or_default();
        matches!(name, "--gateway" | "--join" | "--code" | "--listen")
    })
}

fn read(args: &[OsString], is_meh: bool) -> std::result::Result<Cli, clap::Error> {
    let command = Cli::command();
    let command = if is_meh {
        command.override_help(manual::OUTSIDE)
    } else {
        command.name("mehd").override_help(manual::SERVICE)
    };
    let mut matches = command.try_get_matches_from(args)?;
    Cli::from_arg_matches_mut(&mut matches)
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
        Some(Command::Connector { what }) => lists::connectors(what, out).await,
        Some(Command::Computer { what }) => computers::run(what, out).await,
        Some(Command::Status) => standing::status(out).await,
        Some(Command::Doctor { computer, report }) => {
            computers::doctor(computer.as_deref(), report, out).await
        }
        Some(Command::Logs { follow, lines }) => logs::show(follow, lines, out).await,
        Some(Command::Update {
            computer,
            all,
            check,
            yes,
        }) => {
            let wanted = match (computer, all) {
                (Some(computer), _) => updates::Whose::Named(computer),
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
        Some(Command::Mcp { .. } | Command::Hook | Command::Token { .. }) => {
            unreachable!("handled before this")
        }
    }
}

fn help(topic: &[String], out: Out) -> Result<()> {
    if let [one] = topic
        && let Some(text) = manual::topic(one)
    {
        out.say(text.trim_end());
        return Ok(());
    }
    let words = topic.iter().map(OsString::from);
    let args = std::iter::once("meh".into()).chain(words);
    let args: Vec<_> = args.chain(["--help".into()]).collect();
    match read(&old::modern(args), true) {
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            out.say(error.to_string().trim_end());
            Ok(())
        }
        _ => Err(manual::unknown(&topic.join(" "))),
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
