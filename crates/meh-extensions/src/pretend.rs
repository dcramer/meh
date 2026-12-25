use crate::{
    Account, Ask, Destination, GitHub, InAccount, List, OfAccount, Project, Say, SendsTo, Thread,
    ThreadInList,
};
use meh_proto::{
    event::{FileChange, PullRequest},
    extension::Notes,
    folder::{Entry, Look},
    id::{ProjectId, ThreadId},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Pretend {
    Thread(Box<PretendThread>),
    Project(PretendProject),
    Account(PretendAccount),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PretendThread {
    pub id: Option<ThreadId>,
    pub title: Option<String>,
    pub project: Option<String>,
    pub is_chat: bool,
    pub pull_request: Option<ItsPullRequest>,
    pub github: Option<ItsGitHub>,
    pub saved: Option<Value>,
    pub saved_for_project: Option<Value>,
    #[serde(deserialize_with = "that_is_there")]
    pub branch: Option<Value>,
    pub changes: Option<Vec<FileChange>>,
    pub diffs: BTreeMap<String, String>,
    pub files: Option<BTreeMap<String, ItsFile>>,
    pub subthreads: Option<Vec<ThreadInList>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItsPullRequest {
    pub number: u64,
    pub url: String,
    pub state: Value,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItsGitHub {
    pub repository: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ItsFile {
    Text(String),
    Else(BTreeMap<String, bool>),
    Gone(()),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PretendProject {
    pub id: Option<ProjectId>,
    pub name: Option<String>,
    pub threads: Option<Vec<ThreadInList>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PretendAccount {
    pub signed_in: bool,
    pub user_id: Option<String>,
    pub sends_to: Option<PretendChoice>,
    pub answers: BTreeMap<String, Answer>,
}

impl Default for PretendAccount {
    fn default() -> Self {
        Self {
            signed_in: true,
            user_id: None,
            sends_to: None,
            answers: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PretendChoice {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default = "fine")]
    pub status: u16,
    #[serde(default)]
    pub json: Value,
}

fn fine() -> u16 {
    200
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub sent: Vec<String>,
    pub started: Vec<Started>,
    pub saved: Vec<Value>,
    pub saved_for_project: Vec<Value>,
    pub posted: Vec<Posted>,
    pub sends_threads_to: Vec<Option<Destination>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub title: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub save: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Posted {
    pub url: String,
    pub body: Value,
}

impl PretendThread {
    pub fn known_to(&self, extension: &str) -> Result<Thread, String> {
        let pull_request = self.pull_request.as_ref().map(|its| {
            let its = json!({"number": its.number, "url": its.url, "state": its.state,
                "checks": "none", "changes_requested": false});
            serde_json::from_value::<PullRequest>(its).map_err(|why| format!("pull_request: {why}"))
        });
        let saved = |its: &Option<Value>| -> Notes {
            let its = its.iter().filter(|its| !its.is_null());
            its.map(|its| (extension.to_owned(), its.clone())).collect()
        };
        let github = self.github.as_ref().map(|its| GitHub {
            repository: its.repository.clone(),
        });
        Ok(Thread {
            id: self.id.unwrap_or_else(|| ThreadId::made_at(1)),
            title: self.title.clone().unwrap_or_else(|| "A thread".to_owned()),
            project: self.project.clone().unwrap_or_else(|| "shop".to_owned()),
            is_chat: self.is_chat,
            pull_request: pull_request.transpose()?,
            github,
            notes: saved(&self.saved),
            choices: saved(&self.saved_for_project),
        })
    }

    fn looks(&self, look: &Look) -> Option<Result<Value, String>> {
        match look {
            Look::Branch => self.branch.clone().map(Ok),
            Look::Changes => self.changes.as_ref().map(|its| Ok(json!(its))),
            Look::Diff { path } => self.diffs.get(path).map(|its| Ok(json!(its))),
            Look::Read { path } => self.reads(path),
            Look::List { path } => self.lists(path),
            Look::Search { words } => {
                let words: Vec<_> = words.split_whitespace().map(str::to_lowercase).collect();
                let is_it = |path: &&String| {
                    let path = path.to_lowercase();
                    !words.is_empty() && words.iter().all(|word| path.contains(word))
                };
                let found: Vec<_> = self.those_there()?.filter(is_it).collect();
                Some(Ok(json!(found)))
            }
            Look::Find { .. } => None,
        }
    }

    fn those_there(&self) -> Option<impl Iterator<Item = &String>> {
        let all = self.files.as_ref()?.iter();
        let there = all.filter(|(_, its)| !matches!(its, ItsFile::Gone(())));
        Some(there.map(|(path, _)| path))
    }

    fn reads(&self, path: &str) -> Option<Result<Value, String>> {
        Some(match self.files.as_ref()?.get(path)? {
            ItsFile::Text(text) => Ok(json!({ "text": text })),
            ItsFile::Else(its) => Ok(json!(its)),
            ItsFile::Gone(()) => Err(format!("{path} isn't there")),
        })
    }

    fn lists(&self, path: &str) -> Option<Result<Value, String>> {
        let its = self.files.as_ref()?.get(path);
        match its {
            Some(ItsFile::Gone(())) => return Some(Err(format!("{path} isn't there"))),
            Some(_) => return Some(Ok(Value::Null)),
            None => {}
        }
        let within = match path.trim_end_matches('/') {
            "" => String::new(),
            path => format!("{path}/"),
        };
        let inside = self.those_there()?;
        let inside = inside.filter_map(|its| its.strip_prefix(&within));
        let entries = inside.map(|its| match its.split_once('/') {
            Some((name, _)) => (name.to_owned(), true),
            None => (its.to_owned(), false),
        });
        let entries: BTreeSet<_> = entries.collect();
        if entries.is_empty() && !within.is_empty() {
            return None;
        }
        let entries = entries.into_iter();
        let entries = entries.map(|(name, folder)| Entry { name, folder });
        Some(Ok(json!(entries.collect::<Vec<_>>())))
    }
}

impl PretendProject {
    pub fn known(&self) -> Project {
        Project {
            id: self.id.unwrap_or_else(|| ProjectId::made_at(1)),
            name: self.name.clone().unwrap_or_else(|| "shop".to_owned()),
        }
    }
}

impl PretendAccount {
    pub fn known(&self) -> InAccount {
        InAccount {
            sign_in: "pretend".to_owned(),
            account: Account {
                signed_in: self.signed_in,
                user_id: self.user_id.clone(),
            },
            sends_to: self.sends_to.clone().map(|its| SendsTo {
                label: its.label,
                value: its.value,
            }),
        }
    }
}

pub struct Host<'a> {
    given: &'a Pretend,
    effects: Mutex<Effects>,
    missing: Mutex<Vec<String>>,
}

fn named(ask: &Ask) -> String {
    match ask {
        Ask::Look(Look::Branch) => "thread.branch()".to_owned(),
        Ask::Look(Look::Changes) => "thread.changes()".to_owned(),
        Ask::Look(Look::Diff { path }) => format!("thread.diff({path:?})"),
        Ask::Look(Look::List { path }) => format!("thread.list({path:?})"),
        Ask::Look(Look::Read { path }) => format!("thread.read({path:?})"),
        Ask::Look(Look::Search { words }) => format!("thread.search({words:?})"),
        Ask::Look(Look::Find { link }) => link.clone(),
        Ask::List(List::Subthreads) => "thread.subthreads()".to_owned(),
        Ask::List(List::Threads) => "project.threads()".to_owned(),
        Ask::Account(OfAccount::Get { url, .. } | OfAccount::Post { url, .. }) => url.clone(),
        Ask::Account(OfAccount::SendThreadsTo { .. }) | Ask::Say(_) => String::new(),
    }
}

impl<'a> Host<'a> {
    pub fn of(given: &'a Pretend) -> Self {
        Self {
            given,
            effects: Mutex::default(),
            missing: Mutex::default(),
        }
    }

    pub fn ends(self) -> (Effects, Vec<String>) {
        let missing = self.missing.into_inner().unwrap();
        (self.effects.into_inner().unwrap(), missing)
    }

    pub async fn answer(&self, ask: Ask) -> Result<Value, String> {
        let name = named(&ask);
        let answer = match ask {
            Ask::Say(say) => Some(Ok(self.says(say))),
            Ask::Look(look) => match self.given {
                Pretend::Thread(its) => its.looks(&look),
                Pretend::Project(_) | Pretend::Account(_) => None,
            },
            Ask::List(_) => match self.given {
                Pretend::Thread(its) => its.subthreads.as_ref().map(|its| Ok(json!(its))),
                Pretend::Project(its) => its.threads.as_ref().map(|its| Ok(json!(its))),
                Pretend::Account(_) => None,
            },
            Ask::Account(OfAccount::Get { url, .. }) => self.answers(&url),
            Ask::Account(OfAccount::Post { url, body }) => {
                let answer = self.answers(&url);
                self.does(|effects| effects.posted.push(Posted { url, body }));
                answer
            }
            Ask::Account(OfAccount::SendThreadsTo { to }) => {
                self.does(|effects| effects.sends_threads_to.push(to));
                Some(Ok(Value::Null))
            }
        };
        answer.unwrap_or_else(|| {
            self.missing.lock().unwrap().push(name.clone());
            Err(format!("nothing pretends to be {name}"))
        })
    }

    fn does(&self, change: impl FnOnce(&mut Effects)) {
        change(&mut self.effects.lock().unwrap());
    }

    fn says(&self, say: Say) -> Value {
        self.does(|effects| match say {
            Say::Send { text } => effects.sent.push(text),
            Say::Start { title, text, keep } => effects.started.push(Started {
                title,
                text,
                save: keep,
            }),
            Say::Keep { keep } => effects.saved.push(keep),
            Say::Choose { choice } => effects.saved_for_project.push(choice),
        });
        Value::Null
    }

    fn answers(&self, url: &str) -> Option<Result<Value, String>> {
        let Pretend::Account(its) = self.given else {
            return None;
        };
        let Answer { status, json } = its.answers.get(url)?;
        Some(Ok(json!({"status": status, "json": json, "requests": 1})))
    }
}
