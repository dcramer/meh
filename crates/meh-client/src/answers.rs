use crate::link::Link;
use meh_link::{
    api::{Index, threads::ListEvents},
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
    now: Now,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Now {
    #[default]
    Going,
    Unsure {
        why: Why,
        since_ms: u64,
        tries: usize,
        next_ms: u64,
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

    pub fn open(file: PathBuf, now_ms: u64) -> Self {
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
            answer.now = unsure(Why::Closed, now_ms);
        }
        answers
    }

    pub fn add(&mut self, writing: Writing, now_ms: u64) -> u64 {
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
            now: Now::Going,
        });
        self.keep();
        self.numbers
    }

    pub fn on_its_way(&self, thread: ThreadId) -> Option<&Answer> {
        let mut all = self.all.iter().rev();
        all.find(|answer| answer.thread == thread && !answer.is_back)
    }

    pub fn is_going(&self, question: QuestionId) -> bool {
        let mut all = self.all.iter();
        all.any(|answer| answer.question == question && !answer.is_back)
    }

    pub fn waits(&self, is_online: bool) -> bool {
        let unsure = |answer: &Answer| matches!(answer.now, Now::Unsure { .. });
        let mut all = self.all.iter().filter(|answer| unsure(answer));
        all.any(|answer| is_online || !answer.is_back)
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
        let wasnt_sent = never_got_there(&error);
        let was_refused = matches!(&error, ClientError::Refused { code, .. } if code.is_certain());
        let why = Why::Failed {
            why: why(&error),
            is_certain: wasnt_sent || was_refused,
        };
        if wasnt_sent {
            return Some(self.goes_back(at, why));
        }
        self.all[at].now = unsure(why, now_ms);
        None
    }

    pub fn looks(&mut self, gateway: DeviceId, own: DeviceId, now_ms: u64) -> Vec<Look> {
        let its = self.all.iter_mut();
        its.filter(|answer| answer.gateway == gateway)
            .filter_map(|answer| {
                let Now::Unsure {
                    next_ms,
                    is_looking,
                    is_over,
                    is_last,
                    ..
                } = &mut answer.now
                else {
                    return None;
                };
                if *is_looking || *next_ms > now_ms {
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
        let Now::Unsure {
            why,
            tries,
            next_ms,
            is_looking,
            is_over,
            is_last,
            ..
        } = &mut self.all[at].now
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
                *next_ms = if *is_over && !*is_last {
                    now_ms
                } else {
                    now_ms + TRIES_AFTER_MS[(*tries).min(TRIES_AFTER_MS.len() - 1)]
                };
                *tries += 1;
                let is_back = unknown.is_ok() && !*is_over;
                return is_back.then(|| self.comes_back(at)).flatten();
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
        let has_waited = |answer: &Answer| match answer.now {
            Now::Unsure { since_ms, .. } => {
                now_ms.saturating_sub(since_ms) >= LOOKS_BEFORE_IT_GIVES_BACK_MS
            }
            _ => false,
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

    pub fn is_back(&mut self) {
        for answer in &mut self.all {
            if let Now::Unsure { tries, next_ms, .. } = &mut answer.now {
                (*tries, *next_ms) = (0, 0);
            }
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
            if let Now::Unsure {
                is_over, next_ms, ..
            } = &mut answer.now
                && !*is_over
                && listed.is_some()
                && asks != Some(answer.question)
            {
                (*is_over, *next_ms) = (true, 0);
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
        let words: Vec<_> = its
            .filter(|answer| answer.typed.is_some() && answer.now != Now::Arrived)
            .collect();
        let kept = if words.is_empty() {
            match fs::remove_file(file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            let bytes = serde_json::to_vec(&words).map_err(std::io::Error::other);
            bytes.and_then(|bytes| replace_private(file, &bytes))
        };
        self.is_kept = kept.is_ok();
        if let Err(error) = kept {
            tracing::warn!("exception.message" = %error, "couldn't keep an answer");
        }
    }
}

fn unsure(why: Why, now_ms: u64) -> Now {
    Now::Unsure {
        why,
        since_ms: now_ms,
        tries: 0,
        next_ms: 0,
        is_looking: false,
        is_over: false,
        is_last: false,
    }
}

fn never_got_there(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::Unreachable { .. }
            | ClientError::WrongGateway { .. }
            | ClientError::TooOld
            | ClientError::Moved(_)
            | ClientError::Pairing(_)
            | ClientError::Tls(_)
    )
}
