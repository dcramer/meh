use crate::{
    project_name,
    sidebar::{Place, State},
    words,
};
use meh_link::{
    api::Index,
    search::{Hit, Results, Search, Searched},
};
use meh_proto::id::{ProjectId, ThreadId};
use std::{collections::BTreeSet, ops::Range};

const FEWEST_LETTERS: usize = 2;
const MOST: usize = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typed {
    pub words: String,
    pub project: Option<ProjectId>,
    pub file: Option<String>,
    pub no_project: Option<String>,
}

impl Typed {
    pub fn read(index: &Index, typed: &str) -> Self {
        let mut read = Self::default();
        let mut words = vec![];
        for word in typed.split_whitespace() {
            if let Some(name) = word.strip_prefix("in:") {
                read.project = project_called(index, name);
                let is_unknown = read.project.is_none() && !name.is_empty();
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

    pub fn search(&self) -> Option<Search> {
        let is_long = |text: &str| text.chars().count() >= FEWEST_LETTERS;
        let is_worth_it = is_long(&self.words) || self.file.as_deref().is_some_and(is_long);
        (is_worth_it && self.no_project.is_none()).then(|| Search {
            words: self.words.clone(),
            project: self.project,
            file: self.file.clone(),
        })
    }

    pub fn can_list(&self, index: &Index, place: Place) -> bool {
        if self.file.is_some() || self.no_project.is_some() {
            return false;
        }
        self.project.is_none_or(|only| match place {
            Place::Thread(thread) => index.threads[&thread].project == only,
            Place::Project(project) | Place::ProjectSettings(project) => project == only,
            _ => false,
        })
    }
}

fn project_called(index: &Index, name: &str) -> Option<ProjectId> {
    let name = name.to_lowercase();
    let all = index.state.projects.iter();
    let named = all.map(|(id, project)| (project.name.to_lowercase(), *id));
    let fits = named.filter(|(its, _)| !name.is_empty() && its.starts_with(&name));
    fits.min_by_key(|(its, id)| (its.len(), *id))
        .map(|(_, id)| id)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looking {
    words: String,
    shown: Searched,
    coming: Searched,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub thread: ThreadId,
    pub seq: u64,
    pub title: String,
    pub mark: (State, bool),
    pub about: String,
    pub line: String,
    pub found: Vec<Range<usize>>,
}

impl Said {
    pub fn words(&self) -> Vec<String> {
        let words = self.found.iter().filter_map(|at| self.line.get(at.clone()));
        let words: BTreeSet<_> = words.map(str::to_owned).collect();
        words.into_iter().collect()
    }
}

impl Looking {
    pub fn words(&self) -> &str {
        &self.words
    }

    pub fn start(&mut self, typed: &str) {
        typed.trim().clone_into(&mut self.words);
        self.coming = Searched::default();
        self.shown.is_done = false;
    }

    pub fn take(&mut self, results: Results) {
        self.coming.take(results);
        if self.coming.is_done || !self.coming.hits.is_empty() {
            self.shown.clone_from(&self.coming);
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

    pub fn said(&self, index: &Index, titles: &[ThreadId], now: u64) -> Vec<Said> {
        let said = self.shown.hits.iter().filter_map(|hit| {
            let listed = index.threads.get(&hit.thread)?;
            let summary = &listed.summary;
            let title = &summary.title;
            if titles.contains(&hit.thread) && says_no_more_than(title, hit) {
                return None;
            }
            let project = project_name(index, listed.project);
            Some(Said {
                thread: hit.thread,
                seq: hit.seq,
                title: title.clone(),
                mark: (State::of(summary), State::is_working(summary)),
                about: format!("{project}, {}", words::ago(hit.at_ms, now)),
                line: hit.line.clone(),
                found: hit.found.clone(),
            })
        });
        said.take(MOST).collect()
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

fn says_no_more_than(title: &str, hit: &Hit) -> bool {
    let start = hit.line.get(..title.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(title))
        && hit.found.iter().all(|at| at.end <= title.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::DeviceId;

    fn hits(line: &str) -> Results {
        let hit = Hit {
            thread: ThreadId::made_at(1),
            seq: 7,
            at_ms: 1,
            line: line.into(),
            found: vec![4..11, 12..17, 24..31],
        };
        Results::Hits {
            worker: DeviceId::made_at(1),
            hits: vec![hit],
        }
    }

    fn lines(looking: &Looking) -> Vec<&str> {
        let hits = looking.shown.hits.iter();
        hits.map(|hit| hit.line.as_str()).collect()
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
    fn a_line_that_only_repeats_the_title_above_isnt_shown() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the refresh token", |_| {});
        let said = |line: &str, titles: &[ThreadId]| {
            let found = line.match_indices("token");
            let found = found.map(|(at, word)| at..at + word.len());
            let hit = Hit {
                thread,
                seq: 7,
                at_ms: 1,
                line: line.into(),
                found: found.collect(),
            };
            let mut looking = Looking::default();
            let (worker, hits) = (bench.worker, vec![hit]);
            looking.take(Results::Hits { worker, hits });
            looking.said(&bench.index, titles, 1).len()
        };
        let message = "fix the refresh token. Then test it.";
        assert_eq!(said(message, &[thread]), 0);
        assert_eq!(said(message, &[]), 1, "nothing else shows it");
        assert_eq!(said("The token is shared", &[thread]), 1);
        assert_eq!(said("Fix the refresh, not the token", &[thread]), 1);
    }

    #[test]
    fn the_page_marks_each_word_once() {
        let said = Said {
            thread: ThreadId::made_at(1),
            seq: 7,
            title: String::new(),
            mark: (State::Quiet, false),
            about: String::new(),
            line: "The refresh token, then refresh".into(),
            found: vec![4..11, 12..17, 24..31, 90..99],
        };
        assert_eq!(said.words(), ["refresh", "token"]);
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
    fn a_project_and_a_file_narrow_it() {
        let mut bench = Bench::new();
        let api = bench.another_project("api");
        let read = |typed| Typed::read(&bench.index, typed);
        let search = read("refresh in:API token file:src/due.rs").search();
        let expected = Search {
            words: "refresh token".into(),
            project: Some(api),
            file: Some("src/due.rs".into()),
        };
        assert_eq!(search, Some(expected));
        assert_eq!(read("in:api-").project, Some(bench.project));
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
