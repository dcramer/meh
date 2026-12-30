use super::{Part, edge_cases::FallbackHost, id_aliases::IdAliases};
use crate::{
    Account, Ask, DbAsk, Destination, Extension, GitHub, InAccount, List, OfAccount, Project, Say,
    SendsTo, Thread, ThreadInList,
};
use meh_extension_db::{ExtensionDb, MigrationStep, RenderBudget};
use meh_link::{
    address::{self, LARGEST_ANSWER, is_usual},
    api::{exports::Picked, extensions::WriteToAccount},
};
use meh_proto::{
    event::{FileChange, PullRequest},
    extension::{ExtensionMetadata, Service, TEST, fits, fits_a_project},
    folder::{Entry, Look, PathQuery},
    id::{ProjectId, ThreadId},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::poll_fn,
    sync::{Arc, Mutex},
    task::Poll,
};

const KINDS: [&str; 3] = ["thread", "project", "account"];

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MockFixture {
    Thread(Box<MockThread>),
    Project(MockProject),
    Account(MockAccount),
}

pub enum ResolvedFixture {
    Thread(Box<Thread>),
    Project(Project),
    Account(InAccount),
}

impl MockFixture {
    pub fn read(part: Part, given: Value) -> Result<Self, String> {
        let fields = given.as_object().into_iter().flat_map(Map::keys);
        if let Some(odd) = fields.clone().find(|its| !KINDS.contains(&&***its)) {
            return Err(format!("what's given: unknown field `{odd}`"));
        }
        if fields.count() > 1 {
            return Err("what's given: only one of thread, project and account".to_owned());
        }
        let given = Self::deserialize(given).map_err(|why| format!("what's given: {why}"))?;
        let (is_fine, wants) = match part {
            Part::Panel => (matches!(given, Self::Thread(_)), "a thread"),
            Part::Page => (!matches!(given, Self::Thread(_)), "a project or an account"),
            Part::Settings => (matches!(given, Self::Account(_)), "an account"),
        };
        let why = || format!("render.{} needs {wants}", part.name());
        is_fine.then_some(given).ok_or_else(why)
    }

    pub fn sample(part: Part, mut given: Value) -> Result<(Self, IdAliases), String> {
        let named = |why| format!("samples.{} in {TEST}: {why}", part.name());
        let names = IdAliases::of(&mut given);
        let clicks = given.as_object_mut().and_then(|its| its.remove("clicks"));
        let clicks = serde_json::from_value::<Option<Vec<String>>>(clicks.unwrap_or_default());
        clicks.map_err(|why| named(format!("clicks: {why}")))?;
        let given = Self::read(part, given).map_err(named)?;
        Ok((given, names))
    }

    pub fn known_to(&self, extension: &Extension) -> Result<ResolvedFixture, String> {
        Ok(match self {
            Self::Thread(its) => ResolvedFixture::Thread(Box::new(its.known_to(&extension.id)?)),
            Self::Project(its) => ResolvedFixture::Project(its.known()),
            Self::Account(its) => ResolvedFixture::Account(its.known(extension)),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockThread {
    pub id: Option<ThreadId>,
    pub title: Option<String>,
    pub project: Option<String>,
    pub is_chat: bool,
    pub pull_request: Option<MockPullRequest>,
    pub github: Option<MockGitHub>,
    pub saved: Option<Value>,
    pub saved_for_project: Option<Value>,
    #[serde(deserialize_with = "that_is_there")]
    pub branch: Option<Value>,
    pub changes: Option<Vec<FileChange>>,
    pub diffs: BTreeMap<String, String>,
    pub files: Option<BTreeMap<String, MockFile>>,
    pub subthreads: Option<Vec<ThreadInList>>,
    pub activity: Vec<MockActivity>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MockActivity {
    pub thread: ThreadId,
    #[serde(default)]
    pub details: Map<String, Value>,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockPullRequest {
    pub number: u64,
    pub url: String,
    pub state: Value,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockGitHub {
    pub repository: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum MockFile {
    Text(String),
    Else(BTreeMap<String, bool>),
    Gone(()),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockProject {
    pub id: Option<ProjectId>,
    pub name: Option<String>,
    pub threads: Option<Vec<ThreadInList>>,
    pub activity: Vec<MockActivity>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockAccount {
    pub signed_in: bool,
    pub user_id: Option<String>,
    pub sends_to: Option<MockChoice>,
    pub responses: BTreeMap<String, MockResponse>,
}

impl Default for MockAccount {
    fn default() -> Self {
        Self {
            signed_in: true,
            user_id: None,
            sends_to: None,
            responses: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockChoice {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockResponse {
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

impl MockThread {
    pub fn known_to(&self, extension: &str) -> Result<Thread, String> {
        let pull_request = self.pull_request.as_ref().map(|its| {
            let its = json!({"number": its.number, "url": its.url, "state": its.state,
                "checks": "none", "changes_requested": false});
            serde_json::from_value::<PullRequest>(its).map_err(|why| format!("pull_request: {why}"))
        });
        let saved = |its: &Option<Value>| -> ExtensionMetadata {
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
                let words = PathQuery::of(words);
                let all = self.those_there()?.map(String::as_str);
                let all = all.filter(|_| !words.is_empty());
                Some(Ok(json!(words.best(all, |_| true))))
            }
            Look::Find { .. } => None,
        }
    }

    fn those_there(&self) -> Option<impl Iterator<Item = &String>> {
        let all = self.files.as_ref()?.iter();
        let there = all.filter(|(_, its)| !matches!(its, MockFile::Gone(())));
        Some(there.map(|(path, _)| path))
    }

    fn reads(&self, path: &str) -> Option<Result<Value, String>> {
        Some(match self.files.as_ref()?.get(path)? {
            MockFile::Text(text) => Ok(json!({ "text": text })),
            MockFile::Else(its) => Ok(json!(its)),
            MockFile::Gone(()) => Err(format!("{path} isn't there")),
        })
    }

    fn lists(&self, path: &str) -> Option<Result<Value, String>> {
        let its = self.files.as_ref()?.get(path);
        match its {
            Some(MockFile::Gone(())) => return Some(Err(format!("{path} isn't there"))),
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
            return Some(Err(format!("{path} isn't there")));
        }
        let entries = entries.into_iter();
        let entries = entries.map(|(name, folder)| Entry { name, folder });
        Some(Ok(json!(entries.collect::<Vec<_>>())))
    }
}

impl MockProject {
    pub fn known(&self) -> Project {
        Project {
            id: self.id.unwrap_or_else(|| ProjectId::made_at(1)),
            name: self.name.clone().unwrap_or_else(|| "shop".to_owned()),
        }
    }
}

impl MockAccount {
    pub fn known(&self, extension: &Extension) -> InAccount {
        let account = extension.is.account.as_ref();
        let site = account.map(|its| its.site()).unwrap_or_default();
        InAccount {
            sign_in: "pretend".to_owned(),
            account: Account {
                signed_in: self.signed_in,
                site,
                user_id: self.user_id.clone(),
            },
            sends_to: self.sends_to.clone().map(|its| SendsTo {
                label: its.label,
                value: its.value,
            }),
        }
    }
}

pub struct MockHost<'a> {
    of: &'a Extension,
    given: MockFixture,
    known: Option<Mutex<MockResponses>>,
    otherwise: Option<FallbackHost>,
    db: Mutex<Option<Arc<Mutex<ExtensionDb>>>>,
    db_budget: Mutex<RenderBudget>,
    effects: Mutex<Effects>,
    seen: Mutex<Seen>,
}

pub type MockResponses = BTreeMap<String, Option<MockResponse>>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PendingRequest {
    id: String,
    url: String,
    method: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<u32>,
}

#[derive(Default)]
struct Seen {
    requests: Vec<String>,
    asked: usize,
    needs: Vec<PendingRequest>,
    missing: Vec<String>,
}

fn missing(ask: &Ask) -> String {
    let (asks, gives) = match ask {
        Ask::Look(Look::Branch) => (
            "thread.branch()".to_owned(),
            "branch, or null for none".to_owned(),
        ),
        Ask::Look(Look::Changes) => ("thread.changes()".to_owned(), "changes".to_owned()),
        Ask::Look(Look::Diff { path }) => {
            (format!("thread.diff({path:?})"), format!("diffs[{path:?}]"))
        }
        Ask::Look(Look::List { path }) => (format!("thread.list({path:?})"), "files".to_owned()),
        Ask::Look(Look::Read { path }) => (
            format!("thread.read({path:?})"),
            format!("files[{path:?}], or null for one that isn't there"),
        ),
        Ask::Look(Look::Search { words }) => {
            (format!("thread.search({words:?})"), "files".to_owned())
        }
        Ask::List(List::Subthreads) => ("thread.subthreads()".to_owned(), "subthreads".to_owned()),
        Ask::List(List::Threads) => ("project.threads()".to_owned(), "threads".to_owned()),
        Ask::Account(OfAccount::Get { url, .. }) => {
            (format!("get({url:?})"), "that in responses".to_owned())
        }
        Ask::Account(OfAccount::Post { url, .. }) => {
            (format!("post({url:?})"), "that in responses".to_owned())
        }
        Ask::Account(OfAccount::SendThreadsTo { to: Some(to) }) => (
            format!("{:?}, to send threads there", to.url),
            "that in responses".to_owned(),
        ),
        other => (format!("{other:?}"), "it".to_owned()),
    };
    format!("it asks for {asks}, and what's pretended has no {gives}")
}

impl<'a> MockHost<'a> {
    pub fn of(of: &'a Extension, given: MockFixture, has_a_function: bool) -> Self {
        Self::with_db(of, given, has_a_function, None)
    }

    pub fn with_db(
        of: &'a Extension,
        given: MockFixture,
        has_a_function: bool,
        db: Option<Arc<Mutex<ExtensionDb>>>,
    ) -> Self {
        Self {
            of,
            given,
            known: has_a_function.then(Mutex::default),
            otherwise: None,
            db: Mutex::new(db),
            db_budget: Mutex::default(),
            effects: Mutex::default(),
            seen: Mutex::default(),
        }
    }

    pub fn with_fallback(of: &'a Extension, given: MockFixture, otherwise: FallbackHost) -> Self {
        Self {
            otherwise: Some(otherwise),
            ..Self::of(of, given, false)
        }
    }

    pub fn given(&self) -> &MockFixture {
        &self.given
    }

    pub fn effects(&self) -> Effects {
        self.effects.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().requests.clone()
    }

    pub fn is_missing(&self) -> Option<String> {
        self.seen.lock().unwrap().missing.first().cloned()
    }

    pub fn needs(&self) -> Vec<PendingRequest> {
        std::mem::take(&mut self.seen.lock().unwrap().needs)
    }

    pub fn knows(&self, more: MockResponses) {
        if let Some(known) = &self.known {
            known.lock().unwrap().extend(more);
        }
    }

    pub async fn answer(&self, ask: Ask) -> Result<Value, String> {
        let lacks = missing(&ask);
        let otherwise = self.otherwise.as_ref().map(|its| its.answers(&ask));
        let answer = match ask {
            Ask::Say(say) => Some(Ok(self.says(say))),
            Ask::Look(look) => match &self.given {
                MockFixture::Thread(its) => its.looks(&look),
                MockFixture::Project(_) | MockFixture::Account(_) => None,
            },
            Ask::List(_) => match &self.given {
                MockFixture::Thread(its) => its.subthreads.as_ref().map(|its| Ok(json!(its))),
                MockFixture::Project(its) => its.threads.as_ref().map(|its| Ok(json!(its))),
                MockFixture::Account(_) => None,
            },
            Ask::Account(ask) => self.in_account(ask).await,
            Ask::Db(ask) => self.in_db(ask),
        };
        answer.or(otherwise).unwrap_or_else(|| {
            self.seen.lock().unwrap().missing.push(lacks.clone());
            Err(lacks)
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

    fn may_read(&self, url: &str) -> Result<String, String> {
        let at = address::read(url)?;
        let server = self.of.service.as_ref();
        self.may_go_to(url, self.of.is.keeps_reads_from(server, at.as_str()))
    }

    fn may_write_to(&self, url: &str) -> Result<String, String> {
        self.may_go_to(url, self.of.service.as_ref())
    }

    fn may_go_to(&self, url: &str, server: Option<&Service>) -> Result<String, String> {
        let at = address::read(url)?;
        let host = at.host_str().unwrap_or_default();
        self.account()?.may_go_to((host, is_usual(&at)), server)?;
        Ok(host.to_owned())
    }

    fn account(&self) -> Result<&'a meh_proto::extension::Account, String> {
        let account = self.of.is.account.as_ref();
        account.ok_or_else(|| "it has no account".to_owned())
    }

    fn in_db(&self, ask: DbAsk) -> Option<Result<Value, String>> {
        let MockFixture::Account(its) = &self.given else {
            return None;
        };
        if !its.signed_in {
            return Some(Err("sign in first".to_owned()));
        }
        let handle = {
            let mut slot = self.db.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                Arc::clone(existing)
            } else {
                let steps: Vec<_> = self
                    .of
                    .migrations
                    .iter()
                    .map(|its| MigrationStep {
                        name: &its.name,
                        sql: &its.sql,
                    })
                    .collect();
                let opened = match ExtensionDb::open_memory(&steps) {
                    Ok(db) => Arc::new(Mutex::new(db)),
                    Err(err) => return Some(Err(err.to_string())),
                };
                *slot = Some(Arc::clone(&opened));
                opened
            }
        };
        let mut db = handle.lock().unwrap();
        let mut budget = self.db_budget.lock().unwrap();
        let answer = match ask {
            DbAsk::DbQuery { sql, params } => db
                .query(&sql, &params, &mut budget, None)
                .map(|rows| json!(rows)),
            DbAsk::DbExec { sql, params } => db
                .exec(&sql, &params, &mut budget, None)
                .map(|write| json!(write)),
            DbAsk::DbBatch { statements } => db
                .batch(&statements, &mut budget, None)
                .map(|results| json!(results)),
        };
        Some(answer.map_err(|err| err.to_string()))
    }

    async fn in_account(&self, ask: OfAccount) -> Option<Result<Value, String>> {
        let MockFixture::Account(its) = &self.given else {
            return None;
        };
        if !its.signed_in {
            return Some(Err("sign in first".to_owned()));
        }
        match ask {
            OfAccount::Get { url, max_pages, .. } => {
                let host = match self.may_read(&url) {
                    Ok(host) => host,
                    Err(why) => return Some(Err(why)),
                };
                self.seen.lock().unwrap().requests.push(url.clone());
                let answer = self.answers(its, "GET", url, None, max_pages).await?;
                Some(
                    answer.read(&host).map(
                        |(status, json)| json!({"status": status, "json": json, "requests": 1}),
                    ),
                )
            }
            OfAccount::Post { url, body } => {
                let host = match self.may_write_to(&url) {
                    Ok(host) => host,
                    Err(why) => return Some(Err(why)),
                };
                if body.to_string().len() > WriteToAccount::LARGEST_BODY {
                    let most = WriteToAccount::LARGEST_BODY / 1024;
                    return Some(Err(format!("it can send {most} KB at most")));
                }
                let its_body = Some(body.clone());
                let answer = self
                    .answers(its, "POST", url.clone(), its_body, None)
                    .await?;
                self.does(|effects| effects.posted.push(Posted { url, body }));
                Some(match answer.status {
                    500.. => Err(format!("{host} answered {}", answer.status)),
                    status => answer
                        .fits(&host)
                        .map(|()| json!({"status": status, "json": answer.json})),
                })
            }
            OfAccount::SendThreadsTo { to } => {
                if let Some(to) = &to
                    && let Err(why) = self.can_send_to(its, to).await?
                {
                    return Some(Err(why));
                }
                self.does(|effects| effects.sends_threads_to.push(to));
                Some(Ok(Value::Null))
            }
        }
    }

    async fn can_send_to(&self, its: &MockAccount, to: &Destination) -> Option<Result<(), String>> {
        let Destination {
            url,
            pointer,
            label,
            value,
        } = to;
        let may = Picked::check(label, value).map_err(|why| why.to_string());
        let host = match may.and_then(|()| self.may_read(url)) {
            Ok(host) => host,
            Err(why) => return Some(Err(why)),
        };
        let answer = self.answers(its, "GET", url.clone(), None, None).await?;
        Some(answer.read(&host).and_then(|(status, json)| {
            if !(200..300).contains(&status) {
                return Err(format!("{host} answered {status}"));
            }
            let found = Picked::found_at(pointer, &json);
            Picked::is_at(&found, label, self.account()?).map_err(|why| why.to_string())
        }))
    }

    async fn answers(
        &self,
        its: &MockAccount,
        method: &'static str,
        url: String,
        body: Option<Value>,
        pages: Option<u32>,
    ) -> Option<MockResponse> {
        let Some(known) = &self.known else {
            let said = its.responses.get(&format!("{method} {url}"));
            let said = said.or_else(|| its.responses.get(&url)).cloned();
            return said.or_else(|| self.otherwise.as_ref().map(FallbackHost::service));
        };
        let id = {
            let mut seen = self.seen.lock().unwrap();
            seen.asked += 1;
            let id = seen.asked.to_string();
            seen.needs.push(PendingRequest {
                id: id.clone(),
                url,
                method,
                body,
                pages,
            });
            id
        };
        poll_fn(|_| match known.lock().unwrap().remove(&id) {
            Some(answer) => Poll::Ready(answer),
            None => Poll::Pending,
        })
        .await
    }
}

impl MockResponse {
    fn fits(&self, host: &str) -> Result<(), String> {
        match self.json.to_string().len() > LARGEST_ANSWER {
            true => Err(address::answered_more_than(host, LARGEST_ANSWER)),
            false => Ok(()),
        }
    }

    fn read(self, host: &str) -> Result<(u16, Value), String> {
        if !(200..300).contains(&self.status) {
            return Ok((self.status, Value::Null));
        }
        self.fits(host).map(|()| (self.status, self.json))
    }
}

impl Effects {
    pub fn are_done(&self) -> Result<(), String> {
        let started = self.started.iter();
        let mut said = self.sent.iter().chain(started.clone().map(|its| &its.text));
        if said.any(|text| text.trim().is_empty()) {
            return Err("there's nothing in that message".to_owned());
        }
        let mut kept = self.saved.iter().chain(started.map(|its| &its.save));
        let mut for_a_project = self.saved_for_project.iter();
        for_a_project.try_for_each(fits_a_project)?;
        match kept.all(fits) {
            true => Ok(()),
            false => Err("that's more than an extension can keep about a thread".to_owned()),
        }
    }

    pub fn change(&self) -> Value {
        let mut changes = Map::new();
        let mut last = |name: &str, all: &[Value]| {
            let last = all.last().cloned();
            changes.extend(last.map(|its| (name.to_owned(), its)));
        };
        last("saved", &self.saved);
        last("saved_for_project", &self.saved_for_project);
        let to = self.sends_threads_to.iter().map(|to| match to {
            Some(to) => json!({"label": to.label, "value": to.value}),
            None => Value::Null,
        });
        last("sends_to", &to.collect::<Vec<_>>());
        changes.into()
    }
}
