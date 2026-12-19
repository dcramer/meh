use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::secrets::SecretId,
    github::{GitHub, Pace, Session},
    kept::{Held, Kept, Trouble},
    lending::BY_YOU,
    shared::signing_in::NOT_OPEN,
    together::devices,
};
use crate::now_ms;
use meh_link::api::{
    FinishSignIn, GitHub as Account, News, Scope, SignInStarted, StartSignIn, order,
};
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

pub type Prs = Kept<GitHub>;

const STILL_ALLOWED: &str = "you're signed out here, but GitHub couldn't be told. To end meh's access, \
                             revoke it on GitHub, under Settings, Applications";

const NOBODY_CLICKED: &str = "only you can change a pull request, in the app";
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

pub(super) fn pr_of(summary: &Summary) -> Option<PrId> {
    PrId::of_url(&summary.pr.as_ref()?.url)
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
        core.index.show(News::Pr {
            pr: id.clone(),
            card: card.map(Box::new),
        });
        let Some(held) = held else { return };
        let threads = core.index.threads.values();
        let its = threads.filter(|listed| pr_of(&listed.summary).as_ref() == Some(id));
        let workers: BTreeSet<_> = its.map(|listed| listed.worker).collect();
        for worker in workers {
            self.tell_pr(&mut core, worker, id, held.known.clone());
        }
    }

    pub(super) fn catch_up_on_prs(&self, core: &mut Core, worker: DeviceId) {
        let threads = core.index.threads.values();
        let its = threads.filter(|listed| listed.worker == worker);
        let ids: BTreeSet<_> = its.filter_map(|listed| pr_of(&listed.summary)).collect();
        for id in &ids {
            if let Some(pr) = self.0.prs.known(id) {
                self.tell_pr(core, worker, id, pr);
            }
        }
    }

    fn tell_pr(&self, core: &mut Core, worker: DeviceId, id: &PrId, pr: Known<PrDetail>) {
        let pr = Box::new(pr);
        if self.knows_its_pr(core, worker, id, &pr.is) {
            let _ = core.send(worker, None, order::Pr { pr });
            return;
        }
        let (gateway, id) = (self.clone(), id.clone());
        tokio::spawn(async move {
            if gateway.may_see_pr(worker, &id, &pr.is).await.is_ok() {
                let _ = gateway.core().send(worker, None, order::Pr { pr });
            }
        });
    }

    pub async fn pr(&self, id: &PrId, at_most: Duration) -> Result<Known<PrDetail>> {
        Ok(self.0.prs.get(id, at_most).await?)
    }

    pub async fn pr_for(
        &self,
        worker: DeviceId,
        id: &PrId,
        at_most: Duration,
    ) -> Result<Known<PrDetail>> {
        let known = self.pr(id, at_most).await?;
        self.may_see_pr(worker, id, &known.is).await?;
        Ok(known)
    }

    pub async fn open_pr(&self, device: DeviceId, new: NewPr) -> Result<Known<PrDetail>> {
        drop(self.changing()?);
        self.may_open_pr(device, &new).await?;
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
        if !self.changing()?.was_clicked(device, id, &change, now_ms()) {
            return Err(GatewayError::Worker(NOBODY_CLICKED.into()));
        }
        let prs = &self.0.prs;
        let before = self.pr_for(device, id, USUAL).await?.is;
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

    pub fn begin_github(&self, device: DeviceId, start: StartSignIn) -> Result<SignInStarted> {
        let mut core = self.changing()?;
        core.may(device, Scope::Admin)?;
        let (url, attempt) = self.0.github.begin(start.redirect)?;
        self.audit(&mut core, device, "started signing in to GitHub", false);
        core.githubs.insert(device, attempt);
        Ok(SignInStarted { url })
    }

    pub async fn finish_github(&self, device: DeviceId, finish: FinishSignIn) -> Result<()> {
        let attempt = self.core().githubs.remove(&device);
        let attempt = attempt.ok_or_else(|| Trouble::Refused(NOT_OPEN.into()))?;
        let session = self.0.github.finish(attempt, &finish.back).await?;
        let _one = self.0.renewing.lock().await;
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Admin)?;
        core.act(&caller, Keep::ForSure, |step| {
            let secrets = step.secrets();
            secrets.set(&SecretId::GitHub, session.kept(), BY_YOU)?;
            step.log("signed in to GitHub".into());
            Ok(())
        })?;
        self.use_github(&mut core, Some(&session));
        Ok(())
    }

    pub async fn leave_github(&self, device: DeviceId) -> Result<()> {
        let session = {
            let _one = self.0.renewing.lock().await;
            let mut core = self.changing()?;
            let caller = core.may(device, Scope::Admin)?;
            let session = core.act(&caller, Keep::ForSure, |step| {
                let secrets = step.secrets();
                let kept = secrets.get(&SecretId::GitHub);
                let session = kept.and_then(|kept| Session::read(kept.reveal()));
                secrets.remove(&SecretId::GitHub);
                step.log("signed out of GitHub".into());
                Ok(session)
            })?;
            core.githubs.clear();
            self.use_github(&mut core, None);
            session
        };
        let Some(session) = session.filter(|session| !session.account().is_over) else {
            return Ok(());
        };
        self.0.github.revoke(&session).await.map_err(|error| {
            tracing::warn!("exception.message" = %error, "couldn't end the GitHub sign-in");
            GatewayError::Worker(STILL_ALLOWED.into())
        })
    }

    fn show_github(&self, core: &mut Core, account: Account) {
        if core.index.github != account {
            core.index.show(News::GitHub { github: account });
        }
    }

    fn use_github(&self, core: &mut Core, session: Option<&Session>) {
        self.0.github.use_token(session.and_then(Session::access));
        let account = self.0.github.account(session);
        let who = account.who.iter().cloned().collect();
        self.0.repositories.keep_only(&who);
        self.show_github(core, account);
        devices::github_changed(&mut core.view());
    }

    #[doc(hidden)]
    pub fn end_github_soon(&self) {
        let mut core = self.core();
        let kept = core.secrets.get(&SecretId::GitHub);
        if let Some(mut session) = kept.and_then(|kept| Session::read(kept.reveal())) {
            session.end_soon();
            let _ = core.renewed(&SecretId::GitHub.to_string(), session.kept());
        }
    }

    #[doc(hidden)]
    pub fn lose_github_token(&self) {
        self.0.github.use_token(None);
    }

    pub async fn renew_github(&self) {
        let _one = self.0.renewing.lock().await;
        let kept = |core: &Core| core.secrets.get(&SecretId::GitHub).cloned();
        let Ok(kept) = self.changing().map(|core| kept(&core)) else {
            return;
        };
        let session = kept.and_then(|kept| Session::read(kept.reveal()));
        if !self.0.github.can_sign_in() {
            let account = self.0.github.account(session.as_ref());
            let core = &mut self.core();
            if core.index.github != account {
                self.show_github(core, account);
                devices::github_changed(&mut core.view());
            }
            return;
        }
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
        if core.secrets.get(&SecretId::GitHub).is_none() {
            return;
        }
        if let Err(error) = core.renewed(&SecretId::GitHub.to_string(), session.kept()) {
            meh_telemetry::report!(error, "couldn't save the GitHub sign-in");
        }
        self.use_github(&mut core, Some(&session));
    }

    pub fn github_token(&self) -> Result<Option<meh_link::api::Hidden>> {
        Ok(self.0.github.token())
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
