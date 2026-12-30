use super::{gateway_client, runtime, shim_exec};
#[cfg(target_os = "macos")]
use crate::habitat::sandbox::isolation::macos_sandbox;
use crate::{
    agent_socket,
    cli_error::{CliError, Result},
    search_path::shell,
    steps,
    tools::definitions::INSTRUCTIONS,
};
use meh_proto::{json_lines, system::System};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, BufRead, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(super) struct Thread {
    socket: PathBuf,
    key: String,
}

impl Thread {
    pub(super) fn of_this_process() -> Option<Self> {
        Some(Self {
            socket: std::env::var_os(agent_socket::SOCKET_ENV)?.into(),
            key: std::env::var(agent_socket::KEY_ENV).ok()?,
        })
    }

    pub(super) fn ask(&self, method: &str, params: Value) -> Result<Value> {
        agent_socket::request(&self.socket, Some(&self.key), method, params)
    }
}

pub enum Plumbing {
    Mcp(Option<String>),
    AcpBridge(PathBuf),
    Hook,
    Command {
        name: String,
        args: Vec<OsString>,
    },
    Token {
        socket: PathBuf,
        name: String,
    },
    #[cfg(target_os = "macos")]
    Guard {
        file: PathBuf,
        command: Vec<OsString>,
    },
    AskForPath,
    SayPath {
        word: String,
    },
    Steps,
    WhatGatewayRuns,
}

pub fn read(args: &[OsString]) -> Option<Plumbing> {
    let text = |at: usize| args.get(at).map(|arg| arg.to_string_lossy().into_owned());
    Some(match (text(1)?.as_str(), args.len()) {
        ("mcp", 2 | 3) => Plumbing::Mcp(text(2)),
        ("acp-bridge", 3) => Plumbing::AcpBridge(args[2].clone().into()),
        ("hook", 2) => Plumbing::Hook,
        ("command", 3..) => Plumbing::Command {
            name: text(2)?,
            args: args[3..].to_vec(),
        },
        ("token", 4) => Plumbing::Token {
            socket: args[2].clone().into(),
            name: text(3)?,
        },
        #[cfg(target_os = "macos")]
        (macos_sandbox::GUARD_SUBCOMMAND, 4..) => Plumbing::Guard {
            file: args[2].clone().into(),
            command: args[3..].to_vec(),
        },
        ("path", 2) => Plumbing::AskForPath,
        ("steps", 2) => Plumbing::Steps,
        ("gateway-runs", 2) => Plumbing::WhatGatewayRuns,
        ("path", 3) => Plumbing::SayPath { word: text(2)? },
        _ => return None,
    })
}

pub fn run(command: Plumbing) -> Result<()> {
    match command {
        Plumbing::Mcp(server) => mcp(server),
        Plumbing::AcpBridge(config) => acp_bridge(&config),
        Plumbing::Hook => hook(),
        Plumbing::Command { name, args } => shim_exec::run(name, args),
        Plumbing::Token { socket, name } => token(&socket, &name),
        #[cfg(target_os = "macos")]
        Plumbing::Guard { file, command } => Ok(macos_sandbox::guard::run_guard(&file, &command)?),
        Plumbing::AskForPath => Ok(shell::answer()?),
        Plumbing::SayPath { word } => Ok(shell::say(&word)?),
        Plumbing::Steps => {
            print!("{}", steps::list().map_err(|error| error.to_string())?);
            Ok(())
        }
        Plumbing::WhatGatewayRuns => {
            println!("{}", runtime()?.block_on(what_gateway_runs())?);
            Ok(())
        }
    }
}

async fn what_gateway_runs() -> Result<String> {
    let reach = gateway_client::connect().await?;
    let info = reach.index.workers.get(&reach.gateway());
    let runs = info.and_then(|info| {
        let kind = System::that_runs(&info.update.build.as_ref()?.file)?;
        Some((kind.name(), info.update.number()?))
    });
    let (kind, number) =
        runs.ok_or("your gateway doesn't say what it runs yet. Try again in a minute")?;
    let channel = reach.index.state.followed_channel();
    Ok(format!("{kind} {channel} {number}"))
}

pub(super) fn outside() -> CliError {
    CliError::usage("this only works inside a thread")
}

fn acp_bridge(config_path: &Path) -> Result<()> {
    let bytes = std::fs::read(config_path)
        .map_err(|error| format!("couldn't read {}: {error}", config_path.display()))?;
    let config: meh_acp::DeclarativeConfig = serde_json::from_slice(&bytes)
        .map_err(|error| format!("invalid ACP bridge config: {error}"))?;
    let adapter = Arc::new(meh_acp::DeclarativeAdapter::new(config));
    runtime()?.block_on(meh_acp::bridge::run_stdio(adapter))?;
    Ok(())
}

fn mcp(server: Option<String>) -> Result<()> {
    let thread = Arc::new(Thread::of_this_process().ok_or_else(outside)?);
    let one_line_at_a_time = Arc::new(Mutex::new(io::stdout()));
    let send = move |message: Value| {
        let mut out = one_line_at_a_time.lock().unwrap();
        let line = json_lines::write(&message);
        let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
    };
    let in_progress = Arc::new(InProgress::default());
    for line in io::stdin().lock().split(b'\n') {
        let message = json_lines::read::<Value>(&line?);
        let Some(mut message) = message.ok().filter(Value::is_object) else {
            continue;
        };
        let id = message["id"].take();
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let params = message["params"].take();
        let is_notification = id.is_null();
        if is_notification {
            if method == "notifications/cancelled" {
                in_progress.stop(&params["requestId"]);
            }
            continue;
        }
        let (thread, send) = (thread.clone(), send.clone());
        if let Some(name) = &server {
            let asked = json!({"name": name, "method": method, "params": params});
            let in_progress = in_progress.clone();
            let stream = agent_socket::connect(&thread.socket).and_then(|stream| {
                in_progress.begin(&id, stream.try_clone()?);
                Ok(stream)
            });
            std::thread::spawn(move || {
                let reply = stream.and_then(|stream| {
                    agent_socket::request_on(stream, Some(&thread.key), "server", asked)
                });
                let was_stopped = !in_progress.end(&id);
                if was_stopped && reply.is_err() {
                    return;
                }
                let mut reply = reply.unwrap_or_else(
                    |problem| json!({"error": {"code": -32603, "message": problem.to_string()}}),
                );
                reply["jsonrpc"] = json!("2.0");
                reply["id"] = id;
                send(reply);
            });
        } else {
            std::thread::spawn(move || send(answer(&thread, &id, &method, params)));
        }
    }
    Ok(())
}

#[derive(Default)]
struct InProgress(Mutex<HashMap<String, UnixStream>>);

impl InProgress {
    fn begin(&self, id: &Value, stream: UnixStream) {
        self.0.lock().unwrap().insert(id.to_string(), stream);
    }

    fn end(&self, id: &Value) -> bool {
        self.0.lock().unwrap().remove(&id.to_string()).is_some()
    }

    fn stop(&self, id: &Value) {
        if let Some(stream) = self.0.lock().unwrap().remove(&id.to_string()) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn initialize_result(instructions: Value, params: &Value) -> Value {
    json!({
        "protocolVersion": meh_link::servers::negotiate_protocol_version(params),
        "capabilities": {"tools": {}},
        "instructions": instructions,
        "serverInfo": {
            "name": meh_link::servers::MEH,
            "version": meh_link::release::VERSION,
        },
    })
}

fn answer(thread: &Thread, id: &Value, method: &str, params: Value) -> Value {
    let result = match method {
        "initialize" => {
            let instructions = thread
                .ask("instructions", Value::Null)
                .unwrap_or_else(|_| INSTRUCTIONS.into());
            Ok(initialize_result(instructions, &params))
        }
        "ping" => Ok(json!({})),
        "tools/list" => thread
            .ask("tools", Value::Null)
            .map(|tools| json!({"tools": tools})),
        "tools/call" => thread.ask("call", params),
        _ => {
            let error = json!({"code": -32601, "message": format!("no such method: {method}")});
            return json!({"jsonrpc": "2.0", "id": id, "error": error});
        }
    };
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(problem) => {
            let error = json!({"code": -32603, "message": problem.to_string()});
            json!({"jsonrpc": "2.0", "id": id, "error": error})
        }
    }
}

fn token(socket: &Path, name: &str) -> Result<()> {
    let token = agent_socket::request(socket, None, "token", json!({"name": name}))?;
    println!("{}", token.as_str().unwrap_or_default());
    Ok(())
}

fn hook() -> Result<()> {
    io::copy(&mut io::stdin(), &mut io::sink())?;
    if let Some(thread) = Thread::of_this_process() {
        let _ = thread.ask("tool_done", Value::Null);
    }
    println!("{{}}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_initialize_negotiates_supported_versions_and_falls_back() {
        let negotiated =
            initialize_result(json!("hello"), &json!({"protocolVersion": "2025-03-26"}));
        assert_eq!(negotiated["protocolVersion"], "2025-03-26");
        assert_eq!(negotiated["serverInfo"]["name"], meh_link::servers::MEH);

        for invalid in [
            json!({}),
            json!({"protocolVersion": null}),
            json!({"protocolVersion": "2099-01-01"}),
        ] {
            let fallback = initialize_result(json!("hello"), &invalid);
            assert_eq!(fallback["protocolVersion"], "2025-11-25", "{invalid}");
        }
    }
}
