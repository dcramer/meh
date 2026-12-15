//! What an agent under test sees of meh.

use meh_proto::id::ThreadId;
use mehd::adapter::{Host, Work};
use serde_json::{Value, json};
use std::sync::Mutex;

/// Refuses pushes, comments on everything else, and remembers calls.
#[derive(Default)]
pub struct Meh(pub Mutex<Vec<(ThreadId, String, Value)>>);

impl Host for Meh {
    fn tools(&self) -> Value {
        json!([{"name": "notify", "description": "Leave a note",
            "inputSchema": {"type": "object", "properties": {"message": {"type": "string"}}}}])
    }
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value> {
        self.0.lock().unwrap().push((thread, name, arguments));
        Box::pin(async { json!({"content": [{"type": "text", "text": "Noted for the person."}]}) })
    }
    fn steer(&self, thread: ThreadId, params: Value) -> Work<Value> {
        self.0
            .lock()
            .unwrap()
            .push((thread, "steer".into(), params.clone()));
        let command = params["input"]["command"].to_string();
        Box::pin(async move {
            match params["when"].as_str() {
                Some("before") if command.contains("git push") => json!({"deny": "Use pr_open."}),
                Some("after") => json!({"note": "Remember to run the checks."}),
                _ => json!({}),
            }
        })
    }
}
