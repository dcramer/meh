use super::server::{Leaves, RunnerArgs};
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
use tokio::signal::unix::{SignalKind, signal};

pub fn start(args: &RunnerArgs) -> io::Result<u32> {
    if !cfg!(target_os = "linux") {
        return Ok(spawn(args, None, Stdio::null(), Stdio::null())?.id());
    }
    let collector = spawn(args, Some("--collect"), Stdio::null(), Stdio::piped())?;
    let mut said = String::new();
    if let Some(output) = collector.stdout {
        BufReader::new(output).read_line(&mut said)?;
    }
    let pid = said.trim().parse();
    pid.map_err(|_| io::Error::other("it ended before it started"))
}

pub fn collect(args: &RunnerArgs) -> io::Result<()> {
    processes::adopt_what_is_orphaned();
    let mut runner = spawn(args, None, Stdio::null(), Stdio::null())?;
    if let Err(nobody_knows_of_it) = writeln!(io::stdout(), "{}", runner.id()) {
        runner.kill()?;
        return Err(nobody_knows_of_it);
    }
    let runner = Pid::from_raw(runner.id().cast_signed());
    let said = runner.and_then(collect_until_it_ends);
    if let Some(leaves) = said.and_then(Leaves::said_by) {
        leaves.stop_the_rest();
        collect_what_has_ended();
    }
    Ok(())
}

pub fn supervise_sandbox(args: &RunnerArgs) -> io::Result<()> {
    let its_socket = Stdio::inherit();
    std::thread::spawn(ends_when_told);
    let runner = spawn(args, Some("--on-stdin"), its_socket, Stdio::null())?;
    Pid::from_raw(runner.id().cast_signed()).and_then(collect_until_it_ends);
    Ok(())
}

fn ends_when_told() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build();
    let told = runtime.and_then(|runtime| {
        runtime.block_on(async {
            signal(SignalKind::terminate())?.recv().await;
            Ok(())
        })
    });
    if told.is_ok() {
        std::process::exit(0);
    }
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

fn spawn(args: &RunnerArgs, flag: Option<&str>, hears: Stdio, says: Stdio) -> io::Result<Child> {
    let mut command = Command::new(&args.program);
    command
        .arg("runner")
        .args(flag)
        .arg("--home")
        .arg(&args.home)
        .arg("--id")
        .arg(&args.id)
        .arg("--program")
        .arg(&args.program);
    if let Some(door) = &args.door {
        command.arg("--door").arg(door);
    }
    command
        .stdin(hears)
        .stdout(says)
        .stderr(Stdio::inherit())
        .process_group(0)
        .spawn()
}
