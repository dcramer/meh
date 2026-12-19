use super::{Core, Gateway, GatewayError, Result, components::github, shared::access::is_for};
use meh_link::{
    api::{Ask, StartThread, ThreadCommand, ask},
    shared::State,
};
use meh_proto::id::{DeviceId, ProjectId, ThreadId};

const NOT_FOR_IT: &str = "this device isn't for that project";
const NOT_ITS_OWN: &str = "a device can only speak for its own threads";
const ONLY_MESSAGES: &str = "an agent can only message or interrupt another thread";

fn only_if(is_allowed: bool, why: &str) -> Result<()> {
    match is_allowed {
        true => Ok(()),
        false => Err(GatewayError::Worker(why.into())),
    }
}

impl Core {
    pub(super) fn is_for(&self, worker: DeviceId, project: ProjectId) -> bool {
        is_for(&self.index.state, worker, project)
    }

    pub(super) fn runs_on(&self, worker: DeviceId, thread: ThreadId) -> bool {
        let listed = self.index.threads.get(&thread);
        listed.is_some_and(|listed| listed.worker == worker)
    }

    fn may_have(&self, worker: DeviceId, project: ProjectId) -> Result<()> {
        only_if(self.is_for(worker, project), NOT_FOR_IT)
    }

    fn may_reach(&self, worker: DeviceId, thread: ThreadId) -> Result<()> {
        match self.index.threads.get(&thread) {
            Some(listed) if !self.is_for(worker, listed.project) => Err(GatewayError::NoThread),
            _ => Ok(()),
        }
    }

    fn may_start(&self, worker: DeviceId, start: &StartThread) -> Result<()> {
        self.may_have(worker, start.project)?;
        let parent = start.parent.filter(|parent| self.runs_on(worker, *parent));
        let parent = parent.and_then(|parent| self.index.threads.get(&parent));
        let is_below_its_own = parent.is_some_and(|parent| parent.project == start.project);
        let sender = start.sender.as_ref();
        let speaks_for_it = sender.is_none_or(|sender| Some(sender.thread) == start.parent);
        only_if(is_below_its_own && speaks_for_it, NOT_ITS_OWN)
    }

    fn may_tell(&self, worker: DeviceId, told: &ask::Thread) -> Result<()> {
        self.may_reach(worker, told.thread)?;
        match &told.command {
            ThreadCommand::Interrupt => Ok(()),
            ThreadCommand::Send { from, .. } => {
                let from = from.as_ref();
                let is_its_own = from.is_some_and(|from| self.runs_on(worker, from.thread));
                only_if(is_its_own, NOT_ITS_OWN)
            }
            _ => only_if(false, ONLY_MESSAGES),
        }
    }
}

impl Gateway {
    pub(super) fn may_ask(&self, worker: DeviceId, what: &Ask) -> Result<()> {
        let core = self.core();
        match what {
            Ask::Computers(its) => core.may_have(worker, its.project),
            Ask::Profiles(its) => core.may_have(worker, its.project),
            Ask::Threads(its) => core.may_have(worker, its.project),
            Ask::Search(its) => match its.search.project {
                Some(project) => core.may_have(worker, project),
                None => only_if(false, NOT_FOR_IT),
            },
            Ask::Start(its) => core.may_start(worker, &its.start),
            Ask::Thread(its) => core.may_tell(worker, its),
            Ask::Describe(its) => core.may_reach(worker, its.thread),
            Ask::Commits(its) => core.may_reach(worker, its.thread),
            Ask::Finished(its) => {
                let news = &its.finished;
                let is_known = core.index.threads.contains_key(&news.thread);
                only_if(!is_known || core.runs_on(worker, news.thread), NOT_ITS_OWN)?;
                core.may_reach(worker, news.parent)
            }
            Ask::Pr(_)
            | Ask::OpenPr(_)
            | Ask::ChangePr(_)
            | Ask::GitHubToken(_)
            | Ask::TurnsUsed(_)
            | Ask::Measured(_) => Ok(()),
        }
    }

    pub(super) fn is_only_for_others(&self, state: &State, worker: DeviceId, remote: &str) -> bool {
        let now_called = |name: &str| self.0.github.now_called(name);
        github::is_only_for_others(state, worker, remote, now_called)
    }
}
