use super::{Core, Gateway, GatewayError, Result};
use axum::http::Method;
use meh_link::{
    api::{ForThread, ThreadCommand},
    pairing::DeviceKind,
    shared::Op,
};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Everything,
    Threads,
}

impl Access {
    pub fn of(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Phone => Self::Threads,
            DeviceKind::App | DeviceKind::Script | DeviceKind::Computer => Self::Everything,
        }
    }

    fn has_request(self, method: &Method, route: &str) -> bool {
        self == Self::Everything
            || matches!(
                (method.as_str(), route),
                ("GET", "/v1/index")
                    | ("GET", "/v1/news")
                    | ("GET", "/v1/search")
                    | ("GET" | "POST", "/v1/notifications")
                    | ("POST", "/v1/here")
                    | ("POST", "/v1/changes")
                    | ("POST", "/v1/threads")
                    | ("POST", "/v1/threads/{thread}")
                    | ("GET", "/v1/threads/{thread}/log")
                    | ("GET", "/v1/threads/{thread}/events")
                    | ("GET", "/v1/threads/{thread}/turns")
                    | ("GET", "/v1/threads/{thread}/turns/{at}")
                    | ("GET", "/v1/threads/{thread}/blobs/{blob}")
            )
    }

    fn has_change(self, author: DeviceId, op: &Op) -> bool {
        self == Self::Everything || matches!(op, Op::DeviceGone { id } if *id == author)
    }

    fn has_command(self, command: &ForThread) -> bool {
        self == Self::Everything
            || match command {
                ForThread::ThreadCommand(command) => loses_no_work(command),
                ForThread::App(_) => true,
                ForThread::Panels(_)
                | ForThread::Panel(_)
                | ForThread::Fetch(_)
                | ForThread::LookInFolder(_)
                | ForThread::WatchFolder(_)
                | ForThread::UnsavedFolders(_)
                | ForThread::SayTried(_) => false,
            }
    }
}

fn loses_no_work(command: &ThreadCommand) -> bool {
    match command {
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
        | ThreadCommand::Restore
        | ThreadCommand::Keep => true,
        ThreadCommand::Archive { drop_folders } => drop_folders.is_empty(),
        ThreadCommand::DropFolder
        | ThreadCommand::StopTrying
        | ThreadCommand::Note { .. }
        | ThreadCommand::Delete => false,
    }
}

impl Core {
    fn access(&self, device: DeviceId) -> Result<Access> {
        let device = self.shared.state().devices.get(&device);
        let device = device.ok_or(GatewayError::NotPaired)?;
        Ok(Access::of(device.kind))
    }

    pub(super) fn may_change(&self, author: DeviceId, op: &Op) -> Result<()> {
        allowed(self.access(author)?.has_change(author, op))
    }
}

impl Gateway {
    pub(super) fn may_request(&self, device: DeviceId, method: &Method, route: &str) -> Result<()> {
        allowed(self.core().access(device)?.has_request(method, route))
    }

    pub(super) fn may_command(&self, device: DeviceId, command: &ForThread) -> Result<()> {
        allowed(self.core().access(device)?.has_command(command))
    }
}

fn allowed(is_allowed: bool) -> Result<()> {
    if is_allowed {
        return Ok(());
    }
    let why = "a phone can only read threads, start them and answer. Do this in the desktop app";
    Err(GatewayError::Worker(why.into()))
}
