use super::{commands::Cli, reach};
use crate::{
    names,
    problem::{Problem, Result},
};
use clap::CommandFactory;
use clap_complete::{
    CompletionCandidate,
    env::{CompleteEnv, Shells},
};
use meh_link::shared::Device;
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    process::ExitCode,
    time::Duration,
};

const ASKED: &str = "MEH_COMPLETE";
const PATIENCE: Duration = Duration::from_secs(1);

pub fn answer(args: &[OsString]) -> Option<ExitCode> {
    std::env::var_os(ASKED)?;
    let answering = CompleteEnv::with_factory(Cli::command)
        .var(ASKED)
        .bin("meh");
    let folder = std::env::current_dir().ok();
    match answering.try_complete(args, folder.as_deref()) {
        Ok(true) => Some(ExitCode::SUCCESS),
        Ok(false) => None,
        Err(_) => Some(fail_without_words_while_somebody_types()),
    }
}

fn fail_without_words_while_somebody_types() -> ExitCode {
    ExitCode::FAILURE
}

pub fn print(shell: &str) -> Result<()> {
    let known = Shells::builtins();
    let wanted = known.completer(shell).filter(|_| shell != "elvish");
    let Some(shell) = wanted else {
        let text = format!("meh has no completions for {shell}, only for bash, zsh and fish");
        return Err(Problem::usage(text));
    };
    let mut script = vec![];
    shell.write_registration(ASKED, "meh", "meh", "meh", &mut script)?;
    std::io::stdout().write_all(&script)?;
    Ok(())
}

fn ask(
    typed: &OsStr,
    names: impl Fn(&reach::Reach) -> Vec<(String, String)>,
) -> Vec<CompletionCandidate> {
    let typed = typed.to_string_lossy();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return vec![];
    };
    let connecting = async { tokio::time::timeout(PATIENCE, reach::connect()).await };
    let Ok(Ok(reach)) = runtime.block_on(connecting) else {
        return vec![];
    };
    let fits = names(&reach)
        .into_iter()
        .filter(|(name, _)| name.starts_with(&*typed));
    fits.map(|(name, about)| CompletionCandidate::new(name).help(Some(about.into())))
        .collect()
}

pub fn threads(typed: &OsStr) -> Vec<CompletionCandidate> {
    ask(typed, |reach| {
        let all = reach.threads();
        let open = all.iter().filter(|it| it.summary().archived.is_none());
        open.map(|it| (names::name(&all, it), it.summary().title.clone()))
            .collect()
    })
}

pub fn devices(typed: &OsStr) -> Vec<CompletionCandidate> {
    ask(typed, |reach| {
        let all = reach.index.workers.iter();
        let state = |online| if online { "online" } else { "offline" };
        all.map(|(&id, info)| (reach.device_name(id), state(info.online).to_owned()))
            .collect()
    })
}

pub fn every_device(typed: &OsStr) -> Vec<CompletionCandidate> {
    among(typed, |_| true)
}

pub fn devices_to_suspend(typed: &OsStr) -> Vec<CompletionCandidate> {
    among(typed, |device| device.suspended.is_none())
}

pub fn suspended_devices(typed: &OsStr) -> Vec<CompletionCandidate> {
    among(typed, |device| device.suspended.is_some())
}

fn among(typed: &OsStr, fits: fn(&Device) -> bool) -> Vec<CompletionCandidate> {
    ask(typed, |reach| {
        let all = reach.index.state.devices.iter();
        let all = all.filter(|(id, device)| **id != reach.gateway() && fits(device));
        all.map(|(_, device)| (device.name.clone(), String::new()))
            .collect()
    })
}

pub fn projects(typed: &OsStr) -> Vec<CompletionCandidate> {
    ask(typed, |reach| {
        let all = reach.index.state.projects.values();
        all.map(|it| (it.name.clone(), it.remote.clone().unwrap_or_default()))
            .collect()
    })
}

pub fn profiles(typed: &OsStr) -> Vec<CompletionCandidate> {
    ask(typed, |reach| {
        let all = reach.index.state.profiles.values();
        all.map(|it| (it.name.clone(), it.harness.name().to_owned()))
            .collect()
    })
}
