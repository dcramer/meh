use crate::{
    formatting::error_string,
    habitat,
    outpost::Outpost,
    repository::{self, Toward},
    worker::WorkerError,
};
use meh_link::{
    answer::{Answer, Failure, FailureKind, Request, read},
    api::{
        Ask, Commits, Listed, There, Threads,
        ask::{self, KnownThread},
        order, with_families,
    },
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::Summary,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::Duration,
};
use tokio::{sync::oneshot, time::Instant};

pub(super) const BACK_WITHIN: Duration = Duration::from_secs(2 * 60);
pub(super) const LOOKS_EVERY: Duration = Duration::from_millis(250);

struct Questions {
    last: u64,
    waiting: HashMap<u64, oneshot::Sender<Answer>>,
}

#[derive(Default)]
pub(super) struct Asked(Mutex<Questions>);

impl Asked {
    pub(super) fn is_broken(&self) -> bool {
        self.0.is_poisoned()
    }
}

impl Default for Questions {
    fn default() -> Self {
        Self {
            last: rand::random::<u64>() >> 12,
            waiting: HashMap::new(),
        }
    }
}

enum Unanswered {
    NotAsked,
    MayHaveArrived,
}

fn nobody() -> Failure {
    let why = "meh can't reach its gateway right now";
    Failure::new(FailureKind::Unreachable, why)
}

fn may_have_arrived() -> Failure {
    let why = "meh lost the other device before it answered. It may have done that, so look before \
               you try again";
    Failure::new(FailureKind::Unreachable, why)
}

fn but_may_have_arrived(why: &Failure) -> Failure {
    let text = format!("{why}. An earlier try may have arrived, so look before you try again");
    Failure::new(why.kind, text)
}

type KnownThreads = BTreeMap<ThreadId, KnownThread>;

fn threads_of(project: ProjectId, with_families: bool) -> ask::Threads {
    ask::Threads {
        project,
        only: None,
        in_its_group: false,
        with_families,
    }
}

pub struct InProject {
    here: Threads,
    elsewhere: Result<KnownThreads, Failure>,
}

impl InProject {
    pub fn why_not_all(&self) -> Option<&Failure> {
        self.elsewhere.as_ref().err()
    }

    pub fn those_known(self) -> Threads {
        let elsewhere = self.elsewhere.unwrap_or_default().into_iter();
        let elsewhere = elsewhere.map(|(id, known)| (id, known.listed));
        self.here.into_iter().chain(elsewhere).collect()
    }

    pub fn all(self) -> Result<Threads, Failure> {
        match self.why_not_all() {
            Some(why) => Err(why.clone()),
            None => Ok(self.those_known()),
        }
    }
}

impl Outpost {
    pub fn has_heard_nothing() -> Failure {
        nobody()
    }

    pub async fn hears_once(&self, thread: ThreadId, project: ProjectId) -> bool {
        let known = self.known_elsewhere(project, thread).await;
        known.is_ok_and(|its| its.is_some_and(|its| its.hears_once))
    }

    pub async fn known_elsewhere(
        &self,
        project: ProjectId,
        thread: ThreadId,
    ) -> Result<Option<KnownThread>, Failure> {
        self.known(project, thread, false).await
    }

    pub async fn known_in_its_group(
        &self,
        project: ProjectId,
        thread: ThreadId,
    ) -> Result<Option<KnownThread>, Failure> {
        self.known(project, thread, true).await
    }

    async fn known(
        &self,
        project: ProjectId,
        thread: ThreadId,
        in_its_group: bool,
    ) -> Result<Option<KnownThread>, Failure> {
        let asked = ask::Threads {
            project,
            only: Some([thread].into()),
            in_its_group,
            with_families: false,
        };
        Ok(self.ask(asked).await?.remove(&thread))
    }

    pub async fn ask<R: Request + Into<Ask>>(&self, request: R) -> Result<R::Reply, Failure> {
        let answer = self.try_to_ask(request.into()).await;
        read::<R>(answer.map_err(|_| nobody())??)
    }

    pub async fn ask_until_answered<R: Request + Into<Ask>>(
        &self,
        request: R,
    ) -> Result<R::Reply, Failure> {
        let what = request.into();
        let mut gives_up = Instant::now() + BACK_WITHIN;
        let mut may_have_it = false;
        loop {
            let asked = Instant::now();
            match self.try_to_ask(what.clone()).await {
                Ok(Err(slow)) if slow.kind == FailureKind::TimedOut => {
                    return Err(may_have_arrived());
                }
                Ok(Err(lost)) if may_have_it && lost.kind == FailureKind::Unreachable => {}
                Ok(Err(why)) if may_have_it => return Err(but_may_have_arrived(&why)),
                Ok(answer) => return read::<R>(answer?),
                Err(Unanswered::MayHaveArrived) => {
                    may_have_it = true;
                    gives_up += asked.elapsed();
                }
                Err(Unanswered::NotAsked) => {}
            }
            if Instant::now() >= gives_up {
                return Err(match may_have_it {
                    true => may_have_arrived(),
                    false => nobody(),
                });
            }
            tokio::time::sleep(LOOKS_EVERY).await;
        }
    }

    fn expect(&self, reply: oneshot::Sender<Answer>) -> u64 {
        let mut asked = self.0.asked.0.lock().unwrap();
        asked.last += 1;
        let ask = asked.last;
        asked.waiting.insert(ask, reply);
        ask
    }

    pub fn answered(&self, ask: u64, result: Option<Answer>) {
        let reply = self.0.asked.0.lock().unwrap().waiting.remove(&ask);
        if let (Some(reply), Some(result)) = (reply, result) {
            let _ = reply.send(result);
        }
    }

    async fn try_to_ask(&self, what: Ask) -> Result<Answer, Unanswered> {
        let line = self.line().ok_or(Unanswered::NotAsked)?;
        let (reply, answer) = oneshot::channel();
        let ask = self.expect(reply);
        let answer = match line.asks(ask, what).await {
            false => Err(Unanswered::NotAsked),
            true => tokio::select! {
                answer = answer => answer.map_err(|_| Unanswered::MayHaveArrived),
                () = line.closed() => Err(Unanswered::MayHaveArrived),
            },
        };
        self.answered(ask, None);
        answer
    }

    pub async fn project_threads(&self, project: ProjectId) -> Result<InProject, WorkerError> {
        let known = self.ask(threads_of(project, false)).await;
        let here = self.threads_here(project)?;
        Ok(self.in_project(here, known))
    }

    pub async fn with_families(&self, project: ProjectId) -> Result<InProject, WorkerError> {
        let known = self.ask(threads_of(project, true)).await;
        let mut here = self.worker().all()?;
        for (id, its) in known.iter().flatten() {
            if let Some((_, summary)) = here.get_mut(id) {
                summary.parent = its.listed.summary.parent;
            }
        }
        let own = here.iter();
        let own = own.map(|(id, (its, summary))| (*id, (*its, summary.parent)));
        let mut all: BTreeMap<_, _> = own.collect();
        for (id, its) in known.iter().flatten() {
            let its = &its.listed;
            all.entry(*id).or_insert((its.project, its.summary.parent));
        }
        let related = with_families(&all, project);
        here.retain(|id, _| related.contains(id));
        Ok(self.in_project(self.all_listed(here), known))
    }

    fn in_project(&self, here: Threads, known: Result<KnownThreads, Failure>) -> InProject {
        let elsewhere = known.map(|mut known| {
            known.retain(|id, its| its.listed.worker != self.own() && !here.contains_key(id));
            known
        });
        InProject { here, elsewhere }
    }

    pub fn threads_here(&self, project: ProjectId) -> Result<Threads, WorkerError> {
        let mut here = self.worker().all()?;
        here.retain(|_, (its, _)| *its == project);
        Ok(self.all_listed(here))
    }

    fn all_listed(&self, all: BTreeMap<ThreadId, (ProjectId, Summary)>) -> Threads {
        let all = all.into_iter();
        all.map(|(id, (project, summary))| (id, self.listed(id, project, summary)))
            .collect()
    }

    pub fn listed(&self, thread: ThreadId, project: ProjectId, summary: Summary) -> Listed {
        let line = self.worker().room().borrow().waits_for_room();
        let there = There {
            held: line.and_then(|line| line.holds(thread)),
            ..self.folder_of(thread)
        };
        Listed::new(self.own(), project, summary).with(there, false)
    }

    pub fn computer(&self, listed: &Listed) -> String {
        let state = self.state();
        state
            .devices
            .get(&listed.worker)
            .map_or_else(|| "another device".to_owned(), |d| d.name.clone())
    }

    pub async fn commits(&self, thread: ThreadId) -> Result<Commits, String> {
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        habitat.pack().await.map_err(error_string)
    }

    pub async fn bring(
        &self,
        here: ThreadId,
        thread: ThreadId,
        listed: &Listed,
    ) -> Result<String, Failure> {
        let commits = self.ask(order::Commits { thread }).await?;
        let repo = self.worker().local(here).map_err(error_string)?.repo;
        let computer = habitat::slug(&self.computer(listed));
        let name = format!(
            "{}/{computer}/{}",
            repository::DEVICES,
            commits.branch.trim_start_matches("meh/")
        );
        let to = name.clone();
        let git_proxy = self.git_proxy(&repo, Toward::Fetching).await;
        let receive = move || repository::receive(&repo, &commits, Some(&to), git_proxy.as_ref());
        meh_telemetry::blocking(receive)
            .await
            .map_err(error_string)?
            .map_err(error_string)?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use serde_json::Value;

    #[test]
    fn an_answer_to_a_question_from_before_a_restart_answers_no_other() {
        let folder = meh_testing::Folder::new();
        let asks = || {
            let outpost = test_worker::outpost(&folder);
            let (reply, answer) = oneshot::channel();
            (outpost.expect(reply), answer, outpost)
        };
        let (old, ..) = asks();
        let (new, mut answer, outpost) = asks();
        assert_ne!(old, new);
        outpost.answered(old, Some(Ok(Value::from("for the old one"))));
        assert!(answer.try_recv().is_err());
        outpost.answered(new, Some(Ok(Value::from("for the new one"))));
        assert_eq!(answer.try_recv().unwrap(), Ok("for the new one".into()));
    }
}
