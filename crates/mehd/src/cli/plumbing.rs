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
                    "serverInfo": {"name": "meh", "version": env!("CARGO_PKG_VERSION")},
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
    let event = input["hook_event_name"].as_str().unwrap_or_default();
    let when = if event == "PreToolUse" {
        "before"
    } else {
        "after"
    };
    let params = json!({"when": when, "tool": input["tool_name"], "input": input["tool_input"]});
    let advice_if_any = Thread::of_this_process()
        .and_then(|thread| thread.ask("steer", params).ok())
        .unwrap_or_default();
    let output = if let Some(reason) = advice_if_any["deny"].as_str() {
        json!({"permissionDecision": "deny", "permissionDecisionReason": reason})
    } else if let Some(note) = advice_if_any["note"].as_str() {
        json!({"additionalContext": note})
    } else {
        return Ok(());
    };
    let mut output = output;
    output["hookEventName"] = json!(event);
    println!("{}", json!({"hookSpecificOutput": output}));
    Ok(())
}
