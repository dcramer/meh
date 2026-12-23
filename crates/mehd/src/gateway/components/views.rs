use crate::gateway::View;
use meh_proto::folder::Watched;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};
use tokio::sync::Semaphore;

const AT_ONCE: usize = 4;
const MOST_KNOWN: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestsOn {
    pub given: String,
    pub watched: Vec<Watched>,
}

pub struct State {
    turns: Arc<Semaphore>,
    known: HashMap<String, Arc<RestsOn>>,
    oldest: VecDeque<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            known: HashMap::new(),
            oldest: VecDeque::new(),
        }
    }
}

impl State {
    fn knows(&mut self, as_of: &str, its: RestsOn) {
        if self.known.insert(as_of.to_owned(), its.into()).is_some() {
            return;
        }
        self.oldest.push_back(as_of.to_owned());
        if self.oldest.len() > MOST_KNOWN
            && let Some(oldest) = self.oldest.pop_front()
        {
            self.known.remove(&oldest);
        }
    }
}

pub fn turns(view: &View) -> Arc<Semaphore> {
    view.mine::<State>().turns.clone()
}

pub fn knows(view: &mut View, as_of: &str, its: RestsOn) {
    view.mine_mut::<State>().knows(as_of, its);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_forgets_the_oldest_and_never_keeps_more() {
        let mut state = State::default();
        for at in 0..MOST_KNOWN + 2 {
            state.knows(&at.to_string(), RestsOn::default());
            state.knows(&at.to_string(), RestsOn::default());
        }
        assert_eq!(
            (state.known.len(), state.oldest.len()),
            (MOST_KNOWN, MOST_KNOWN)
        );
        assert!(!state.known.contains_key("1") && state.known.contains_key("2"));
    }
}
