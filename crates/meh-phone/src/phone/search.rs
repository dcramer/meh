use super::{Actor, Done};
use crate::search_results;
use meh_client::{
    formatting::sentence,
    now_ms,
    search::{Looking, Typed},
};
use meh_link::{api::threads::ThreadsFound, client::ClientError, search::Results};
use meh_phone_api::{PhoneEvent, SearchResults};
use meh_proto::id::ThreadId;
use serde_json::json;
use tokio::task::AbortHandle;

#[derive(Default)]
pub(super) struct ThreadSearch {
    looking: Looking,
    trouble: Option<String>,
    generation: u64,
    requests: Vec<AbortHandle>,
}

pub(super) struct PendingJump {
    pub thread: ThreadId,
    pub seq: u64,
    pub words: Vec<String>,
}

impl ThreadSearch {
    fn cancel(&mut self) {
        self.generation += 1;
        self.trouble = None;
        self.requests.drain(..).for_each(|its| its.abort());
    }

    pub fn clear(&mut self) {
        self.cancel();
        self.looking = Looking::default();
    }

    #[cfg(test)]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub fn requests(&self) -> Vec<AbortHandle> {
        self.requests.clone()
    }

    pub fn is_active(&self) -> bool {
        !self.looking.words().is_empty()
    }
}

impl Drop for ThreadSearch {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Actor {
    pub(super) fn search(&mut self, typed: &str) {
        if typed.trim().is_empty() {
            return self.search.clear();
        }
        self.search.cancel();
        self.search.looking.start(typed);
        let read = Typed::read(&self.board.index, typed);
        let (titles, said) = (read.titles(), read.search());
        self.search.trouble = read.no_project;
        let link = self.board.link.clone();
        if said.is_none() || link.is_none() {
            self.search.looking.give_up();
        }
        self.tell_found();
        let Some(link) = link else { return };
        let generation = self.search.generation;
        if let Some(titles) = titles {
            let answer = link.ask(titles).while_its_wanted();
            let done = self.done.clone();
            let request = self.runtime.spawn(async move {
                let _ = done.send(Done::FoundTitles(generation, answer.await));
            });
            self.search.requests.push(request.abort_handle());
        }
        if let Some(said) = said {
            let (mut answers, done) = (link.search(said), self.done.clone());
            let request = self.runtime.spawn(async move {
                while let Some(results) = answers.news.recv().await {
                    if done.send(Done::FoundMessages(generation, results)).is_err() {
                        return;
                    }
                }
            });
            self.search.requests.push(request.abort_handle());
        }
    }

    pub(super) fn found_titles(
        &mut self,
        generation: u64,
        answer: Result<ThreadsFound, ClientError>,
    ) {
        if generation != self.search.generation {
            return;
        }
        match answer {
            Ok(found) => self.search.looking.found_titles(found),
            Err(error) => self.search.trouble = Some(sentence(&self.board.why(&error))),
        }
        self.tell_found();
    }

    pub(super) fn found_messages(&mut self, generation: u64, answer: Result<Results, ClientError>) {
        if generation != self.search.generation {
            return;
        }
        match answer {
            Ok(results) => {
                self.search.trouble = None;
                self.search.looking.take(results);
            }
            Err(error) => {
                self.search.trouble = Some(sentence(&self.board.why(&error)));
                self.search.looking.give_up();
            }
        }
        self.tell_found();
    }

    pub(super) fn tell_found(&self) {
        let ThreadSearch {
            looking, trouble, ..
        } = &self.search;
        let index = &self.board.index;
        let connected = self.has_synced && !self.is_disconnected();
        let can_operate = self.can_operate();
        let typed = looking.words();
        let groups =
            search_results::groups(index, typed, looking, now_ms(), connected, can_operate);
        let note = trouble.clone().or_else(|| looking.not_searched(index));
        let is_empty = groups.is_empty();
        let empty = (is_empty && note.is_none()).then(|| match looking.is_done() {
            true => "No matches.",
            false => "Searching…",
        });
        self.tell(json!(PhoneEvent::Found(SearchResults {
            typed: typed.to_owned(),
            groups,
            empty: empty.map(str::to_owned),
            note,
        })));
    }

    pub(super) fn jump_to(&mut self, jump: PendingJump) {
        if self.page.thread() == Some(jump.thread) {
            self.pending_jump = None;
            self.page.find(jump.thread, jump.seq, jump.words);
        } else {
            self.pending_jump = Some(jump);
        }
    }
}
