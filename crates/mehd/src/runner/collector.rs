use super::{engine::SHUTDOWN_GRACE, server::RunnerArgs};
use crate::processes;
use rustix::{
    io::Errno,
    process::{Pid, WaitOptions, wait},
};
use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
};

pub fn start(args: &RunnerArgs) -> io::Result<u32> {
    if !cfg!(target_os = "linux") {
        return Ok(spawn(args, None, Stdio::null())?.id());
    }
    let collector = spawn(args, Some("--collect"), Stdio::piped())?;
    let mut said = String::new();
    if let Some(output) = collector.stdout {
        BufReader::new(output).read_line(&mut said)?;
    }
    let pid = said.trim().parse();
    pid.map_err(|_| io::Error::other("it ended before it started"))
}

pub fn collect(args: &RunnerArgs) -> io::Result<()> {
    processes::adopt_what_is_orphaned();
    let mut runner = spawn(args, None, Stdio::null())?;
    if let Err(nobody_knows_of_it) = writeln!(io::stdout(), "{}", runner.id()) {
        runner.kill()?;
        return Err(nobody_knows_of_it);
    }
    let runner = Pid::from_raw(runner.id().cast_signed());
    let has_crashed = runner.and_then(collect_until_it_ends) != Some(0);
    if !has_crashed {
        processes::stop_what_this_one_started(SHUTDOWN_GRACE);
        collect_what_has_ended();
    }
    Ok(())
}

pub fn collect_what_has_ended() {
    while let Ok(Some(_)) = wait(WaitOptions::NOHANG) {}
}

fn collect_until_it_ends(runner: Pid) -> Option<i32> {
    loop {
        match wait(WaitOptions::empty()) {
            Ok(Some((ended, how))) if ended == runner => return how.exit_status(),
            Err(Errno::CHILD) => return None,
            _ => {}
        }
    }
}

fn spawn(args: &RunnerArgs, flag: Option<&str>, says: Stdio) -> io::Result<Child> {
    let mut command = Command::new(&args.program);
    command
        .arg("runner")
        .args(flag)
        .arg("--home")
        .arg(&args.home)
        .arg("--id")
        .arg(&args.id)
        .arg("--program")
        .arg(&args.program)
        .stdin(Stdio::null())
        .stdout(says)
        .stderr(Stdio::inherit())
        .process_group(0)
        .spawn()
}
