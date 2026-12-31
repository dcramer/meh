use crate::quirks::{LoadSession, Quirks};
use meh_acp::{
    AgentCapabilities, ClientCapabilities, SIGN_IN_NEEDED, config_options::SessionConfig,
    protocol as acp,
};
use meh_harness::rpc::{INTERNAL, Incoming, NOT_FOUND, Peer, RpcError};
use meh_proto::event::ModelChoice;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, pin::pin};
use tokio::sync::mpsc;

pub struct Options {
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub choice: ModelChoice,
    pub servers: Vec<Value>,
    pub additional_directories: Vec<PathBuf>,
    pub auth_method: Option<String>,
    pub client_version: String,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("the agent doesn't have that session anymore")]
    Gone,
    #[error("the agent didn't return a session ID")]
    NoSession,
}

pub struct Opened {
    pub peer: Peer,
    pub session: String,
    pub capabilities: AgentCapabilities,
    pub config: SessionConfig,
    pub incoming: mpsc::UnboundedReceiver<Incoming>,
    pub unread: Vec<Incoming>,
}

impl Opened {
    async fn ask(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        let asked = self.peer.request_in_order(method, params)?;
        while let Some(message) = self.incoming.recv().await {
            match message {
                Incoming::Reply { id, result } if id == asked => return result,
                Incoming::Request { id, method, .. } => {
                    acp::refuse_request(&self.peer, id, &method)
                }
                message => self.unread.push(message),
            }
        }
        Err(self.peer.unanswered())
    }

    async fn resume(&mut self, params: Value, load: LoadSession) -> Result<Value, OpenError> {
        let can = &self.capabilities;
        let (can_resume, can_load) = (can.resume_session, can.load_session);
        match load {
            LoadSession::TellsWhetherItsGone => {
                let refused = match self.ask("session/resume", params.clone()).await {
                    Err(refused @ RpcError::Refused(INTERNAL | NOT_FOUND, ..)) => refused,
                    resumed => return Ok(resumed?),
                };
                match self.ask("session/load", params).await {
                    Err(RpcError::Refused(NOT_FOUND, ..)) => Err(OpenError::Gone),
                    _ => Err(refused.into()),
                }
            }
            LoadSession::Restores if !can_resume && !can_load => Err(OpenError::Gone),
            LoadSession::Restores => {
                if can_resume {
                    match self.ask("session/resume", params.clone()).await {
                        Err(RpcError::Refused(code, ..)) if can_load && code != SIGN_IN_NEEDED => {}
                        resumed => return Ok(resumed?),
                    }
                }
                self.unread.clear();
                let loaded = self.ask("session/load", params).await?;
                for replayed in std::mem::take(&mut self.unread) {
                    self.configures(&replayed);
                }
                Ok(loaded)
            }
        }
    }

    fn configures(&mut self, message: &Incoming) {
        if let Incoming::Notification { params, .. } = message {
            configures(&mut self.config, &params["update"]);
        }
    }
}

pub fn configures(config: &mut SessionConfig, update: &Value) -> bool {
    let is_it = update["sessionUpdate"] == "config_option_update";
    if is_it && update["configOptions"].is_array() {
        config.update_config_options(update["configOptions"].clone());
    }
    is_it
}

pub async fn open(
    peer: Peer,
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    options: &Options,
    quirks: &Quirks,
) -> Result<Opened, OpenError> {
    let client = ClientCapabilities {
        elicitation_form: quirks.has_forms,
        meta: None,
    };
    let auth_method = options.auth_method.as_deref();
    let initializes = acp::initialize(&peer, &options.client_version, &client, auth_method);
    let mut unread = vec![];
    let capabilities = {
        let mut initializes = pin!(initializes);
        loop {
            tokio::select! {
                initialized = &mut initializes => break initialized?,
                Some(message) = incoming.recv() => match message {
                    Incoming::Request { id, method, .. } => {
                        acp::refuse_request(&peer, id, &method);
                    }
                    message => unread.push(message),
                },
            }
        }
    };
    let mut params = Map::new();
    params.insert("cwd".to_owned(), json!(options.folder));
    params.insert("mcpServers".to_owned(), json!(options.servers));
    if capabilities.additional_directories && !options.additional_directories.is_empty() {
        let directories = json!(options.additional_directories);
        params.insert("additionalDirectories".to_owned(), directories);
    }
    let mut opened = Opened {
        peer,
        session: String::new(),
        capabilities,
        config: SessionConfig::default(),
        incoming,
        unread,
    };
    let reply = match &options.resume {
        Some(session) => {
            params.insert("sessionId".to_owned(), json!(session));
            opened.session.clone_from(session);
            opened.resume(params.into(), quirks.load_session).await?
        }
        None => {
            let reply = opened.ask("session/new", params.into()).await?;
            opened.session = acp::session_id(&reply).ok_or(OpenError::NoSession)?;
            reply
        }
    };
    let has_config = !reply["configOptions"].is_null();
    if has_config || reply["models"]["availableModels"].is_array() {
        opened.config = SessionConfig::from_opened(&reply);
    }
    Ok(opened)
}
