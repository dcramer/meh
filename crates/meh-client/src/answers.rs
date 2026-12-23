use crate::{
    drafts::{Back, Origin},
    queue::isnt_decided,
};
use meh_link::{
    api::{Index, threads::AnswerQuestion},
    client::ClientError,
    keys::replace_private,
};
use meh_proto::id::{DeviceId, QuestionId, ThreadId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

const ELSEWHERE_FOR_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const TRIES_AFTER_MS: [u64; 5] = [1_000, 2_000, 5_000, 15_000, 60_000];

pub fn file(home: &Path) -> PathBuf {
    home.join("answers.json")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub thread: ThreadId,
    pub question: QuestionId,
    pub text: String,
    pub typed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default, rename = "is_back", skip_serializing)]
    went_back: bool,
    gateway: DeviceId,
    at_ms: u64,
    #[serde(skip)]
    number: u64,
    #[serde(skip)]
    tries: usize,
    #[serde(skip)]
    is_told: bool,
    #[serde(skip)]
    next_ms: u64,
    #[serde(skip)]
    now: Now,
}

impl Answer {
    pub fn back(&self) -> Back {
        let (question, at_ms) = (self.question, self.at_ms);
        Back::Answer { question, at_ms }
    }

    fn rests(&mut self, now_ms: u64) {
        let last = TRIES_AFTER_MS.len() - 1;
        self.next_ms = now_ms + TRIES_AFTER_MS[self.tries.min(last)];
        self.tries += 1;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Now {
    #[default]
    Waits,
    Going,
    Arrived,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Arrived(Answer),
    Back(Answer, String),
    CantGoBack(String),
}

pub struct Writing {
    pub gateway: DeviceId,
    pub thread: ThreadId,
    pub question: QuestionId,
    pub text: String,
    pub typed: Option<String>,
    pub origin: Option<Origin>,
}

pub struct Answers {
    file: Option<PathBuf>,
    all: Vec<Answer>,
    numbers: u64,
    is_kept: bool,
}

impl Answers {
    pub fn memory() -> Self {
        Self {
            file: None,
            all: vec![],
            numbers: 0,
            is_kept: true,
        }
    }

    pub fn open(file: PathBuf) -> Self {
        let kept = fs::read(&file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice::<Vec<Answer>>(&bytes).ok());
        let mut answers = Self {
            file: Some(file),
            all: kept.unwrap_or_default(),
            numbers: 0,
            is_kept: true,
        };
        answers.all.retain(|answer| !answer.went_back);
        for answer in &mut answers.all {
            answers.numbers += 1;
            answer.number = answers.numbers;
        }
        answers
    }

    pub fn add(&mut self, writing: Writing, now_ms: u64) {
        let Writing {
            gateway,
            thread,
            question,
            text,
            typed,
            origin,
        } = writing;
        self.numbers += 1;
        self.all.retain(|answer| answer.question != question);
        self.all.push(Answer {
            thread,
            question,
            text,
            typed,
            origin,
            went_back: false,
            gateway,
            at_ms: now_ms,
            number: self.numbers,
            tries: 0,
            is_told: false,
            next_ms: 0,
            now: Now::Waits,
        });
        self.keep();
    }

    pub fn next(&mut self, gateway: DeviceId, now_ms: u64) -> Vec<(u64, AnswerQuestion)> {
        let is_next = |answer: &&mut Answer| {
            answer.gateway == gateway && answer.now == Now::Waits && answer.next_ms <= now_ms
        };
        let its = self.all.iter_mut().filter(is_next);
        its.map(|answer| {
            answer.now = Now::Going;
            let asked = AnswerQuestion {
                thread: answer.thread,
                question: answer.question,
                answer: answer.text.clone(),
            };
            (answer.number, asked)
        })
        .collect()
    }

    pub fn is_to_send(&self, thread: ThreadId) -> bool {
        self.on_its_way(thread)
            .is_some_and(|answer| answer.now != Now::Arrived)
    }

    pub fn on_its_way(&self, thread: ThreadId) -> Option<&Answer> {
        let mut all = self.all.iter().rev();
        all.find(|answer| answer.thread == thread)
    }

    pub fn is_going(&self, question: QuestionId) -> bool {
        let mut all = self.all.iter();
        all.any(|answer| answer.question == question)
    }

    pub fn is_waiting(&self) -> bool {
        let mut all = self.all.iter();
        all.any(|answer| answer.now == Now::Waits)
    }

    pub fn went(
        &mut self,
        number: u64,
        answer: Result<(), ClientError>,
        why: impl FnOnce(&ClientError) -> String,
        puts_back: impl FnOnce(&Answer) -> Result<(), String>,
        now_ms: u64,
    ) -> Option<Notice> {
        let at = self.at(number)?;
        let Err(error) = answer else {
            return Some(self.arrived(at));
        };
        if isnt_decided(&error) || matches!(error, ClientError::Lost) {
            self.all[at].now = Now::Waits;
            self.all[at].rests(now_ms);
            return None;
        }
        if let Err(unsaved) = puts_back(&self.all[at]) {
            let answer = &mut self.all[at];
            let was_told = std::mem::replace(&mut answer.is_told, true);
            answer.now = Now::Waits;
            answer.rests(now_ms);
            return (!was_told).then_some(Notice::CantGoBack(unsaved));
        }
        let answer = self.all.remove(at);
        self.keep();
        Some(Notice::Back(answer, why(&error)))
    }

    pub fn went_back(&mut self, back: Back) {
        let before = self.all.len();
        self.all.retain(|answer| answer.back() != back);
        if self.all.len() != before {
            self.keep();
        }
    }

    pub fn is_back(&mut self) {
        for answer in &mut self.all {
            (answer.tries, answer.next_ms) = (0, 0);
        }
    }

    pub fn threads(&self) -> impl Iterator<Item = ThreadId> {
        self.all.iter().map(|answer| answer.thread)
    }

    pub fn tidy(
        &mut self,
        index: &Index,
        not_known: &BTreeSet<ThreadId>,
        gateway: DeviceId,
        now_ms: u64,
    ) {
        let before = self.all.len();
        self.all.retain(|answer| {
            let Some(listed) = index.threads.get(&answer.thread) else {
                let is_old = now_ms.saturating_sub(answer.at_ms) > ELSEWHERE_FOR_MS;
                return match answer.gateway == gateway {
                    true => not_known.contains(&answer.thread),
                    false => !is_old,
                };
            };
            answer.now != Now::Arrived || listed.summary.question == Some(answer.question)
        });
        let mut has_moved = false;
        for answer in &mut self.all {
            if answer.gateway != gateway && index.threads.contains_key(&answer.thread) {
                (answer.gateway, has_moved) = (gateway, true);
            }
        }
        if has_moved || self.all.len() != before {
            self.keep();
        }
    }

    pub fn forget_all(&mut self) {
        self.all.clear();
        self.keep();
    }

    pub fn was_refused_by(&mut self, gateway: DeviceId) {
        self.all.retain(|answer| answer.gateway != gateway);
        self.keep();
    }

    fn at(&self, number: u64) -> Option<usize> {
        let mut all = self.all.iter();
        all.position(|answer| answer.number == number)
    }

    fn arrived(&mut self, at: usize) -> Notice {
        let answer = self.all[at].clone();
        self.all[at].now = Now::Arrived;
        self.keep();
        Notice::Arrived(answer)
    }

    pub fn origins(&self) -> impl Iterator<Item = &Origin> {
        self.all.iter().filter_map(|answer| answer.origin.as_ref())
    }

    pub fn is_kept(&self) -> bool {
        self.is_kept
    }

    fn keep(&mut self) {
        let Some(file) = &self.file else {
            self.is_kept = true;
            return;
        };
        let its = self.all.iter();
        let its: Vec<_> = its.filter(|answer| answer.now != Now::Arrived).collect();
        let kept = if its.is_empty() {
            match fs::remove_file(file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            let bytes = serde_json::to_vec(&its).map_err(std::io::Error::other);
            bytes.and_then(|bytes| replace_private(file, &bytes))
        };
        self.is_kept = kept.is_ok();
        if let Err(error) = kept {
            tracing::warn!("exception.message" = %error, "couldn't keep an answer");
        }
    }
}
