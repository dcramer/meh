use crate::{
    adapter::Work,
    problem::{self, Problem},
    processes::{self, Environment},
};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{SocketAddr, UnixStream as BlockingStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

pub const SOCKET: &str = "MEH_SOCKET";
pub const KEY: &str = "MEH_KEY";
const LARGEST: u64 = 64 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize)]
struct Ask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Ok(Value),
    Error(String),
}

fn too_long_if_invalid_input(path: &Path, error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::InvalidInput => {
            let said = format!(
                "{} is too long a path. Set MEH_HOME to a shorter folder",
                path.display()
            );
            io::Error::new(error.kind(), said)
        }
        _ => error,
    }
}

pub fn check_socket_path(path: &Path) -> io::Result<()> {
    SocketAddr::from_pathname(path)
        .map(|_| ())
        .map_err(|error| too_long_if_invalid_input(path, error))
}

pub fn bind_unix(path: &Path) -> io::Result<UnixListener> {
    UnixListener::bind(path).map_err(|error| too_long_if_invalid_input(path, error))
}

pub struct Door {
    socket: PathBuf,
    pub program: PathBuf,
    keys: Mutex<HashMap<String, ThreadId>>,
}

pub type Owner = Arc<dyn Fn(String, Value) -> Work<Result<Value, String>> + Send + Sync>;
pub type AgentDoor =
    Arc<dyn Fn(ThreadId, String, Value) -> Work<Result<Value, String>> + Send + Sync>;

impl Door {
    pub fn new(dir: &Path, program: PathBuf) -> Arc<Self> {
        Self::at(dir.join("mehd.sock"), program)
    }

    pub fn at(socket: PathBuf, program: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            socket,
            program,
            keys: Mutex::default(),
        })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    fn key(&self, thread: ThreadId) -> String {
        let mut keys = self.keys.lock().unwrap();
        if let Some((key, _)) = keys.iter().find(|(_, held)| **held == thread) {
            return key.clone();
        }
        let key = format!("{:032x}", rand::random::<u128>());
        keys.insert(key.clone(), thread);
        key
    }

    pub fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        let mut all = processes::environment(thread, port);
        all.insert(SOCKET.to_owned(), self.socket.display().to_string());
        all.insert(KEY.to_owned(), self.key(thread));
        all
    }

    pub async fn open(self: Arc<Self>, agent: Option<AgentDoor>, owner: Owner) -> io::Result<()> {
        if let Some(dir) = self.socket.parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        if BlockingStream::connect(&self.socket).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "meh is already running here",
            ));
        }
        let _ = std::fs::remove_file(&self.socket);
        let listener = bind_unix(&self.socket)?;
        std::fs::set_permissions(&self.socket, std::fs::Permissions::from_mode(0o600))?;
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let (door, agent, owner) = (self.clone(), agent.clone(), owner.clone());
                        tokio::spawn(async move { door.serve(stream, agent, owner).await });
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                }
            }
        });
        Ok(())
    }

    async fn serve(&self, stream: UnixStream, agent: Option<AgentDoor>, owner: Owner) {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader).take(LARGEST);
        let mut line = String::new();
        if !matches!(reader.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let work = self.answer(&line, agent, owner);
        let mut rest = String::new();
        let reply = tokio::select! {
            reply = work => reply,
            _ = reader.read_line(&mut rest) => return,
        };
        let mut reply = serde_json::to_vec(&reply).expect("a reply is always valid JSON");
        reply.push(b'\n');
        let _ = writer.write_all(&reply).await;
    }

    async fn answer(&self, line: &str, agent: Option<AgentDoor>, owner: Owner) -> Reply {
        let Ask {
            key,
            method,
            params,
        } = match serde_json::from_str(line) {
            Ok(ask) => ask,
            Err(error) => return Reply::Error(error.to_string()),
        };
        let Some(key) = key else {
            return owner(method, params)
                .await
                .map_or_else(Reply::Error, Reply::Ok);
        };
        let Some(thread) = self.keys.lock().unwrap().get(&key).copied() else {
            return Reply::Error("that thread's key isn't valid any more".to_owned());
        };
        let Some(agent) = agent else {
            return Reply::Error(format!("mehd has no method called {method}"));
        };
        agent(thread, method, params)
            .await
            .map_or_else(Reply::Error, Reply::Ok)
    }
}

pub fn ask(
    socket: &Path,
    key: Option<&str>,
    method: &str,
    params: Value,
) -> problem::Result<Value> {
    let a_tool_may_take_long = key.is_some();
    let patience = (!a_tool_may_take_long).then_some(PATIENCE);
    let stream = connect(socket)?;
    stream.set_read_timeout(patience)?;
    ask_over(stream, key, method, params)
}

pub fn connect(socket: &Path) -> problem::Result<BlockingStream> {
    BlockingStream::connect(socket).map_err(|_| not_running())
}

pub fn ask_over(
    mut stream: BlockingStream,
    key: Option<&str>,
    method: &str,
    params: Value,
) -> problem::Result<Value> {
    let ask = Ask {
        key: key.map(str::to_owned),
        method: method.to_owned(),
        params,
    };
    let mut line = json!(ask).to_string();
    line.push('\n');
    let lost = |error: io::Error| match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            Problem::timed_out("mehd runs, but it doesn't answer").hint("meh restart")
        }
        _ => Problem::unreachable(format!("lost the connection to mehd: {error}")),
    };
    stream.write_all(line.as_bytes()).map_err(lost)?;
    let mut reply = String::new();
    io::BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(lost)?;
    match serde_json::from_str(&reply) {
        Ok(Reply::Ok(value)) => Ok(value),
        Ok(Reply::Error(error)) => Err(error.into()),
        Err(_) => Err(Problem::unreachable("mehd stopped before it answered")),
    }
}

pub fn not_running() -> Problem {
    Problem::unreachable("mehd isn't running on this device")
        .hint("meh start, or meh doctor to find out why")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_speaks_for_its_own_thread_only() {
        let dir = meh_testing::Folder::new();
        let door = Door::new(&dir, "/opt/meh/meh".into());
        let agent: AgentDoor = Arc::new(|thread, method, params| {
            Box::pin(async move {
                match method.as_str() {
                    "call" => Ok(json!([thread, params["name"]])),
                    _ => Err(format!("unknown {method}")),
                }
            })
        });
        let owner: Owner = Arc::new(|method, _| Box::pin(async move { Ok(json!(method)) }));
        door.clone()
            .open(Some(agent.clone()), owner.clone())
            .await
            .unwrap();
        let mode = std::fs::metadata(door.socket())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        let (one, two) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let environment = door.environment(one, Some(4100));
        assert_ne!(environment[KEY], door.environment(two, None)[KEY]);
        let socket = door.socket().to_owned();
        let asked = meh_telemetry::blocking(move || {
            let params = json!({"name": "user_notify", "thread": two});
            (
                ask(&socket, Some(&environment[KEY]), "call", params),
                ask(&socket, Some("made up"), "call", json!({})),
                ask(&socket, None, "status", json!({})),
            )
        });
        let (own, stranger, person) = asked.await.unwrap();
        assert_eq!(own.unwrap(), json!([one, "user_notify"]));
        assert!(stranger.is_err());
        assert_eq!(person.unwrap(), "status");

        let second = Door::new(&dir, "meh".into()).open(Some(agent), owner).await;
        assert!(second.is_err(), "two can't run at once");
    }

    #[test]
    fn a_mehd_that_hangs_isnt_waited_for() {
        let (asks, _never_answers) = BlockingStream::pair().unwrap();
        asks.set_read_timeout(Some(Duration::from_millis(1)))
            .unwrap();
        let problem = ask_over(asks, None, "status", Value::Null).unwrap_err();
        assert_eq!(problem.exit, problem::Exit::TimedOut);
        assert_eq!(problem.hint.as_deref(), Some("meh restart"));
    }

    #[tokio::test]
    async fn check_socket_path_and_bind_unix_agree_at_the_limit() {
        let dir = meh_testing::Folder::new();
        let base = dir.display().to_string();
        let mut max_len = base.len() + 2;
        while SocketAddr::from_pathname(dir.join("a".repeat(max_len - base.len() - 1))).is_ok() {
            max_len += 1;
        }
        max_len -= 1;

        let ok_path = dir.join("a".repeat(max_len - base.len() - 1));
        assert_eq!(ok_path.display().to_string().len(), max_len);
        check_socket_path(&ok_path).unwrap();
        let _listener = bind_unix(&ok_path).unwrap();

        let bad_path = dir.join("b".repeat(max_len + 1 - base.len() - 1));
        assert_eq!(bad_path.display().to_string().len(), max_len + 1);
        let check_err = check_socket_path(&bad_path).unwrap_err();
        assert_eq!(check_err.kind(), io::ErrorKind::InvalidInput);
        assert!(
            check_err
                .to_string()
                .contains("is too long a path. Set MEH_HOME to a shorter folder"),
            "{check_err}"
        );
        let bind_err = bind_unix(&bad_path).unwrap_err();
        assert_eq!(bind_err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(bind_err.to_string(), check_err.to_string());
    }
}
