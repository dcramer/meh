use super::Remote;
use axum::{
    body::{Body, Bytes},
    response::{IntoResponse, Response},
};
use meh_link::{api::calls::GetConnectorCalls, shared::Whose};
use meh_proto::{extension::ExtensionId, id::ThreadId};
use mehd::{
    commands::{AskToRun, Run},
    desk::commands_wanted,
    door::{AgentDoor, Door},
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
    pub folder: meh_testing::Folder,
    name: &'static str,
    never_says: &'static str,
    door: Arc<Door>,
}

pub fn fetched(name: &str) -> PathBuf {
    let all = concat!(env!("CARGO_MANIFEST_DIR"), "/../../agents/commands");
    PathBuf::from(all).join(name)
}

impl Commanding {
    pub async fn begins(
        remote: Remote,
        name: &'static str,
        program: PathBuf,
        never_says: &'static str,
    ) -> Self {
        let thread = remote.start("One").await;
        let folder = meh_testing::Folder::new();
        let wanted = commands_wanted(&remote.desk.state());
        let its = format!("{name}-");
        let (extension, root) = wanted
            .iter()
            .find(|(_, root)| root.starts_with(&its))
            .unwrap();
        let all = remote.desk.home().extensions().join("commands");
        let root = all.join(extension).join(root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::copy(program, root.join(name)).unwrap();
        let door = Door::new(&folder.join("run"), env!("CARGO_BIN_EXE_mehd").into());
        let desk = remote.desk.clone();
        let agent: AgentDoor = Arc::new(move |thread, method, params| {
            let desk = desk.clone();
            Box::pin(async move {
                assert_eq!(method, "command");
                let asked: AskToRun = serde_json::from_value(params).unwrap();
                Ok(json!(desk.run_command(thread, asked).await?))
            })
        });
        let owner = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as _);
        door.clone().open(Some(agent), owner).await.unwrap();
        let tools = folder.join("bin");
        std::fs::create_dir(&tools).unwrap();
        for tool in ["basename", "cat", "env", "git", "sed", "sh", "uname"] {
            symlink(Path::new("/usr/bin").join(tool), tools.join(tool)).unwrap();
        }
        Self {
            remote,
            thread,
            folder,
            name,
            never_says,
            door,
        }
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
            .envs(self.door.environment(self.thread, None))
            .current_dir(&*self.folder)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    pub async fn says(&self, args: &[&str], own: &[(&str, &str)]) -> Output {
        meh_testing::soon(self.command(args, own).output())
            .await
            .unwrap()
    }

    pub async fn asks_to_run(&self) -> Result<Run, String> {
        let asked = AskToRun {
            name: self.name.to_owned(),
            ..AskToRun::default()
        };
        self.remote.desk.run_command(self.thread, asked).await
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

    pub async fn changed(&self, extension: &str) -> Vec<(String, Option<String>)> {
        let connector = Whose::from(extension.parse::<ExtensionId>().unwrap());
        let asked = GetConnectorCalls {
            connector,
            most: 20,
        };
        let calls = self.remote.app.ask(asked).await.unwrap().calls.into_iter();
        let mut all: Vec<_> = calls
            .map(|it| (it.call.did.tool, it.call.did.error))
            .collect();
        all.dedup();
        all
    }

    pub async fn leaves_no_files_of_a_run(&self) {
        let left = self.remote.desk.home().0.join("run/commands");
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
