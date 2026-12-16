//! One adapter per agent. Each turns what its agent says into meh's events
//! (HA3), so nothing past this point knows which agent it is.

pub mod agents;
pub mod claude;
pub mod claude_session;
pub mod codex;
pub mod codex_session;
mod plan;

use crate::{
    install,
    problem::{self, Done},
    processes::{self, Environment},
    proxy::Refusal,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Live, ModelChoice},
    id::{ProfileId, QuestionId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
};
use serde_json::Value;
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Goes in the thread's log.
    Event(EventKind),
    /// Goes to apps watching now, and nowhere else.
    Live(Live),
    /// Belongs to the profile, not the thread.
    Quota(Vec<Reading>),
}

/// The agent asks again by itself. This is for whoever is watching meanwhile. Without a
/// status, nothing answered at all.
fn retrying(company: &str, status: Option<u64>) -> String {
    match status {
        None => format!("Can't reach {company}. Trying again."),
        Some(429) => format!("{company} is getting too many requests. Trying again."),
        Some(503 | 529) => format!("{company} is overloaded. Trying again."),
        Some(status) => format!("{company} answered with an error ({status}). Trying again."),
    }
}

/// What an agent can do, so apps only offer what works (HA5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub steer: bool,
    pub fork: bool,
    pub switch_model: bool,
    pub subthreads: bool,
    pub quotas: bool,
    pub inline_apps: bool,
}

pub type Reply<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// An agent working on one thread. Errors are sentences to show as they are.
pub trait Agent: Send + Sync {
    /// The agent's own ID for the conversation, needed to resume it.
    fn session(&self) -> String;
    fn capabilities(&self) -> Capabilities;
    /// Start a turn. What happens in it comes out of the thread's outputs.
    fn send<'a>(&'a mut self, content: &'a [Block], choice: &'a ModelChoice) -> Reply<'a, ()>;
    fn steer<'a>(&'a self, content: &'a [Block]) -> Reply<'a, ()>;
    fn interrupt(&self) -> Reply<'_, ()>;
    /// Answer something the agent itself asked, rather than through meh's tools.
    fn answer(&self, question: QuestionId, answer: &str) -> Result<(), String>;
}

pub struct Launch {
    pub thread: ThreadId,
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub port: Option<u16>,
}

pub type Running = (Box<dyn Agent>, mpsc::UnboundedReceiver<Output>);

/// How a profile signs in on this worker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignIn {
    /// `None` for the settings folder the agent normally uses (PF4).
    pub home: Option<PathBuf>,
    pub api_key: Option<String>,
    pub plan: Option<Plan>,
}

/// A ChatGPT plan the gateway is signed in to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Where it's used.
    pub api: String,
    /// Prints a token for it.
    pub token: Vec<String>,
}

/// Who is signed in, and what they can use.
pub type Inspected = (Option<Account>, Vec<Model>);

/// The rest of mehd, as agents see it: meh's tools, and advice around tool calls.
pub trait Host: Send + Sync {
    /// Tool definitions, in MCP's shape.
    fn tools(&self) -> Value;
    /// Returns an MCP tool result. Which thread is asking is known here, and never
    /// taken from what the agent says (MT1).
    fn call(&self, thread: ThreadId, name: String, arguments: Value) -> Work<Value>;
    fn command(&self, _: ThreadId, _: String, _: Value) -> Work<problem::Result<Done>> {
        Box::pin(async { Err("this mehd has no commands".into()) })
    }
    fn about(&self, _: ThreadId) -> Value {
        Value::Null
    }
    /// The project's own MCP servers, by the names agents know them by.
    fn servers(&self, _: ThreadId) -> Vec<String> {
        vec![]
    }
    /// Anything an agent asks one of them.
    fn ask_server(
        &self,
        _: ThreadId,
        _: String,
        _: String,
        _: Value,
    ) -> Work<Result<Value, Refusal>> {
        Box::pin(async { Err("there's no such server".into()) })
    }
    /// `{"deny": reason}` before a tool, `{"note": text}` after one, or `{}`.
    fn steer(&self, thread: ThreadId, params: Value) -> Work<Value>;
}

pub type Work<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Starts the right agent for a profile.
pub trait Launcher: Send + Sync {
    fn launch(&self, launch: Launch) -> Reply<'_, Running>;
    /// Which agent a profile uses, if this computer has the profile.
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        None
    }
    /// From now on, this profile signs in like this.
    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignIn);
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignIn) -> Reply<'a, Inspected>;
    /// Whether an API key works. Agents take any key without a word until they use it.
    fn check_key<'a>(&'a self, _: Harness, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    /// A title for a conversation, from a small model on the same account.
    fn title<'a>(&'a self, _: ProfileId, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Err("this agent can't write titles".to_owned()) })
    }
    /// What programs in a thread find in their environment.
    fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        processes::environment(thread, port)
    }
    /// The plan whose token is lent under this name.
    fn plan(&self, _name: &str) -> Plan {
        Plan::default()
    }
    /// Which agents are installed. `None` if that's not up to meh.
    fn agents(&self) -> Option<install::Agents> {
        None
    }
    /// Returns once this one is.
    fn install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    /// The agent's own sign-in, to run in a terminal.
    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String>;
}

/// A program with its arguments, and what to add to its environment.
pub type Command = (Vec<String>, Environment);
