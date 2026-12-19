use super::{Core, Gateway, GatewayError, Result};
use axum::http::Method;
use meh_link::{
    api::{ForThread, Index, ProjectSource, ThreadCommand, for_worker::WorkerCommand},
    pairing::DeviceKind,
    shared::Op,
};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Everything,
    Threads,
    Work,
}

impl Access {
    pub fn of(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Phone => Self::Threads,
            DeviceKind::Computer => Self::Work,
            DeviceKind::App | DeviceKind::Script => Self::Everything,
        }
    }

    fn has_request(self, method: &Method, route: &str) -> bool {
        let request = (method.as_str(), route);
        match self {
            Self::Everything => true,
            Self::Threads => matches!(
                request,
                ("GET", "/v1/index")
                    | ("GET", "/v1/news")
                    | ("GET", "/v1/search")
                    | ("GET", "/v1/usage")
                    | ("GET" | "POST", "/v1/notifications")
                    | ("POST", "/v1/here")
                    | ("POST", "/v1/changes")
                    | ("POST", "/v1/projects")
                    | ("POST", "/v1/skills")
                    | ("POST", "/v1/workers/{worker}")
                    | ("POST", "/v1/threads")
                    | ("POST", "/v1/threads/{thread}")
                    | ("GET", "/v1/threads/{thread}/log")
                    | ("GET", "/v1/threads/{thread}/events")
                    | ("GET", "/v1/threads/{thread}/turns")
                    | ("GET", "/v1/threads/{thread}/usage")
                    | ("GET", "/v1/threads/{thread}/turns/{at}")
                    | ("GET", "/v1/threads/{thread}/blobs/{blob}")
            ),
            Self::Work => {
                route.starts_with("/link/")
                    || matches!(
                        request,
                        ("GET", "/v1/index")
                            | ("POST", "/v1/changes")
                            | ("POST", "/v1/updates")
                            | ("POST", "/v1/gateway/settle")
                    )
            }
        }
    }

    fn has_change(self, author: DeviceId, op: &Op) -> bool {
        self == Self::Everything || matches!(op, Op::DeviceGone { id } if *id == author)
    }

    fn has_source(self, from: &ProjectSource) -> bool {
        match self {
            Self::Everything => true,
            Self::Work => false,
            Self::Threads => matches!(from, ProjectSource::New(_)),
        }
    }

    fn has_worker_command(self, command: &WorkerCommand) -> bool {
        match self {
            Self::Everything => true,
            Self::Work => false,
            Self::Threads => matches!(command, WorkerCommand::LookForNew(_)),
        }
    }

    fn has_command(self, command: &ForThread) -> bool {
        match self {
            Self::Everything => true,
            Self::Work => false,
            Self::Threads => match command {
                ForThread::ThreadCommand(command) => loses_no_work(command),
                ForThread::App(_) => true,
                ForThread::Panels(_)
                | ForThread::Panel(_)
                | ForThread::Fetch(_)
                | ForThread::LookInFolder(_)
                | ForThread::WatchFolder(_)
                | ForThread::SeeScreens(_)
                | ForThread::SeeScreen(_)
                | ForThread::UseScreen(_)
                | ForThread::UnsavedFolders(_)
                | ForThread::SayTried(_) => false,
            },
        }
    }

    fn only_if(self, is_allowed: bool) -> Result<()> {
        let why = match self {
            _ if is_allowed => return Ok(()),
            Self::Work => "only a client can do that. This device just runs threads",
            _ => "a phone can only use threads and start new projects. Do this in the desktop app",
        };
        Err(GatewayError::Worker(why.into()))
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
        | ThreadCommand::LetRun { .. }
        | ThreadCommand::StopTrying
        | ThreadCommand::Note { .. }
        | ThreadCommand::Delete => false,
    }
}

impl Gateway {
    fn access(&self, core: &Core, id: DeviceId) -> Result<Access> {
        let device = core.shared.state().devices.get(&id);
        let kind = device.ok_or(GatewayError::NotPaired)?.kind;
        Ok(match id == self.0.own {
            true => Access::Everything,
            false => Access::of(kind),
        })
    }

    pub(super) fn may_request(&self, device: DeviceId, method: &Method, route: &str) -> Result<()> {
        let access = self.access(&self.core(), device)?;
        access.only_if(access.has_request(method, route))
    }

    pub(super) fn may_command(&self, device: DeviceId, command: &ForThread) -> Result<()> {
        let access = self.access(&self.core(), device)?;
        access.only_if(access.has_command(command))
    }

    pub(super) fn may_add(&self, device: DeviceId, from: &ProjectSource) -> Result<()> {
        let access = self.access(&self.core(), device)?;
        access.only_if(access.has_source(from))
    }

    pub(super) fn may_tell_worker(&self, device: DeviceId, command: &WorkerCommand) -> Result<()> {
        let access = self.access(&self.core(), device)?;
        access.only_if(access.has_worker_command(command))
    }

    pub(super) fn may_change(&self, core: &Core, author: DeviceId, op: &Op) -> Result<()> {
        let access = self.access(core, author)?;
        access.only_if(access.has_change(author, op))
    }

    pub(super) fn may_update(&self, device: DeviceId, devices: &[DeviceId]) -> Result<()> {
        let access = self.access(&self.core(), device)?;
        let is_itself = devices.iter().all(|id| *id == device);
        access.only_if(is_itself || access != Access::Work)
    }

    pub fn index_for(&self, device: DeviceId) -> Result<Index> {
        let core = self.core();
        match self.access(&core, device)? {
            Access::Everything | Access::Threads => Ok(core.index.clone()),
            Access::Work => Ok(only_its_own(&core.index, device)),
        }
    }
}

fn only_its_own(index: &Index, worker: DeviceId) -> Index {
    let threads = index.threads.iter();
    let threads = threads.filter(|(_, listed)| listed.worker == worker);
    let info = index.workers.get_key_value(&worker);
    let handouts = index.handouts.as_ref().map(|all| {
        let its = all.get_key_value(&worker).into_iter();
        its.map(|(id, handout)| (*id, handout.clone())).collect()
    });
    Index {
        state: index.state.clone(),
        newest: index.newest,
        threads: threads.map(|(id, its)| (*id, its.clone())).collect(),
        workers: info
            .map(|(id, info)| (*id, info.clone()))
            .into_iter()
            .collect(),
        handouts,
        ..Index::default()
    }
}
