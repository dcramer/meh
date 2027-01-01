mod preview;
mod results;

use crate::{Named, formatting, sidebar::Place};
use meh_link::{
    api::{
        Index, Listed, Threads,
        threads::{SearchThreads, SearchTitles, ThreadsFound},
    },
    search::{By, Hit, Results, Searched, Words},
};
use meh_proto::{id::ThreadId, thread::ThreadTarget};
pub use preview::{Near, Preview, preview};
use results::found_thread;
pub use results::{Found, Group, Is, groups, groups_of};
use std::{cmp::Reverse, collections::BTreeSet, ops::Range};

const FEWEST_LETTERS: usize = 2;
const MOST: usize = 30;
const MOST_THREADS: usize = 8;
const MOST_IN_A_PROJECT: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typed {
    pub words: String,
    pub target: Option<ThreadTarget>,
    pub file: Option<String>,
    pub no_project: Option<String>,
}

impl Typed {
    pub fn read(index: &Index, typed: &str) -> Self {
        let mut read = Self::default();
        let mut words = vec![];
        for word in typed.split_whitespace() {
            if let Some(name) = word.strip_prefix("in:") {
                read.target = target_called(index, name);
                let is_unknown = read.target.is_none() && !name.is_empty();
                read.no_project = is_unknown.then(|| format!("No project called {name}"));
            } else if let Some(file) = word.strip_prefix("file:") {
                read.file = (!file.is_empty()).then(|| file.to_owned());
            } else {
                words.push(word);
            }
        }
        read.words = words.join(" ");
        read
    }

    pub fn search(&self) -> Option<SearchThreads> {
        let is_long = |text: &str| text.chars().count() >= FEWEST_LETTERS;
        let is_worth_it = is_long(&self.words) || self.file.as_deref().is_some_and(is_long);
        (is_worth_it && self.no_project.is_none()).then(|| SearchThreads {
            words: self.words.clone(),
            project: self.target.and_then(|it| it.project()),
            chat: self.target.and_then(|it| it.chat()),
            space: self.target.and_then(|it| it.space()),
            kind: None,
            file: self.file.clone(),
            knows_spaces: true,
            knows_chats: true,
        })
    }

    fn names_things(&self) -> bool {
        self.file.is_none() && self.no_project.is_none()
    }

    pub fn titles(&self) -> Option<SearchTitles> {
        let is_empty = self.words.is_empty() && self.target.is_none();
        (self.names_things() && !is_empty).then(|| SearchTitles {
            words: self.words.clone(),
            project: self.target.and_then(|it| it.project()),
            chat: self.target.and_then(|it| it.chat()),
            limit: Some(self.most_threads()),
            knows_spaces: true,
            knows_chats: true,
        })
    }

    fn most_threads(&self) -> usize {
        match self.words.is_empty() {
            true => MOST_IN_A_PROJECT,
            false => MOST_THREADS,
        }
    }

    pub fn can_list(&self, index: &Index, place: Place) -> bool {
        if !self.names_things() {
            return false;
        }
        self.target.is_none_or(|only| match place {
            Place::Thread(thread) => {
                let listed = index.threads.get(&thread);
                listed.is_some_and(|listed| listed.target == only)
            }
            Place::Project(project)
            | Place::ProjectSettings(project)
            | Place::Extension(project, ..) => only.is_in(project),
            Place::Artifact(artifact) => {
                let Some(summary) = index.artifacts.get(&artifact) else {
                    return false;
                };
                meh_link::api::artifacts::owner_target(
                    index,
                    meh_link::api::artifacts::root_of(index, summary.owner),
                ) == Some(only)
            }
            _ => false,
        })
    }
}

fn target_called(index: &Index, name: &str) -> Option<ThreadTarget> {
    let name = name.to_lowercase();
    let projects = index.state.projects.iter();
    let projects = projects.map(|(id, its)| (its.name.to_lowercase(), ThreadTarget::from(*id)));
    let chats = index.state.chats.iter();
    let chats = chats.map(|(id, its)| (its.name().to_lowercase(), ThreadTarget::from(*id)));
    let named = projects.chain(chats);
    let fits = named.filter(|(its, _)| !name.is_empty() && its.starts_with(&name));
    fits.min_by_key(|(its, id)| (its.len(), *id))
        .map(|(_, id)| id)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looking {
    words: String,
    shown: Searched,
    coming: Searched,
    titles: Threads,
    said_in: Threads,
    coming_in: Threads,
    besides: Threads,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quoted {
    pub seq: u64,
    pub by: String,
    pub icon: Option<&'static str>,
    pub age: String,
    pub line: String,
    pub found: Vec<Range<usize>>,
}

impl Quoted {
    fn of(index: &Index, listed: &Listed, its: &Words, now: u64) -> Self {
        Self {
            seq: its.seq,
            by: whose(index, listed, its.by),
            icon: what_it_did(its.by),
            age: formatting::age(its.at_ms, now),
            line: its.line.clone(),
            found: its.found.clone(),
        }
    }

    pub fn words(&self) -> Vec<String> {
        let words = self.found.iter().filter_map(|at| self.line.get(at.clone()));
        let words: BTreeSet<_> = words.map(str::to_owned).collect();
        words.into_iter().collect()
    }

    pub fn parts_in_a_row(&self) -> Vec<(&str, bool)> {
        let yours = (self.by == "You").then_some(("You: ", false));
        yours.into_iter().chain(self.parts()).collect()
    }

    pub fn parts(&self) -> Vec<(&str, bool)> {
        let mut parts = vec![];
        let mut end = 0;
        for at in &self.found {
            let between = self.line.get(end..at.start);
            if let Some((between, found)) = between.zip(self.line.get(at.clone())) {
                parts.extend([(between, false), (found, true)]);
                end = at.end;
            }
        }
        parts.extend(self.line.get(end..).map(|rest| (rest, false)));
        parts.retain(|(text, _)| !text.is_empty());
        parts
    }
}

fn what_it_did(by: By) -> Option<&'static str> {
    match by {
        By::Read | By::Changed => Some("file"),
        By::Searched => Some("search"),
        By::Ran | By::Used => Some("square-terminal"),
        By::You | By::Agent | By::Thread | By::PullRequest | By::Unknown => None,
    }
}

fn whose(index: &Index, listed: &Listed, by: By) -> String {
    let agent = || {
        let profile = index.state.profiles.get(&listed.summary.profile);
        profile.map_or("Agent", |profile| profile.harness.short_name())
    };
    let words = match by {
        By::You => "You",
        By::Agent => agent(),
        By::Thread => "Another thread",
        By::PullRequest => "Pull request",
        By::Read => "Read",
        By::Changed => "Changed",
        By::Ran => "Command",
        By::Searched => "Searched",
        By::Used => "Used",
        By::Unknown => "",
    };
    words.to_owned()
}

impl Looking {
    pub fn words(&self) -> &str {
        &self.words
    }

    pub fn start(&mut self, typed: &str) {
        typed.trim().clone_into(&mut self.words);
        self.coming = Searched::default();
        self.coming_in = Threads::new();
        self.shown.is_done = false;
    }

    pub fn knows<'a>(&'a self, index: &'a Index) -> Named<'a> {
        Named::new(index, &self.besides)
    }

    pub fn found_titles(&mut self, found: ThreadsFound) {
        self.titles = found.threads;
        self.has_besides();
    }

    fn has_besides(&mut self) {
        self.besides.clone_from(&self.titles);
        self.besides.extend(self.said_in.clone());
    }

    pub fn take(&mut self, results: Results) {
        if let Results::Hits { threads, .. } = &results {
            self.coming_in.extend(threads.clone());
        }
        self.coming.take(results);
        if self.coming.is_done || !self.coming.hits.is_empty() {
            self.shown.clone_from(&self.coming);
            self.said_in.clone_from(&self.coming_in);
            self.has_besides();
        }
    }

    pub fn give_up(&mut self) {
        self.shown = Searched {
            is_done: true,
            ..Searched::default()
        };
    }

    pub fn is_done(&self) -> bool {
        self.shown.is_done
    }

    fn said(&self, index: &Index, listed_already: &BTreeSet<ThreadId>, now: u64) -> Vec<Found> {
        let hits = self.shown.hits.iter();
        let hits = hits.filter(|hit| !listed_already.contains(&hit.thread));
        let mut said: Vec<_> = hits
            .filter_map(|hit| {
                let listed = self.knows(index).get(hit.thread)?;
                if crate::spaces::is_hidden(index, listed.target)
                    || crate::automations::is_unpromoted_run(listed)
                {
                    return None;
                }
                let line = Quoted::of(index, listed, &hit.best, now);
                let found = found_thread(index, self, hit.thread, listed, Some(line), now);
                Some((listed.summary.last_active_ms, found))
            })
            .collect();
        said.sort_by_key(|(active, _)| Reverse(*active));
        said.into_iter()
            .map(|(_, found)| found)
            .take(MOST)
            .collect()
    }

    fn hit(&self, thread: ThreadId) -> Option<&Hit> {
        self.shown.hits.iter().find(|hit| hit.thread == thread)
    }

    fn is_waiting(&self) -> bool {
        !self.words.is_empty() && !self.shown.is_done
    }

    pub fn not_searched(&self, index: &Index) -> Option<String> {
        let devices = &index.state.devices;
        let silent = self.shown.no_answer.iter();
        let silent = silent.filter_map(|id| Some(devices.get(id)?.name.as_str()));
        let mut names: Vec<_> = silent.collect();
        names.sort_unstable();
        (!names.is_empty()).then(|| format!("Not searched: {}", names.join(", ")))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::DeviceId;

    pub fn hit(thread: ThreadId, by: By, line: &str) -> Hit {
        Hit {
            thread,
            best: Words {
                seq: 7,
                at_ms: 1,
                line: line.into(),
                found: vec![],
                by,
            },
            more: vec![],
        }
    }

    pub fn found(hits: Vec<Hit>) -> Looking {
        let worker = DeviceId::made_at(1);
        let mut looking = Looking::default();
        looking.start("words");
        let threads = Threads::new();
        looking.take(Results::Hits {
            worker,
            hits,
            threads,
        });
        looking.take(Results::Done);
        looking
    }

    fn hits(line: &str) -> Results {
        Results::Hits {
            worker: DeviceId::made_at(1),
            hits: vec![hit(ThreadId::made_at(1), By::You, line)],
            threads: Threads::new(),
        }
    }

    fn lines(looking: &Looking) -> Vec<&str> {
        let hits = looking.shown.hits.iter();
        hits.map(|hit| hit.best.line.as_str()).collect()
    }

    #[test]
    fn what_was_found_stays_until_theres_something_newer() {
        let mut looking = Looking::default();
        looking.start("ref ");
        assert_eq!(looking.words(), "ref");
        looking.take(hits("old"));
        looking.take(Results::Done);
        assert!(looking.is_done());

        looking.start("refr");
        assert_eq!((lines(&looking), looking.is_done()), (vec!["old"], false));
        let worker = DeviceId::made_at(2);
        looking.take(Results::NoAnswer { worker });
        assert_eq!(lines(&looking), ["old"], "nobody found anything yet");
        looking.take(hits("new"));
        assert_eq!(lines(&looking), ["new"]);
        assert_eq!(looking.shown.no_answer, [worker]);

        looking.start("refrx");
        looking.take(Results::Done);
        assert_eq!(lines(&looking), [""; 0]);
    }

    #[test]
    fn the_page_marks_each_word_once() {
        let said = Quoted {
            seq: 7,
            by: String::new(),
            icon: None,
            age: String::new(),
            line: "The refresh token, then refresh".into(),
            found: vec![4..11, 12..17, 24..31, 90..99],
        };
        assert_eq!(said.words(), ["refresh", "token"]);
    }

    #[test]
    fn a_line_falls_into_what_was_found_and_the_rest() {
        let said = |by: &str, found: &[Range<usize>]| Quoted {
            seq: 7,
            by: by.into(),
            icon: None,
            age: String::new(),
            line: "Größe, then size".into(),
            found: found.to_vec(),
        };
        let parts = [("You: ", false), ("Größe", true), (", then size", false)];
        assert_eq!(
            said("You", std::slice::from_ref(&(0..7))).parts_in_a_row(),
            parts
        );
        let whole = [("Größe, then size", false)];
        assert_eq!(said("Claude", &[]).parts(), whole);
        assert_eq!(said("Claude", &[0..3, 90..99]).parts(), whole);
        let overlapping = [("Größe", true), (", then size", false)];
        assert_eq!(said("Claude", &[0..7, 2..7]).parts(), overlapping);
    }

    #[test]
    fn one_letter_isnt_worth_asking_every_device() {
        let index = Bench::new().index;
        let asks = |typed| Typed::read(&index, typed).search().is_some();
        assert!(!asks(" r "));
        assert!(!asks("in:api file:r"));
        assert!(asks("re"));
        assert!(asks("file:re"));
    }

    #[test]
    fn titles_are_worth_asking_for_from_the_first_letter() {
        let mut bench = Bench::new();
        let api = bench.another_project("api");
        let asks = |typed| {
            let titles = Typed::read(&bench.index, typed).titles()?;
            Some((titles.words, titles.project))
        };
        assert_eq!(asks(" r "), Some(("r".into(), None)));
        assert_eq!(asks("in:api"), Some((String::new(), Some(api))));
        for nothing in ["", "in:web r", "file:due.rs r"] {
            assert_eq!(asks(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn a_project_and_a_file_narrow_it() {
        let mut bench = Bench::new();
        let api = bench.another_project("api");
        let read = |typed| Typed::read(&bench.index, typed);
        let search = read("refresh in:API token file:src/due.rs").search();
        let expected = SearchThreads {
            words: "refresh token".into(),
            project: Some(api),
            chat: None,
            space: None,
            kind: None,
            file: Some("src/due.rs".into()),
            knows_spaces: true,
            knows_chats: true,
        };
        assert_eq!(search, Some(expected));
        assert_eq!(read("in:api-").target, Some(bench.project.into()));
        assert_eq!(read("in: file: token"), read("token"), "still typing");
        let unknown = read("in:web token");
        assert_eq!(unknown.no_project.as_deref(), Some("No project called web"));
        assert_eq!(unknown.search(), None);
    }

    #[test]
    fn only_what_the_filters_allow_is_listed_by_name() {
        let mut bench = Bench::new();
        let api = bench.another_project("api");
        let thread = bench.thread("Fix the token", |_| {});
        let can = |typed, place| Typed::read(&bench.index, typed).can_list(&bench.index, place);
        assert!(can("token", Place::Keys));
        assert!(can("in:api-server", Place::Thread(thread)));
        assert!(!can("in:api", Place::Thread(thread)));
        assert!(can("in:api", Place::Project(api)));
        assert!(!can("in:api", Place::Keys));
        assert!(!can("file:due.rs", Place::Thread(thread)));
        assert!(!can("in:web", Place::Thread(thread)));
    }
}
