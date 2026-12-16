//! The `meh` command: setting a computer up, and what agents in a thread can do.

use crate::{
    config::{self, Config, JoinError},
    desk::Home,
    doctor, door, service,
};
use clap::{Args, Parser, Subcommand};
use meh_link::{client, pairing::Code};
use serde_json::{Map, Value, json};
use std::{
    io::{self, BufRead, IsTerminal, Read, Write},
    net::IpAddr,
    path::PathBuf,
    process::ExitCode,
    sync::{Arc, Mutex},
    time::Duration,
};

/// meh runs coding agents, each in its own git worktree.
#[derive(Parser)]
#[command(name = "meh", version, disable_help_subcommand = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[command(flatten)]
    pub run: Run,
}

/// Without a command, this runs mehd itself.
#[derive(Args)]
pub struct Run {
    /// Run as a gateway
    #[arg(long, hide = true)]
    pub gateway: bool,
    /// Join a gateway, then run
    #[arg(long, value_name = "ADDRESS", hide = true, conflicts_with = "gateway")]
    pub join: Option<String>,
    /// The one-time code from the app
    #[arg(long, hide = true)]
    pub code: Option<Code>,
    /// Listen on this address instead of the local network and Tailscale
    #[arg(long, hide = true, requires = "gateway")]
    pub listen: Vec<IpAddr>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Make this computer your gateway: the one your apps connect to
    Gateway {
        /// The one-time code from the app
        #[arg(long)]
        code: Option<Code>,
        /// Listen on this address instead of the local network and Tailscale
        #[arg(long)]
        listen: Vec<IpAddr>,
    },
    /// Join a gateway, so threads can run on this computer too
    Join {
        /// The gateway's address. Defaults to the one tried last
        address: Option<String>,
        /// The one-time code from the app
        #[arg(long)]
        code: Option<Code>,
    },
    /// Show a code for connecting an app or another computer
    Code,
    /// Show what your devices did, newest last
    Audit {
        /// How many lines
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Start mehd in the background, or restart it
    Start,
    /// Stop mehd, and don't start it again
    Stop,
    /// Check that everything works, and say what to do if it doesn't
    Doctor {
        /// Print a report to share, without secrets in it
        #[arg(long)]
        report: bool,
        #[arg(long, hide = true)]
        json: bool,
    },
    /// Leave the gateway this computer joined
    Reset {
        /// Don't ask first
        #[arg(long)]
        yes: bool,
    },
    /// Remove meh from this computer
    Uninstall,

    /// Start, message, follow and stop other threads
    #[command(subcommand)]
    Thread(Thread),
    /// Be told when something happens, instead of polling for it
    Wait {
        #[command(subcommand)]
        what: Wait,
        /// How long at most. Defaults to 60, and can be up to 1440
        #[arg(long, global = true)]
        minutes: Option<f64>,
    },
    /// Give the person your answer, in Markdown
    Reply { message: String },
    /// Ask the person something. The answer comes as a message
    Ask {
        question: String,
        /// A choice to offer. Repeat it for more, up to 9
        #[arg(long = "choice", short)]
        choices: Vec<String>,
        /// The choice you'd make, counting from 1
        #[arg(long)]
        pick: Option<usize>,
    },
    /// List computers that could run a thread in this project
    Computers {
        /// Only ones with this tag
        #[arg(long)]
        tag: Option<String>,
    },
    /// Leave a note in the conversation
    Notify { message: String },
    /// Show something in the conversation, from a file or standard input
    Show {
        file: Option<PathBuf>,
        /// markdown, table, chart or html. Taken from the file's name if left out
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        title: Option<String>,
    },
    /// Open a page in the person's Preview panel
    Preview { url: String },
    /// Open this thread's pull request, or see how it's doing
    #[command(subcommand)]
    Pr(Pr),

    /// Serve meh's tools to an agent over MCP, or pass on one of the project's servers
    #[command(hide = true)]
    Mcp { server: Option<String> },
    /// Runs around each of an agent's tool calls
    #[command(hide = true)]
    Hook,
    /// Prints the ChatGPT token lent to this computer, for Codex. It asks again whenever one
    /// is refused, so a thread outlives its token
    #[command(hide = true)]
    Token { socket: PathBuf, name: String },
}

#[derive(Subcommand)]
pub enum Thread {
    /// Start another agent on a separate piece of work
    Start {
        /// Everything it needs to know
        prompt: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// A computer, a tag such as gpu, or anywhere. Defaults to this computer
        #[arg(long)]
        on: Option<String>,
    },
    /// Send a thread a message
    Send { thread: String, message: String },
    /// Read a thread's state, latest messages and changed files
    Read {
        thread: String,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// List the threads you started
    List {
        /// Every open thread in this project
        #[arg(long)]
        project: bool,
    },
    /// Stop a thread you started
    Stop { thread: String },
}

#[derive(Subcommand)]
pub enum Wait {
    /// Until these are finished, or one needs the person
    Threads {
        #[arg(required = true)]
        threads: Vec<String>,
    },
    /// Until your pull request's checks are done
    Checks,
    /// Until somebody reviews or comments on your pull request
    Review,
    /// Until `--minutes` are over
    Time,
}

#[derive(Subcommand)]
pub enum Pr {
    /// Push your branch and open a pull request
    Open {
        #[arg(long)]
        title: String,
        /// In Markdown
        #[arg(long)]
        body: String,
        /// Ready for review, not a draft
        #[arg(long)]
        ready: bool,
    },
    /// Read its checks, reviews and comments
    Status,
}

/// Leaves out what wasn't given, so the tool's own default applies.
fn given<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let kept = pairs.into_iter().filter(|(_, value)| !value.is_null());
    Value::Object(
        kept.map(|(name, value)| (name.to_owned(), value))
            .collect::<Map<_, _>>(),
    )
}

fn kind_of(file: Option<&PathBuf>) -> &'static str {
    match file.and_then(|file| file.extension()?.to_str()) {
        Some("csv") => "table",
        Some("html" | "htm") => "html",
        Some("json") => "chart",
        _ => "markdown",
    }
}

/// The tool behind a command, or `None` for commands that aren't tools.
fn tool(command: &Command) -> io::Result<Option<(&'static str, Value)>> {
    Ok(Some(match command {
        Command::Thread(Thread::Start {
            prompt,
            title,
            profile,
            model,
            effort,
            on,
        }) => (
            "thread_start",
            given([
                ("prompt", json!(prompt)),
                ("title", json!(title)),
                ("profile", json!(profile)),
                ("model", json!(model)),
                ("effort", json!(effort)),
                ("on", json!(on)),
            ]),
        ),
        Command::Thread(Thread::Send { thread, message }) => {
            ("thread_send", json!({"thread": thread, "message": message}))
        }
        Command::Thread(Thread::Read { thread, limit }) => (
            "thread_read",
            given([("thread", json!(thread)), ("limit", json!(limit))]),
        ),
        Command::Thread(Thread::List { project }) => (
            "thread_list",
            json!({"scope": if *project { "project" } else { "children" }}),
        ),
        Command::Thread(Thread::Stop { thread }) => ("thread_stop", json!({"thread": thread})),
        Command::Wait { what, minutes } => {
            let (what, threads) = match what {
                Wait::Threads { threads } => ("threads", json!(threads)),
                Wait::Checks => ("checks", Value::Null),
                Wait::Review => ("review", Value::Null),
                Wait::Time => ("time", Value::Null),
            };
            let arguments = [
                ("for", json!(what)),
                ("threads", threads),
                ("minutes", json!(minutes)),
            ];
            ("wait", given(arguments))
        }
        Command::Reply { message } => ("reply", json!({"message": message})),
        Command::Ask {
            question,
            choices,
            pick,
        } => {
            // People count from one.
            let pick = pick.and_then(|pick| pick.checked_sub(1));
            let arguments = [
                ("question", json!(question)),
                ("choices", json!(choices)),
                ("pick", json!(pick)),
            ];
            ("ask_user", given(arguments))
        }
        Command::Computers { tag } => ("computers", given([("tag", json!(tag))])),
        Command::Notify { message } => ("notify", json!({"message": message})),
        Command::Show { file, kind, title } => {
            let content = match file {
                Some(file) => std::fs::read_to_string(file).map_err(|error| {
                    let text = match error.kind() {
                        io::ErrorKind::InvalidData => format!(
                            "{} isn't text, and that's all this can show",
                            file.display()
                        ),
                        _ => format!("couldn't read {}: {error}", file.display()),
                    };
                    io::Error::new(error.kind(), text)
                })?,
                None => io::read_to_string(io::stdin())?,
            };
            let name = file
                .as_ref()
                .and_then(|file| Some(file.file_name()?.to_string_lossy().into_owned()));
            let title = title.as_ref().or(name.as_ref());
            let kind = kind.as_deref().unwrap_or_else(|| kind_of(file.as_ref()));
            (
                "show",
                given([
                    ("content", json!(content)),
                    ("kind", json!(kind)),
                    ("title", json!(title)),
                ]),
            )
        }
        Command::Preview { url } => ("preview", json!({"url": url})),
        Command::Pr(Pr::Open { title, body, ready }) => (
            "pr_open",
            json!({"title": title, "body": body, "draft": !ready}),
        ),
        Command::Pr(Pr::Status) => ("pr_status", json!({})),
        _ => return Ok(None),
    }))
}

/// This thread's way in, from the environment mehd gave it.
struct Inside {
    socket: PathBuf,
    key: String,
}

impl Inside {
    fn new() -> Option<Self> {
        Some(Self {
            socket: std::env::var_os(door::SOCKET)?.into(),
            key: std::env::var(door::KEY).ok()?,
        })
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        door::ask(&self.socket, Some(&self.key), method, params)
    }
}

pub fn run(command: Command) -> ExitCode {
    let result = match tool(&command) {
        Ok(Some((name, arguments))) => use_tool(name, arguments),
        Ok(None) => match command {
            Command::Mcp { server } => mcp(server),
            Command::Hook => hook(),
            Command::Token { socket, name } => token(&socket, &name),
            other => {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build();
                runtime
                    .map_err(|error| error.to_string())
                    .and_then(|r| r.block_on(set_up(other)))
            }
        },
        Err(error) => Err(error.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("meh: {error}");
            ExitCode::FAILURE
        }
    }
}

fn use_tool(name: &str, arguments: Value) -> Result<(), String> {
    let inside = Inside::new().ok_or("this only works inside a thread")?;
    let reply = inside.ask("call", json!({"name": name, "arguments": arguments}))?;
    let content = reply["content"].as_array().into_iter().flatten();
    let text = content
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if reply["isError"] == true {
        return Err(text);
    }
    println!("{text}");
    Ok(())
}

// --- Setting up ---------------------------------------------------------------

async fn set_up(command: Command) -> Result<(), String> {
    let home = config::home();
    let say = |error: io::Error| error.to_string();
    match command {
        Command::Gateway { code, listen } => {
            service::not_as_root().map_err(say)?;
            let mut config = Config::load(&home).map_err(say)?;
            config
                .become_gateway(&home, listen)
                .map_err(|error| error.to_string())?;
            start(&home)?;
            let status = wait_for(&home).await?;
            let addresses: Vec<_> = status["gateway"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let shown = addresses
                .iter()
                .find(|a| !a.starts_with("127."))
                .or(addresses.first());
            let shown = shown.ok_or("mehd is running, but isn't listening anywhere")?;
            let host = shown.rsplit_once(':').map_or(*shown, |(host, _)| host);
            println!("meh: {} is your gateway, listening on {host}", config.name);
            // An app that made up the code has it already.
            let link = match code {
                Some(code) => {
                    owner(&home, "offer", json!({"code": code.reveal()})).await?;
                    format!("https://{shown}")
                }
                None => {
                    let new = owner(&home, "code", Value::Null).await?;
                    client::invitation(shown, new["code"].as_str().unwrap_or_default())
                }
            };
            println!("meh: to connect, paste this link into meh:\n\n  {link}\n");
            println!("meh: it works once, for 10 minutes. For another one, run: meh code");
            Ok(())
        }
        Command::Join { address, code } => {
            service::not_as_root().map_err(say)?;
            let mut config = Config::load(&home).map_err(say)?;
            let tried = match &config.role {
                config::Role::Joining { address } => Some(address.clone()),
                _ => None,
            };
            let address = address
                .or(tried)
                .ok_or("which gateway? Run: meh join <address>")?;
            join(&home, &mut config, &address, code.as_ref()).await?;
            start(&home)?;
            println!(
                "meh: joined {} as {}",
                config.belongs_to().unwrap_or_default(),
                config.name
            );
            Ok(())
        }
        Command::Code => {
            let new = owner(&home, "code", Value::Null).await?;
            let code = new["code"].as_str().unwrap_or_default();
            let address = new["addresses"][0].as_str().unwrap_or_default();
            println!("{}\n", client::invitation(address, code));
            println!("Paste that link into meh on another device. It works once, for 10 minutes.");
            println!("To run agents on another computer, run this on it instead:");
            println!("meh join {address} --code {code}");
            Ok(())
        }
        Command::Audit { limit } => {
            let audited = owner(&home, "audit", json!({"limit": limit})).await?;
            for it in audited.as_array().into_iter().flatten().rev() {
                let at =
                    jiff::Timestamp::from_millisecond(it["at_ms"].as_i64().unwrap_or_default())
                        .unwrap_or_default();
                let at = at
                    .to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime("%Y-%m-%d %H:%M:%S");
                let device = it["device"]
                    .as_str()
                    .or(it["id"].as_str())
                    .unwrap_or_default();
                println!(
                    "{at}  {device}  {}",
                    it["what"].as_str().unwrap_or_default()
                );
            }
            Ok(())
        }
        Command::Start => {
            if Config::load(&home).map_err(say)?.belongs_to().is_none() {
                return Err(
                    "this computer isn't set up. Run: meh gateway, or meh join <address>".into(),
                );
            }
            start(&home)?;
            wait_for(&home).await.map(drop)
        }
        Command::Stop => {
            service::remove(&home).map_err(say)?;
            println!("meh: stopped. To start it again, run: meh start");
            Ok(())
        }
        Command::Doctor { report, json } => {
            if report {
                println!("{}", doctor::report(&home).await);
                return Ok(());
            }
            let checks = doctor::check(&home).await;
            if json {
                println!("{}", doctor::as_json(&checks));
                return Ok(());
            }
            for (fine, text) in &checks {
                println!("{} {text}", if *fine { "✓" } else { "✗" });
            }
            match checks.iter().filter(|(fine, _)| !fine).count() {
                0 => Ok(()),
                1 => Err("1 thing needs attention".to_owned()),
                count => Err(format!("{count} things need attention")),
            }
        }
        Command::Reset { yes } => {
            let mut config = Config::load(&home).map_err(say)?;
            let Some(name) = config.belongs_to().map(str::to_owned) else {
                return Err("this computer hasn't joined a gateway".to_owned());
            };
            let question = format!(
                "Leave {name}? Its threads stay on this computer, but no app can reach them"
            );
            if !yes && !confirm(&question)? {
                return Ok(());
            }
            service::remove(&home).map_err(say)?;
            config.role = config::Role::Undecided;
            config.save(&home).map_err(say)?;
            println!("meh: done. Remove this computer in the app too, under Settings, Devices");
            Ok(())
        }
        Command::Uninstall => uninstall(&home),
        _ => unreachable!("handled before this"),
    }
}

pub async fn join(
    home: &Home,
    config: &mut Config,
    address: &str,
    code: Option<&Code>,
) -> Result<(), String> {
    let show = |code: &str| {
        println!("meh: in the app, choose Add a computer, then enter this code: {code}");
        println!("meh: waiting. The code works once, for 10 minutes");
    };
    config.join(home, address, code, show).await.map_err(|error| {
        let unreachable =
            matches!(error, JoinError::Client(meh_link::client::ClientError::Unreachable { .. }));
        if unreachable {
            format!(
                "can't reach {address}\n     Put this computer on your tailnet, then run: meh join\n     \
                 Or connect it through SSH from the meh app."
            )
        } else {
            error.to_string()
        }
    })
}

fn start(home: &Home) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let user = std::env::var("USER").unwrap_or_else(|_| "you".to_owned());
    match service::start(&program, home) {
        Ok(service::Started::Service) => {
            println!("meh: installed as a service for {user}");
            println!("meh: set to keep running after you log out");
        }
        Ok(service::Started::UntilLogout { command }) => {
            println!("meh: installed as a service for {user}");
            println!("meh: it stops when you log out. To keep it running, run: {command}");
        }
        Ok(service::Started::ByItself) => {
            println!("meh: started. This system has no systemd, so after a restart run: meh start");
        }
        Err(error) => return Err(format!("couldn't start mehd: {error}")),
    }
    Ok(())
}

/// Until mehd answers, or it's clear that it won't.
async fn wait_for(home: &Home) -> Result<Value, String> {
    let log = service::log_file(home);
    let mut last = Err(String::new());
    for _ in 0..100 {
        last = owner(home, "status", Value::Null).await;
        if last.as_ref().is_ok_and(is_up) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    last.map_err(|_| {
        let why = std::fs::read(&log).ok().and_then(|log| last_words(&log));
        let why = why.map_or_else(
            || "mehd didn't start".to_owned(),
            |why| format!("mehd didn't start: {why}"),
        );
        format!("{why}. Its log is {}", log.display())
    })
}

/// It answers here a moment before it listens on the network.
fn is_up(status: &Value) -> bool {
    status["gateway"]
        .as_array()
        .is_none_or(|addresses| !addresses.is_empty())
}

/// What mehd said as it gave up, if that's the last thing in its log.
fn last_words(log: &[u8]) -> Option<String> {
    let log = String::from_utf8_lossy(log);
    let last = log.lines().rev().find(|line| !line.trim().is_empty())?;
    let why = last.strip_prefix("mehd: ")?.trim_end_matches('.');
    Some(why.to_owned())
}

async fn owner(home: &Home, method: &'static str, params: Value) -> Result<Value, String> {
    let socket = home.0.join("run/mehd.sock");
    let asked = tokio::task::spawn_blocking(move || door::ask(&socket, None, method, params));
    asked.await.map_err(|error| error.to_string())?
}

fn confirm(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err("this needs an answer, so run it in a terminal".to_owned());
    }
    print!("{question}. Continue? [y/N] ");
    let mut answer = String::new();
    io::stdout()
        .flush()
        .and_then(|()| io::stdin().read_line(&mut answer))
        .map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// The program goes. What threads made is a separate question (ON7).
fn uninstall(home: &Home) -> Result<(), String> {
    let say = |error: io::Error| error.to_string();
    if !confirm("Remove meh from this computer")? {
        return Ok(());
    }
    service::remove(home).map_err(say)?;
    let _ = std::fs::remove_dir_all(home.0.join("agents"));
    let program = std::env::current_exe().map_err(say)?;
    if let Some(folder) = program.parent() {
        // `meh` is a link to `mehd`, and only ours if it still is one.
        for name in ["meh", "mehd"] {
            let path = folder.join(name);
            if path.canonicalize().is_ok_and(|real| real == program) {
                std::fs::remove_file(path).map_err(say)?;
            }
        }
    }
    println!(
        "meh: removed. Your threads are still in {}",
        home.0.display()
    );
    let question = format!(
        "Also delete every thread, worktree and sign-in in {}? Work that isn't pushed is lost",
        home.0.display()
    );
    if confirm(&question)? {
        std::fs::remove_dir_all(&home.0).map_err(say)?;
        println!("meh: deleted");
    }
    Ok(())
}

// --- For agents ---------------------------------------------------------------

/// An MCP server on standard input and output. mehd does the work.
fn mcp(server: Option<String>) -> Result<(), String> {
    let inside = Arc::new(Inside::new().ok_or("this only works inside a thread")?);
    // Two calls can finish at once, and their lines mustn't mix.
    let out = Arc::new(Mutex::new(io::stdout()));
    let send = move |message: Value| {
        let mut out = out.lock().unwrap();
        let _ = writeln!(out, "{message}").and_then(|()| out.flush());
    };
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|error| error.to_string())?;
        let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message["id"].take();
        // Notifications have no ID and get no answer.
        if id.is_null() {
            continue;
        }
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let params = message["params"].take();
        let (inside, send, server) = (inside.clone(), send.clone(), server.clone());
        // One can take a while, and the other tools have to keep working.
        std::thread::spawn(move || {
            if let Some(name) = server {
                let asked = inside.ask(
                    "server",
                    json!({"name": name, "method": method, "params": params}),
                );
                let mut reply = asked.unwrap_or_else(
                    |message| json!({"error": {"code": -32603, "message": message}}),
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
                "tools/list" => inside
                    .ask("tools", Value::Null)
                    .map(|tools| json!({"tools": tools})),
                "tools/call" => inside.ask("call", params),
                _ => {
                    let error =
                        json!({"code": -32601, "message": format!("no such method: {method}")});
                    return send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                }
            };
            send(match result {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err(message) => {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": message}})
                }
            });
        });
    }
    Ok(())
}

/// Codex runs this before and after each tool call (JS2, JS3).
fn token(socket: &std::path::Path, name: &str) -> Result<(), String> {
    let token = door::ask(socket, None, "token", json!({"name": name}))?;
    println!("{}", token.as_str().unwrap_or_default());
    Ok(())
}

fn hook() -> Result<(), String> {
    let mut text = String::new();
    io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    let input: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let event = input["hook_event_name"].as_str().unwrap_or_default();
    let when = if event == "PreToolUse" {
        "before"
    } else {
        "after"
    };
    let params = json!({"when": when, "tool": input["tool_name"], "input": input["tool_input"]});
    // Advice, not a gate: if mehd can't be asked, the agent carries on.
    let advice = Inside::new()
        .and_then(|inside| inside.ask("steer", params).ok())
        .unwrap_or_default();
    let output = if let Some(reason) = advice["deny"].as_str() {
        json!({"permissionDecision": "deny", "permissionDecisionReason": reason})
    } else if let Some(note) = advice["note"].as_str() {
        json!({"additionalContext": note})
    } else {
        return Ok(());
    };
    let mut output = output;
    output["hookEventName"] = json!(event);
    println!("{}", json!({"hookSpecificOutput": output}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Work;
    use clap::CommandFactory;
    use meh_proto::id::ThreadId;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn parse(line: &[&str]) -> (&'static str, Value) {
        let cli = Cli::try_parse_from([&["meh"], line].concat()).unwrap();
        tool(&cli.command.unwrap()).unwrap().unwrap()
    }

    #[test]
    fn a_daemon_that_gave_up_says_why() {
        let log = b"mehd: an older problem\n2026-12-15T18:05:24Z ERROR couldn't start\nmehd: another program already uses port 7433\n\n";
        assert_eq!(
            last_words(log).as_deref(),
            Some("another program already uses port 7433")
        );
        assert_eq!(
            last_words(b"mehd: an older problem\n2026-12-15T18:05:24Z  INFO started\n"),
            None
        );
        assert_eq!(last_words(b""), None);
    }

    struct NoTools;

    impl crate::adapter::Host for NoTools {
        fn tools(&self) -> Value {
            json!([])
        }
        fn call(&self, _: ThreadId, _: String, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
        fn steer(&self, _: ThreadId, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
    }

    #[tokio::test]
    async fn setting_up_waits_until_mehd_listens() {
        let dir = std::env::temp_dir().join(format!("meh-cli-{:x}", rand::random::<u64>()));
        let door = door::Door::new(&dir.join("run"), "/opt/meh/meh".into());
        let asked = Arc::new(AtomicUsize::new(0));
        let owner: door::Owner = Arc::new(move |_, _| {
            let listening = match asked.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => json!([]),
                _ => json!(["127.0.0.1:7433"]),
            };
            Box::pin(async move { Ok(json!({"gateway": listening})) })
        });
        door.open(Arc::new(NoTools), owner).await.unwrap();
        let status = wait_for(&Home(dir.clone())).await.unwrap();
        assert_eq!(status["gateway"], json!(["127.0.0.1:7433"]));
        // One that isn't a gateway has nothing to wait for.
        assert!(is_up(&json!({"gateway": null})));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commands_become_the_same_tools_mcp_has() {
        Cli::command().debug_assert();
        let (name, arguments) = parse(&["ask", "Which?", "-c", "A", "-c", "B", "--pick", "2"]);
        assert_eq!(name, "ask_user");
        assert_eq!(
            arguments,
            json!({"question": "Which?", "choices": ["A", "B"], "pick": 1})
        );
        let (name, arguments) = parse(&["thread", "start", "Do it", "--model", "haiku"]);
        assert_eq!(
            (name, arguments),
            ("thread_start", json!({"prompt": "Do it", "model": "haiku"}))
        );
        let (_, arguments) = parse(&["thread", "start", "Train it", "--on", "gpu"]);
        assert_eq!(arguments, json!({"prompt": "Train it", "on": "gpu"}));
        let known = crate::tools::definitions();
        for line in [
            &["thread", "list"][..],
            &["wait", "threads", "a", "b"],
            &["wait", "checks", "--minutes", "5"],
            &["reply", "x"],
            &["thread", "stop", "a"],
            &["thread", "read", "a"],
            &["thread", "send", "a", "b"],
            &["computers", "--tag", "gpu"],
            &["notify", "x"],
            &["preview", "3000"],
            &["pr", "status"],
            &["pr", "open", "--title", "a", "--body", "b"],
        ] {
            let (name, _) = parse(line);
            assert!(
                known
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["name"] == name),
                "{name}"
            );
        }
    }
}
