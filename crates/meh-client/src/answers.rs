use crate::{link::Link, queue::isnt_decided};
use meh_link::{
    api::{
        Index,
        threads::{AnswerQuestion, ListEvents},
    },
    client::ClientError,
    keys::replace_private,
};
use meh_proto::{
    event::EventKind,
    id::{DeviceId, QuestionId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

const LOOKS_BEFORE_IT_GIVES_BACK_MS: u64 = 15 * 1000;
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
    pub is_back: bool,
    gateway: DeviceId,
    after: u64,
    at_ms: u64,
    #[serde(skip)]
    number: u64,
    #[serde(skip)]
    unsure_since_ms: Option<u64>,
    #[serde(skip)]
    tries: usize,
    #[serde(skip)]
    next_ms: u64,
    #[serde(skip)]
    now: Now,
}

impl Answer {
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
    Unsure {
        why: Why,
        is_looking: bool,
        is_over: bool,
        is_last: bool,
    },
    Arrived,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Closed,
    Failed { why: String, is_certain: bool },
    AnsweredAlready,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Arrived(Answer),
    Back(Answer, Why),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Its,
    Another,
    Nothing,
}

pub struct Look {
    pub number: u64,
    thread: ThreadId,
    question: QuestionId,
    text: String,
    own: DeviceId,
    after: u64,
}

impl Look {
    pub async fn run(self, link: Link) -> Result<Found, ClientError> {
        let mut after = self.after;
        loop {
            let events = link
                .ask(ListEvents {
                    thread: self.thread,
                    after,
                    limit: None,
                    whole: false,
                })
                .await?
                .items;
            let Some(last) = events.last() else {
                return Ok(Found::Nothing);
            };
            after = last.last_seq();
            let found = events.iter().find_map(|event| self.read(&event.kind));
            if let Some(found) = found {
                return Ok(found);
            }
        }
    }

    fn read(&self, event: &EventKind) -> Option<Found> {
        let EventKind::Answered {
            id, answer, device, ..
        } = event
        else {
            return None;
        };
        (*id == self.question).then(|| {
            let is_its = *device == self.own && answer.trim() == self.text.trim();
            if is_its { Found::Its } else { Found::Another }
        })
    }
}

pub struct Writing {
    pub gateway: DeviceId,
    pub thread: ThreadId,
    pub question: QuestionId,
    pub after: u64,
    pub text: String,
    pub typed: Option<String>,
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
        for answer in &mut answers.all {
            answers.numbers += 1;
            answer.number = answers.numbers;
            answer.now = unsure(Why::Closed);
        }
        answers
    }

    pub fn add(&mut self, writing: Writing, now_ms: u64) {
        let Writing {
            gateway,
            thread,
            question,
            after,
            text,
            typed,
        } = writing;
        self.numbers += 1;
        self.all.retain(|answer| answer.question != question);
        self.all.push(Answer {
            thread,
            question,
            text,
            typed,
            is_back: false,
            gateway,
            after,
            at_ms: now_ms,
            number: self.numbers,
            unsure_since_ms: None,
            tries: 0,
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
        all.find(|answer| answer.thread == thread && !answer.is_back)
    }

    pub fn is_going(&self, question: QuestionId) -> bool {
        let mut all = self.all.iter();
        all.any(|answer| answer.question == question && !answer.is_back)
    }

    pub fn is_waiting(&self) -> bool {
        let mut all = self.all.iter();
        all.any(|answer| matches!(answer.now, Now::Waits | Now::Unsure { .. }))
    }

    pub fn went(
        &mut self,
        number: u64,
        answer: Result<(), ClientError>,
        why: impl FnOnce(&ClientError) -> String,
        now_ms: u64,
    ) -> Option<Notice> {
        let at = self.at(number)?;
        let Err(error) = answer else {
            return Some(self.arrived(at));
        };
        if isnt_decided(&error) {
            self.all[at].now = Now::Waits;
            self.all[at].rests(now_ms);
            return None;
        }
        let wasnt_sent = never_got_there(&error);
        let was_refused = matches!(&error, ClientError::Refused { code, .. } if code.is_certain());
        let why = Why::Failed {
            why: why(&error),
            is_certain: wasnt_sent || was_refused,
        };
        if wasnt_sent {
            return Some(self.goes_back(at, why));
        }
        self.all[at].now = unsure(why);
        self.all[at].next_ms = now_ms;
        self.all[at].unsure_since_ms.get_or_insert(now_ms);
        None
    }

    pub fn looks(&mut self, gateway: DeviceId, own: DeviceId, now_ms: u64) -> Vec<Look> {
        let its = self.all.iter_mut();
        its.filter(|answer| answer.gateway == gateway)
            .filter_map(|answer| {
                let Now::Unsure {
                    is_looking,
                    is_over,
                    is_last,
                    ..
                } = &mut answer.now
                else {
                    return None;
                };
                if *is_looking || answer.next_ms > now_ms {
                    return None;
                }
                (*is_looking, *is_last) = (true, *is_over);
                Some(Look {
                    number: answer.number,
                    thread: answer.thread,
                    question: answer.question,
                    text: answer.text.clone(),
                    own,
                    after: answer.after,
                })
            })
            .collect()
    }

    pub fn looked(
        &mut self,
        number: u64,
        found: Result<Found, ClientError>,
        now_ms: u64,
    ) -> Option<Notice> {
        let at = self.at(number)?;
        let answer = &mut self.all[at];
        let Now::Unsure {
            why,
            is_looking,
            is_over,
            is_last,
        } = &mut answer.now
        else {
            return None;
        };
        let was_refused = matches!(
            why,
            Why::Failed {
                is_certain: true,
                ..
            }
        );
        let why = match found {
            Ok(Found::Its) => return Some(self.arrived(at)),
            Ok(Found::Another) => Why::AnsweredAlready,
            Ok(Found::Nothing) if was_refused => why.clone(),
            Ok(Found::Nothing) if *is_last => match why.clone() {
                Why::Failed { why, .. } => Why::Failed {
                    why,
                    is_certain: true,
                },
                why => why,
            },
            unknown => {
                *is_looking = false;
                let began_before = *is_over && !*is_last;
                let goes_again = unknown.is_ok() && !*is_over && !answer.is_back;
                match began_before {
                    true => answer.next_ms = now_ms,
                    false => answer.rests(now_ms),
                }
                if goes_again {
                    answer.now = Now::Waits;
                }
                return None;
            }
        };
        if self.all[at].is_back {
            self.all.remove(at);
            self.keep();
            return None;
        }
        Some(self.goes_back(at, why))
    }

    pub fn gives_back(&mut self, now_ms: u64) -> Vec<Notice> {
        let has_waited = |answer: &Answer| {
            let since_ms = answer.unsure_since_ms.unwrap_or(now_ms);
            now_ms.saturating_sub(since_ms) >= LOOKS_BEFORE_IT_GIVES_BACK_MS
        };
        let waited = (0..self.all.len()).filter(|at| has_waited(&self.all[*at]));
        let waited: Vec<_> = waited.collect();
        let back = waited.into_iter().filter_map(|at| self.comes_back(at));
        back.collect()
    }

    fn comes_back(&mut self, at: usize) -> Option<Notice> {
        let answer = &mut self.all[at];
        let Now::Unsure { why, .. } = &answer.now else {
            return None;
        };
        if answer.is_back {
            return None;
        }
        let why = why.clone();
        answer.is_back = true;
        let notice = Notice::Back(answer.clone(), why);
        self.keep();
        Some(notice)
    }

    pub fn is_back(&mut self, now_ms: u64) {
        for answer in &mut self.all {
            (answer.tries, answer.next_ms) = (0, 0);
            let is_unsure = matches!(answer.now, Now::Unsure { .. });
            answer.unsure_since_ms = is_unsure.then_some(now_ms);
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
            let listed = index.threads.get(&answer.thread);
            let asks = listed.and_then(|listed| listed.summary.question);
            if let Now::Unsure { is_over, .. } = &mut answer.now
                && !*is_over
                && listed.is_some()
                && asks != Some(answer.question)
            {
                (*is_over, answer.next_ms) = (true, 0);
            }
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
        (self.all[at].now, self.all[at].is_back) = (Now::Arrived, false);
        self.keep();
        Notice::Arrived(answer)
    }

    fn goes_back(&mut self, at: usize, why: Why) -> Notice {
        let mut answer = self.all.remove(at);
        answer.is_back = true;
        self.keep();
        Notice::Back(answer, why)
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
        let has_words = |answer: &&Answer| answer.typed.is_some() || !answer.is_back;
        let its = its.filter(|answer| answer.now != Now::Arrived);
        let its: Vec<_> = its.filter(has_words).collect();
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

fn unsure(why: Why) -> Now {
    Now::Unsure {
        why,
        is_looking: false,
        is_over: false,
        is_last: false,
    }
}

fn never_got_there(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::WrongGateway { .. }
            | ClientError::TooOld
            | ClientError::Pairing(_)
            | ClientError::Tls(_)
    )
}
