use meh_proto::id::ThreadId;
use mehd::{
    adapter::{Refusal, Work},
    runner::{CallContext, HostCall, SessionSetup},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SKILL: &str = "acme-skills:ship";
pub const IN_A_BIG_CONNECTOR: &str = "Lends out a book from the library";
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
    pub Mutex<Vec<PathBuf>>,
);

impl Meh {
    pub fn with_a_skill(folder: &Path) -> Self {
        let plugin = json!({"name": "acme-skills", "version": "1"}).to_string();
        let skill = "---\nname: ship\ndescription: Ships it\n---\nShip.";
        for (path, content) in [
            ("plugin.json", &*plugin),
            (".claude-plugin/plugin.json", &plugin),
            ("skills/ship/SKILL.md", skill),
        ] {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        Self(Mutex::default(), Mutex::new(vec![folder.to_owned()]))
    }
}

impl SessionSetup for Meh {
    fn tools(&self) -> Value {
        json!([{"name": "user_notify", "description": "Leave a note",
            "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}}}])
    }
    fn servers(&self, _: ThreadId) -> Vec<String> {
        vec!["connectors".to_owned()]
    }
    fn skills(&self, _: ThreadId) -> Work<Vec<PathBuf>> {
        let skills = self.1.lock().unwrap().clone();
        Box::pin(async { skills })
    }
}

impl HostCall for Meh {
    fn ask_server(
        &self,
        _: ThreadId,
        _: CallContext,
        _: String,
        method: String,
        params: Value,
    ) -> Work<Result<Value, Refusal>> {
        let answer = match &*method {
            "initialize" => json!({"protocolVersion": params["protocolVersion"],
                "instructions": what_the_connectors_say(),
                "capabilities": {"tools": {}}, "serverInfo": {"name": "connectors", "version": "1"}}),
            "tools/list" => {
                let about = format!("{IN_A_BIG_CONNECTOR}. ").repeat(60);
                let tool = |n: usize| {
                    json!({"name": format!("library_lend_{n:0>30}"), "description": about,
                        "inputSchema": {"type": "object", "properties": {}}})
                };
                json!({"tools": (0..80).map(tool).collect::<Vec<_>>()})
            }
            _ => return Box::pin(async { Err("no".into()) }),
        };
        Box::pin(async { Ok(answer) })
    }
    fn call(
        &self,
        thread: ThreadId,
        _: CallContext,
        name: String,
        arguments: Value,
    ) -> Work<Value> {
        self.0.lock().unwrap().push((thread, name, arguments));
        Box::pin(async { json!({"content": [{"type": "text", "text": "Noted for the person."}]}) })
    }
}
