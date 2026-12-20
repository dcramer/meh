use super::{engine::Engine, transport::Connection};
use crate::{
    door::{self, Door},
    home::Home,
    log::Log,
    processes,
};
use meh_link::release::Version;
use std::{
    fs, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::signal::unix::{SignalKind, signal};

pub const DETACHED_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerArgs {
    pub home: PathBuf,
    pub id: String,
    pub program: PathBuf,
    pub detach: bool,
}

pub fn runner_socket(run_dir: &Path, id: &str) -> PathBuf {
    run_dir.join(format!("r-{id}.sock"))
}

pub fn runner_pid_file(run_dir: &Path, id: &str) -> PathBuf {
    run_dir.join(format!("r-{id}.pid"))
}

pub fn agent_socket(run_dir: &Path, id: &str) -> PathBuf {
    run_dir.join(format!("a-{id}.sock"))
}

pub fn spawn_detached(args: &RunnerArgs) -> io::Result<u32> {
    let mut command = Command::new(&args.program);
    command
        .args(["runner", "--home"])
        .arg(&args.home)
        .arg("--id")
        .arg(&args.id)
        .arg("--program")
        .arg(&args.program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .process_group(0);
    let child = command.spawn()?;
    Ok(child.id())
}

pub fn cleanup_files(run_dir: &Path, id: &str) {
    let _ = fs::remove_file(runner_socket(run_dir, id));
    let _ = fs::remove_file(runner_pid_file(run_dir, id));
    let _ = fs::remove_file(agent_socket(run_dir, id));
    let screen_prefix = format!("s-{id}-");
    let entries = fs::read_dir(run_dir).into_iter().flatten().flatten();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&screen_prefix) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub async fn run(args: RunnerArgs) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    processes::adopt_what_is_orphaned();
    let home = Home(args.home);
    let log = Log::follow(&home);
    let _telemetry = meh_telemetry::start_logging_to("mehd-runner", log);
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let _hangup = signal(SignalKind::hangup())?;

    let stop = async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    };
    serve(
        &home,
        args.id,
        args.program,
        Version::own(),
        DETACHED_TIMEOUT,
        stop,
    )
    .await?;
    Ok(())
}

pub async fn serve<F>(
    home: &Home,
    id: String,
    program: PathBuf,
    version: Version,
    detached_timeout: Duration,
    stop: F,
) -> io::Result<()>
where
    F: std::future::Future<Output = ()>,
{
    let run_dir = home.0.join("run");
    fs::create_dir_all(&run_dir)?;
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))?;

    let door = Door::at(agent_socket(&run_dir, &id), program);
    let engine = Engine::new(id.clone(), version, run_dir.clone(), door.clone());
    door.open(Some(engine.agent_door()), engine.token_owner())
        .await?;

    let pid_path = runner_pid_file(&run_dir, &id);
    fs::write(&pid_path, std::process::id().to_string())?;
    let _ = fs::set_permissions(&pid_path, fs::Permissions::from_mode(0o600));

    let sock_path = runner_socket(&run_dir, &id);
    let _ = fs::remove_file(&sock_path);
    let listener = door::bind_unix(&sock_path)?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))?;

    let mut shutdown = engine.shutdown_rx();
    let accept_engine = engine.clone();
    let accept_loop = async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let conn_id = accept_engine.next_conn_id();
                    let engine_req = accept_engine.clone();
                    let conn = Connection::spawn(
                        stream,
                        Arc::new(move |conn, body| {
                            let engine = engine_req.clone();
                            Box::pin(async move {
                                engine.handle_raw_request(conn_id, &conn, body).await
                            })
                        }),
                        Arc::new(|_| {}),
                    );
                    let engine_close = accept_engine.clone();
                    tokio::spawn(async move {
                        conn.closed().await;
                        engine_close.on_disconnect(conn_id);
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };

    let wait_shutdown = async move {
        let _ = shutdown.wait_for(|done| *done).await;
    };

    tokio::select! {
        () = accept_loop => {}
        () = wait_shutdown => {}
        () = wait_detached_timeout(&engine, detached_timeout) => {
            tracing::info!(runner = %id, "runner exiting after detached timeout");
        }
        () = stop => {}
    }

    engine.stop_all().await;
    cleanup_files(&run_dir, &id);
    Ok(())
}

async fn wait_detached_timeout(engine: &Engine, timeout: Duration) {
    loop {
        let changed = engine.attached_notified();
        if engine.is_attached() {
            changed.await;
            continue;
        }
        tokio::select! {
            () = changed => {}
            () = tokio::time::sleep(timeout) => {
                if !engine.is_attached() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_files_removes_both_short_and_legacy_screen_sockets() {
        let dir = meh_testing::Folder::new();
        let own = [
            "r-deadbeef.sock",
            "r-deadbeef.pid",
            "a-deadbeef.sock",
            "s-deadbeef-1.s",
            "s-deadbeef-01234567.screen",
        ];
        for name in own {
            fs::write(dir.join(name), "").unwrap();
        }
        let other = dir.join("s-cafebabe-1.s");
        fs::write(&other, "").unwrap();

        cleanup_files(&dir, "deadbeef");

        for name in own {
            assert!(!dir.join(name).exists(), "{name} should be removed");
        }
        assert!(other.exists(), "other runner's screen socket must stay");
    }
}
