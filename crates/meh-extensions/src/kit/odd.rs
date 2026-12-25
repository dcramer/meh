use super::{
    Going, Kit, Part,
    names::Names,
    pretend::{Answer, Host, ItsFile, Pretend, PretendAccount, PretendProject, PretendThread},
};
use crate::Ask;
use meh_proto::folder::Look;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug)]
pub struct Otherwise {
    file: Option<Value>,
    service: Answer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Odd {
    pub part: Part,
    pub when: &'static str,
    pub failed: Option<String>,
}

const TOO_BIG: &str = "too_big";
const NOT_TEXT: &str = "not_text";

fn says(status: u16, json: Value) -> Answer {
    Answer { status, json }
}

impl Otherwise {
    fn with_a_file(its: Option<&str>) -> Self {
        let file = its.map(|its| json!({ its: true }));
        let service = says(404, Value::Null);
        Self { file, service }
    }

    fn with_a_service(service: Answer) -> Self {
        let file = None;
        Self { file, service }
    }

    pub fn service(&self) -> Answer {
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

type Situation = (&'static str, Pretend, Otherwise);

fn of_a_thread(its: &PretendThread, reads: bool) -> Vec<Situation> {
    let with = |files: Option<&str>| {
        let all = its.files.iter().flatten();
        let all = all.filter(|_| files.is_some()).map(|(path, _)| {
            let file = BTreeMap::from_iter(files.map(|its| (its.to_owned(), true)));
            (path.clone(), ItsFile::Else(file))
        });
        let its = PretendThread {
            files: Some(all.collect()),
            ..its.clone()
        };
        let otherwise = Otherwise::with_a_file(files);
        (Pretend::Thread(Box::new(its)), otherwise)
    };
    let in_a_chat = PretendThread {
        is_chat: true,
        pull_request: None,
        github: None,
        branch: Some(Value::Null),
        changes: Some(vec![]),
        diffs: BTreeMap::new(),
        ..its.clone()
    };
    let in_a_chat = Pretend::Thread(Box::new(in_a_chat));
    let mut all = vec![(
        "in a chat, without a repository, a pull request or changes",
        in_a_chat,
        Otherwise::with_a_file(None),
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

fn of_a_project(its: &PretendProject) -> Vec<Situation> {
    let its = PretendProject {
        threads: Some(vec![]),
        ..its.clone()
    };
    let otherwise = Otherwise::with_a_file(None);
    vec![(
        "in a project without threads",
        Pretend::Project(its),
        otherwise,
    )]
}

fn of_an_account(its: &PretendAccount) -> Vec<Situation> {
    let signed_in = PretendAccount {
        signed_in: true,
        responses: BTreeMap::new(),
        ..its.clone()
    };
    let signed_out = PretendAccount {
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
        let otherwise = Otherwise::with_a_service(answers);
        (when, Pretend::Account(its), otherwise)
    })
    .collect()
}

impl Kit {
    pub(super) fn parts(&self) -> Vec<(Part, Value)> {
        let is = &self.it.is;
        let all = [
            (is.panel.is_some(), Part::Panel, "thread"),
            (is.page_of_a_project().is_some(), Part::Page, "project"),
            (is.page_of_its_account().is_some(), Part::Page, "account"),
            (is.settings.is_some(), Part::Settings, "account"),
        ];
        let there = all.into_iter().filter(|(is_there, ..)| *is_there);
        there
            .map(|(_, part, of)| (part, json!({ of: {} })))
            .collect()
    }

    pub fn odd(&self, samples: &Map<String, Value>) -> Vec<Odd> {
        let reads = self.it.is.scopes.read.is_any();
        let mut all = vec![];
        for (part, nothing) in self.parts() {
            if self.lacks(part).is_some() {
                continue;
            }
            let sample = samples.get(part.name()).cloned();
            let (given, names) = Pretend::sample(part, sample.unwrap_or_default())
                .or_else(|_| Pretend::sample(part, nothing))
                .expect("nothing given is fine");
            let situations = match given {
                Pretend::Thread(its) => of_a_thread(&its, reads),
                Pretend::Project(its) => of_a_project(&its),
                Pretend::Account(its) => of_an_account(&its),
            };
            all.extend(situations.into_iter().map(|(when, given, otherwise)| Odd {
                part,
                when,
                failed: self.draws_oddly(part, &names, (given, otherwise)).err(),
            }));
        }
        all
    }

    fn draws_oddly(
        &self,
        part: Part,
        names: &Names,
        (given, otherwise): (Pretend, Otherwise),
    ) -> Result<(), String> {
        let host = || Arc::new(Host::oddly(&self.it, given.clone(), otherwise.clone()));
        let ends = |host: Arc<Host<'_>>, run| {
            let names = names.clone();
            let mut going = Going { host, names, run };
            going
                .goes_on()
                .unwrap_or_else(|| Err("It never finished.".to_owned()))
                .err()
                .map(|why| going.names.back(&why))
        };
        self.it.forgets();
        let glanced = (part == Part::Panel).then(|| {
            let host = host();
            ends(host.clone(), Box::pin(self.glances(host)))
        });
        self.it.forgets();
        let host = host();
        let drew = ends(host.clone(), Box::pin(self.draws(part, host, None)));
        match (glanced.flatten().map(|why| format!("glance: {why}")), drew) {
            (None, None) => Ok(()),
            (Some(why), None) | (None, Some(why)) => Err(why),
            (Some(glanced), Some(drew)) => Err(format!("{glanced}; {}: {drew}", part.name())),
        }
    }
}
