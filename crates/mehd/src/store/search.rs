pub mod begin;

use super::{Failure, Reads, Result};
use crate::log_error;
use meh_link::{
    api::threads::SearchThreads,
    search::{By, Hit, Words},
};
use meh_proto::{
    content::{Block, texts},
    event::{Event, EventKind, Step, StepKind, StepStatus},
    excerpt,
    id::{MessageId, ThreadId},
    thread::ThreadTarget,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{cell::OnceCell, collections::HashMap, ops::Range};

const MOST_THREADS: usize = 20;
const MOST_LINES: usize = 3;
const LOOKS_FOR_WORDS_THROUGH: usize = 20_000;
const BEFORE_THE_WORD: usize = 40;
const LONGEST_LINE: usize = 200;
const START: char = '\u{1}';
const END: char = '\u{2}';

const TOKENS: &str = "tokenize = 'unicode61 remove_diacritics 2'";

enum Change {
    Says(By, Option<MessageId>, String),
    Edits(MessageId, String),
    TakesBack(MessageId),
}

fn change(kind: &EventKind) -> Option<Change> {
    let says = |by, words| Some(Change::Says(by, None, words));
    match kind {
        EventKind::UserMessage {
            id,
            content,
            from,
            artifact,
            ..
        } => {
            let by = if from.is_some() || artifact.is_some() {
                By::Thread
            } else {
                By::You
            };
            Some(Change::Says(by, Some(*id), text(content)))
        }
        EventKind::MessageEdited { id, content } => Some(Change::Edits(*id, text(content))),
        EventKind::MessageRemoved { id } => Some(Change::TakesBack(*id)),
        EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. } => {
            says(By::Agent, text(content))
        }
        EventKind::Asked { question, .. } => says(By::Agent, question.clone()),
        EventKind::SecretAsked(its) => says(By::Agent, format!("{}\n{}", its.name, its.why)),
        EventKind::Answered { answer, from, .. } => {
            let by = if from.is_some() { By::Thread } else { By::You };
            says(by, answer.clone())
        }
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
    texts(content).collect::<Vec<_>>().join("\n")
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

fn words(event: Event) -> Option<String> {
    match change(&event.brief().kind)? {
        Change::Says(_, _, words) | Change::Edits(_, words) => Some(words),
        Change::TakesBack(_) => None,
    }
}

pub fn note(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    match change(&event.clone().brief().kind) {
        Some(Change::Says(by, message, words)) => put(db, thread, event, (by, message), &words),
        Some(Change::Edits(message, words)) => {
            let mut edits = db.prepare_cached(
                "UPDATE said SET seq = ?3 WHERE thread = ?1 AND message = ?2 RETURNING id",
            )?;
            let its = params![thread.to_string(), message.to_string(), event.seq as i64];
            let ids = edits.query_map(its, |row| row.get(0))?;
            let ids = ids.collect::<rusqlite::Result<Vec<i64>>>()?;
            for id in &ids {
                index(db, *id, &words)?;
            }
            match ids.is_empty() {
                true => put(db, thread, event, (By::You, Some(message)), &words),
                false => Ok(()),
            }
        }
        Some(Change::TakesBack(message)) => {
            db.execute(
                "DELETE FROM said WHERE thread = ?1 AND message = ?2",
                [thread.to_string(), message.to_string()],
            )?;
            Ok(())
        }
        None => Ok(()),
    }
}

fn put(
    db: &Connection,
    thread: ThreadId,
    event: &Event,
    (by, message): (By, Option<MessageId>),
    words: &str,
) -> Result<()> {
    if words.trim().is_empty() {
        return Ok(());
    }
    let mut add = db.prepare_cached(
        "INSERT INTO said (thread, seq, at_ms, message, files, by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let id = add.insert(params![
        thread.to_string(),
        event.seq as i64,
        event.at_ms as i64,
        message.map(|id| id.to_string()),
        changed_files(&event.kind),
        written(by)?
    ])?;
    index(db, id, words)
}

fn index(db: &Connection, id: i64, words: &str) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO said_index (rowid, words) VALUES (?1, ?2)")?
        .execute(params![id, words])?;
    Ok(())
}

pub fn index_whats_there(tx: &Transaction) -> std::result::Result<(), Failure> {
    let mut all = tx.prepare(
        "SELECT said.id, events.body FROM said
         LEFT JOIN events ON events.thread = said.thread AND events.seq = said.seq
         ORDER BY said.id",
    )?;
    let mut all = all.query([])?;
    let mut unreadable = 0;
    while let Some(row) = all.next()? {
        let body: Option<String> = row.get(1)?;
        let event = body.and_then(|body| serde_json::from_str(&body).ok());
        match event.and_then(words) {
            Some(words) => index(tx, row.get(0)?, &words)?,
            None => unreadable += 1,
        }
    }
    if unreadable > 0 {
        tracing::warn!(unreadable, "left what can't be read out of the search");
    }
    note_what_only_an_edit_said(tx)?;
    Ok(())
}

fn note_what_only_an_edit_said(tx: &Transaction) -> Result<()> {
    let mut query = tx.prepare(
        "SELECT thread, body FROM (
             SELECT thread, body, row_number() OVER (
                 PARTITION BY thread, body ->> '$.id' ORDER BY seq DESC
             ) AS age
             FROM events WHERE iif(
                 json_valid(body), body ->> '$.kind' IN ('message_edited', 'message_removed'), 0
             )
         ) AS last
         WHERE age = 1 AND body ->> '$.kind' = 'message_edited' AND NOT EXISTS (
             SELECT 1 FROM said
             WHERE said.thread = last.thread AND said.message = last.body ->> '$.id'
         ) ORDER BY body ->> '$.at_ms'",
    )?;
    let rows = query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for (thread, body) in rows.collect::<rusqlite::Result<Vec<_>>>()? {
        if let (Ok(thread), Ok(event)) = (thread.parse(), serde_json::from_str(&body)) {
            note(tx, thread, &event)?;
        }
    }
    Ok(())
}

fn query(words: &str) -> Option<String> {
    let words = words
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|word| word.contains(char::is_alphanumeric));
    let words = words.map(|word| format!("\"{}\"*", word.replace('"', "\"\"")));
    let words: Vec<_> = words.collect();
    (!words.is_empty()).then(|| words.join(" "))
}

const SAID: &str = "SELECT said.id, said.thread, said.seq, said.at_ms, said.by,
         threads.project, threads.chat, threads.space
     FROM said_index CROSS JOIN said ON said.id = said_index.rowid
     CROSS JOIN threads ON threads.id = said.thread
     WHERE said_index MATCH ?1 AND (?2 IS NULL OR threads.project = ?2)
         AND (?4 IS NULL OR threads.chat = ?4)
         AND (?5 IS NULL OR threads.space = ?5)
         AND (?6 IS NULL
             OR (?6 = 'project' AND threads.project IS NOT NULL)
             OR (?6 = 'chat' AND threads.chat IS NOT NULL)
             OR (?6 = 'space' AND threads.space IS NOT NULL))
         AND (?7 = 1 OR threads.space IS NULL)
         AND (?3 IS NULL OR said.thread IN (
             SELECT thread FROM said INDEXED BY said_by_file
             WHERE files IS NOT NULL AND instr(lower(files), lower(?3))
         ))
     ORDER BY said_index.rowid DESC";

const CHANGED: &str = "SELECT said.id, said.thread, said.seq, said.at_ms, said.by,
         threads.project, threads.chat, threads.space
     FROM said INDEXED BY said_by_file CROSS JOIN threads ON threads.id = said.thread
     WHERE ?1 IS NULL AND (?2 IS NULL OR threads.project = ?2)
         AND (?4 IS NULL OR threads.chat = ?4)
         AND (?5 IS NULL OR threads.space = ?5)
         AND (?6 IS NULL
             OR (?6 = 'project' AND threads.project IS NOT NULL)
             OR (?6 = 'chat' AND threads.chat IS NOT NULL)
             OR (?6 = 'space' AND threads.space IS NOT NULL))
         AND (?7 = 1 OR threads.space IS NULL)
         AND files IS NOT NULL AND instr(lower(files), lower(?3))
     ORDER BY said.id DESC";

type Line = (String, Vec<Range<usize>>);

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

#[derive(Default)]
pub struct Marks(OnceCell<Connection>);

impl Marks {
    fn db(&self) -> Result<&Connection> {
        if let Some(db) = self.0.get() {
            return Ok(db);
        }
        let db = Connection::open_in_memory()?;
        db.execute_batch(&format!(
            "CREATE VIRTUAL TABLE marked USING fts5 (words, {TOKENS})"
        ))?;
        Ok(self.0.get_or_init(|| db))
    }

    fn mark(&self, words: &str, wanted: &str) -> Result<Option<String>> {
        let only_for_now = self.db()?.unchecked_transaction()?;
        only_for_now
            .prepare_cached("INSERT INTO marked (words) VALUES (?1)")?
            .execute([words])?;
        let mut query = only_for_now.prepare_cached(
            "SELECT highlight(marked, 0, ?2, ?3) FROM marked WHERE marked MATCH ?1",
        )?;
        let its = params![wanted, START.to_string(), END.to_string()];
        Ok(query.query_row(its, |row| row.get(0)).optional()?)
    }
}

fn row_target(row: &rusqlite::Row<'_>) -> Result<Option<ThreadTarget>> {
    let project: Option<String> = row.get(5)?;
    let chat: Option<String> = row.get(6)?;
    let space: Option<String> = row.get(7)?;
    Ok(match (project, chat, space) {
        (Some(id), None, None) => id.parse().ok().map(ThreadTarget::Project),
        (None, Some(id), None) => id.parse().ok().map(ThreadTarget::Chat),
        (None, None, Some(id)) => id.parse().ok().map(ThreadTarget::Space),
        _ => None,
    })
}

impl Reads<'_> {
    pub fn search(&self, search: &SearchThreads) -> Result<Vec<Hit>> {
        self.search_in(search, None)
    }

    pub fn search_in(
        &self,
        search: &SearchThreads,
        targets: Option<&[ThreadTarget]>,
    ) -> Result<Vec<Hit>> {
        let wanted = query(&search.words);
        let file = search.file.as_deref().map(str::trim);
        let file = file.filter(|file| !file.is_empty());
        let project = search.project.map(|project| project.to_string());
        let chat = search.chat.map(|chat| chat.to_string());
        let space = search.space.map(|space| space.to_string());
        let kind = search.kind.map(|kind| kind.as_str());
        let knows_spaces = i64::from(search.knows_spaces);
        let all = match (&wanted, file) {
            (Some(_), _) => SAID,
            (None, Some(_)) => CHANGED,
            (None, None) => return Ok(vec![]),
        };
        let _at_one_moment = self.db.unchecked_transaction()?;
        let mut all = self.db.prepare_cached(all)?;
        let mut rows = all.query(params![
            wanted,
            project,
            file,
            chat,
            space,
            kind,
            knows_spaces
        ])?;
        let mut found = Found::default();
        while !found.is_enough()
            && let Some(row) = rows.next()?
        {
            if let Some(allowed) = targets
                && !row_target(row)?.is_some_and(|target| allowed.contains(&target))
            {
                continue;
            }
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
                let shown = match (&wanted, file) {
                    (Some(wanted), _) => self.line_with(matches.thread, &its, wanted)?,
                    (None, file) => Some(self.path_with(its.id, file.unwrap_or_default())?),
                };
                let Some((line, found)) = shown else {
                    continue;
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

    fn line_with(&self, thread: ThreadId, its: &Match, wanted: &str) -> Result<Option<Line>> {
        let mut query = self
            .db
            .prepare_cached("SELECT body FROM events WHERE thread = ?1 AND seq = ?2")?;
        let at = params![thread.to_string(), its.seq as i64];
        let body: Option<String> = query.query_row(at, |row| row.get(0)).optional()?;
        let event = body.map(|body| serde_json::from_str(&body)).transpose();
        let event = log_error("couldn't read what was found", event).flatten();
        let Some(words) = event.and_then(words) else {
            return Ok(None);
        };
        let marked = self.marks.mark(&words, wanted)?;
        Ok(Some(best_line(&marked.unwrap_or(words), its.by)))
    }

    fn path_with(&self, id: i64, file: &str) -> Result<Line> {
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

fn best_line(marked: &str, by: By) -> Line {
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
    let best = excerpt::unmarked(best.trim());
    let plain = by.was_said().then(|| excerpt::plain(best));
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

fn found_in(marked: &str) -> Line {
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
