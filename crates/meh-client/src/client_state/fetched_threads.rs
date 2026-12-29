use crate::{outbox::is_starting, queue::is_an_older_gateways};
use meh_link::{
    api::{ErrorCode, Index, Listed, News, Threads, ancestors, family},
    client::ClientError,
};
use meh_proto::id::ThreadId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
enum Asked {
    Going { again: bool },
    Here,
    NotThere,
    Failed(ClientError),
}

#[derive(Debug)]
pub enum Brought<'a> {
    Here,
    Coming,
    NotThere,
    Failed(&'a ClientError),
}

#[derive(Default)]
pub struct Beside {
    open: BTreeSet<ThreadId>,
    needed: BTreeSet<ThreadId>,
    here: BTreeSet<ThreadId>,
    asked: BTreeMap<ThreadId, Asked>,
}

fn isnt_there(error: &ClientError) -> bool {
    let is_gone = matches!(
        error,
        ClientError::Refused {
            code: ErrorCode::NoThread,
            ..
        }
    );
    is_gone || is_an_older_gateways(error)
}

fn families(all: &Threads, of: &BTreeSet<ThreadId>) -> BTreeSet<ThreadId> {
    let mut found = BTreeSet::new();
    for thread in of.iter().filter(|id| all.contains_key(id)) {
        let parent = |id| {
            let parent = all.get(&id)?.summary.parent?;
            all.contains_key(&parent).then_some(parent)
        };
        let top = ancestors(*thread, parent).last().unwrap_or(*thread);
        if found.insert(top) {
            found.extend(family(all, top));
        }
    }
    found
}

fn is_known(index: &Index, thread: &ThreadId) -> bool {
    index.threads.contains_key(thread) || index.starting.contains_key(thread)
}

impl Beside {
    pub fn is_open(&mut self, open: BTreeSet<ThreadId>) -> bool {
        let is_new = self.open != open;
        self.open = open;
        is_new
    }

    pub fn needs(&mut self, index: &mut Index, waits: BTreeSet<ThreadId>) {
        self.needed = self.open.union(&waits).copied().collect();
        let needed = &self.needed;
        self.asked
            .retain(|id, is| needed.contains(id) || matches!(is, Asked::Going { .. }));
        if self.here.is_empty() {
            return;
        }
        let stays = families(&index.threads, &self.needed);
        for thread in self.here.extract_if(.., |id| !stays.contains(id)) {
            index.threads.remove(&thread);
        }
    }

    pub fn asks(&mut self, index: &Index) -> Vec<ThreadId> {
        let (needed, here) = (&self.needed, &self.here);
        let is_listed = |id: &ThreadId| is_known(index, id) && !here.contains(id);
        let wanted = needed.iter().filter(|id| !is_listed(id));
        let wanted: Vec<_> = wanted
            .filter(|id| !self.asked.contains_key(id))
            .copied()
            .collect();
        let going = wanted.iter().map(|id| (*id, Asked::Going { again: false }));
        self.asked.extend(going);
        wanted
    }

    pub fn not_known(&self, index: &Index) -> BTreeSet<ThreadId> {
        let unknown = self.needed.iter().filter(|id| {
            let is_gone = matches!(self.asked.get(id), Some(Asked::NotThere));
            !is_gone && !is_known(index, id)
        });
        unknown.copied().collect()
    }

    pub fn brought(&self, index: &Index, thread: ThreadId) -> Brought<'_> {
        match self.asked.get(&thread) {
            _ if is_known(index, &thread) => Brought::Here,
            Some(Asked::NotThere) => Brought::NotThere,
            Some(Asked::Failed(error)) => Brought::Failed(error),
            Some(Asked::Going { .. } | Asked::Here) | None => Brought::Coming,
        }
    }

    pub fn hears(&mut self, index: &mut Index, news: News) {
        match news {
            News::All { index: all } => {
                let is_listed = |id: &&ThreadId| all.threads.contains_key(id);
                let unlisted = self.needed.iter().filter(|id| !is_listed(id));
                let stays = families(&index.threads, &unlisted.copied().collect());
                let mut before = std::mem::take(&mut index.threads);
                index.apply(News::All { index: all });
                before.retain(|_, listed| !is_starting(listed));
                self.here.clear();
                for (thread, listed) in before {
                    if stays.contains(&thread) && !index.threads.contains_key(&thread) {
                        self.puts(index, thread, listed);
                    }
                }
                self.asks_again();
            }
            News::Thread { thread, .. } | News::ThreadGone { thread } => {
                self.here.remove(&thread);
                self.asked.remove(&thread);
                index.apply(news);
            }
            News::LeftTheList { threads } => {
                let stays = families(&index.threads, &self.needed);
                let (stay, go) = threads.into_iter().partition(|id| stays.contains(id));
                self.here.extend::<Vec<_>>(stay);
                index.apply(News::LeftTheList { threads: go });
                self.asks_again();
            }
            News::NotOnTheList { thread, listed } => {
                if self.here.contains(&thread) {
                    match listed {
                        Some(listed) => self.puts(index, thread, *listed),
                        None => self.takes_out(index, thread),
                    }
                }
                for asked in self.asked.values_mut() {
                    if let Asked::Going { again } = asked {
                        *again = true;
                    }
                }
            }
            news => index.apply(news),
        }
    }

    pub fn came(
        &mut self,
        index: &mut Index,
        thread: ThreadId,
        answer: Result<Threads, ClientError>,
    ) {
        let was = self.asked.remove(&thread);
        let is = match answer {
            Ok(threads) => {
                for id in families(&index.threads, &[thread].into()) {
                    if self.here.contains(&id) && !threads.contains_key(&id) {
                        self.takes_out(index, id);
                    }
                }
                for (id, listed) in threads {
                    if self.here.contains(&id) || !index.threads.contains_key(&id) {
                        self.puts(index, id, listed);
                    }
                }
                Asked::Here
            }
            Err(error) if isnt_there(&error) => {
                if self.here.contains(&thread) {
                    self.takes_out(index, thread);
                }
                Asked::NotThere
            }
            Err(error) => Asked::Failed(error),
        };
        if !matches!(was, Some(Asked::Going { again: true })) {
            self.asked.insert(thread, is);
        }
    }

    pub fn has_failed(&self, thread: ThreadId) -> bool {
        matches!(self.asked.get(&thread), Some(Asked::Failed(_)))
    }

    pub fn tries_again(&mut self, thread: ThreadId) {
        if self.has_failed(thread) {
            self.asked.remove(&thread);
        }
    }

    pub fn start_over(&mut self) {
        self.here.clear();
        self.asks_again();
    }

    fn asks_again(&mut self) {
        self.asked.retain(|_, is| match is {
            Asked::Going { again } => {
                *again = true;
                true
            }
            _ => false,
        });
    }

    fn puts(&mut self, index: &mut Index, thread: ThreadId, listed: Listed) {
        let listed = Box::new(listed);
        index.apply(News::Thread { thread, listed });
        self.here.insert(thread);
    }

    fn takes_out(&mut self, index: &mut Index, thread: ThreadId) {
        index.threads.remove(&thread);
        self.here.remove(&thread);
        self.asked.remove(&thread);
    }
}

#[cfg(test)]
mod tests;
