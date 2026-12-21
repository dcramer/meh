use super::plumbing::{Thread, outside};
use crate::{
    commands::{Around, AskToRun, METHOD, PAST_THE_DOOR, Run, door::hold, proxies, stand_in},
    problem::Result,
};
use rustix::io::{FdFlags, fcntl_setfd};
use serde_json::json;
use std::{
    ffi::OsString, os::unix::process::CommandExt, process::Command, sync::mpsc, time::Duration,
};

const IS_SLOW_AFTER: Duration = Duration::from_secs(3);

pub fn run(name: String, args: Vec<OsString>) -> Result<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    if let Some(own) = stand_in::somebodys_own(&path, &name) {
        return Err(Command::new(own).args(args).exec().into());
    }
    let thread = Thread::of_this_process().ok_or_else(outside)?;
    let around = Around::of(|name| std::env::var(name).ok());
    let asked = json!(AskToRun {
        name: name.clone(),
        around,
    });
    let (tell, told) = mpsc::channel::<()>();
    let says = std::thread::spawn(move || {
        if told.recv_timeout(IS_SLOW_AFTER) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("meh is getting {name}…");
        }
    });
    let asked = thread.ask(METHOD, asked);
    drop(tell);
    let _ = says.join();
    let run: Run = serde_json::from_value(asked?).map_err(std::io::Error::other)?;
    let held = hold(run.port, &run.key)?;
    fcntl_setfd(&held, FdFlags::empty()).map_err(std::io::Error::from)?;
    Err(started(run, args).exec().into())
}

fn started(run: Run, args: Vec<OsString>) -> Command {
    let mut program = Command::new(run.program);
    for name in proxies() {
        program.env_remove(name);
    }
    program.args(args).envs(run.environment);
    program.envs(PAST_THE_DOOR.map(|name| (name, "")));
    program
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn no_proxy_of_somebodys_own_leads_past_the_door() {
        let door = "http://meh:key@127.0.0.1:1";
        let run = Run {
            program: "acme".to_owned(),
            environment: [("https_proxy".to_owned(), door.to_owned())].into(),
            port: 1,
            key: "key".to_owned(),
        };
        let program = started(run, vec![]);
        let set: BTreeMap<_, _> = program
            .get_envs()
            .map(|(name, value)| (name.to_str().unwrap(), value.and_then(|it| it.to_str())))
            .collect();
        let expected = [
            ("ALL_PROXY", None),
            ("HTTPS_PROXY", None),
            ("HTTP_PROXY", None),
            ("NO_PROXY", Some("")),
            ("all_proxy", None),
            ("http_proxy", None),
            ("https_proxy", Some(door)),
            ("no_proxy", Some("")),
        ];
        assert_eq!(set, expected.into());
    }
}
