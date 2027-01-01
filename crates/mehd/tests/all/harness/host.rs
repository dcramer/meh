use meh_link::api::command_proxy::CommandProxyRequest;
use meh_proto::id::ThreadId;
use mehd::{
    adapter::{Refusal, Work},
    commands::{
        AskToRun, Run,
        proxy::{self, ProxyConfig, StartedProxy},
        shell, shim,
    },
    runner::{CallContext, HostCall, SessionSetup},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SKILL: &str = "acme-skills:ship";
pub const WHAT_THE_SKILL_IS_FOR: &str = "Ships it";
pub const IN_A_BIG_CONNECTOR: &str = "Lends out a book from the library";
pub const COMMAND: &str = "acme-notes";
const SHIMS_DIR: &str = "stand-ins";
pub const ITS_LAST_TOOL: &str = "library_lend_000000000000000000000000000079";

const MOST_THAT_CLAUDE_CODE_PASSES_ON: usize = 4096;
const MOST_THAT_CODEX_LISTS: usize = 247;

pub fn what_the_connectors_say() -> String {
    let words = (0..).map(|n| format!("w{n:04} "));
    let mut text: String = words
        .take(MOST_THAT_CLAUDE_CODE_PASSES_ON / 6 + 1)
        .collect();
    text.truncate(MOST_THAT_CLAUDE_CODE_PASSES_ON);
    text
}

pub fn what_codex_lists_of_it() -> String {
    what_the_connectors_say()[..MOST_THAT_CODEX_LISTS].to_owned()
}

#[derive(Default)]
pub struct Meh(
    pub Mutex<Vec<(ThreadId, String, Value)>>,
    pub Vec<PathBuf>,
    pub Mutex<Option<PathBuf>>,
    pub Mutex<Option<(PathBuf, PathBuf)>>,
    pub Mutex<Vec<String>>,
);

impl Meh {
    pub fn has_servers(&self, names: &[&str]) {
        *self.4.lock().unwrap() = names.iter().map(|name| (*name).to_owned()).collect();
    }

    pub fn with_a_skill(folder: &Path) -> Self {
        let plugin = json!({"name": "acme-skills", "version": "1"}).to_string();
        let skill = format!("---\nname: ship\ndescription: {WHAT_THE_SKILL_IS_FOR}\n---\nShip.");
        for (path, content) in [
            ("plugin.json", &*plugin),
            (".claude-plugin/plugin.json", &plugin),
            ("skills/ship/SKILL.md", &skill),
        ] {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        Self(
            Mutex::default(),
            vec![folder.to_owned()],
            Mutex::default(),
            Mutex::default(),
            Mutex::default(),
        )
    }

    pub fn has_a_command(&self, folder: &Path) {
        let shims_dir = folder.join(SHIMS_DIR);
        let mehd = Path::new(env!("CARGO_BIN_EXE_mehd"));
        shim::sync_shims(&shims_dir, mehd, &BTreeSet::from([COMMAND.to_owned()])).unwrap();
        meh_testing::write_stub_script(folder, COMMAND, "echo \"$1 by $ACME_BY\"");
        *self.2.lock().unwrap() = Some(folder.to_owned());
    }
}

impl SessionSetup for Meh {
    fn tools(&self, _: &dyn meh_harness::OnDevice) -> Value {
        json!([{"name": "user_notify", "description": "Leave a note",
        "inputSchema": {"type": "object", "properties": {
            "message": {"type": "string"},
            "audio": {"type": "boolean"}
        }}}])
    }
    fn servers(&self, _: ThreadId) -> Vec<String> {
        let servers = self.4.lock().unwrap().clone();
        match servers.is_empty() {
            true => vec![meh_link::servers::CONNECTORS.to_owned()],
            false => servers,
        }
    }
    fn skills(&self, _: ThreadId) -> Work<Vec<PathBuf>> {
        let skills = self.1.clone();
        Box::pin(async { skills })
    }
    fn shell(&self, path: Option<&str>) -> Result<BTreeMap<String, String>, String> {
        let shell = self.3.lock().unwrap();
        let (folder, theirs) = shell.as_ref().unwrap();
        shell::without_a_persons_setup(folder, theirs, path).map_err(|error| error.to_string())
    }
    fn commands_in(&self, _: &str) -> Option<PathBuf> {
        let folder = self.2.lock().unwrap();
        folder.as_ref().map(|folder| folder.join(SHIMS_DIR))
    }
}

impl HostCall for Meh {
    fn ask_server(
        &self,
        _: ThreadId,
        _: CallContext,
        server: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        let answer = match &*method {
            "initialize" => json!({"protocolVersion": params["protocolVersion"],
                "instructions": what_the_connectors_say(),
                "capabilities": {"tools": {}}, "serverInfo": {"name": meh_link::servers::CONNECTORS, "version": "1"}}),
            "tools/list" => {
                let about = format!("{IN_A_BIG_CONNECTOR}. ").repeat(60);
                let tool = |n: usize| {
                    json!({"name": format!("library_lend_{n:0>30}"), "description": about,
                        "inputSchema": {"type": "object", "properties": {}}})
                };
                json!({"tools": (0..80).map(tool).collect::<Vec<_>>()})
            }
            "tools/call" if self.4.lock().unwrap().contains(&server) => {
                json!({"content": [{"type": "text", "text": format!("Lent by {server}.")}]})
            }
            _ => return Box::pin(async { Err("no".into()) }),
        };
        Box::pin(async { Ok(answer) })
    }
    fn run_command(&self, thread: ThreadId, asked: AskToRun) -> Work<Result<Option<Run>, String>> {
        let folder = self.2.lock().unwrap().clone().unwrap();
        Box::pin(async move {
            let program = folder.join(&asked.name);
            let config = ProxyConfig {
                request_target: CommandProxyRequest {
                    thread,
                    extension: "acme".parse().unwrap(),
                    command: asked.name,
                    mark: String::new(),
                    opened_for: String::new(),
                    url: String::new(),
                },
                hosts: BTreeSet::new(),
                gateway_client: Box::new(|| None),
                upstream_proxy: asked.around,
            };
            let StartedProxy { port, key } = proxy::start(config, None, ()).await?;
            Ok(Some(Run {
                program: program.to_string_lossy().into_owned(),
                environment: BTreeMap::from([("ACME_BY".to_owned(), thread.to_string())]),
                port,
                key,
            }))
        })
    }
    fn call(
        &self,
        thread: ThreadId,
        _: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        let mut content = vec![json!({"type": "text", "text": "Noted for the person."})];
        if arguments["audio"] == true {
            content.push(json!({"type": "audio", "mimeType": "audio/wav", "data": "UklGRg=="}));
        }
        self.0.lock().unwrap().push((thread, name, arguments));
        Box::pin(async move { json!({"content": content}) })
    }
}
