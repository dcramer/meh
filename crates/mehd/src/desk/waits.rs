use crate::{
    desk::Desk,
    log_error, now_ms,
    store::inbox::Seen,
    tools::{find, state, work},
    words::say,
    worker::{Over, Update, WorkerError},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::Listed,
};
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, Wait, WaitEnd},
    id::{ThreadId, WaitId},
    pr::PrDetail,
    thread::{Mark, Summary, WaitsForYou},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::broadcast::{Receiver, error::RecvError};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
const LOOK: Duration = Duration::from_secs(3);
const NO_CHECKS_MS: u64 = 90_000;

#[derive(Deserialize)]
pub struct WaitFor {
    #[serde(rename = "for")]
    what: What,
    #[serde(default)]
    threads: Vec<ThreadId>,
    minutes: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Threads,
    Checks,
    Review,
    Time,
}

struct Outcome {
    note: String,
    detail: String,
    covers: BTreeMap<ThreadId, Seen>,
}

impl Outcome {
    fn new(said: String) -> Self {
        Self {
            note: said.clone(),
            detail: said,
            covers: BTreeMap::new(),
        }
    }
}

type Found = BTreeMap<ThreadId, Listed>;

fn before(wait: WaitId) -> String {
    format!("wait/{wait}")
}

fn settled(found: &Found, asked: &BTreeSet<ThreadId>) -> bool {
    let goes_on = |listed: &Listed| listed.summary.goes_on_by_itself();
    found.iter().any(|(thread, listed)| {
        needs_you(&listed.summary) || !goes_on(listed) && asked.contains(thread)
    }) || !found.values().any(goes_on)
}

fn needs_you(summary: &Summary) -> bool {
    let needs_someone_to_resume_it = summary.pause().is_some() && !summary.goes_on_by_itself();
    let needs_a_person = summary
        .waits_for_you
        .is_some_and(WaitsForYou::needs_a_person);
    summary.mark() == Mark::NeedsYou || needs_someone_to_resume_it || needs_a_person
}

fn covered(found: &Found) -> BTreeMap<ThreadId, Seen> {
    let over = found
        .iter()
        .filter(|(_, listed)| !listed.summary.goes_on_by_itself());
    over.map(|(thread, Listed { summary, .. })| {
        let (line, needs_you) = (summary.seq, needs_you(summary));
        (*thread, Seen { line, needs_you })
    })
    .collect()
}

fn quoted(titles: &[&str]) -> String {
    match titles {
        [] => "nothing".to_owned(),
        [one] => format!("\"{one}\""),
        [one, two] => format!("\"{one}\" and \"{two}\""),
        [one, rest @ ..] => format!("\"{one}\" and {} other threads", rest.len()),
    }
}

fn over_checks(pr: &PrDetail, since_ms: u64, now_ms: u64) -> Option<String> {
    let number = pr.number;
    match pr.state {
        PrState::Merged => return Some(format!("#{number} was merged.")),
        PrState::Closed => return Some(format!("#{number} was closed without merging.")),
        PrState::Draft | PrState::Open => {}
    }
    match pr.checks_state() {
        Checks::Pending => None,
        Checks::None if now_ms < since_ms + NO_CHECKS_MS => None,
        Checks::None => Some(format!("#{number} has no checks.")),
        Checks::Passing | Checks::Failing => {
            let mut old = pr.clone();
            old.checks.clear();
            Some(pr.news(Some(&old)).join(" "))
        }
    }
}

fn over_review(pr: &PrDetail, before: &PrDetail) -> Option<String> {
    let mut old = pr.clone();
    old.state = before.state;
    old.reviews.clone_from(&before.reviews);
    old.comments.clone_from(&before.comments);
    let news = pr.news(Some(&old));
    (!news.is_empty()).then(|| news.join(" "))
}

impl Desk {
    pub async fn begin_wait(&self, thread: ThreadId, wait: WaitFor) -> Result<String, Failure> {
        let now = now_ms();
        let minutes = wait.minutes.unwrap_or(USUAL_MINUTES);
        if !minutes.is_finite() || minutes <= 0.0 {
            return Err("minutes has to be more than 0".into());
        }
        let minutes = minutes.min(MOST_MINUTES);
        let id = WaitId::made_at(now);
        let (what, text) = match wait.what {
            What::Threads => {
                let ids = wait.threads;
                if ids.is_empty() {
                    return Err("say which threads to wait for".into());
                }
                if ids.contains(&thread) {
                    return Err("a thread can't wait for itself".into());
                }
                let found = self.look(thread, &ids).await?;
                let asked = self.worker().waits_for_you_too(thread).map_err(say)?;
                if settled(&found, &asked) {
                    return Ok(self.describe_threads(thread, &found).await);
                }
                let titles: Vec<_> = found.values().map(|l| l.summary.title.as_str()).collect();
                (Awaited::Threads { threads: ids }, quoted(&titles))
            }
            What::Checks | What::Review => {
                let pr = self.worker().summary(thread).map_err(say)?.pr;
                let number = pr.ok_or("this thread has no pull request")?.number;
                let pr = self.pr_at_most(thread, Duration::ZERO).await?;
                let pr = pr.ok_or("this thread has no pull request")?.is;
                if wait.what == What::Checks {
                    if let Some(over) = over_checks(&pr, now, now) {
                        return Ok(over);
                    }
                    (Awaited::Checks, format!("checks on #{number}"))
                } else {
                    let waits = self.worker().summary(thread).map_err(say)?.waits;
                    let since = self.waited_since(&waits, &pr).unwrap_or(pr);
                    let saved = self.worker().set_setting(&before(id), &since);
                    saved.map_err(say)?;
                    (Awaited::Review, format!("a review of #{number}"))
                }
            }
            What::Time if minutes < 1.5 => (Awaited::Time, "a minute".to_owned()),
            What::Time => (Awaited::Time, format!("{} minutes", minutes.round())),
        };
        let until_ms = now + (minutes * 60_000.0) as u64;
        let ends = format!(
            "Waiting for {text}. End your turn now: what happens comes as your next message."
        );
        let wait = Wait {
            id,
            what,
            text,
            until_ms,
        };
        self.worker().wait(thread, wait).await.map_err(say)?;
        Ok(ends)
    }

    fn waited_since(&self, waits: &[Wait], pr: &PrDetail) -> Option<PrDetail> {
        let mut reviews = waits.iter().filter(|wait| wait.what == Awaited::Review);
        let old = before(reviews.next()?.id);
        let old = self.worker().setting::<Option<PrDetail>>(&old);
        old.ok()?.filter(|old| old.url == pr.url)
    }

    async fn look(&self, own: ThreadId, threads: &[ThreadId]) -> Result<Found, Failure> {
        let mut found = Found::new();
        for thread in threads {
            found.insert(*thread, find(self, own, *thread).await?);
        }
        Ok(found)
    }

    async fn deleted_of(&self, own: ThreadId, threads: &[ThreadId]) -> BTreeMap<ThreadId, Seen> {
        let mut deleted = BTreeMap::new();
        for thread in threads {
            let found = find(self, own, *thread).await;
            if found.is_err_and(|error| error.kind == FailureKind::NoThread) {
                deleted.insert(*thread, Seen::DELETED);
            }
        }
        deleted
    }

    async fn describe_threads(&self, own: ThreadId, found: &Found) -> String {
        let mut lines = vec![];
        for (thread, listed) in found {
            let (title, state) = (&listed.summary.title, state(&listed.summary));
            let mut line = format!("{thread} \"{title}\": {state}");
            if listed.worker != self.own()
                && matches!(listed.summary.mark(), Mark::Idle | Mark::Done)
            {
                line = format!("{line}. {}", work(self, own, *thread, listed).await);
            }
            lines.push(line);
        }
        lines.join("\n")
    }

    async fn outcome(&self, thread: ThreadId, wait: &Wait, now: u64) -> Option<Outcome> {
        match &wait.what {
            Awaited::Threads { threads } => {
                let found = match self.look(thread, threads).await {
                    Ok(found) => found,
                    Err(error) if error.kind == FailureKind::NoThread => {
                        let what = capital(&wait.text);
                        let said = format!("{what} can't be waited for: it was deleted.");
                        let covers = self.deleted_of(thread, threads).await;
                        return Some(Outcome {
                            covers,
                            ..Outcome::new(said)
                        });
                    }
                    Err(_) => return None,
                };
                let asked = self.worker().waits_for_you_too(thread).unwrap_or_default();
                if !settled(&found, &asked) {
                    return None;
                }
                let titles = found.values().map(|l| l.summary.title.as_str());
                let titles = quoted(&titles.collect::<Vec<_>>());
                let asks = found.values().find(|listed| needs_you(&listed.summary));
                let note = match asks {
                    Some(listed) => format!("\"{}\" needs you.", listed.summary.title),
                    None if found.len() == 1 => format!("{titles} is finished."),
                    None => format!("{titles} are finished."),
                };
                Some(Outcome {
                    note,
                    detail: self.describe_threads(thread, &found).await,
                    covers: covered(&found),
                })
            }
            Awaited::Checks => {
                let pr = self.known_pr(thread)?;
                over_checks(&pr, wait.id.created_ms(), now).map(Outcome::new)
            }
            Awaited::Review => {
                let old = self.worker().setting::<Option<PrDetail>>(&before(wait.id));
                over_review(&self.known_pr(thread)?, &old.ok()??).map(Outcome::new)
            }
            Awaited::Time => {
                let said = format!("{} passed.", capital(&wait.text));
                (now >= wait.until_ms).then(|| Outcome::new(said))
            }
            Awaited::Unknown => None,
        }
    }

    async fn check_waits(&self) -> Result<Option<Duration>, WorkerError> {
        let mut next: Option<Duration> = None;
        for (thread, (_, summary)) in self.worker().all()? {
            let mut over = vec![];
            for wait in &summary.waits {
                let now = now_ms();
                let what = &wait.text;
                if let Some(outcome) = self.outcome(thread, wait, now).await {
                    let Outcome {
                        note,
                        detail,
                        covers,
                    } = outcome;
                    let detail = format!("You were waiting for {what}.\n{detail}");
                    let (id, end) = (wait.id, WaitEnd::Happened);
                    over.push(Over {
                        id,
                        end,
                        note,
                        detail,
                        covers,
                    });
                    continue;
                }
                if now >= wait.until_ms {
                    let note = format!("Still nothing from {what}, so it stopped waiting.");
                    let detail = format!(
                        "You were waiting for {what}. It took longer than you allowed, so the \
                         wait is over. Decide whether to wait again."
                    );
                    let (id, end) = (wait.id, WaitEnd::TooLate);
                    over.push(Over {
                        id,
                        end,
                        note,
                        detail,
                        covers: BTreeMap::new(),
                    });
                    continue;
                }
                let mut look = Duration::from_millis(wait.until_ms - now);
                match &wait.what {
                    Awaited::Threads { threads }
                        if threads.iter().any(|t| self.worker().summary(*t).is_err()) =>
                    {
                        look = look.min(LOOK);
                    }
                    Awaited::Checks => look = look.min(Duration::from_secs(30)),
                    _ => {}
                }
                next = Some(next.map_or(look, |next| next.min(look)));
            }
            if !over.is_empty() {
                let ended = self.worker().waits_over(thread, over).await;
                if log_error("couldn't end what a thread waits for", ended).is_none() {
                    next = Some(next.map_or(LOOK, |next| next.min(LOOK)));
                }
            }
        }
        Ok(next)
    }

    pub async fn watch_waits(self) {
        let mut updates = self.worker().updates();
        loop {
            let next = log_error(
                "couldn't check what threads wait for",
                self.check_waits().await,
            );
            let next = next.unwrap_or(Some(LOOK));
            tokio::select! {
                more = changed(&mut updates) => if !more { return },
                () = tokio::time::sleep(next.unwrap_or_default()), if next.is_some() => {}
            }
        }
    }
}

async fn changed(updates: &mut Receiver<Update>) -> bool {
    loop {
        match updates.recv().await {
            Ok(Update::Event { event, .. }) => match event.kind {
                EventKind::TurnFinished { .. }
                | EventKind::Asked { .. }
                | EventKind::Archived { .. }
                | EventKind::PrChanged { .. }
                | EventKind::WaitOver { .. }
                | EventKind::SubthreadFinished { .. }
                | EventKind::Background { .. }
                | EventKind::WakeUps { .. }
                | EventKind::Paused { .. }
                | EventKind::SignInNeeded { .. }
                | EventKind::Note { .. }
                | EventKind::Waiting(_) => return true,
                _ => {}
            },
            Ok(Update::Summary { .. } | Update::Gone { .. }) | Err(RecvError::Lagged(_)) => {
                return true;
            }
            Ok(_) => {}
            Err(RecvError::Closed) => return false,
        }
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::{Event, ModelChoice},
        id::{ProfileId, ProjectId},
        pr::{Check, CheckState, MergeMethod, Mergeable, Review, Verdict},
    };

    #[tokio::test]
    async fn waits_are_looked_at_again_when_what_a_thread_goes_on_with_changes() {
        let (updates, mut heard) = tokio::sync::broadcast::channel(4);
        let choice = ModelChoice {
            model: "m".into(),
            effort: None,
        };
        let created = EventKind::Created {
            title: "one".into(),
            profile: ProfileId::made_at(1),
            choice,
            parent: None,
        };
        let event = |kind| Event {
            seq: 1,
            at_ms: 1,
            kind,
        };
        let _ = updates.send(Update::Event {
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(1),
            summary: Box::new(Summary::start(&event(created)).unwrap()),
            event: event(EventKind::WakeUps { wake_ups: vec![] }),
        });
        drop(updates);
        assert!(changed(&mut heard).await);
    }

    fn pr(checks: &[CheckState]) -> PrDetail {
        let check = |(at, state): (usize, &CheckState)| Check {
            name: format!("check {at}"),
            state: *state,
            url: None,
        };
        PrDetail {
            node: String::new(),
            number: 482,
            url: String::new(),
            title: String::new(),
            branch: String::new(),
            state: PrState::Open,
            checks: checks.iter().enumerate().map(check).collect(),
            reviews: vec![],
            comments: vec![],
            mergeable: Mergeable::Yes,
            changes_requested: false,
            size: None,
            yours: true,
            head: String::new(),
            merges_by: MergeMethod::Merge,
            from: "acme/api".into(),
        }
    }

    #[test]
    fn checks_are_over_when_they_say_so_or_never_come() {
        use CheckState::{Failed, Passed, Running};
        let over = |checks: &[CheckState], after| over_checks(&pr(checks), 0, after);
        assert_eq!(over(&[Passed, Running], NO_CHECKS_MS), None);
        assert_eq!(over(&[Passed, Passed], 1).unwrap(), "Both checks passed.");
        assert_eq!(
            over(&[Passed, Failed], 1).unwrap(),
            "Checks failed: check 1."
        );
        assert_eq!(over(&[], 1), None, "GitHub may not know them yet");
        assert_eq!(over(&[], NO_CHECKS_MS).unwrap(), "#482 has no checks.");
        let mut merged = pr(&[Running]);
        merged.state = PrState::Merged;
        assert_eq!(over_checks(&merged, 0, 1).unwrap(), "#482 was merged.");
    }

    #[test]
    fn only_a_review_or_comment_ends_a_wait_for_one() {
        let before = pr(&[CheckState::Running]);
        let mut now = pr(&[CheckState::Passed]);
        assert_eq!(over_review(&now, &before), None);
        now.reviews.push(Review {
            id: "1".into(),
            author: "maria".into(),
            verdict: Verdict::Approved,
            body: String::new(),
        });
        assert_eq!(over_review(&now, &before).unwrap(), "maria approved #482.");
    }
}
