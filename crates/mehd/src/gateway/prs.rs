use super::{
    Core, Gateway, GatewayError, Result,
    github::{GitHub, Pace, Session},
    kept::{Held, Kept, Trouble},
};
use crate::{now_ms, secrets::GITHUB};
use meh_link::api::{GitHub as Account, GitHubStarted, News, What};
use meh_proto::{
    event::{Awaited, PrState},
    id::DeviceId,
    known::Known,
    pr::{NewPr, PrChange, PrDetail, PrId},
    thread::Summary,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::task::AbortHandle;

pub type Prs = Kept<GitHub>;

const LOOK: Duration = Duration::from_secs(5);
const WAITED_FOR: Duration = Duration::from_secs(30);
const USUAL: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(5 * 60);
const PUT_AWAY: Duration = Duration::from_secs(60 * 60);

fn every(summary: &Summary, pace: Pace) -> Option<Duration> {
    let is_open = summary
        .pr
        .as_ref()
        .is_some_and(|pr| matches!(pr.state, PrState::Draft | PrState::Open));
    if !is_open || pace == Pace::Stopped {
        return None;
    }
    if summary.archived.is_some() {
        return Some(PUT_AWAY);
    }
    let waits = summary.waits.iter();
    let is_waited_for = waits
        .into_iter()
        .any(|wait| matches!(wait.what, Awaited::Checks | Awaited::Review));
    Some(match pace {
        Pace::Slow => SLOW,
        _ if is_waited_for => WAITED_FOR,
        _ => USUAL,
    })
}

fn due(wanted: &BTreeMap<PrId, Duration>, looked: &BTreeMap<PrId, u64>, now: u64) -> Vec<PrId> {
    let is_older = |id: &PrId, than: Duration| {
        let last = looked.get(id).copied().unwrap_or_default();
        now.saturating_sub(last) >= than.as_millis() as u64
    };
    if !wanted.iter().any(|(id, every)| is_older(id, *every)) {
        return vec![];
    }
    let soon = wanted
        .iter()
        .filter(|(id, every)| is_older(id, **every / 2));
    soon.map(|(id, _)| id.clone()).collect()
}

fn pr_of(summary: &Summary) -> Option<PrId> {
    PrId::of_url(&summary.pr.as_ref()?.url)
}

fn only_clients(core: &Core, device: DeviceId) -> Result<()> {
    let why = "only a client can sign in to GitHub. Open meh, then Settings, Devices";
    match core.is_worker(device) {
        true => Err(GatewayError::Worker(why.into())),
        false => Ok(()),
    }
}

impl Gateway {
    pub(super) fn pr_changed(&self, id: &PrId, held: Option<&Held<PrDetail>>) {
        let mut core = self.core();
        let kept = core.store.keep("pr", id, held);
        if let Err(error) = kept {
            meh_telemetry::report!(error, "couldn't save a pull request");
        }
        let card = held.map(|held| {
            let mut card = held.known.is.card();
            card.trouble.clone_from(&held.known.trouble);
            card
        });
        match &card {
            Some(card) => drop(core.index.prs.insert(id.clone(), card.clone())),
            None => drop(core.index.prs.remove(id)),
        }
        self.tell(News::Pr {
            pr: id.clone(),
            card: card.map(Box::new),
        });
        let Some(held) = held else { return };
        let threads = core.index.threads.values();
        let its = threads.filter(|listed| pr_of(&listed.summary).as_ref() == Some(id));
        let workers: BTreeSet<_> = its.map(|listed| listed.worker).collect();
        for worker in workers {
            let pr = Box::new(held.known.clone());
            let _ = core.send(worker, None, What::Pr { pr });
        }
    }

    pub(super) fn catch_up_on_prs(&self, core: &mut Core, worker: DeviceId) {
        let threads = core.index.threads.values();
        let its = threads.filter(|listed| listed.worker == worker);
        let ids: BTreeSet<_> = its.filter_map(|listed| pr_of(&listed.summary)).collect();
        for pr in ids.iter().filter_map(|id| self.0.prs.known(id)) {
            let _ = core.send(worker, None, What::Pr { pr: Box::new(pr) });
        }
    }

    pub async fn pr(&self, id: &PrId, at_most: Duration) -> Result<Known<PrDetail>> {
        Ok(self.0.prs.get(id, at_most).await?)
    }

    pub async fn open_pr(&self, device: DeviceId, new: NewPr) -> Result<Known<PrDetail>> {
        drop(self.changing()?);
        let opened = self.0.prs.change(self.0.github.open(&new)).await?;
        let what = format!(
            "opened pull request {}#{}",
            new.repository, opened.is.number
        );
        self.note(&self.core(), device, &what, false);
        Ok(opened)
    }

    pub async fn change_pr(
        &self,
        device: DeviceId,
        id: &PrId,
        change: PrChange,
    ) -> Result<Known<PrDetail>> {
        drop(self.changing()?);
        let prs = &self.0.prs;
        let before = prs.get(id, USUAL).await?.is;
        let work = async {
            self.0.github.change(&before, &change).await?;
            Ok(id.clone())
        };
        let changed = prs.change(work).await?;
        let did = match change {
            PrChange::Ready => "marked ready",
            PrChange::Approve => "approved",
            PrChange::Comment { .. } => "commented on",
            PrChange::Merge => "merged",
        };
        self.note(
            &self.core(),
            device,
            &format!("{did} pull request {id}"),
            false,
        );
        Ok(changed)
    }

    pub async fn watch_prs(self) {
        let mut looked = BTreeMap::new();
        loop {
            self.look_at_prs(&mut looked).await;
            tokio::time::sleep(LOOK).await;
        }
    }

    async fn look_at_prs(&self, looked: &mut BTreeMap<PrId, u64>) {
        if self.0.github.token().is_none() {
            looked.clear();
            return;
        }
        let pace = self.0.github.pace();
        let mut wanted: BTreeMap<PrId, Duration> = BTreeMap::new();
        let mut used = BTreeSet::new();
        {
            let Ok(core) = self.changing() else { return };
            for listed in core.index.threads.values() {
                let Some(id) = pr_of(&listed.summary) else {
                    continue;
                };
                used.insert(id.clone());
                if let Some(every) = every(&listed.summary, pace) {
                    let soonest = wanted.entry(id).or_insert(every);
                    *soonest = every.min(*soonest);
                }
            }
        }
        self.0.prs.keep_only(&used);
        looked.retain(|id, _| wanted.contains_key(id));
        let due = due(&wanted, looked, now_ms());
        if due.is_empty() {
            return;
        }
        looked.extend(due.iter().map(|id| (id.clone(), now_ms())));
        self.0.prs.refresh(&due).await;
    }

    pub async fn begin_github(&self, device: DeviceId) -> Result<GitHubStarted> {
        {
            let mut core = self.changing()?;
            only_clients(&core, device)?;
            self.audit(&mut core, device, "started signing in to GitHub", false);
        }
        let (started, attempt) = self.0.github.begin().await?;
        let number = {
            let mut core = self.core();
            let account = Account {
                trouble: None,
                ..core.index.github.clone()
            };
            self.show_github(&mut core, account);
            core.github_attempt = core.next();
            core.github_attempt
        };
        let gateway = self.clone();
        let waiting = tokio::spawn(async move {
            let finished = gateway.0.github.finish(attempt).await;
            gateway.finish_github(device, number, finished).await;
        });
        let before = self.core().github_waits.replace(waiting.abort_handle());
        before.inspect(AbortHandle::abort);
        Ok(started)
    }

    async fn finish_github(
        &self,
        device: DeviceId,
        number: u64,
        finished: std::result::Result<Session, Trouble>,
    ) {
        let _one = self.0.renewing.lock().await;
        let Ok(mut core) = self.changing() else {
            return;
        };
        if core.github_attempt != number {
            return;
        }
        let saved = finished.map_err(|error| error.to_string());
        let saved = saved.and_then(|session| {
            let saved = core.secrets.set(GITHUB, &session.kept());
            saved.map_err(|error| error.to_string())?;
            Ok(session)
        });
        match saved {
            Ok(session) => {
                self.audit(&mut core, device, "signed in to GitHub", false);
                self.use_github(&mut core, Some(&session));
            }
            Err(trouble) => {
                let account = Account {
                    trouble: Some(trouble),
                    ..core.index.github.clone()
                };
                self.show_github(&mut core, account);
            }
        }
    }

    pub fn leave_github(&self, device: DeviceId) -> Result<()> {
        let mut core = self.changing()?;
        only_clients(&core, device)?;
        core.secrets.set(GITHUB, "")?;
        core.github_attempt = 0;
        core.github_waits.take().inspect(AbortHandle::abort);
        self.audit(&mut core, device, "signed out of GitHub", false);
        self.use_github(&mut core, None);
        Ok(())
    }

    fn show_github(&self, core: &mut Core, account: Account) {
        if core.index.github != account {
            core.index.github = account.clone();
            self.tell(News::GitHub { github: account });
        }
    }

    fn use_github(&self, core: &mut Core, session: Option<&Session>) {
        self.0.github.use_token(session.and_then(Session::access));
        let account = session.map(Session::account).unwrap_or_default();
        self.show_github(core, account);
    }

    #[doc(hidden)]
    pub fn end_github_soon(&self) {
        let core = self.core();
        let kept = core.secrets.get(GITHUB);
        if let Some(mut session) = kept.and_then(|kept| Session::read(&kept)) {
            session.end_soon();
            let _ = core.secrets.set(GITHUB, &session.kept());
        }
    }

    pub async fn renew_github(&self) {
        let _one = self.0.renewing.lock().await;
        let Ok(kept) = self.changing().map(|core| core.secrets.get(GITHUB)) else {
            return;
        };
        let session = kept.and_then(|kept| Session::read(&kept));
        let was_refused = self.0.github.token().is_none();
        let Some(mut session) = session.filter(|its| its.needs_renewing(was_refused)) else {
            return;
        };
        match self.0.github.renew(&mut session).await {
            Ok(()) => {}
            Err(Trouble::SignedOut(_)) => session.end(),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't renew the GitHub sign-in");
                return;
            }
        }
        let mut core = self.core();
        if core.secrets.get(GITHUB).is_none() {
            return;
        }
        if let Err(error) = core.secrets.set(GITHUB, &session.kept()) {
            meh_telemetry::report!(error, "couldn't save the GitHub sign-in");
        }
        self.use_github(&mut core, Some(&session));
    }

    pub fn github_token(&self) -> Result<Option<meh_link::api::Hidden>> {
        drop(self.changing()?);
        Ok(self.0.github.token())
    }
}

impl From<Trouble> for GatewayError {
    fn from(trouble: Trouble) -> Self {
        Self::Worker(trouble.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_due_soon_are_asked_about_together() {
        let id = |number| PrId::new("acme/api", number).unwrap();
        let wanted = BTreeMap::from([(id(1), USUAL), (id(2), USUAL), (id(3), PUT_AWAY)]);
        let looked = BTreeMap::from([(id(1), 0), (id(2), 20_000), (id(3), 0)]);
        assert_eq!(due(&wanted, &looked, 59_999), []);
        assert_eq!(due(&wanted, &looked, 60_000), [id(1), id(2)]);
        assert_eq!(
            due(&wanted, &BTreeMap::new(), 60_000_000),
            [id(1), id(2), id(3)]
        );
    }
}
