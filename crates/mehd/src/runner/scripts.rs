use super::{ProgramMatch, RunningScript, StartScript};
use crate::processes::{self, Uses};
use meh_proto::id::ThreadId;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::oneshot,
};

const LAST_WORDS: Duration = Duration::from_secs(1);
const MOST_SAID: usize = 64 * 1024;

pub async fn stop_processes(threads: &[ThreadId], program_match: Option<ProgramMatch>) {
    if threads.is_empty() {
        return;
    }
    processes::remember_whose_is_what().await;
    let threads = threads.to_vec();
    let _ = meh_telemetry::blocking(move || match program_match {
        Some(program_match) => {
            for thread in threads {
                processes::stop_program(thread, |program| program_match.matches(program));
            }
        }
        None => processes::stop_all(&threads),
    })
    .await;
}

pub async fn stop_server(thread: ThreadId, port: u16) {
    processes::remember_whose_is_what().await;
    let _ = meh_telemetry::blocking(move || processes::stop_server(thread, port)).await;
}

pub async fn uses() -> Result<Uses, String> {
    meh_telemetry::blocking(processes::used_by_each)
        .await
        .map_err(|error| error.to_string())
}

pub fn start_script(spec: StartScript) -> RunningScript {
    let (done_tx, done_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let limit = Duration::from_millis(spec.limit_ms);
        let result = run_script(
            &spec.script,
            &spec.folder,
            spec.thread,
            spec.port,
            spec.path.as_deref(),
            limit,
        )
        .await;
        let _ = done_tx.send(result);
    });
    let abort = task.abort_handle();
    RunningScript::new(
        async move { done_rx.await.unwrap_or_else(|_| Err("stopped".to_owned())) },
        move || abort.abort(),
    )
}

pub async fn run_script(
    script: &str,
    folder: &Path,
    thread: ThreadId,
    port: Option<u16>,
    path: Option<&str>,
    limit: Duration,
) -> Result<(), String> {
    let environment = processes::environment(thread, port);
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", &format!("exec 2>&1\n{script}")])
        .current_dir(folder)
        .envs(path.map(|path| ("PATH", path)))
        .envs(&environment)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut running = command.spawn().map_err(|e| e.to_string())?;
    processes::started(running.id(), &environment);
    let said = Arc::<Mutex<Vec<u8>>>::default();
    let listening = running
        .stdout
        .take()
        .map(|output| tokio::spawn(listen(output, said.clone())));
    let ended = tokio::time::timeout(limit, running.wait()).await;
    let (why, was_stopped) = match ended {
        Ok(Ok(status)) if status.success() => return Ok(()),
        Ok(Ok(status)) => {
            if let Some(listening) = listening {
                let _ = tokio::time::timeout(LAST_WORDS, listening).await;
            }
            (status.to_string(), false)
        }
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => {
            stop_processes(&[thread], None).await;
            let minutes = limit.as_secs() / 60;
            let why = format!("It wasn't done after {minutes} minutes, so meh stopped it.");
            (why, true)
        }
    };
    let said = said.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&said);
    let lines = text.lines().collect::<Vec<_>>();
    let end = lines[lines.len().saturating_sub(40)..].join("\n");
    Err(if end.trim().is_empty() {
        why
    } else if was_stopped {
        format!("{why} The end of what it said:\n{end}")
    } else {
        end
    })
}

async fn listen(mut output: impl AsyncRead + Unpin, said: Arc<Mutex<Vec<u8>>>) {
    let mut heard = [0; 8 * 1024];
    while let Ok(read @ 1..) = output.read(&mut heard).await {
        let mut said = said.lock().unwrap();
        said.extend_from_slice(&heard[..read]);
        let extra = said.len().saturating_sub(MOST_SAID);
        said.drain(..extra);
    }
}
