use super::{Core, Gateway, GatewayError, Result, kept::Trouble};
use meh_link::{
    api::{Ask, StartThread, ThreadCommand, ask},
    shared::shares,
};
use meh_proto::{
    id::{DeviceId, ProjectId, ThreadId},
    pr::{NewPr, PrDetail, PrId, github_repository},
};

const SIGNED_OUT: Trouble = Trouble::SignedOut("GitHub");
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
        let state = &self.index.state;
        let Some(device) = state.devices.get(&worker) else {
            return false;
        };
        let project = state.projects.get(&project);
        match project {
            Some(project) => shares(&project.group, &device.group),
            None => device.group.is_none(),
        }
    }

    fn repositories_of(&self, is_one: impl Fn(ProjectId) -> bool) -> Vec<String> {
        let projects = self.index.state.projects.iter();
        let some = projects.filter(|(id, _)| is_one(**id));
        some.filter_map(|(_, project)| github_repository(project.remote.as_deref()?))
            .collect()
    }

    fn repositories_for(&self, worker: DeviceId) -> Vec<String> {
        self.repositories_of(|id| self.is_for(worker, id))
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

    pub(super) fn is_only_for_others(&self, core: &Core, worker: DeviceId, remote: &str) -> bool {
        let others = core.repositories_of(|id| !core.is_for(worker, id));
        github_repository(remote).is_some_and(|name| self.is_among(&others, &[&name]))
    }

    fn is_among(&self, its: &[String], names: &[&str]) -> bool {
        let github = &self.0.github;
        its.iter().any(|its| {
            let now = github.now_called(its);
            let is_it =
                |name: &&str| name.eq_ignore_ascii_case(its) || name.eq_ignore_ascii_case(&now);
            names.iter().any(is_it)
        })
    }

    async fn has_one_of(&self, worker: DeviceId, names: &[&str]) -> Result<bool> {
        let its = self.core().repositories_for(worker);
        if self.is_among(&its, names) {
            return Ok(true);
        }
        self.0.github.learn_names(&its).await?;
        Ok(self.is_among(&its, names))
    }

    pub(super) fn knows_its_pr(
        &self,
        core: &Core,
        worker: DeviceId,
        id: &PrId,
        pr: &PrDetail,
    ) -> bool {
        self.is_among(
            &core.repositories_for(worker),
            &[&repository_of(id), &pr.from],
        )
    }

    pub(super) async fn may_see_pr(
        &self,
        worker: DeviceId,
        id: &PrId,
        pr: &PrDetail,
    ) -> Result<()> {
        let into = repository_of(id);
        let is_its_own = self.has_one_of(worker, &[&into, &pr.from]).await?;
        only_if(is_its_own, &not_a_project(&into))
    }

    pub(super) async fn may_open_pr(&self, worker: DeviceId, new: &NewPr) -> Result<()> {
        if self.0.github.token().is_none() {
            return Err(SIGNED_OUT.into());
        }
        let is_its_own = self.has_one_of(worker, &[&new.from]).await?;
        only_if(is_its_own, &not_a_project(&new.from))
    }
}

fn repository_of(id: &PrId) -> String {
    format!("{}/{}", id.owner(), id.repository())
}

fn not_a_project(repository: &str) -> String {
    format!("{repository} isn't one of this device's projects in meh. Add it as a project first")
}
