use meh_proto::id::{DeviceId, ProjectId, ThreadId};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    #[serde(default)]
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl Search {
    pub fn path(&self) -> String {
        let mut asks = url::form_urlencoded::Serializer::for_suffix(
            "/v1/search?".to_owned(),
            "/v1/search?".len(),
        );
        asks.append_pair("words", &self.words);
        asks.extend_pairs(self.project.map(|id| ("project", id.to_string())));
        asks.extend_pairs(self.file.as_ref().map(|file| ("file", file)));
        asks.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub thread: ThreadId,
    pub seq: u64,
    pub at_ms: u64,
    pub line: String,
    #[serde(default)]
    pub found: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "search", rename_all = "snake_case")]
pub enum Results {
    Hits { worker: DeviceId, hits: Vec<Hit> },
    NoAnswer { worker: DeviceId },
    Done,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Searched {
    pub hits: Vec<Hit>,
    pub no_answer: Vec<DeviceId>,
    pub is_done: bool,
}

impl Searched {
    pub fn take(&mut self, results: Results) {
        match results {
            Results::Hits { hits, .. } => {
                self.hits.extend(hits);
                self.hits
                    .sort_by_key(|hit| std::cmp::Reverse((hit.at_ms, hit.thread)));
            }
            Results::NoAnswer { worker } => self.no_answer.push(worker),
            Results::Done => self.is_done = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(thread: u64, at_ms: u64) -> Hit {
        Hit {
            thread: ThreadId::made_at(thread),
            seq: 1,
            at_ms,
            line: "a line".into(),
            found: vec![],
        }
    }

    #[test]
    fn anything_typed_fits_in_a_path() {
        let search = |words: &str, project| Search {
            words: words.into(),
            project,
            file: None,
        };
        let path = search("a&b #491 é", None).path();
        assert_eq!(path, "/v1/search?words=a%26b+%23491+%C3%A9");
        let project = ProjectId::made_at(1);
        let path = search("a", Some(project)).path();
        assert_eq!(path, format!("/v1/search?words=a&project={project}"));
        let search = Search {
            file: Some("src/due.rs".into()),
            ..search("", None)
        };
        assert_eq!(search.path(), "/v1/search?words=&file=src%2Fdue.rs");
    }

    #[test]
    fn whoever_answers_first_the_newest_is_on_top() {
        let (near, far) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let mut searched = Searched::default();
        for (worker, times) in [(near, [5, 1]), (far, [9, 3])] {
            let hits = times.map(|at| hit(at, at)).to_vec();
            searched.take(Results::Hits { worker, hits });
        }
        let times: Vec<_> = searched.hits.iter().map(|hit| hit.at_ms).collect();
        assert_eq!(times, [9, 5, 3, 1]);
        assert!(!searched.is_done);
        searched.take(Results::NoAnswer { worker: near });
        searched.take(Results::Done);
        assert_eq!((searched.no_answer, searched.is_done), (vec![near], true));
    }
}
