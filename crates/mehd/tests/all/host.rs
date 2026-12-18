use meh_proto::id::ThreadId;
use mehd::adapter::{Host, Work};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SKILL: &str = "acme-skills:ship";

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

impl Host for Meh {
    fn tools(&self) -> Value {
        json!([{"name": "notify", "description": "Leave a note",
            "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}}}])
    }
    fn skills(&self, _: ThreadId) -> Work<Vec<PathBuf>> {
        let skills = self.1.lock().unwrap().clone();
        Box::pin(async { skills })
    }
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value> {
        self.0.lock().unwrap().push((thread, name, arguments));
        Box::pin(async { json!({"content": [{"type": "text", "text": "Noted for the person."}]}) })
    }
    fn tool_done(&self, thread: ThreadId) -> Work<()> {
        let done = (thread, "tool_done".into(), Value::Null);
        self.0.lock().unwrap().push(done);
        Box::pin(async {})
    }
}
