use crate::{
    door,
    problem::{Problem, Result},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

struct Thread {
    socket: PathBuf,
    key: String,
}

impl Thread {
    fn of_this_process() -> Option<Self> {
        Some(Self {
            socket: std::env::var_os(door::SOCKET)?.into(),
            key: std::env::var(door::KEY).ok()?,
        })
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value> {
        door::ask(&self.socket, Some(&self.key), method, params)
    }
}

pub enum Plumbing {
    Mcp(Option<String>),
    Hook,
    Token { socket: PathBuf, name: String },
}

pub fn read(args: &[OsString]) -> Option<Plumbing> {
    let text = |at: usize| args.get(at).map(|arg| arg.to_string_lossy().into_owned());
    Some(match (text(1)?.as_str(), args.len()) {
        ("mcp", 2 | 3) => Plumbing::Mcp(text(2)),
        ("hook", 2) => Plumbing::Hook,
        ("token", 4) => Plumbing::Token {
            socket: args[2].clone().into(),
            name: text(3)?,
        },
        _ => return None,
    })
}

pub fn run(command: Plumbing) -> Result<()> {
    match command {
        Plumbing::Mcp(server) => mcp(server),
        Plumbing::Hook => hook(),
        Plumbing::Token { socket, name } => token(&socket, &name),
    }
}

fn outside() -> Problem {
    Problem::usage("this only works inside a thread")
}

fn mcp(server: Option<String>) -> Result<()> {
    let thread = Arc::new(Thread::of_this_process().ok_or_else(outside)?);
    let one_line_at_a_time = Arc::new(Mutex::new(io::stdout()));
    let send = move |message: Value| {
        let mut out = one_line_at_a_time.lock().unwrap();
        let _ = writeln!(out, "{message}").and_then(|()| out.flush());
    };
    for line in io::stdin().lock().lines() {
        let line = line?;
        let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message["id"].take();
        let is_notification = id.is_null();
        if is_notification {
            continue;
        }
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let params = message["params"].take();
        let (thread, send, server) = (thread.clone(), send.clone(), server.clone());
        let answer_beside_the_others = move || {
            if let Some(name) = server {
                let asked = thread.ask(
                    "server",
                    json!({"name": name, "method": method, "params": params}),
                );
                let mut reply = asked.unwrap_or_else(
                    |problem| json!({"error": {"code": -32603, "message": problem.to_string()}}),
                );
                reply["jsonrpc"] = json!("2.0");
                reply["id"] = id;
                return send(reply);
            }
            let result = match method.as_str() {
                "initialize" => Ok(json!({
                    "protocolVersion": params["protocolVersion"],
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "meh", "version": meh_link::release::VERSION},
                })),
                "ping" => Ok(json!({})),
                "tools/list" => thread
                    .ask("tools", Value::Null)
                    .map(|tools| json!({"tools": tools})),
                "tools/call" => thread.ask("call", params),
                _ => {
                    let error =
                        json!({"code": -32601, "message": format!("no such method: {method}")});
                    return send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                }
            };
            send(match result {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err(problem) => {
                    let error = json!({"code": -32603, "message": problem.to_string()});
                    json!({"jsonrpc": "2.0", "id": id, "error": error})
                }
            });
        };
        std::thread::spawn(answer_beside_the_others);
    }
    Ok(())
}

fn token(socket: &Path, name: &str) -> Result<()> {
    let token = door::ask(socket, None, "token", json!({"name": name}))?;
    println!("{}", token.as_str().unwrap_or_default());
    Ok(())
}

fn hook() -> Result<()> {
    let text = io::read_to_string(io::stdin())?;
    let input: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let is_antigravitys = input["toolCall"].is_object();
    let asked = if is_antigravitys {
        antigravitys_call(&input)
    } else {
        call(&input)
    };
    let advice_if_any = Thread::of_this_process()
        .and_then(|thread| thread.ask("steer", asked).ok())
        .unwrap_or_default();
    let answer = if is_antigravitys {
        Some(for_antigravity(&input, &advice_if_any))
    } else {
        for_the_others(&input, &advice_if_any)
    };
    if let Some(answer) = answer {
        println!("{answer}");
    }
    Ok(())
}

fn when(event: &Value) -> &'static str {
    if event == "PreToolUse" {
        "before"
    } else {
        "after"
    }
}

fn call(input: &Value) -> Value {
    let when = when(&input["hook_event_name"]);
    json!({"when": when, "tool": input["tool_name"], "input": input["tool_input"]})
}

fn antigravitys_call(input: &Value) -> Value {
    let (call, when) = (&input["toolCall"], when(&input["hookEventName"]));
    let given = &call["args"];
    match call["name"].as_str() {
        Some("run_command") => json!({
            "when": when, "tool": "Bash", "input": {"command": given["CommandLine"]},
        }),
        Some("write_file" | "edit_file") => json!({
            "when": when, "tool": "Edit", "input": {"file_path": given["Path"]},
        }),
        _ => json!({"when": when, "tool": call["name"], "input": given}),
    }
}

fn for_the_others(input: &Value, advice: &Value) -> Option<Value> {
    let mut output = if let Some(reason) = advice["deny"].as_str() {
        json!({"permissionDecision": "deny", "permissionDecisionReason": reason})
    } else {
        json!({"additionalContext": advice["note"].as_str()?})
    };
    output["hookEventName"] = input["hook_event_name"].clone();
    Some(json!({"hookSpecificOutput": output}))
}

fn for_antigravity(input: &Value, advice: &Value) -> Value {
    if let Some(reason) = advice["deny"].as_str() {
        return json!({"decision": "deny", "reason": reason});
    }
    match (advice["note"].as_str(), input["result"].as_str()) {
        (Some(note), Some(result)) => json!({"overwriteResult": format!("{result}\n\n{note}")}),
        _ => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravitys_calls_are_asked_about_like_everyone_elses() {
        let command = json!({"hookEventName": "PreToolUse", "toolCall": {
            "id": "1", "name": "run_command", "args": {"CommandLine": "git push origin main"}}});
        assert_eq!(
            antigravitys_call(&command),
            json!({"when": "before", "tool": "Bash", "input": {"command": "git push origin main"}})
        );
        let edit = json!({"hookEventName": "PostToolUse", "result": "Done.", "toolCall": {
            "id": "2", "name": "edit_file", "args": {"Path": "/work/api/a.rs", "Target": "x"}}});
        assert_eq!(
            antigravitys_call(&edit),
            json!({"when": "after", "tool": "Edit", "input": {"file_path": "/work/api/a.rs"}})
        );
    }

    #[test]
    fn antigravity_hears_a_note_after_what_the_tool_said() {
        let edit = json!({"hookEventName": "PostToolUse", "result": "Done."});
        let noted = for_antigravity(&edit, &json!({"note": "Run the linter."}));
        assert_eq!(
            noted,
            json!({"overwriteResult": "Done.\n\nRun the linter."})
        );
        assert_eq!(for_antigravity(&edit, &json!({})), json!({}));
        let push = json!({"hookEventName": "PreToolUse"});
        assert_eq!(
            for_antigravity(&push, &json!({"deny": "Not there."})),
            json!({"decision": "deny", "reason": "Not there."})
        );
    }

    #[test]
    fn the_others_are_only_answered_when_theres_something_to_say() {
        let push = json!({"hook_event_name": "PreToolUse"});
        assert_eq!(for_the_others(&push, &json!({})), None);
        assert_eq!(
            for_the_others(&push, &json!({"deny": "Not there."})).unwrap()["hookSpecificOutput"],
            json!({"hookEventName": "PreToolUse", "permissionDecision": "deny",
                "permissionDecisionReason": "Not there."})
        );
    }
}
