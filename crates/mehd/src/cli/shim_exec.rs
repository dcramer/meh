use super::plumbing::{Thread, outside};
use crate::{
    cli_error::{CliError, Result},
    commands::{
        Around, AskToRun, METHOD, NO_PROXY_VARS, Run, proxies, proxy::connect_keepalive, shim,
    },
};
use meh_link::api::command_proxy::is_off_there;
use rustix::io::{FdFlags, fcntl_setfd};
use serde_json::json;
use std::{
    ffi::OsString, os::unix::process::CommandExt, process::Command, sync::mpsc, time::Duration,
};

const SIGNS_GIT_IN: [&str; 2] = ["auth", "git-credential"];
const IS_SLOW_AFTER: Duration = Duration::from_secs(3);

pub fn run(name: String, args: Vec<OsString>) -> Result<()> {
    if args.iter().take(SIGNS_GIT_IN.len()).eq(SIGNS_GIT_IN) {
        let why = format!("this device has no {name} of its own to sign git in");
        return runs_its_own(&name, &args, why);
    }
    let thread = Thread::of_this_process().ok_or_else(outside)?;
    let around = Around::of(|name| std::env::var(name).ok());
    let asked = json!(AskToRun {
        name: name.clone(),
        around,
    });
    let (tell, told) = mpsc::channel::<()>();
    let its = name.clone();
    let says = std::thread::spawn(move || {
        if told.recv_timeout(IS_SLOW_AFTER) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("Waiting for meh to start {its}…");
        }
    });
    let asked = thread.ask(METHOD, asked);
    drop(tell);
    let _ = says.join();
    let run: Option<Run> = serde_json::from_value(asked?).map_err(std::io::Error::other)?;
    let Some(run) = run else {
        return runs_its_own(&name, &args, is_off_there(&name));
    };
    let keepalive = connect_keepalive(run.port, &run.key)?;
    fcntl_setfd(&keepalive, FdFlags::empty()).map_err(std::io::Error::from)?;
    Err(started(run, args).exec().into())
}

fn runs_its_own(name: &str, args: &[OsString], or_why: String) -> Result<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    let its = shim::find_non_shim(&path, name).ok_or_else(|| CliError::usage(or_why))?;
    let mut program = Command::new(its);
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("MEH_") {
            program.env_remove(&var);
        }
    }
    Err(program.args(args).exec().into())
}

fn started(run: Run, args: Vec<OsString>) -> Command {
    let mut program = Command::new(run.program);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("MEH_") {
            program.env_remove(&name);
        }
    }
    for name in proxies() {
        program.env_remove(name);
    }
    program.args(args).envs(run.environment);
    program.envs(NO_PROXY_VARS.map(|name| (name, "")));
    program
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn no_proxy_of_somebodys_own_never_bypasses_command_proxy() {
        let proxy_url = "http://meh:key@127.0.0.1:1";
        let run = Run {
            program: "acme".to_owned(),
            environment: [("https_proxy".to_owned(), proxy_url.to_owned())].into(),
            port: 1,
            key: "key".to_owned(),
        };
        let program = started(run, vec![]);
        let mut set: BTreeMap<_, _> = program
            .get_envs()
            .map(|(name, value)| (name.to_str().unwrap(), value.and_then(|it| it.to_str())))
            .collect();
        for (name, value) in &set {
            if name.starts_with("MEH_") {
                assert_eq!(*value, None, "{name} should be stripped");
            }
        }
        set.retain(|name, _| !name.starts_with("MEH_"));
        let expected = [
            ("ALL_PROXY", None),
            ("HTTPS_PROXY", None),
            ("HTTP_PROXY", None),
            ("NO_PROXY", Some("")),
            ("all_proxy", None),
            ("http_proxy", None),
            ("https_proxy", Some(proxy_url)),
            ("no_proxy", Some("")),
        ];
        assert_eq!(set, expected.into());
    }
}
