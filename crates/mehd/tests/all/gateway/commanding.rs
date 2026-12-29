use super::Remote;
use axum::{
    body::{Body, Bytes},
    response::{IntoResponse, Response},
};
use meh_link::api::command_proxy::is_off_there;
use meh_proto::id::ThreadId;
use mehd::{
    agent_socket::{AgentHandler, AgentSocket},
    commands::{AskToRun, Run},
    local_device::commands_wanted,
};
use serde_json::{Value, json};
use std::{
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    pin::Pin,
    process::{Output, Stdio},
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

pub struct Commanding {
    pub remote: Remote,
    pub thread: ThreadId,
    pub folder: meh_testing::TestDir,
    name: &'static str,
    never_says: &'static str,
    agent_socket: Arc<AgentSocket>,
    program: PathBuf,
}

pub fn fetched(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../agents/commands")
        .join(name)
}

impl Commanding {
    pub async fn begins(
        remote: Remote,
        name: &'static str,
        program: PathBuf,
        never_says: &'static str,
    ) -> Self {
        let thread = remote.start("One").await;
        let folder = meh_testing::TestDir::new();
        let agent_socket = AgentSocket::new(&folder.join("run"), env!("CARGO_BIN_EXE_mehd").into());
        let local_device = remote.local_device.clone();
        let agent: AgentHandler = Arc::new(move |thread, method, params| {
            let local_device = local_device.clone();
            Box::pin(async move {
                assert_eq!(method, "command");
                let asked: AskToRun = serde_json::from_value(params).unwrap();
                Ok(json!(local_device.run_command(thread, asked).await?))
            })
        });
        let owner = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as _);
        agent_socket.clone().open(Some(agent), owner).await.unwrap();
        let tools = folder.join("bin");
        std::fs::create_dir(&tools).unwrap();
        for tool in ["basename", "cat", "env", "git", "sed", "sh", "uname"] {
            symlink(Path::new("/usr/bin").join(tool), tools.join(tool)).unwrap();
        }
        let its = Self {
            remote,
            thread,
            folder,
            name,
            never_says,
            agent_socket,
            program,
        };
        its.is_fetched().await;
        its
    }

    pub async fn is_fetched(&self) {
        let its = format!("{}-", self.name);
        let local_device = &self.remote.local_device;
        let wanted = async || {
            let mut all = commands_wanted(&local_device.state(), local_device.own()).into_iter();
            all.find(|(_, root)| root.starts_with(&its))
        };
        let wanted = meh_testing::until(wanted, Option::is_some).await;
        let (extension, root) = wanted.unwrap();
        let all = local_device.home().extensions().join("commands");
        let root = all.join(extension).join(root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::copy(&self.program, root.join(self.name)).unwrap();
        std::fs::write(root.join("program"), self.name).unwrap();
    }

    pub fn command(&self, args: &[&str], own: &[(&str, &str)]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_mehd"));
        let own = own.iter().copied();
        command
            .args(["command", self.name])
            .args(args)
            .env_clear()
            .env("PATH", self.folder.join("bin"))
            .env("HOME", &*self.folder)
            .envs(own)
            .envs(self.agent_socket.environment(self.thread, None))
            .current_dir(&*self.folder)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    pub async fn says(&self, args: &[&str], own: &[(&str, &str)]) -> Output {
        meh_testing::run_command(&mut self.command(args, own)).await
    }

    pub async fn asks_to_run(&self) -> Result<Run, String> {
        let asked = AskToRun {
            name: self.name.to_owned(),
            ..AskToRun::default()
        };
        let run = self
            .remote
            .local_device
            .run_command(self.thread, asked)
            .await?;
        run.ok_or_else(|| is_off_there(self.name))
    }

    pub async fn tells(&self, args: &[&str], own: &[(&str, &str)]) -> (bool, String, String) {
        let said = self.says(args, own).await;
        let [out, error] = [said.stdout, said.stderr].map(|it| String::from_utf8(it).unwrap());
        assert!(!format!("{out}{error}").contains(self.never_says));
        (said.status.success(), out, error)
    }

    pub async fn fine(&self, args: &[&str]) -> String {
        let (went_well, out, error) = self.tells(args, &[]).await;
        assert!(went_well, "{args:?}: {out}{error}");
        out
    }

    pub async fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.fine(args).await).unwrap()
    }

    pub async fn leaves_no_files_of_a_run(&self) {
        let left = self.remote.local_device.home().0.join("run/commands");
        let left = async || std::fs::read_dir(&left).unwrap().count();
        meh_testing::until(left, |count| *count == 0).await;
    }
}

struct Says(UnboundedReceiver<Bytes>);

impl futures_core::Stream for Says {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|said| said.map(Ok))
    }
}

pub fn streams_as_told() -> (UnboundedSender<Bytes>, Response) {
    let (tell, told) = unbounded_channel();
    let kind = [("content-type", "text/event-stream")];
    let stream = (kind, Body::from_stream(Says(told))).into_response();
    (tell, stream)
}

pub async fn records_who_asks() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let hears = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut said = vec![0; 8 * 1024];
            let read = stream.read(&mut said).await.unwrap_or_default();
            let said = String::from_utf8_lossy(&said[..read]).into_owned();
            hears.lock().unwrap().push(said);
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await;
        }
    });
    (format!("http://own:secret@{address}"), asked)
}
