use super::{MINUTE_MS, Row};
use meh_link::api::{
    Listed,
    notifications::{About, Happened, Notification},
};
use meh_proto::{
    event::Archived,
    id::ThreadId,
    thread::{Needs, Status, Went},
};
use meh_thread::waits_for_you;

const TIME_TO_READ_MS: u64 = 5 * MINUTE_MS;
const NEWS_FOR_MS: u64 = 24 * 60 * MINUTE_MS;

struct Newest {
    id: String,
    at_ms: u64,
    what: Happened,
}

fn needs_you(text: Option<String>, sign_in: bool) -> Happened {
    let text = text.unwrap_or_default();
    Happened::NeedsYou { text, sign_in }
}

fn about(status: &Status) -> About {
    match (status.held, status.went) {
        (Some(_), _) => About::Held,
        (None, Went::NeedsAFix) => About::PullRequest,
        (None, _) => About::Other,
    }
}

fn newest(thread: ThreadId, listed: &Listed) -> Option<Newest> {
    let summary = &listed.summary;
    let is = |id: String, at_ms, what| {
        Some(Newest {
            id: format!("{thread}-{id}"),
            at_ms,
            what,
        })
    };
    if let Some(why) = summary.archived {
        let is_news = matches!(why, Archived::Merged | Archived::Closed);
        let at = summary.archived_at_ms.filter(|_| is_news)?;
        let pr = summary.pr.as_ref().map(|pr| pr.number);
        return is(format!("archived-{at}"), at, Happened::Archived { why, pr });
    }
    let status = &listed.status;
    if let Some((needs, since)) = status.needs.zip(status.needs_since_ms) {
        let (id, text) = match needs {
            Needs::SignIn => ("signed-out".to_owned(), summary.sign_in.clone()),
            Needs::Answer => {
                let question = summary.question.map(|id| format!("asked-{id}"));
                return is(question?, since, needs_you(summary.said.clone(), false));
            }
            Needs::Message => {
                let told = summary.unread_because.clone();
                let text = told.or_else(|| status.held.map(waits_for_you));
                ("held".to_owned(), text)
            }
        };
        let what = needs_you(text, needs == Needs::SignIn);
        return is(format!("{id}-{since}"), since, what);
    }
    let over = summary.unread.filter(|_| status.is_unread)?;
    let has_failed = status.went == Went::Failed;
    let error = summary.said.as_deref().filter(|_| has_failed);
    let why = summary.unread_because.as_deref();
    let text = why.into_iter().chain(error).collect::<Vec<_>>().join(" ");
    let what = match why {
        _ if has_failed => Happened::Failed { text },
        Some(_) => Happened::Unread {
            text,
            about: about(status),
        },
        None => Happened::Finished,
    };
    is(format!("over-{over}"), summary.last_active_ms, what)
}

#[cfg(test)]
pub fn whats_news(thread: ThreadId, listed: &Listed) -> Option<Happened> {
    newest(thread, listed).map(|new| new.what)
}

#[derive(Debug, PartialEq)]
pub(super) enum Next {
    Stay,
    Put(Box<Row>),
    Read,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Around {
    pub(super) now_ms: u64,
    pub(super) is_away: bool,
    pub(super) is_put_back: bool,
    pub(super) is_put_away_by_you: bool,
}

pub(super) fn next(
    row: Option<&Row>,
    before: Option<&Listed>,
    thread: ThreadId,
    listed: &Listed,
    around: Around,
) -> Next {
    let summary = &listed.summary;
    let Some(new) = newest(thread, listed) else {
        let still_needs_you = row.is_some_and(|row| row.is.what.needs_you());
        let goes_on_unread = summary.unread.is_some() && !still_needs_you;
        let went_along =
            summary.archived == Some(Archived::WithParent) && !around.is_put_away_by_you;
        return match row {
            Some(_) if !goes_on_unread && !went_along => Next::Read,
            _ => Next::Stay,
        };
    };
    if let Some(row) = row.filter(|row| row.is.id == new.id) {
        if row.is.what == new.what {
            return Next::Stay;
        }
        let mut row = row.clone();
        row.is.what = new.what;
        return Next::Put(Box::new(row));
    }
    let was_there = match before {
        Some(before) => newest(thread, before).is_some_and(|old| old.id == new.id),
        None => around.now_ms.saturating_sub(new.at_ms) > NEWS_FOR_MS,
    };
    if was_there {
        return Next::Stay;
    }
    let finished = new.what == Happened::Finished;
    let came = row.is_some_and(|row| row.is.came_ms <= around.now_ms);
    let came_ms = match finished {
        _ if around.is_put_back => new.at_ms,
        true if !around.is_away && !came => around.now_ms + TIME_TO_READ_MS,
        _ => around.now_ms,
    };
    let is_told_later = summary.unread_because.is_some() && before.is_some();
    let at_ms = match is_told_later {
        true => around.now_ms,
        false => new.at_ms,
    };
    let rang_for_this =
        row.is_some_and(|row| row.rang && row.is.what == Happened::Finished) && finished;
    let is_silent = matches!(new.what, Happened::Archived { .. });
    Next::Put(Box::new(Row {
        rang: around.is_put_back || rang_for_this || is_silent,
        is: Notification {
            id: new.id,
            thread,
            at_ms,
            came_ms,
            read_ms: None,
            what: new.what,
        },
    }))
}

#[cfg(test)]
mod tests;
