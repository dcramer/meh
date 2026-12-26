use super::{Result, last_message, last_of};
use meh_link::api::{Asks, Finished};
use meh_proto::{
    event::{EventKind, SubthreadEnd, TurnEnd},
    id::ThreadId,
    thread::{Summary, WaitsForYou},
};
use rusqlite::{Connection, params};

const LONGEST: usize = 200;

pub fn of(
    db: &Connection,
    thread: ThreadId,
    parent: ThreadId,
    summary: &Summary,
    why: &[EventKind],
) -> Result<Finished> {
    let question = what_it_asks(db, thread, summary)?;
    let needs_someone = what_it_needs(summary, question.as_ref(), why);
    let waits_for_you = needs_someone.is_some();
    let (end, said) = match needs_someone {
        Some(what) => (SubthreadEnd::Finished, what),
        None => how_it_ended(db, thread, summary)?,
    };
    Ok(Finished {
        thread,
        parent,
        title: summary.title.clone(),
        summary: said,
        end,
        waits_for_you,
        line: Some(summary.seq),
        question: question.map(Box::new),
        from_project: None,
    })
}

pub fn is_for_you(finished: &Finished, parent: &Summary) -> bool {
    let is_at_rest =
        !parent.as_stored().running && !parent.waits.iter().any(|it| it.is_for(finished.thread));
    is_at_rest && !finished.waits_for_you && finished.end != SubthreadEnd::Stopped
}

pub fn of_deleted(thread: ThreadId, parent: ThreadId, summary: &Summary) -> Finished {
    Finished {
        thread,
        parent,
        title: summary.title.clone(),
        summary: "Stopped.".to_owned(),
        end: SubthreadEnd::Stopped,
        waits_for_you: false,
        line: Some(summary.seq + 1),
        question: None,
        from_project: None,
    }
}

pub fn waits_for_someone_now(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
    why: &[EventKind],
) -> Result<bool> {
    if !why.iter().any(says_it_waits) {
        return Ok(false);
    }
    let first = (summary.seq + 1).saturating_sub(why.len() as u64);
    let said_before = "SELECT EXISTS (
             SELECT 1 FROM events
             WHERE thread = ?1 AND seq < ?2 AND body ->> '$.kind' = 'note'
             AND body ->> '$.waits_for_you' AND seq > coalesce((
                 SELECT seq FROM events
                 WHERE thread = ?1 AND body ->> '$.kind' = 'turn_started'
                 ORDER BY seq DESC LIMIT 1
             ), 0)
         )";
    let its = params![thread.to_string(), first as i64];
    let was_told: bool = db.query_row(said_before, its, |row| row.get(0))?;
    Ok(!was_told)
}

pub fn changes_its_parent(kind: &EventKind) -> bool {
    matches!(kind, EventKind::ParentChanged { .. })
}

fn says_it_waits(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Note {
            waits_for_you: true,
            ..
        }
    )
}

pub fn what_it_asks(db: &Connection, thread: ThreadId, summary: &Summary) -> Result<Option<Asks>> {
    let Some(open) = summary.question.filter(|_| summary.archived.is_none()) else {
        return Ok(None);
    };
    let asked = last_of(db, thread, "asked")?.map(|event| event.kind);
    Ok(match asked {
        Some(EventKind::Asked {
            id,
            question,
            choices,
            pick,
            blocks,
            offer,
        }) if id == open => Some(Asks {
            id,
            question,
            choices,
            pick,
            only_the_person: blocks || offer.is_some(),
        }),
        _ => None,
    })
}

fn what_it_needs(summary: &Summary, asks: Option<&Asks>, why: &[EventKind]) -> Option<String> {
    if summary.archived.is_some() {
        return None;
    }
    if summary.question.is_some() {
        let question = asks.and_then(|asks| first_line(&asks.question));
        let question = question.unwrap_or_default();
        return Some(format!("It asks: {question}").trim().to_owned());
    }
    if let Some(secret) = &summary.secret {
        return Some(format!(
            "It needs {}, which only the person can give it.",
            secret.name
        ));
    }
    if let Some(sign_in) = &summary.sign_in {
        return Some(format!("It's signed out. {sign_in}"));
    }
    if summary.pause().is_some() {
        return Some("It was interrupted, and goes on once someone writes to it.".to_owned());
    }
    if let Some(stuck) = summary.stuck() {
        return Some(format!("It's stuck on its goal: {}", stuck.words()));
    }
    let is_held = summary
        .waits_for_you
        .is_some_and(|why| why != WaitsForYou::Failed);
    let has_moved = why.iter().any(changes_its_parent);
    let waits = why.iter().any(says_it_waits) || has_moved && is_held;
    waits.then(|| what_holds(summary.waits_for_you))
}

fn what_holds(why: Option<WaitsForYou>) -> String {
    let what = match why {
        Some(WaitsForYou::OutOfTurns) => "It used up its turns without the person",
        Some(WaitsForYou::YouStoppedIt) => "The person stopped it",
        Some(WaitsForYou::AThreadStoppedIt) => "It was stopped",
        Some(WaitsForYou::AgentOff) => "The person removed its agent",
        Some(WaitsForYou::CutOff) => "It kept being cut off",
        Some(WaitsForYou::NoRoom) => "The disk was full",
        None | Some(WaitsForYou::Failed | WaitsForYou::Archived | WaitsForYou::Unknown) => {
            "It couldn't go on"
        }
    };
    let who = match why.is_none_or(WaitsForYou::needs_a_person) {
        true => "they write",
        false => "someone writes",
    };
    format!("{what}, and it goes on once {who} to it.")
}

fn how_it_ended(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
) -> Result<(SubthreadEnd, String)> {
    let stopped = || (SubthreadEnd::Stopped, "Stopped.".to_owned());
    if summary.archived.is_some() {
        return Ok(stopped());
    }
    let last = last_of(db, thread, "turn_finished")?.map(|event| event.kind);
    Ok(match last {
        Some(EventKind::TurnFinished {
            end: TurnEnd::Failed { error },
            ..
        }) => (SubthreadEnd::Failed, format!("Failed: {error}")),
        Some(EventKind::TurnFinished {
            end: TurnEnd::Interrupted,
            ..
        }) => stopped(),
        _ => {
            let said = last_message(db, thread)?.unwrap_or_default();
            let said = first_line(&said).unwrap_or_else(|| "Finished.".to_owned());
            let said = match summary.has_a_paused_goal() {
                true => format!("{said} (Its goal isn't met: the person paused it.)"),
                false => said,
            };
            (SubthreadEnd::Finished, said)
        }
    })
}

fn first_line(said: &str) -> Option<String> {
    let line = said.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_start_matches(['#', ' ']);
    if line.chars().count() <= LONGEST {
        return Some(line.to_owned());
    }
    let cut: String = line.chars().take(LONGEST).collect();
    let words = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(words, _)| words);
    Some(format!("{words}…"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parent_hears_one_line() {
        assert_eq!(first_line("\n## Done\nMore").as_deref(), Some("Done"));
        assert_eq!(first_line(""), None);
        let long = first_line(&"word ".repeat(100)).unwrap();
        assert!(
            long.ends_with("word…") && long.chars().count() <= LONGEST,
            "{long}"
        );
    }
}
