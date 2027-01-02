use super::{
    Going, Part, TestRunner,
    id_aliases::IdAliases,
    mock_host::{
        MockAccount, MockArtifact, MockFile, MockFixture, MockHost, MockProject, MockResponse,
        MockThread,
    },
};
use crate::Ask;
use meh_proto::{
    extension::{PageId, PageOf},
    folder::Look,
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug)]
pub struct FallbackHost {
    file: Option<Value>,
    service: MockResponse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeCaseResult {
    pub part: Part,
    pub page: Option<PageId>,
    pub when: &'static str,
    pub failed: Option<String>,
}

const TOO_BIG: &str = "too_big";
const NOT_TEXT: &str = "not_text";

fn says(status: u16, json: Value) -> MockResponse {
    MockResponse {
        status,
        headers: BTreeMap::new(),
        json,
    }
}

impl FallbackHost {
    fn with_a_file(its: Option<&str>) -> Self {
        let file = its.map(|its| json!({ its: true }));
        let service = says(404, Value::Null);
        Self { file, service }
    }

    fn with_a_service(service: MockResponse) -> Self {
        let file = None;
        Self { file, service }
    }

    pub fn service(&self) -> MockResponse {
        self.service.clone()
    }

    pub fn answers(&self, ask: &Ask) -> Result<Value, String> {
        let gone = |path: &str| format!("{path} isn't there");
        match ask {
            Ask::Look(Look::Branch) => Ok(Value::Null),
            Ask::Look(Look::Diff { .. }) => Ok(json!("")),
            Ask::Look(Look::Read { path }) => self.file.clone().ok_or_else(|| gone(path)),
            Ask::Look(Look::List { path }) if !path.trim_matches('/').is_empty() => Err(gone(path)),
            _ => Ok(json!([])),
        }
    }
}

type Situation = (&'static str, MockFixture, FallbackHost);

fn of_a_thread(its: &MockThread, reads: bool) -> Vec<Situation> {
    let with = |files: Option<&str>| {
        let all = its.files.iter().flatten();
        let all = all.filter(|_| files.is_some()).map(|(path, _)| {
            let file = BTreeMap::from_iter(files.map(|its| (its.to_owned(), true)));
            (path.clone(), MockFile::Else(file))
        });
        let its = MockThread {
            files: Some(all.collect()),
            ..its.clone()
        };
        let otherwise = FallbackHost::with_a_file(files);
        (MockFixture::Thread(Box::new(its)), otherwise)
    };
    let in_a_chat = MockThread {
        is_chat: true,
        pull_request: None,
        github: None,
        branch: Some(Value::Null),
        changes: Some(vec![]),
        diffs: BTreeMap::new(),
        ..its.clone()
    };
    let in_a_chat = MockFixture::Thread(Box::new(in_a_chat));
    let mut all = vec![(
        "in a chat, without a repository, a pull request or changes",
        in_a_chat,
        FallbackHost::with_a_file(None),
    )];
    let files = [
        ("when no file is there", None),
        ("when each file is too big", Some(TOO_BIG)),
        ("when no file is text", Some(NOT_TEXT)),
    ];
    let files = files.into_iter().filter(|_| reads).map(|(when, file)| {
        let (given, otherwise) = with(file);
        (when, given, otherwise)
    });
    all.extend(files);
    all
}

fn of_a_project(its: &MockProject) -> Vec<Situation> {
    let its = MockProject {
        threads: Some(vec![]),
        ..its.clone()
    };
    let otherwise = FallbackHost::with_a_file(None);
    vec![(
        "in a project without threads",
        MockFixture::Project(its),
        otherwise,
    )]
}

fn of_an_account(its: &MockAccount) -> Vec<Situation> {
    let signed_in = MockAccount {
        signed_in: true,
        responses: BTreeMap::new(),
        ..its.clone()
    };
    let signed_out = MockAccount {
        signed_in: false,
        user_id: None,
        ..signed_in.clone()
    };
    let refuses = says(403, Value::Null);
    let all = [
        ("signed out", signed_out, refuses.clone()),
        ("when the service refuses", signed_in.clone(), refuses),
        (
            "when the service answers {}",
            signed_in,
            says(200, json!({})),
        ),
    ];
    let all = all.into_iter();
    all.map(|(when, its, answers)| {
        let otherwise = FallbackHost::with_a_service(answers);
        (when, MockFixture::Account(its), otherwise)
    })
    .collect()
}

fn of_an_artifact(its: &MockArtifact) -> Vec<Situation> {
    let empty = MockArtifact {
        files: Some(BTreeMap::new()),
        state: Some(json!({})),
        saved: None,
        ..its.clone()
    };
    vec![(
        "with an empty artifact",
        MockFixture::Artifact(Box::new(empty)),
        FallbackHost::with_a_file(None),
    )]
}

impl TestRunner {
    pub(super) fn parts(&self) -> Vec<(Part, Option<PageId>, Value)> {
        let is = &self.it.is;
        let mut all = vec![];
        if is.panel.is_some() {
            all.push((Part::Panel, None, json!({"thread": {}})));
        }
        if is.artifact.is_some() {
            all.push((Part::Artifact, None, json!({"artifact": {}})));
        }
        for (page_id, page) in is.all_pages() {
            let of = match page.of {
                PageOf::Project => "project",
                PageOf::Account => "account",
            };
            all.push((Part::Page, page_id, json!({ of: {} })));
        }
        if is.settings.is_some() {
            all.push((Part::Settings, None, json!({"account": {}})));
        }
        all
    }

    pub fn edge_cases(&self, samples: &Map<String, Value>) -> Vec<EdgeCaseResult> {
        let reads = self.it.is.scopes.read.is_any();
        let mut all = vec![];
        for (part, page, nothing) in self.parts() {
            if self.lacks(part, page).is_some() {
                continue;
            }
            let sample = match (part, page) {
                (Part::Page, Some(id)) => samples
                    .get("pages")
                    .and_then(|its| its.get(id.as_str()))
                    .cloned(),
                _ => samples.get(part.name()).cloned(),
            };
            let (given, names) = MockFixture::sample(part, sample.unwrap_or_default())
                .or_else(|_| MockFixture::sample(part, nothing))
                .expect("nothing given is fine");
            let situations = match given {
                MockFixture::Thread(its) => of_a_thread(&its, reads),
                MockFixture::Project(its) => of_a_project(&its),
                MockFixture::Account(its) => of_an_account(&its),
                MockFixture::Artifact(its) => of_an_artifact(&its),
            };
            all.extend(situations.into_iter().map(|(when, given, otherwise)| {
                EdgeCaseResult {
                    part,
                    page,
                    when,
                    failed: self
                        .draws_oddly(part, page, &names, (given, otherwise))
                        .err(),
                }
            }));
        }
        all
    }

    fn draws_oddly(
        &self,
        part: Part,
        page: Option<PageId>,
        names: &IdAliases,
        (given, otherwise): (MockFixture, FallbackHost),
    ) -> Result<(), String> {
        let host = || {
            Arc::new(MockHost::with_fallback(
                &self.it,
                given.clone(),
                otherwise.clone(),
            ))
        };
        let ends = |host: Arc<MockHost<'_>>, run| {
            let names = names.clone();
            let mut going = Going { host, names, run };
            going
                .goes_on()
                .unwrap_or_else(|| Err("The extension never finished.".to_owned()))
                .err()
                .map(|why| going.names.back(&why))
        };
        self.it.forgets();
        let glanced = matches!(part, Part::Panel | Part::Artifact).then(|| {
            let host = host();
            ends(host.clone(), Box::pin(self.glances(part, None, host)))
        });
        self.it.forgets();
        let host = host();
        let drew = ends(
            host.clone(),
            Box::pin(self.draws(part, page, host, None, false)),
        );
        match (glanced.flatten().map(|why| format!("glance: {why}")), drew) {
            (None, None) => Ok(()),
            (Some(why), None) | (None, Some(why)) => Err(why),
            (Some(glanced), Some(drew)) => Err(format!("{glanced}; {}: {drew}", part.name())),
        }
    }
}
