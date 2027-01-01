use super::{Part, edge_cases::FallbackHost, id_aliases::IdAliases};
use crate::{
    Account, ActionFeedback, Artifact, ArtifactAccount, Ask, CacheAsk, CacheBudget, Destination,
    Extension, GitHub, HttpAsk, InAccount, List, MemoryCache, OfAccount, OfArtifact, Project,
    ResourceRead, Say, SendsTo, Thread, ThreadInList, cache::now_ms,
};
use meh_artifact_bundle::{BundleOptions, BundleTarget, bundle_standalone};
use meh_link::{
    address::{self, LARGEST_ANSWER, is_usual},
    api::{exports::Picked, extensions::WriteToAccount},
};
use meh_proto::{
    artifact::{ArtifactKind, ArtifactSummary, guess_mime},
    event::{FileChange, PullRequest},
    extension::{ExtensionMetadata, Service, TEST, fits, fits_a_project},
    folder::{Entry, Look, PathQuery},
    id::{ArtifactId, ProjectId, ThreadId},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::poll_fn,
    sync::{Arc, Mutex},
    task::Poll,
};

const KINDS: [&str; 4] = ["thread", "project", "account", "artifact"];

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MockFixture {
    Thread(Box<MockThread>),
    Project(MockProject),
    Account(MockAccount),
    Artifact(Box<MockArtifact>),
}

pub enum ResolvedFixture {
    Thread(Box<Thread>),
    Project(Project),
    Account(InAccount),
    Artifact(Box<Artifact>),
}

impl MockFixture {
    pub fn read(part: Part, given: Value) -> Result<Self, String> {
        let fields = given.as_object().into_iter().flat_map(Map::keys);
        if let Some(odd) = fields.clone().find(|its| !KINDS.contains(&&***its)) {
            return Err(format!("what's given: unknown field `{odd}`"));
        }
        if fields.count() > 1 {
            return Err(
                "what's given: only one of thread, project, account and artifact".to_owned(),
            );
        }
        let given = Self::deserialize(given).map_err(|why| format!("what's given: {why}"))?;
        let (is_fine, wants) = match part {
            Part::Panel => (matches!(given, Self::Thread(_)), "a thread"),
            Part::Artifact => (matches!(given, Self::Artifact(_)), "an artifact"),
            Part::Page => (
                matches!(given, Self::Project(_) | Self::Account(_)),
                "a project or an account",
            ),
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
            Self::Thread(its) => ResolvedFixture::Thread(Box::new(its.known_to(extension)?)),
            Self::Project(its) => ResolvedFixture::Project(its.known(extension)),
            Self::Account(its) => ResolvedFixture::Account(its.known(extension)),
            Self::Artifact(its) => ResolvedFixture::Artifact(Box::new(its.known(extension))),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockArtifactAccount {
    pub signed_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockArtifact {
    pub id: Option<ArtifactId>,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub version: Option<u64>,
    pub state_rev: Option<u64>,
    pub updated_at_ms: Option<u64>,
    pub scope: Option<String>,
    pub archived: bool,
    pub is_sandboxed: bool,
    pub hosts: Option<Vec<String>>,
    pub account: Option<MockArtifactAccount>,
    pub saved: Option<Value>,
    pub files: Option<BTreeMap<String, String>>,
    pub state: Option<Value>,
    pub responses: BTreeMap<String, MockResponse>,
}

impl MockArtifact {
    pub fn known(&self, extension: &Extension) -> Artifact {
        let signed_in = self.account.is_none_or(|its| its.signed_in);
        let resource = extension.is.resource_host();
        Artifact {
            id: self.id.unwrap_or_else(|| ArtifactId::made_at(1)),
            name: self
                .name
                .clone()
                .unwrap_or_else(|| "An artifact".to_owned()),
            icon: self.icon.clone(),
            version: self.version.unwrap_or(1),
            state_rev: self.state_rev.unwrap_or(0),
            updated_at_ms: self.updated_at_ms.unwrap_or(1000),
            scope: self.scope.clone().unwrap_or_else(|| "global".to_owned()),
            archived: self.archived,
            is_sandboxed: self.is_sandboxed,
            hosts: self
                .hosts
                .clone()
                .unwrap_or_else(|| extension.is.hosts.clone()),
            account: resource.map(|_| ArtifactAccount { signed_in }),
            saved: self.saved.clone().filter(|v| !v.is_null()),
            idempotency_key: None,
        }
    }

    fn summary(&self) -> ArtifactSummary {
        ArtifactSummary {
            id: self.id.unwrap_or_else(|| ArtifactId::made_at(1)),
            kind: ArtifactKind::Widget,
            owner: meh_proto::id::ThreadId::made_at(1),
            owner_device: None,
            ownership_generation: 0,
            name: self
                .name
                .clone()
                .unwrap_or_else(|| "An artifact".to_owned()),
            icon: self.icon.clone(),
            latest_version: self.version.unwrap_or(1),
            state_schema_version: 1,
            state_rev: self.state_rev.unwrap_or(0),
            has_errors: false,
            is_sandboxed: self.is_sandboxed,
            created_at_ms: 1000,
            updated_at_ms: self.updated_at_ms.unwrap_or(1000),
            archived_at_ms: self.archived.then_some(2000),
        }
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
    pub options: BTreeMap<String, bool>,
    pub saved: Option<Value>,
    pub saved_for_project: Option<Value>,
    pub resources: BTreeMap<String, ResourceRead>,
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
    pub options: BTreeMap<String, bool>,
    pub threads: Option<Vec<ThreadInList>>,
    pub activity: Vec<MockActivity>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MockAccount {
    pub signed_in: bool,
    pub user_id: Option<String>,
    pub sends_to: Option<MockChoice>,
    pub options: BTreeMap<String, bool>,
    pub responses: BTreeMap<String, MockResponse>,
}

impl Default for MockAccount {
    fn default() -> Self {
        Self {
            signed_in: true,
            user_id: None,
            sends_to: None,
            options: BTreeMap::new(),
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
    pub headers: BTreeMap<String, String>,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub http: Vec<HttpCall>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copied: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub toasted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HttpCall {
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compress: Option<String>,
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

fn resolved_options(
    extension: &Extension,
    given: &BTreeMap<String, bool>,
) -> BTreeMap<String, bool> {
    extension
        .is
        .options
        .keys()
        .map(|key| (key.clone(), given.get(key).copied().unwrap_or(false)))
        .collect()
}

impl MockThread {
    pub fn known_to(&self, extension: &Extension) -> Result<Thread, String> {
        let pull_request = self.pull_request.as_ref().map(|its| {
            let its = json!({"number": its.number, "url": its.url, "state": its.state,
                "checks": "none", "changes_requested": false});
            serde_json::from_value::<PullRequest>(its).map_err(|why| format!("pull_request: {why}"))
        });
        let saved = |its: &Option<Value>| -> ExtensionMetadata {
            let its = its.iter().filter(|its| !its.is_null());
            its.map(|its| (extension.id.clone(), its.clone())).collect()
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
            options: resolved_options(extension, &self.options),
            notes: saved(&self.saved),
            choices: saved(&self.saved_for_project),
            resources: self.resources.clone(),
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
    pub fn known(&self, extension: &Extension) -> Project {
        Project {
            id: self.id.unwrap_or_else(|| ProjectId::made_at(1)),
            name: self.name.clone().unwrap_or_else(|| "shop".to_owned()),
            options: resolved_options(extension, &self.options),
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
            options: resolved_options(extension, &self.options),
        }
    }
}

pub struct MockHost<'a> {
    of: &'a Extension,
    given: MockFixture,
    known: Option<Mutex<MockResponses>>,
    otherwise: Option<FallbackHost>,
    cache: Mutex<Option<Arc<Mutex<MemoryCache>>>>,
    cache_budget: Mutex<CacheBudget>,
    is_signed_out_page: bool,
    bundles: Mutex<BTreeMap<String, String>>,
    effects: Mutex<Effects>,
    seen: Mutex<Seen>,
}

pub type MockResponses = BTreeMap<String, Option<MockResponse>>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PendingRequest {
    id: String,
    url: String,
    method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pages: Option<u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compress: Option<String>,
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
        Self {
            of,
            given,
            known: has_a_function.then(Mutex::default),
            otherwise: None,
            cache: Mutex::default(),
            cache_budget: Mutex::default(),
            is_signed_out_page: false,
            bundles: Mutex::default(),
            effects: Mutex::default(),
            seen: Mutex::default(),
        }
    }

    pub fn for_part(mut self, part: Part, cache: Option<Arc<Mutex<MemoryCache>>>) -> Self {
        let is_signed_out = matches!(&self.given, MockFixture::Account(its) if !its.signed_in);
        self.is_signed_out_page = is_signed_out && part == Part::Page;
        self.cache = Mutex::new(cache);
        self
    }

    pub fn record_feedback(&self, feedback: ActionFeedback) {
        self.does(|effects| {
            if let Some(copy) = feedback.copy {
                effects.copied.push(copy);
            }
            if let Some(toast) = feedback.toast {
                effects.toasted.push(toast);
            }
        });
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
                MockFixture::Project(_) | MockFixture::Account(_) | MockFixture::Artifact(_) => {
                    None
                }
            },
            Ask::List(_) => match &self.given {
                MockFixture::Thread(its) => its.subthreads.as_ref().map(|its| Ok(json!(its))),
                MockFixture::Project(its) => its.threads.as_ref().map(|its| Ok(json!(its))),
                MockFixture::Account(_) | MockFixture::Artifact(_) => None,
            },
            Ask::Account(ask) => self.in_account(ask).await,
            Ask::Cache(ask) => self.in_cache(ask),
            Ask::Artifact(ask) => self.in_artifact(ask),
            Ask::Http(ask) => self.in_http(ask).await,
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

    fn in_cache(&self, ask: CacheAsk) -> Option<Result<Value, String>> {
        if self.is_signed_out_page {
            return Some(Err("sign in first".to_owned()));
        }
        let handle = {
            let mut slot = self.cache.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                Arc::clone(existing)
            } else {
                let opened = Arc::new(Mutex::new(MemoryCache::new()));
                *slot = Some(Arc::clone(&opened));
                opened
            }
        };
        let mut cache = handle.lock().unwrap();
        let mut budget = self.cache_budget.lock().unwrap();
        Some(cache.run(&ask, Some(&mut budget), now_ms()))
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

    fn in_artifact(&self, ask: OfArtifact) -> Option<Result<Value, String>> {
        let MockFixture::Artifact(its) = &self.given else {
            return None;
        };
        match ask {
            OfArtifact::ArtifactFiles => {
                let files = mock_artifact_files(its);
                let listed: Vec<_> = files
                    .iter()
                    .map(|(path, content)| {
                        json!({
                            "path": path,
                            "mime": guess_mime(path),
                            "bytes": content.len(),
                        })
                    })
                    .collect();
                Some(Ok(json!(listed)))
            }
            OfArtifact::ArtifactRead { path } => {
                let files = mock_artifact_files(its);
                let Some(text) = files.get(&path) else {
                    return Some(Err(format!("{path} isn't there")));
                };
                Some(Ok(json!({ "text": text })))
            }
            OfArtifact::ArtifactState => Some(Ok(its.state.clone().unwrap_or_else(|| json!({})))),
            OfArtifact::ArtifactBundle { include_state } => {
                let raw_files = mock_artifact_files(its);
                let files: BTreeMap<String, Vec<u8>> = raw_files
                    .into_iter()
                    .map(|(k, v)| (k, v.into_bytes()))
                    .collect();
                let state = its.state.clone().unwrap_or_else(|| json!({}));
                let summary = its.summary();
                let bundled = match bundle_standalone(&BundleOptions {
                    summary: &summary,
                    files: &files,
                    include_state: include_state.then_some(&state),
                    target: BundleTarget::Public,
                }) {
                    Ok(b) => b,
                    Err(err) => return Some(Err(err)),
                };
                let handle = format!("bundle-{}", self.bundles.lock().unwrap().len() + 1);
                self.bundles
                    .lock()
                    .unwrap()
                    .insert(handle.clone(), bundled.html);
                Some(Ok(json!({
                    "handle": handle,
                    "bytes": bundled.bytes,
                    "sha256": bundled.sha256,
                    "warnings": bundled.warnings,
                })))
            }
            OfArtifact::ArtifactSave { keep } => {
                self.does(|effects| effects.saved.push(keep));
                Some(Ok(Value::Null))
            }
        }
    }

    async fn in_http(&self, ask: HttpAsk) -> Option<Result<Value, String>> {
        let MockFixture::Artifact(its) = &self.given else {
            return None;
        };
        let HttpAsk::Http {
            method,
            url,
            headers,
            body,
            body_handle,
            compress,
        } = ask;
        let at = match address::read(&url) {
            Ok(at) => at,
            Err(err) => return Some(Err(err)),
        };
        let host = at.host_str().unwrap_or_default().to_owned();
        if !is_usual(&at) || !self.of.is.hosts.iter().any(|h| h == &host) {
            return Some(Err(format!("{host} isn't in this extension's hosts")));
        }
        let resolved_body = if let Some(handle) = body_handle {
            let Some(html) = self.bundles.lock().unwrap().get(&handle).cloned() else {
                return Some(Err(format!("unknown bundle handle {handle}")));
            };
            Some(Value::String(html))
        } else {
            body
        };
        self.seen.lock().unwrap().requests.push(url.clone());
        let answer = self
            .answers_map(
                &its.responses,
                &method,
                url.clone(),
                resolved_body.clone(),
                None,
                headers.clone(),
                compress.clone(),
            )
            .await?;
        self.does(|effects| {
            effects.http.push(HttpCall {
                method: method.clone(),
                url: url.clone(),
                headers,
                body: resolved_body,
                compress,
            });
        });
        Some(answer.fits(&host).map(|()| {
            json!({
                "status": answer.status,
                "headers": answer.headers,
                "json": answer.json,
            })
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
        self.answers_map(
            &its.responses,
            method,
            url,
            body,
            pages,
            BTreeMap::new(),
            None,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "test helper mirrors request fields"
    )]
    async fn answers_map(
        &self,
        responses: &BTreeMap<String, MockResponse>,
        method: &str,
        url: String,
        body: Option<Value>,
        pages: Option<u32>,
        headers: BTreeMap<String, String>,
        compress: Option<String>,
    ) -> Option<MockResponse> {
        let Some(known) = &self.known else {
            let said = responses.get(&format!("{method} {url}"));
            let said = said.or_else(|| responses.get(&url)).cloned();
            return said.or_else(|| self.otherwise.as_ref().map(FallbackHost::service));
        };
        let id = {
            let mut seen = self.seen.lock().unwrap();
            seen.asked += 1;
            let id = seen.asked.to_string();
            seen.needs.push(PendingRequest {
                id: id.clone(),
                url,
                method: method.to_owned(),
                body,
                pages,
                headers,
                compress,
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

fn mock_artifact_files(its: &MockArtifact) -> BTreeMap<String, String> {
    its.files.clone().unwrap_or_else(|| {
        BTreeMap::from([(
            "index.html".to_owned(),
            "<!doctype html><html><body>ok</body></html>".to_owned(),
        )])
    })
}
