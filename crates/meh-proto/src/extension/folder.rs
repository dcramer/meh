use super::{CODE, MANIFEST, Package, PageSource, SERVERS, Server, VIEW, VIEW_CODE, ours_in};
use crate::folder::{Found, Look, Seen, Watched};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, sync::Arc};

fn needs_code(manifest: &str) -> bool {
    ours_in(manifest).is_ok_and(|ours| ours.needs_code())
}

fn supports_html(manifest: &str) -> bool {
    ours_in(manifest).is_ok_and(|ours| ours.check_html_api().is_ok())
}

pub struct InFolder {
    pub read: Vec<Watched>,
    pub files: BTreeMap<String, Arc<str>>,
    main: Result<(Arc<str>, Arc<str>), String>,
    view: Result<Option<PageSource>, String>,
}

struct Looking<'a, F> {
    folder: &'a str,
    look: F,
    read: Vec<Watched>,
}

impl<F> Looking<'_, F> {
    async fn text<E, S>(&mut self, file: &str) -> Result<Result<Arc<str>, String>, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        let path = format!("{}/{file}", self.folder);
        let look = Look::Read { path };
        let Seen { stamp, found } = (self.look)(look.clone()).await?;
        self.read.push(Watched { look, stamp });
        Ok(match found {
            Found::Answer(found) => found["text"]
                .as_str()
                .map(Arc::from)
                .ok_or_else(|| format!("{file} isn't text, or it's too big")),
            Found::Failed(why) => Err(format!("{file}: {why}")),
            Found::Gone => Err("its folder is gone".to_owned()),
        })
    }
}

impl InFolder {
    pub async fn look<E, S>(folder: &str, look: impl Fn(Look) -> S) -> Result<Self, E>
    where
        S: Future<Output = Result<Seen, E>>,
    {
        let mut looking = Looking {
            folder,
            look,
            read: vec![],
        };
        let (manifest, code) = (looking.text(MANIFEST).await?, looking.text(CODE).await?);
        let mut files = BTreeMap::new();
        if let Ok(servers) = looking.text(SERVERS).await? {
            if let Ok(Server::Program(program)) = Server::read(&servers) {
                for file in program.files() {
                    if let Ok(found) = looking.text(file).await? {
                        files.insert(file.to_owned(), found);
                    }
                }
            }
            files.insert(SERVERS.to_owned(), servers);
        }
        let view = match &manifest {
            Ok(manifest) if supports_html(manifest) => {
                let (html, code) = (looking.text(VIEW).await?, looking.text(VIEW_CODE).await?);
                PageSource::of(html.ok(), code.ok())
            }
            _ => Ok(None),
        };
        let main = manifest.and_then(|manifest| {
            let code = match code {
                Err(_) if !needs_code(&manifest) => Arc::default(),
                code => code?,
            };
            Ok((manifest, code))
        });
        Ok(Self {
            read: looking.read,
            files,
            main,
            view,
        })
    }

    pub fn package(self) -> Result<Package, String> {
        let (manifest, code) = self.main?;
        Ok(Package {
            files: self.files,
            view: self.view?,
            ..Package::new(manifest, code)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    pub read: Vec<Watched>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drew: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub report: Vec<Reported>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_checks: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<SampledPage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampledPage {
    pub place: String,
    pub html: Arc<str>,
    pub code: Arc<str>,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Value>,
    #[serde(default)]
    pub details: Map<String, Value>,
    #[serde(default)]
    pub clicks: Vec<String>,
}

impl SampledPage {
    pub fn ending_at(mut self, now_ms: u64) -> Self {
        let mut all: Vec<_> = self.threads.iter_mut().collect();
        all.extend(self.details.values_mut());
        let mut newest = 0;
        for its in &mut all {
            map_times(its, &mut |name, ms| {
                if name != "resumes_ms" {
                    newest = newest.max(ms);
                }
                ms
            });
        }
        for its in all {
            map_times(its, &mut |_, ms| (now_ms + ms).saturating_sub(newest));
        }
        self
    }
}

fn map_times(its: &mut Value, is: &mut dyn FnMut(&str, u64) -> u64) {
    match its {
        Value::Array(all) => all.iter_mut().for_each(|its| map_times(its, is)),
        Value::Object(all) => {
            for (name, its) in all {
                match its.as_u64().filter(|_| name.ends_with("_ms")) {
                    Some(ms) => *its = is(name, ms).into(),
                    None => map_times(its, is),
                }
            }
        }
        _ => {}
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    pub what: String,
    pub is_fine: bool,
    pub says: String,
}

impl Reported {
    pub fn found(what: &str, says: Result<String, String>) -> Self {
        Self {
            what: what.to_owned(),
            is_fine: says.is_ok(),
            says: says.unwrap_or_else(|why| why),
        }
    }
}

pub fn shortened(words: &str, longest: usize) -> String {
    match words.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words.to_owned(),
    }
}
