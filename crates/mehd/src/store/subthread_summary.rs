use super::{Result, last_message, last_of};
use meh_link::api::{Asks, Finished};
use meh_proto::{
    artifact::{ArtifactRef, Kind},
    event::{Delivered, EventKind, SubthreadEnd, TurnEnd},
    id::ThreadId,
    thread::{Summary, WaitsForYou},
};
use rusqlite::{Connection, OptionalExtension, params};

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
    let shown = match end == SubthreadEnd::Finished {
        true => last_shown_in_turn(db, thread)?,
        false => None,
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
        from_space: None,
        from_chat: None,
        shown: shown.map(Box::new),
    })
}

fn last_shown_in_turn(db: &Connection, thread: ThreadId) -> Result<Option<Delivered>> {
    let sql = "SELECT seq, place, kind, title FROM things
         WHERE thread = ?1 AND used_by IS NULL AND url IS NULL
         AND seq > coalesce((
             SELECT seq FROM events
             WHERE thread = ?1 AND body ->> '$.kind' = 'turn_started'
             ORDER BY seq DESC LIMIT 1
         ), 0)
         ORDER BY seq DESC, place ASC LIMIT 1";
    let row = db
        .query_row(sql, [thread.to_string()], |row| {
            let seq = row.get::<_, i64>(0)?.cast_unsigned();
            let index = row.get::<_, i64>(1)? as usize;
            let kind: String = row.get(2)?;
            let title: Option<String> = row.get(3)?;
            Ok((ArtifactRef { seq, index }, kind, title))
        })
        .optional()?;
    Ok(row.map(|(at, kind, title)| {
        let kind = serde_json::from_value(kind.into()).unwrap_or(Kind::File);
        let title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| kind.word().to_owned());
        Delivered { at, title, kind }
    }))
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
        from_space: None,
        from_chat: None,
        shown: None,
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

    #[test]
    fn finished_carries_what_was_shown_in_the_last_turn_only() {
        use crate::store::{Store, tests::with_thread};
        use meh_proto::{
            content::{Block, Data, Looks},
            event::Usage,
        };
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let parent = ThreadId::made_at(99);
        let report = Block::Resource {
            uri: "meh://shown/report.md".into(),
            mime: "text/markdown".into(),
            data: Data::Text("# Critic".into()),
            looks: Looks::default(),
            card: None,
        };
        let page = Block::ResourceLink {
            uri: "http://localhost:3000/".into(),
            name: "Dev".into(),
            mime: None,
            bytes: None,
            resource: None,
        };
        store.append(thread, 1, EventKind::TurnStarted).unwrap();
        let (shown_ev, _) = store
            .append(
                thread,
                2,
                EventKind::Shown {
                    content: vec![report],
                    by: "show".into(),
                    title: Some("Critic report".into()),
                },
            )
            .unwrap();
        store
            .append(
                thread,
                3,
                EventKind::Shown {
                    content: vec![page],
                    by: "preview".into(),
                    title: None,
                },
            )
            .unwrap();
        let (_, summary) = store
            .append(
                thread,
                4,
                EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
            )
            .unwrap();
        let finished = of(&store.db, thread, parent, &summary, &[]).unwrap();
        assert_eq!(
            finished.shown.as_deref(),
            Some(&Delivered {
                at: ArtifactRef {
                    seq: shown_ev.seq,
                    index: 0,
                },
                title: "Critic report".into(),
                kind: Kind::Text,
            })
        );

        store.append(thread, 5, EventKind::TurnStarted).unwrap();
        let (_, summary) = store
            .append(
                thread,
                6,
                EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
            )
            .unwrap();
        let next = of(&store.db, thread, parent, &summary, &[]).unwrap();
        assert_eq!(next.shown, None);

        store.append(thread, 7, EventKind::TurnStarted).unwrap();
        store
            .append(
                thread,
                8,
                EventKind::Shown {
                    content: vec![Block::Image {
                        mime: "image/png".into(),
                        data: Data::Base64(String::new()),
                        name: Some("shot.png".into()),
                        looks: Looks::default(),
                    }],
                    by: "show".into(),
                    title: None,
                },
            )
            .unwrap();
        let (_, failed) = store
            .append(
                thread,
                9,
                EventKind::turn_finished(
                    TurnEnd::Failed {
                        error: "boom".into(),
                    },
                    Usage::default(),
                ),
            )
            .unwrap();
        let failed = of(&store.db, thread, parent, &failed, &[]).unwrap();
        assert_eq!(failed.shown, None);
    }
}
