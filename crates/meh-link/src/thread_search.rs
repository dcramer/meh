use crate::{
    api::{Index, Listed, Threads, ancestors, threads::SearchTitles},
    shared::State,
};
use meh_proto::{id::ThreadId, thread::ThreadTarget};
use std::{cmp::Reverse, iter::once};

pub const MOST_TITLES: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SearchMatch {
    pub score: u32,
    pub recent: (bool, u64),
}

pub fn title_fits(state: &State, words: &str, listed: &Listed) -> Option<SearchMatch> {
    let summary = &listed.summary;
    let is_open = summary.archived.is_none();
    let is = if is_open { "" } else { "archived" };
    let (typed, title) = (words.to_lowercase(), summary.title.to_lowercase());
    let mut each = typed.split_whitespace();
    let names_it = |word| title.contains(word) || is.starts_with(word);
    if !typed.trim().is_empty() && !each.any(names_it) {
        return None;
    }
    let place = match listed.target {
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => state.target_name(listed.target),
        ThreadTarget::Space(_) => None,
    };
    let place = place.unwrap_or_default();
    Some(SearchMatch {
        score: score(words, &summary.title, &format!("{place} {is}"))?,
        recent: (is_open, summary.last_active_ms),
    })
}

pub fn titles(index: &Index, asked: &SearchTitles) -> Vec<ThreadId> {
    let all = index.threads.iter();
    let all = all.filter(|(_, its)| asked.target().is_none_or(|only| its.target == only));
    let fits = all.filter_map(|(id, its)| {
        let fits = title_fits(&index.state, &asked.words, its)?;
        Some((Reverse(fits), *id))
    });
    let mut found: Vec<_> = fits.collect();
    found.sort_unstable();
    let most = asked.limit.unwrap_or(MOST_TITLES).min(MOST_TITLES);
    found.into_iter().take(most).map(|(_, id)| id).collect()
}

pub fn with_those_above(all: &Threads, of: impl IntoIterator<Item = ThreadId>) -> Threads {
    let mut found = Threads::new();
    let parent = |id| all.get(&id)?.summary.parent;
    for thread in of {
        for id in once(thread).chain(ancestors(thread, parent)) {
            let Some(listed) = all.get(&id) else { break };
            if found.insert(id, listed.clone()).is_some() {
                break;
            }
        }
    }
    found
}

pub fn score(typed: &str, name: &str, also: &str) -> Option<u32> {
    let typed = typed.trim().to_lowercase();
    let (name, also) = (name.to_lowercase(), also.to_lowercase());
    let starts = |text: &str, word: &str| {
        text.match_indices(word).any(|(at, _)| {
            text[..at]
                .chars()
                .next_back()
                .is_none_or(|before| !before.is_alphanumeric())
        })
    };
    let mut score = if !typed.is_empty() && name.starts_with(&typed) {
        10
    } else {
        0
    };
    for word in typed.split_whitespace() {
        score += match () {
            () if starts(&name, word) => 4,
            () if name.contains(word) => 2,
            () if starts(&also, word) => 1,
            () => return None,
        };
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_starts_with_it_is_the_best_find() {
        let found = |name, also| score(" Web ", name, also);
        assert!(found("web-shop", "") > found("the web", ""));
        assert!(found("the web", "") > found("cobweb", ""));
        assert!(found("cobweb", "") > found("api", "web team"));
        assert_eq!(found("api", "cobweb"), None);
    }

    #[test]
    fn every_word_has_to_be_somewhere() {
        assert!(score("claude work", "Claude", "me@work.example").is_some());
        assert_eq!(score("claude home", "Claude", "me@work.example"), None);
        assert_eq!(score("", "Claude", ""), Some(0));
    }
}
