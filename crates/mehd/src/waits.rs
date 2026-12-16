//! What threads wait for between turns (WT1 to WT7).
//!
//! A wait is in the thread's log, so nothing here has to be remembered: after a restart,
//! this looks at the threads and goes on.

use crate::{
    desk::{Desk, log_error, say},
    now_ms,
    tools::{NO_THREAD, find, state, work},
    worker::{Over, Update, WorkerError},
};
use meh_link::api::Listed;
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, Wait, WaitEnd},
    id::{ThreadId, WaitId},
    pr::PrDetail,
    thread::{Mark, Summary},
};
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::broadcast::{Receiver, error::RecvError};

const USUAL_MINUTES: f64 = 60.0;
const MOST_MINUTES: f64 = 24.0 * 60.0;
/// How often to look at a thread on another computer while something waits for it.
const LOOK: Duration = Duration::from_secs(3);
/// GitHub takes a while to say which checks a new commit has.
const NO_CHECKS_MS: u64 = 90_000;

/// What an agent asks to wait for.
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

/// What came of it: for the conversation, and for the agent.
type Outcome = (String, String);
type Found = BTreeMap<ThreadId, Listed>;

/// Where a pull request's reviews and comments stood when the wait began.
fn before(wait: WaitId) -> String {
    format!("wait/{wait}")
}

/// Every one finished, or one needs the person, which nothing here can wait out.
fn settled(found: &Found) -> bool {
    let going = |summary: &Summary| {
        summary.due || matches!(summary.mark(), Mark::Running | Mark::Paused | Mark::Waiting)
    };
    found
        .values()
        .any(|listed| listed.summary.mark() == Mark::NeedsYou)
        || !found.values().any(|listed| going(&listed.summary))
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
            // Put the way it's always said, as if nothing had run before.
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
    pub async fn begin_wait(&self, thread: ThreadId, wait: WaitFor) -> Result<String, String> {
        let now = now_ms();
        let minutes = wait.minutes.unwrap_or(USUAL_MINUTES);
        if !minutes.is_finite() || minutes <= 0.0 {
            return Err("minutes has to be more than 0".to_owned());
        }
        let minutes = minutes.min(MOST_MINUTES);
        let id = WaitId::new(now);
        let (what, text) = match wait.what {
            What::Threads => {
                let ids = wait.threads;
                if ids.is_empty() {
                    return Err("say which threads to wait for".to_owned());
                }
                if ids.contains(&thread) {
                    return Err("a thread can't wait for itself".to_owned());
                }
                let found = self.look(thread, &ids).await?;
                if settled(&found) {
                    return Ok(self.describe_threads(thread, &found).await);
                }
                let titles: Vec<_> = found.values().map(|l| l.summary.title.as_str()).collect();
                (Awaited::Threads { threads: ids }, quoted(&titles))
            }
            What::Checks | What::Review => {
                let pr = self.worker().summary(thread).map_err(say)?.pr;
                let number = pr.ok_or("this thread has no pull request")?.number;
                // What was heard last may be from before the latest push.
                let pr = self.refresh_pr(thread, number).await?;
                let pr = pr.ok_or("GitHub can't find this thread's pull request")?;
                if wait.what == What::Checks {
                    if let Some(over) = over_checks(&pr, now, now) {
                        return Ok(over);
                    }
                    (Awaited::Checks, format!("checks on #{number}"))
                } else {
                    let saved = self.worker().set_setting(&before(id), &pr);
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

    /// How these threads are now, wherever they run.
    async fn look(&self, own: ThreadId, threads: &[ThreadId]) -> Result<Found, String> {
        let mut found = Found::new();
        for thread in threads {
            found.insert(*thread, find(self, own, *thread).await?);
        }
        Ok(found)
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

    /// What came of a wait, or `None` if it still goes on.
    async fn outcome(&self, thread: ThreadId, wait: &Wait, now: u64) -> Option<Outcome> {
        let same = |said: String| (said.clone(), said);
        match &wait.what {
            Awaited::Threads { threads } => {
                let found = match self.look(thread, threads).await {
                    Ok(found) => found,
                    // Deleted, so there's nothing left to wait for.
                    Err(error) if error == NO_THREAD => {
                        let what = capital(&wait.text);
                        return Some(same(format!("{what} can't be waited for: it was deleted.")));
                    }
                    // Without a gateway for a while, what was known stands. It'll be back.
                    Err(_) => return None,
                };
                if !settled(&found) {
                    return None;
                }
                let titles = found.values().map(|l| l.summary.title.as_str());
                let titles = quoted(&titles.collect::<Vec<_>>());
                let asks = found
                    .values()
                    .find(|listed| listed.summary.mark() == Mark::NeedsYou);
                let note = match asks {
                    Some(listed) => format!("\"{}\" needs you.", listed.summary.title),
                    None if found.len() == 1 => format!("{titles} is finished."),
                    None => format!("{titles} are finished."),
                };
                Some((note, self.describe_threads(thread, &found).await))
            }
            Awaited::Checks => {
                let pr = self.known_pr(thread)?;
                over_checks(&pr, wait.id.created_ms(), now).map(same)
            }
            Awaited::Review => {
                let old = self.worker().setting::<Option<PrDetail>>(&before(wait.id));
                over_review(&self.known_pr(thread)?, &old.ok()??).map(same)
            }
            Awaited::Time => {
                let said = format!("{} are over.", capital(&wait.text));
                (now >= wait.until_ms).then(|| same(said))
            }
            Awaited::Unknown => None,
        }
    }

    /// End every wait that's over. Returns how long until the next look, if one is needed.
    async fn check_waits(&self) -> Result<Option<Duration>, WorkerError> {
        let mut next: Option<Duration> = None;
        for (thread, (_, summary)) in self.worker().all()? {
            let mut over = vec![];
            for wait in &summary.waits {
                let now = now_ms();
                let what = &wait.text;
                if let Some((note, detail)) = self.outcome(thread, wait, now).await {
                    let detail = format!("You were waiting for {what}.\n{detail}");
                    let (id, end) = (wait.id, WaitEnd::Happened);
                    over.push(Over {
                        id,
                        end,
                        note,
                        detail,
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
                    });
                    continue;
                }
                let mut look = Duration::from_millis(wait.until_ms - now);
                match &wait.what {
                    // The others are heard of as it happens.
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
                self.worker().waits_over(thread, over).await?;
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

/// Wait for something a wait could be about. False once mehd stops.
async fn changed(updates: &mut Receiver<Update>) -> bool {
    loop {
        match updates.recv().await {
            Ok(Update::Event { event, .. }) => match event.kind {
                EventKind::TurnFinished { .. }
                | EventKind::Asked { .. }
                | EventKind::Archived { .. }
                | EventKind::PrChanged { .. }
                | EventKind::WaitOver { .. }
                | EventKind::Waiting(_) => return true,
                _ => {}
            },
            Ok(Update::Gone { .. }) | Err(RecvError::Lagged(_)) => return true,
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
    use meh_proto::pr::{Check, CheckState, Mergeable, Review, Verdict};

    fn pr(checks: &[CheckState]) -> PrDetail {
        let check = |(at, state): (usize, &CheckState)| Check {
            name: format!("check {at}"),
            state: *state,
            url: None,
        };
        PrDetail {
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
            yours: true,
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
