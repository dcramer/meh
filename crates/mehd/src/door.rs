//! How programs on this computer talk to mehd: a socket only its user can open.
//!
//! Anything in a thread carries that thread's own key, so what it asks for is
//! always about that thread (GW18). Without a key it's the person, at a prompt.

use crate::{
    adapter::{Host, Work},
    problem::{self, Problem},
    processes::{self, Environment},
    proxy::Refusal,
};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream as BlockingStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

pub const SOCKET: &str = "MEH_SOCKET";
pub const KEY: &str = "MEH_KEY";
/// Bigger than any picture an agent would show.
const LARGEST: u64 = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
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

pub struct Door {
    socket: PathBuf,
    /// meh itself, for agents that run it.
    pub program: PathBuf,
    keys: Mutex<HashMap<String, ThreadId>>,
}

/// What the person can ask for at a prompt.
pub type Owner = Arc<dyn Fn(String, Value) -> Work<Result<Value, String>> + Send + Sync>;

impl Door {
    pub fn new(dir: &Path, program: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            socket: dir.join("mehd.sock"),
            program,
            keys: Mutex::default(),
        })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Holds `meh` and nothing else, so agents get this one whatever is installed.
    fn bin(&self) -> PathBuf {
        self.socket.with_file_name("bin")
    }

    /// Keys last until mehd stops, and so do the agents that hold them.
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
        let path = std::env::var("PATH").unwrap_or_default();
        all.insert(
            "PATH".to_owned(),
            format!("{}:{path}", self.bin().display()),
        );
        all
    }

    pub async fn open(self: Arc<Self>, host: Arc<dyn Host>, owner: Owner) -> io::Result<()> {
        if let Some(dir) = self.socket.parent() {
            std::fs::create_dir_all(dir)?;
            // Closed to others first, so there's no moment when the socket isn't.
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        if BlockingStream::connect(&self.socket).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "meh is already running here",
            ));
        }
        // Left by one that didn't stop cleanly.
        let _ = std::fs::remove_file(&self.socket);
        let meh = self.bin().join("meh");
        std::fs::create_dir_all(self.bin())?;
        let _ = std::fs::remove_file(&meh);
        std::os::unix::fs::symlink(&self.program, meh)?;
        let listener = UnixListener::bind(&self.socket).map_err(|error| match error.kind() {
            // Systems allow about 100 characters.
            io::ErrorKind::InvalidInput => {
                let said = format!(
                    "{} is too long a path. Set MEH_HOME to a shorter folder",
                    self.socket.display()
                );
                io::Error::new(error.kind(), said)
            }
            _ => error,
        })?;
        std::fs::set_permissions(&self.socket, std::fs::Permissions::from_mode(0o600))?;
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let (door, host, owner) = (self.clone(), host.clone(), owner.clone());
                        tokio::spawn(async move { door.serve(stream, host, owner).await });
                    }
                    // Out of file handles. Trying again at once would only spin.
                    Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
                }
            }
        });
        Ok(())
    }

    /// One question per connection.
    async fn serve(&self, stream: UnixStream, host: Arc<dyn Host>, owner: Owner) {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader).take(LARGEST);
        let mut line = String::new();
        if !matches!(reader.read_line(&mut line).await, Ok(n) if n > 0) {
            return;
        }
        let work = self.answer(&line, host, owner);
        // An answer can take hours. If whoever asked goes away, so does the work.
        let mut rest = String::new();
        let reply = tokio::select! {
            reply = work => reply,
            _ = reader.read_line(&mut rest) => return,
        };
        let mut reply = serde_json::to_vec(&reply).expect("a reply is always valid JSON");
        reply.push(b'\n');
        let _ = writer.write_all(&reply).await;
    }

    async fn answer(&self, line: &str, host: Arc<dyn Host>, owner: Owner) -> Reply {
        let Ask {
            key,
            method,
            mut params,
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
        match method.as_str() {
            "tools" => Reply::Ok(host.tools()),
            "call" => {
                let name = params["name"].as_str().unwrap_or_default().to_owned();
                Reply::Ok(host.call(thread, name, params["arguments"].take()).await)
            }
            "command" => {
                let name = params["name"].as_str().unwrap_or_default().to_owned();
                Reply::Ok(json!(
                    host.command(thread, name, params["arguments"].take()).await
                ))
            }
            "about" => Reply::Ok(host.about(thread)),
            "server" => {
                let [name, method] = ["name", "method"]
                    .map(|key| params[key].as_str().unwrap_or_default().to_owned());
                let asked = host.ask_server(thread, name, method, params["params"].take());
                // The way MCP says it, so the relay can send it on as it is.
                Reply::Ok(match asked.await {
                    Ok(result) => json!({"result": result}),
                    Err(Refusal { code, message }) => {
                        json!({"error": {"code": code, "message": message}})
                    }
                })
            }
            "steer" => Reply::Ok(host.steer(thread, params).await),
            _ => Reply::Error(format!("mehd has no method called {method}")),
        }
    }
}

/// The other side, for the `meh` command.
pub fn ask(
    socket: &Path,
    key: Option<&str>,
    method: &str,
    params: Value,
) -> problem::Result<Value> {
    let mut stream = BlockingStream::connect(socket).map_err(|_| not_running())?;
    let ask = Ask {
        key: key.map(str::to_owned),
        method: method.to_owned(),
        params,
    };
    let mut line = json!(ask).to_string();
    line.push('\n');
    let lost = |error| Problem::unreachable(format!("lost the connection to mehd: {error}"));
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
    Problem::unreachable("mehd isn't running on this computer")
        .hint("meh start, or meh doctor to find out why")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Which;

    impl Host for Which {
        fn tools(&self) -> Value {
            json!([])
        }
        fn call(&self, thread: ThreadId, name: String, _: Value) -> Work<Value> {
            Box::pin(async move { json!([thread, name]) })
        }
        fn steer(&self, _: ThreadId, _: Value) -> Work<Value> {
            Box::pin(async { json!({}) })
        }
    }

    #[tokio::test]
    async fn a_key_speaks_for_its_own_thread_only() {
        let dir = std::env::temp_dir().join(format!("meh-door-{:x}", rand::random::<u64>()));
        let door = Door::new(&dir, "/opt/meh/meh".into());
        let owner: Owner = Arc::new(|method, _| Box::pin(async move { Ok(json!(method)) }));
        door.clone()
            .open(Arc::new(Which), owner.clone())
            .await
            .unwrap();
        let mode = std::fs::metadata(door.socket())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        let (one, two) = (ThreadId::new(1), ThreadId::new(2));
        let environment = door.environment(one, Some(4100));
        let bin = dir.join("bin");
        assert!(environment["PATH"].starts_with(&format!("{}:", bin.display())));
        assert_eq!(std::fs::read_link(bin.join("meh")).unwrap(), door.program);
        assert_ne!(environment[KEY], door.environment(two, None)[KEY]);
        let socket = door.socket().to_owned();
        let asked = tokio::task::spawn_blocking(move || {
            // Saying it's another thread changes nothing.
            let params = json!({"name": "notify", "thread": two});
            (
                ask(&socket, Some(&environment[KEY]), "call", params),
                ask(&socket, Some("made up"), "call", json!({})),
                ask(&socket, None, "status", json!({})),
            )
        });
        let (own, stranger, person) = asked.await.unwrap();
        assert_eq!(own.unwrap(), json!([one, "notify"]));
        assert!(stranger.is_err());
        assert_eq!(person.unwrap(), "status");

        let second = Door::new(&dir, "meh".into())
            .open(Arc::new(Which), owner)
            .await;
        assert!(second.is_err(), "two can't run at once");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
