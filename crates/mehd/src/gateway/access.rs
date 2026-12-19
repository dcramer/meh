use super::{
    Core, Gateway, GatewayError, Result,
    shared::access::{Caller, not_suspended},
};
use axum::http::Method;
use meh_link::api::{ForThread, ProjectSource, Scope, ThreadCommand, for_worker::WorkerCommand};
use meh_proto::id::DeviceId;
use tokio::sync::watch;

pub fn scopes_of(method: &Method, route: &str) -> &'static [Scope] {
    match (method.as_str(), route) {
        (_, route) if route.starts_with("/link/") => &[Scope::Work],
        ("GET", "/v1/index") | ("POST", "/v1/changes") => &[Scope::Member],
        ("POST", "/v1/updates" | "/v1/gateway/settle") => &[Scope::Admin, Scope::Work],
        (
            "GET",
            "/v1/news"
            | "/v1/search"
            | "/v1/usage"
            | "/v1/notifications"
            | "/v1/threads/{thread}/log"
            | "/v1/threads/{thread}/events"
            | "/v1/threads/{thread}/turns"
            | "/v1/threads/{thread}/usage"
            | "/v1/threads/{thread}/turns/{at}"
            | "/v1/threads/{thread}/blobs/{blob}",
        )
        | ("POST", "/v1/skills" | "/v1/here") => &[Scope::Read],
        (
            "POST",
            "/v1/notifications"
            | "/v1/projects"
            | "/v1/workers/{worker}"
            | "/v1/threads"
            | "/v1/threads/{thread}",
        ) => &[Scope::Operate],
        _ => &[Scope::Admin],
    }
}

fn scope_of_command(command: &ForThread) -> Scope {
    let command = match command {
        ForThread::ThreadCommand(command) => command,
        ForThread::App(_) => return Scope::Operate,
        ForThread::Panels(_)
        | ForThread::Panel(_)
        | ForThread::Fetch(_)
        | ForThread::LookInFolder(_)
        | ForThread::WatchFolder(_)
        | ForThread::SeeScreens(_)
        | ForThread::SeeScreen(_)
        | ForThread::UseScreen(_)
        | ForThread::UnsavedFolders(_)
        | ForThread::SayTried(_) => return Scope::Admin,
    };
    match command {
        ThreadCommand::Archive { drop_folders } if !drop_folders.is_empty() => Scope::Admin,
        ThreadCommand::Send { .. }
        | ThreadCommand::Edit { .. }
        | ThreadCommand::Remove { .. }
        | ThreadCommand::Move { .. }
        | ThreadCommand::CancelWait { .. }
        | ThreadCommand::StopTask { .. }
        | ThreadCommand::Interrupt
        | ThreadCommand::Answer { .. }
        | ThreadCommand::Suggestion { .. }
        | ThreadCommand::Choose { .. }
        | ThreadCommand::Rename { .. }
        | ThreadCommand::DontResume
        | ThreadCommand::StartAnyway
        | ThreadCommand::Pin { .. }
        | ThreadCommand::Read { .. }
        | ThreadCommand::Unread
        | ThreadCommand::Archive { .. }
        | ThreadCommand::Restore
        | ThreadCommand::Keep => Scope::Operate,
        ThreadCommand::DropFolder
        | ThreadCommand::StopTrying
        | ThreadCommand::Note { .. }
        | ThreadCommand::Delete => Scope::Admin,
        ThreadCommand::LetRun { .. } => Scope::App,
    }
}

impl Core {
    pub(super) fn may(&self, device: DeviceId, scope: Scope) -> Result<Caller> {
        self.access.may(self.settings.state(), device, &[scope])
    }
}

impl Gateway {
    pub(super) fn who_has(&self, token: &str) -> Result<(DeviceId, watch::Receiver<()>)> {
        self.with(|core| core.access.who_has(token))
    }

    pub(super) fn lets_in(&self, device: DeviceId, scopes: &[Scope]) -> Result<Caller> {
        self.with(|core| core.access.admits(core.settings.state(), device, scopes))
    }

    pub(super) fn why_its_out(&self, device: DeviceId) -> GatewayError {
        let suspended = self.with(|core| not_suspended(core.settings.state(), device));
        suspended.err().unwrap_or(GatewayError::NotPaired)
    }

    pub(super) fn may_command(&self, device: DeviceId, command: &ForThread) -> Result<Caller> {
        self.core().may(device, scope_of_command(command))
    }

    pub(super) fn may_add(&self, device: DeviceId, from: &ProjectSource) -> Result<Caller> {
        let is_new = matches!(from, ProjectSource::New(_));
        let scope = if is_new { Scope::Operate } else { Scope::Admin };
        self.core().may(device, scope)
    }

    pub(super) fn may_tell_worker(
        &self,
        device: DeviceId,
        command: &WorkerCommand,
    ) -> Result<Caller> {
        let is_for_a_new_project = matches!(command, WorkerCommand::LookForNew(_));
        let scope = match is_for_a_new_project {
            true => Scope::Operate,
            false => Scope::Admin,
        };
        self.core().may(device, scope)
    }

    pub(super) fn may_update(&self, device: DeviceId, devices: &[DeviceId]) -> Result<Caller> {
        let is_itself = devices.iter().all(|id| *id == device);
        let scope = if is_itself {
            Scope::Member
        } else {
            Scope::Admin
        };
        self.core().may(device, scope)
    }
}
