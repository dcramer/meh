use super::{engine::Engine, relay, transport::Connection};
use crate::{
    agent_socket::{AgentSocket, bind_unix},
    harness::LiveHarnesses,
    log::Log,
    processes,
};
use meh_daemon_common::home::Home;
use meh_link::release::Version;
use std::{
    fs, io,
    os::{
        fd::AsFd,
        unix::{fs::PermissionsExt, net::UnixListener as StdListener},
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::UnixListener,
    signal::unix::{SignalKind, signal},
};

pub const DETACHED_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerArgs {
    pub home: PathBuf,
    pub id: String,
    pub program: PathBuf,
    pub door: Option<PathBuf>,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Starts,
    Collects,
    Runs,
    HoldsRoom,
    RunsOnStdin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaves {
    Nothing,
    WhatThreadsLeft,
}

impl Leaves {
    const ALL: [Self; 2] = [Self::Nothing, Self::WhatThreadsLeft];

    pub fn exit_code(self) -> u8 {
        match self {
            Self::Nothing => 0,
            Self::WhatThreadsLeft => 10,
        }
    }

    pub fn said_by(code: i32) -> Option<Self> {
        let mut all = Self::ALL.into_iter();
        all.find(|leaves| i32::from(leaves.exit_code()) == code)
    }

    pub fn stop_the_rest(self) {
        match self {
            Self::Nothing => processes::stop_what_this_one_started(SHUTDOWN_GRACE),
            Self::WhatThreadsLeft => processes::stop_what_no_thread_left(SHUTDOWN_GRACE),
        }
    }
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

pub async fn run(
    args: RunnerArgs,
    harnesses: LiveHarnesses,
) -> Result<Leaves, Box<dyn std::error::Error + Send + Sync>> {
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
    if let Some(proxy_socket) = args.door {
        relay::start_port_forward_relay(proxy_socket.with_file_name(relay::DIALLED));
        relay::leads_to(proxy_socket).await?;
    }
    let hears = match args.part {
        Part::RunsOnStdin => Hears::InARoom(handed_on_stdin()?),
        _ => Hears::OnTheHost(listens_at(&home, &args.id)?),
    };
    let leaves = serve_on(
        hears,
        &home,
        Runner {
            id: args.id,
            program: args.program,
            version: Version::own(),
            harnesses,
        },
        DETACHED_TIMEOUT,
        stop,
    )
    .await?;
    Ok(leaves)
}

fn handed_on_stdin() -> io::Result<UnixListener> {
    let listener = StdListener::from(io::stdin().as_fd().try_clone_to_owned()?);
    listener.set_nonblocking(true)?;
    UnixListener::from_std(listener)
}

fn make_run_dir(home: &Home) -> io::Result<PathBuf> {
    let run_dir = home.0.join("run");
    fs::create_dir_all(&run_dir)?;
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))?;
    Ok(run_dir)
}

fn listens_at(home: &Home, id: &str) -> io::Result<UnixListener> {
    let sock_path = runner_socket(&make_run_dir(home)?, id);
    let _ = fs::remove_file(&sock_path);
    let listener = bind_unix(&sock_path)?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve<F>(
    home: &Home,
    id: String,
    program: PathBuf,
    version: Version,
    detached_timeout: Duration,
    stop: F,
) -> io::Result<Leaves>
where
    F: std::future::Future<Output = ()>,
{
    let listener = listens_at(home, &id)?;
    serve_on(
        Hears::OnTheHost(listener),
        home,
        Runner {
            id,
            program,
            version,
            harnesses: LiveHarnesses::default(),
        },
        detached_timeout,
        stop,
    )
    .await
}

struct Runner {
    id: String,
    program: PathBuf,
    version: Version,
    harnesses: LiveHarnesses,
}

enum Hears {
    OnTheHost(UnixListener),
    InARoom(UnixListener),
}

async fn serve_on<F>(
    hears: Hears,
    home: &Home,
    runner: Runner,
    detached_timeout: Duration,
    stop: F,
) -> io::Result<Leaves>
where
    F: std::future::Future<Output = ()>,
{
    let Runner {
        id,
        program,
        version,
        harnesses,
    } = runner;
    let run_dir = make_run_dir(home)?;
    let socket = AgentSocket::with_path(agent_socket(&run_dir, &id), program);
    let engine = Engine::new(id.clone(), version, home.clone(), socket.clone(), harnesses);
    let listener = match hears {
        Hears::OnTheHost(listener) => listener,
        Hears::InARoom(listener) => {
            engine.is_the_last_in_a_room();
            listener
        }
    };
    socket
        .open(Some(engine.agent_handler()), engine.owner_handler())
        .await?;

    let pid_path = runner_pid_file(&run_dir, &id);
    fs::write(&pid_path, std::process::id().to_string())?;
    let _ = fs::set_permissions(&pid_path, fs::Permissions::from_mode(0o600));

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
        let asked = shutdown.wait_for(Option::is_some).await;
        asked
            .ok()
            .and_then(|leaves| *leaves)
            .unwrap_or(Leaves::Nothing)
    };

    let leaves = tokio::select! {
        () = accept_loop => Leaves::Nothing,
        leaves = wait_shutdown => leaves,
        () = engine.was_told_to_go_and_is_empty() => Leaves::WhatThreadsLeft,
        () = wait_detached_timeout(&engine, detached_timeout) => {
            tracing::info!(runner = %id, "runner exiting after detached timeout");
            Leaves::Nothing
        }
        () = stop => Leaves::Nothing,
    };

    engine.stop_all(leaves).await;
    cleanup_files(&run_dir, &id);
    Ok(leaves)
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
        let dir = meh_testing::TestDir::new();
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
