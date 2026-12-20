use super::{Failure, Result, Store};
use meh_link::{
    api::threads::SearchThreads,
    search::{By, Hit, Words},
};
use meh_proto::{
    brief::MOST_OF_A_COMMAND,
    content::Block,
    event::{Event, EventKind, Step, StepKind, StepStatus},
    gist,
    id::{MessageId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
};

const MOST_THREADS: usize = 20;
const MOST_LINES: usize = 3;
const LOOKS_FOR_WORDS_THROUGH: usize = 20_000;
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
         words TEXT NOT NULL,
         files TEXT
     ) STRICT;
     CREATE INDEX said_by_thread ON said (thread, message);
     CREATE INDEX said_by_file ON said (files, thread) WHERE files IS NOT NULL;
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

pub const WHO: &str = "ALTER TABLE said ADD COLUMN by TEXT NOT NULL DEFAULT 'unknown';
     DROP TRIGGER said_changes;
     CREATE TRIGGER said_changes AFTER UPDATE OF words ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
     UPDATE said SET by = coalesce((
         SELECT CASE body ->> '$.kind'
             WHEN 'user_message' THEN iif(body ->> '$.from' IS NULL, 'you', 'thread')
             WHEN 'message_edited' THEN 'you'
             WHEN 'answered' THEN 'you'
             WHEN 'agent_message' THEN 'agent'
             WHEN 'replied' THEN 'agent'
             WHEN 'asked' THEN 'agent'
             WHEN 'suggested' THEN 'agent'
             WHEN 'pr_changed' THEN 'pull_request'
             WHEN 'step' THEN CASE body ->> '$.action'
                 WHEN 'read' THEN 'read'
                 WHEN 'edit' THEN 'changed'
                 WHEN 'run' THEN 'ran'
                 WHEN 'search' THEN 'searched'
                 ELSE 'used'
             END
         END
         FROM events WHERE events.thread = said.thread AND events.seq = said.seq
     ), 'unknown');";

enum Change {
    Says(By, Option<MessageId>, String),
    Edits(MessageId, String),
    TakesBack(MessageId),
}

fn change(kind: &EventKind) -> Option<Change> {
    let says = |by, words| Some(Change::Says(by, None, words));
    match kind {
        EventKind::UserMessage {
            id, content, from, ..
        } => {
            let by = if from.is_some() { By::Thread } else { By::You };
            Some(Change::Says(by, Some(*id), text(content)))
        }
        EventKind::MessageEdited { id, content } => Some(Change::Edits(*id, text(content))),
        EventKind::MessageRemoved { id } => Some(Change::TakesBack(*id)),
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            says(By::Agent, text(content))
        }
        EventKind::Asked { question, .. } => says(By::Agent, question.clone()),
        EventKind::Answered { answer, .. } => says(By::You, answer.clone()),
        EventKind::Suggested(it) => says(By::Agent, format!("{}\n{}", it.title, it.why)),
        EventKind::Step(step) if step.status != StepStatus::Running => {
            says(doing(step.kind), did(step))
        }
        EventKind::PrChanged { pr, note } if !note.is_empty() => {
            let number = format!("#{}", pr.number);
            let words = match note.contains(&number) {
                true => note.clone(),
                false => format!("{number}: {note}"),
            };
            says(By::PullRequest, words)
        }
        _ => None,
    }
}

fn doing(kind: StepKind) -> By {
    match kind {
        StepKind::Read => By::Read,
        StepKind::Edit => By::Changed,
        StepKind::Run => By::Ran,
        StepKind::Search => By::Searched,
        StepKind::Other => By::Used,
    }
}

fn written(by: By) -> Result<String> {
    Ok(serde_json::to_value(by)?
        .as_str()
        .unwrap_or_default()
        .into())
}

fn read(by: String) -> By {
    serde_json::from_value(by.into()).unwrap_or_default()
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

fn changed_files(kind: &EventKind) -> Option<String> {
    let EventKind::Step(step) = kind else {
        return None;
    };
    let files = step.files.iter().map(|file| file.path.as_str());
    let files = files.collect::<Vec<_>>().join("\n");
    (!files.is_empty()).then_some(files)
}

pub fn note(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    if let Some((id, by)) = note_words(db, thread, event)? {
        let mut says_who = db.prepare_cached("UPDATE said SET by = ?2 WHERE id = ?1")?;
        says_who.execute(params![id, written(by)?])?;
    }
    Ok(())
}

pub fn long_lines(
    db: &Connection,
    thread: ThreadId,
    steps: RangeInclusive<u64>,
) -> Result<Vec<(i64, u64)>> {
    let mut query = db.prepare_cached(
        "SELECT id, seq FROM said
         WHERE thread = ?1 AND seq BETWEEN ?2 AND ?3 AND octet_length(words) > ?4",
    )?;
    let (first, last) = (steps.start().cast_signed(), steps.end().cast_signed());
    let its = params![thread.to_string(), first, last, MOST_OF_A_COMMAND as i64];
    let lines = query.query_map(its, |row| {
        Ok((row.get(0)?, row.get::<_, i64>(1)?.cast_unsigned()))
    })?;
    Ok(lines.collect::<rusqlite::Result<_>>()?)
}

pub fn note_again(db: &Connection, line: i64, event: &Event) -> Result<()> {
    if let Some(Change::Says(_, _, words)) = change(&event.kind) {
        db.prepare_cached("UPDATE said SET words = ?2 WHERE id = ?1 AND words <> ?2")?
            .execute(params![line, words])?;
    }
    Ok(())
}

fn note_words(db: &Connection, thread: ThreadId, event: &Event) -> Result<Option<(i64, By)>> {
    let thread = thread.to_string();
    let (seq, at_ms) = (event.seq as i64, event.at_ms as i64);
    match change(&event.kind) {
        Some(Change::Says(by, message, words)) if !words.trim().is_empty() => {
            let mut add = db.prepare_cached(
                "INSERT INTO said (thread, seq, at_ms, message, words, files)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let message = message.map(|id| id.to_string());
            let files = changed_files(&event.kind);
            let id = add.insert(params![thread, seq, at_ms, message, words, files])?;
            return Ok(Some((id, by)));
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
    Ok(None)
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
            note_words(tx, thread, &event)?;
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

const SAID: &str = "SELECT said.id, said.thread, said.seq, said.at_ms, said.by
     FROM said_index CROSS JOIN said ON said.id = said_index.rowid
     CROSS JOIN threads ON threads.id = said.thread
     WHERE said_index MATCH ?1 AND (?2 IS NULL OR threads.project = ?2)
         AND (?3 IS NULL OR said.thread IN (
             SELECT thread FROM said INDEXED BY said_by_file
             WHERE files IS NOT NULL AND instr(lower(files), lower(?3))
         ))
     ORDER BY said_index.rowid DESC";

const CHANGED: &str = "SELECT said.id, said.thread, said.seq, said.at_ms, said.by
     FROM said INDEXED BY said_by_file CROSS JOIN threads ON threads.id = said.thread
     WHERE ?1 IS NULL AND (?2 IS NULL OR threads.project = ?2)
         AND files IS NOT NULL AND instr(lower(files), lower(?3))
     ORDER BY said.id DESC";

struct Match {
    id: i64,
    seq: u64,
    at_ms: u64,
    by: By,
}

struct Matches {
    thread: ThreadId,
    said: Vec<Match>,
    done: Vec<Match>,
}

#[derive(Default)]
struct Found {
    threads: Vec<Matches>,
    places: HashMap<ThreadId, usize>,
    with_words: usize,
    looked_at: usize,
}

impl Found {
    fn take(&mut self, thread: ThreadId, its: Match) {
        self.looked_at += 1;
        let place = *self.places.entry(thread).or_insert(self.threads.len());
        if place == self.threads.len() {
            self.threads.push(Matches {
                thread,
                said: vec![],
                done: vec![],
            });
        }
        let matches = &mut self.threads[place];
        let was_said = its.by.was_said();
        self.with_words += usize::from(was_said && matches.said.is_empty());
        let kept = match was_said {
            true => &mut matches.said,
            false => &mut matches.done,
        };
        if kept.len() < MOST_LINES {
            kept.push(its);
        }
    }

    fn is_enough(&self) -> bool {
        let has_looked = self.looked_at >= LOOKS_FOR_WORDS_THROUGH;
        self.with_words >= MOST_THREADS || has_looked && self.threads.len() >= MOST_THREADS
    }

    fn best(mut self) -> Vec<Matches> {
        self.threads.sort_by_key(|its| its.said.is_empty());
        self.threads.truncate(MOST_THREADS);
        self.threads
    }
}

impl Store {
    pub fn search(&self, search: &SearchThreads) -> Result<Vec<Hit>> {
        let wanted = query(&search.words);
        let file = search.file.as_deref().map(str::trim);
        let file = file.filter(|file| !file.is_empty());
        let project = search.project.map(|project| project.to_string());
        let mut all = self.db.prepare_cached(match (&wanted, file) {
            (Some(_), _) => SAID,
            (None, Some(_)) => CHANGED,
            (None, None) => return Ok(vec![]),
        })?;
        let mut rows = all.query(params![wanted, project, file])?;
        let mut found = Found::default();
        while !found.is_enough()
            && let Some(row) = rows.next()?
        {
            let Ok(thread) = row.get::<_, String>(1)?.parse() else {
                continue;
            };
            let its = Match {
                id: row.get(0)?,
                seq: row.get::<_, i64>(2)? as u64,
                at_ms: row.get::<_, i64>(3)? as u64,
                by: read(row.get(4)?),
            };
            found.take(thread, its);
        }
        let mut hits = vec![];
        for matches in found.best() {
            let mut lines: Vec<Words> = vec![];
            for its in matches.said.into_iter().chain(matches.done) {
                if lines.len() == MOST_LINES {
                    break;
                }
                let (line, found) = match (&wanted, file) {
                    (None, Some(file)) => self.path_with(its.id, file)?,
                    _ => self.line_with(its.id, wanted.as_deref(), its.by)?,
                };
                if lines.iter().all(|other| other.line != line) {
                    lines.push(Words {
                        seq: its.seq,
                        at_ms: its.at_ms,
                        line,
                        found,
                        by: its.by,
                    });
                }
            }
            let mut lines = lines.into_iter();
            hits.extend(lines.next().map(|best| Hit {
                thread: matches.thread,
                best,
                more: lines.collect(),
            }));
        }
        Ok(hits)
    }

    fn line_with(
        &self,
        id: i64,
        wanted: Option<&str>,
        by: By,
    ) -> Result<(String, Vec<Range<usize>>)> {
        let mut query = self.db.prepare_cached(
            "SELECT highlight(said_index, 0, ?3, ?4) FROM said_index
             WHERE said_index MATCH ?1 AND rowid = ?2",
        )?;
        let its = params![wanted, id, START.to_string(), END.to_string()];
        let marked: Option<String> = query.query_row(its, |row| row.get(0)).optional()?;
        Ok(best_line(&marked.unwrap_or_default(), by))
    }

    fn path_with(&self, id: i64, file: &str) -> Result<(String, Vec<Range<usize>>)> {
        let mut query = self
            .db
            .prepare_cached("SELECT files FROM said WHERE id = ?1")?;
        let files: String = query.query_row([id], |row| row.get(0))?;
        let file = file.to_ascii_lowercase();
        let marked = files.lines().find_map(|path| {
            let at = path.to_ascii_lowercase().find(&file)?;
            let (before, rest) = path.split_at(at);
            let (found, after) = rest.split_at(file.len());
            Some(format!("{before}{START}{found}{END}{after}"))
        });
        Ok(found_in(&around_the_word(&marked.unwrap_or_default())))
    }
}

fn best_line(marked: &str, by: By) -> (String, Vec<Range<usize>>) {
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
    let best = gist::unmarked(best.trim());
    let plain = by.was_said().then(|| gist::plain(best));
    let plain = plain.filter(|plain| plain.contains(START));
    found_in(&around_the_word(plain.as_deref().unwrap_or(best)))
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
