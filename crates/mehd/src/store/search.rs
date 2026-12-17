use super::{Failure, Result, Store};
use meh_link::search::{Hit, Search};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, Step, StepStatus},
    gist,
    id::{MessageId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{collections::HashSet, ops::Range};

const MOST_THREADS: usize = 20;
const BEFORE_THE_WORD: usize = 40;
const LONGEST_LINE: usize = 200;
const START: char = '\u{1}';
const END: char = '\u{2}';

pub const TABLES: &str = "CREATE TABLE said (
         id INTEGER PRIMARY KEY,
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         seq INTEGER NOT NULL,
         at_ms INTEGER NOT NULL,
         message TEXT,
         words TEXT NOT NULL
     ) STRICT;
     CREATE INDEX said_by_thread ON said (thread, message);
     CREATE VIRTUAL TABLE said_index USING fts5 (
         words, content = 'said', content_rowid = 'id',
         tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2 3'
     );
     CREATE TRIGGER said_comes AFTER INSERT ON said BEGIN
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
     CREATE TRIGGER said_goes AFTER DELETE ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
     END;
     CREATE TRIGGER said_changes AFTER UPDATE ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;";

enum Change {
    Says(Option<MessageId>, String),
    Edits(MessageId, String),
    TakesBack(MessageId),
}

fn change(kind: &EventKind) -> Option<Change> {
    Some(match kind {
        EventKind::UserMessage { id, content, .. } => Change::Says(Some(*id), text(content)),
        EventKind::MessageEdited { id, content } => Change::Edits(*id, text(content)),
        EventKind::MessageRemoved { id } => Change::TakesBack(*id),
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            Change::Says(None, text(content))
        }
        EventKind::Asked { question, .. } => Change::Says(None, question.clone()),
        EventKind::Answered { answer, .. } => Change::Says(None, answer.clone()),
        EventKind::Step(step) if step.status != StepStatus::Running => {
            Change::Says(None, did(step))
        }
        EventKind::PrChanged { pr, note } if !note.is_empty() => {
            let number = format!("#{}", pr.number);
            Change::Says(
                None,
                match note.contains(&number) {
                    true => note.clone(),
                    false => format!("{number}: {note}"),
                },
            )
        }
        _ => return None,
    })
}

fn text(content: &[Block]) -> String {
    let texts = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

fn did(step: &Step) -> String {
    let files = step.files.iter().map(|file| file.path.as_str());
    let files = files.filter(|path| !step.subject.contains(path));
    let all = std::iter::once(step.subject.as_str()).chain(files);
    all.collect::<Vec<_>>().join("\n")
}

pub fn note(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    let thread = thread.to_string();
    let (seq, at_ms) = (event.seq as i64, event.at_ms as i64);
    match change(&event.kind) {
        Some(Change::Says(message, words)) if !words.trim().is_empty() => {
            let mut add = db.prepare_cached(
                "INSERT INTO said (thread, seq, at_ms, message, words) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let message = message.map(|id| id.to_string());
            add.execute(params![thread, seq, at_ms, message, words])?;
        }
        Some(Change::Edits(message, words)) => {
            db.execute(
                "UPDATE said SET seq = ?3, words = ?4 WHERE thread = ?1 AND message = ?2",
                params![thread, message.to_string(), seq, words],
            )?;
        }
        Some(Change::TakesBack(message)) => {
            db.execute(
                "DELETE FROM said WHERE thread = ?1 AND message = ?2",
                [thread, message.to_string()],
            )?;
        }
        Some(Change::Says(..)) | None => {}
    }
    Ok(())
}

pub fn note_whats_there(tx: &Transaction) -> std::result::Result<(), Failure> {
    let all = {
        let mut query = tx.prepare(
            "SELECT thread, seq FROM events
             WHERE body ->> '$.kind' IN (
                 'user_message', 'message_edited', 'message_removed', 'agent_message', 'replied',
                 'asked', 'answered', 'step', 'pr_changed'
             )
             ORDER BY body ->> '$.at_ms', thread, seq",
        )?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut read = tx.prepare("SELECT body FROM events WHERE thread = ?1 AND seq = ?2")?;
    for (thread, seq) in all {
        let body: String = read.query_row(params![thread, seq], |row| row.get(0))?;
        if let (Ok(thread), Ok(event)) = (thread.parse(), serde_json::from_str(&body)) {
            note(tx, thread, &event)?;
        }
    }
    Ok(())
}

fn query(words: &str) -> Option<String> {
    let words = words
        .split_whitespace()
        .filter(|word| word.contains(char::is_alphanumeric));
    let words = words.map(|word| format!("\"{}\"*", word.replace('"', "\"\"")));
    let words: Vec<_> = words.collect();
    (!words.is_empty()).then(|| words.join(" "))
}

impl Store {
    pub fn search(&self, search: &Search) -> Result<Vec<Hit>> {
        let Some(wanted) = query(&search.words) else {
            return Ok(vec![]);
        };
        let project = search.project.map(|project| project.to_string());
        let mut all = self.db.prepare_cached(
            "SELECT said.id, said.thread, said.seq, said.at_ms
             FROM said_index CROSS JOIN said ON said.id = said_index.rowid
             CROSS JOIN threads ON threads.id = said.thread
             WHERE said_index MATCH ?1 AND (?2 IS NULL OR threads.project = ?2)
             ORDER BY said_index.rowid DESC",
        )?;
        let mut line_of = self.db.prepare_cached(
            "SELECT highlight(said_index, 0, ?3, ?4) FROM said_index
             WHERE said_index MATCH ?1 AND rowid = ?2",
        )?;
        let mut rows = all.query(params![wanted, project])?;
        let (mut known, mut hits) = (HashSet::new(), vec![]);
        while let Some(row) = rows.next()?
            && hits.len() < MOST_THREADS
        {
            let thread: String = row.get(1)?;
            let Ok(id) = thread.parse() else { continue };
            if !known.insert(thread) {
                continue;
            }
            let its = params![
                wanted,
                row.get::<_, i64>(0)?,
                START.to_string(),
                END.to_string()
            ];
            let marked: Option<String> = line_of.query_row(its, |row| row.get(0)).optional()?;
            let (line, found) = best_line(&marked.unwrap_or_default());
            hits.push(Hit {
                thread: id,
                seq: row.get::<_, i64>(2)? as u64,
                at_ms: row.get::<_, i64>(3)? as u64,
                line,
                found,
            });
        }
        Ok(hits)
    }
}

fn best_line(marked: &str) -> (String, Vec<Range<usize>>) {
    let marks = |line: &&str| line.matches(START).count();
    let mut lines = marked.lines();
    let first = lines.next().unwrap_or_default();
    let best = lines.fold(first, |best, line| {
        if marks(&line) > marks(&best) {
            line
        } else {
            best
        }
    });
    found_in(&around_the_word(gist::unmarked(best.trim())))
}

fn around_the_word(line: &str) -> String {
    let word = line.find(START).unwrap_or(0);
    let before = &line[..word];
    let skipped = before.chars().count().saturating_sub(BEFORE_THE_WORD);
    let start = before
        .char_indices()
        .nth(skipped)
        .map_or(word, |(at, _)| at);
    let start = match before[start..].find(char::is_whitespace) {
        Some(space) if skipped > 0 => start + space + 1,
        _ => start,
    };
    let rest = &line[start..];
    let end = rest.char_indices().nth(LONGEST_LINE).map(|(at, _)| at);
    let lead = if start > 0 { "…" } else { "" };
    let trail = if end.is_some() { "…" } else { "" };
    format!("{lead}{}{trail}", &rest[..end.unwrap_or(rest.len())])
}

fn found_in(marked: &str) -> (String, Vec<Range<usize>>) {
    let (mut line, mut found) = (String::new(), vec![]);
    let mut from = None;
    for letter in marked.chars() {
        match letter {
            START => from = Some(line.len()),
            END => found.extend(from.take().map(|from| from..line.len())),
            letter => line.push(letter),
        }
    }
    found.extend(from.map(|from| from..line.len()));
    (line, found)
}

#[cfg(test)]
mod tests;
