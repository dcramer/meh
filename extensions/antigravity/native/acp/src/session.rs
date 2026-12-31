use crate::self_started_turns::Tracker;
use meh_acp::{SIGN_IN_NEEDED, static_mcp_tool_parser};
use meh_acp_bridge::{
    Bridge, Host, LoadSession, OpenError, Options, Quirks, SteerReadPoint, Steering, ToolNames,
};
use meh_acp_client::{AcpAgent, FromAgent};
use meh_antigravity::{
    Started, param_allowlist,
    session::{
        auth_method, left_something_running, spell_skills,
        steer_read_point::SteerReadPoint as StepReadPoint,
    },
    start_process,
    translator::{CAPABILITIES, resets_in},
};
use meh_harness::{
    LiveEnv, LiveHarness, LiveStart, Output, Reply, StartSession, Work,
    process::Process,
    processes::Environment,
    rpc::{self, RpcError},
    skills::own_names,
};
use meh_link::{release, servers::parse_prefixed_tool};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};

const NAME: &str = "Antigravity";

pub struct Live;

impl LiveHarness for Live {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        Box::pin(async move {
            let Started {
                process,
                stdout,
                stdin,
                options,
            } = start_process(env, spec, environment)?;
            let program = Program {
                process: Arc::new(process),
                helpers: env.program.clone(),
            };
            match start(stdout, stdin, options, program).await {
                Ok((agent, outputs)) => Ok(LiveStart::Started {
                    agent: Box::new(agent),
                    outputs,
                }),
                Err(OpenError::Rpc(RpcError::Refused(SIGN_IN_NEEDED, ..))) => {
                    Ok(LiveStart::NotSignedIn)
                }
                Err(OpenError::Gone) => Ok(LiveStart::SessionGone),
                Err(error) => Err(error.to_string()),
            }
        })
    }
}

struct Program {
    process: Arc<Process>,
    helpers: PathBuf,
}

impl Host for Program {
    fn is_working(&self) -> bool {
        left_something_running(&self.process, &self.helpers)
    }

    fn end(&self) -> Work<()> {
        let process = self.process.clone();
        Box::pin(async move { process.end().await })
    }
}

struct Steps(StepReadPoint);

impl SteerReadPoint for Steps {
    fn prompt_started(&mut self) {
        self.0.prompt_started();
    }

    fn prompt_ended(&mut self) {
        self.0.prompt_ended();
    }

    fn steer_sent(&mut self, is_first: bool) {
        self.0.steer_sent(is_first);
    }

    fn cleared(&mut self) {
        self.0.cleared();
    }

    fn observe(&mut self, update: &Value) -> bool {
        self.0.observe(update)
    }

    fn is_reached(&self) -> bool {
        self.0.is_reached()
    }

    fn is_generating(&self) -> bool {
        self.0.is_generating()
    }

    fn is_mid_sentence(&self) -> bool {
        self.0.is_mid_sentence()
    }
}

fn quirks(options: &meh_antigravity::session::Options) -> Quirks {
    let folder = options.folder.clone();
    let names = own_names(&options.skills);
    let quirks = Quirks::new(NAME, static_mcp_tool_parser(parse_prefixed_tool));
    Quirks {
        capabilities: CAPABILITIES,
        steering: Steering::ConcurrentPrompt,
        load_session: LoadSession::TellsWhetherItsGone,
        closes_sessions: false,
        has_forms: true,
        checks_prompt_capabilities: false,
        can_say_what_it_heard: false,
        parse_pause_ms: Some(resets_in),
        tools: ToolNames {
            hidden_when_elicited: Some("ask_question"),
            qualifies_mcp_tools: false,
            path_keys: &["Path"],
            ..quirks.tools
        },
        spell_prompt: Some(Box::new(move |blocks| {
            spell_skills(&blocks, &folder, &names)
        })),
        steer_read_point: Box::new(Steps(StepReadPoint::default())),
        self_started_turns: Some(Box::new(Tracker::default())),
        ..quirks
    }
}

type Agent = (AcpAgent<Bridge>, mpsc::UnboundedReceiver<Output>);
type Stream = mpsc::UnboundedReceiver<FromAgent>;

pub async fn start(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    options: meh_antigravity::session::Options,
    host: impl Host,
) -> Result<Agent, OpenError> {
    start_through(reader, writer, options, host, |stream| stream).await
}

pub async fn start_through(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    options: meh_antigravity::session::Options,
    host: impl Host,
    relay: impl FnOnce(Stream) -> Stream,
) -> Result<Agent, OpenError> {
    let (peer, incoming) = rpc::connect(reader, writer, Some(param_allowlist::RULES));
    let quirks = quirks(&options);
    let options = Options {
        auth_method: auth_method(&options.sign_in).map(str::to_owned),
        client_version: release::VERSION.to_owned(),
        folder: options.folder,
        resume: options.resume,
        choice: options.choice,
        servers: options.servers,
        additional_directories: options.skills,
    };
    let started =
        meh_acp_bridge::start_through(peer, incoming, options, quirks, host, relay).await?;
    Ok((started.agent, started.outputs))
}
