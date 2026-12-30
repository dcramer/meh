use super::{
    CODE, MANIFEST, Package, PageSource, Program, SERVERS, Server, VIEW, VIEW_CODE, ours_in,
};
use crate::folder::{Entry, File, Look, Seen, Watched};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, sync::Arc};

pub const READ_FIRST: [&str; 5] = [MANIFEST, CODE, SERVERS, VIEW, VIEW_CODE];
pub const MOST_FILES: usize = 500;
const LEFT_OUT: [&str; 4] = ["test", "skills", "node_modules", "tools.meh"];

type Text = Result<Arc<str>, String>;

fn needs_code(manifest: &str) -> bool {
    ours_in(manifest).is_ok_and(|ours| ours.needs_code())
}

fn supports_html(manifest: &str) -> bool {
    ours_in(manifest).is_ok_and(|ours| ours.check_html_api().is_ok())
}

#[derive(Default)]
pub struct Brought {
    named: Vec<String>,
    is_whole_folder: bool,
}

impl Brought {
    pub fn by(manifest: &str, servers: &str) -> Self {
        let server = Server::read(servers).ok();
        let program = server.and_then(Server::program);
        let named = program.iter().flat_map(Program::files);
        let named: Vec<_> = named.map(str::to_owned).collect();
        let ours = ours_in(manifest);
        let brings_it = ours.is_ok_and(|ours| ours.brings_its_folder());
        Self {
            is_whole_folder: brings_it && !named.is_empty(),
            named,
        }
    }

    pub fn has(&self, path: &str) -> bool {
        match self.is_whole_folder {
            true => is_in_the_folder(path),
            false => self.named.iter().any(|its| its == path),
        }
    }
}

fn is_in_the_folder(path: &str) -> bool {
    let first = path.split('/').next().unwrap_or_default();
    let is_hidden = path.split('/').any(|part| part.starts_with('.'));
    path != MANIFEST && !LEFT_OUT.contains(&first) && !is_hidden
}

pub fn check_size(path: &str, size: usize) -> Result<(), String> {
    let most = Package::LARGEST_FILE;
    match size <= most {
        true => Ok(()),
        false => Err(format!("{path} is over {} KB", most / 1024)),
    }
}

pub fn too_big() -> String {
    format!("it's over {} MB", Package::LARGEST / 1024 / 1024)
}

pub fn too_many_files() -> String {
    format!("it has over {MOST_FILES} files")
}

fn package(
    first: &BTreeMap<&str, Text>,
    files: BTreeMap<String, Arc<str>>,
) -> Result<Package, String> {
    let text = |file: &str| {
        let text = first.get(file).cloned();
        text.unwrap_or_else(|| Err(format!("there's no {file}")))
    };
    let manifest = text(MANIFEST)?;
    let code = match text(CODE) {
        Err(_) if !needs_code(&manifest) => Arc::default(),
        code => code?,
    };
    let view = match supports_html(&manifest) {
        true => PageSource::of(text(VIEW).ok(), text(VIEW_CODE).ok())?,
        false => None,
    };
    Ok(Package {
        files,
        view,
        ..Package::new(manifest, code)
    })
}

pub fn package_of(mut texts: BTreeMap<String, Arc<str>>) -> Result<Package, String> {
    for path in READ_FIRST {
        check_size(path, texts.get(path).map_or(0, |its| its.len()))?;
    }
    let first = READ_FIRST.into_iter();
    let first = first.filter_map(|file| Some((file, Ok(texts.get(file)?.clone()))));
    let first = first.collect();
    let both = texts.get(MANIFEST).zip(texts.get(SERVERS));
    let brought = both.map_or_else(Brought::default, |(its, servers)| Brought::by(its, servers));
    texts.retain(|path, _| path == SERVERS || brought.has(path));
    for (path, text) in &texts {
        check_size(path, text.len())?;
    }
    if texts.len() > MOST_FILES {
        return Err(too_many_files());
    }
    package(&first, texts)
}

pub struct InFolder {
    pub read: Vec<Watched>,
    pub files: BTreeMap<String, Arc<str>>,
    first: BTreeMap<&'static str, Text>,
    problem: Option<String>,
}

struct Looking<'a, F> {
    folder: &'a str,
    look: F,
    read: Vec<Watched>,
}

impl<F> Looking<'_, F> {
    async fn found<E, S>(&mut self, look: Look) -> Result<Result<Value, String>, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        let Seen { stamp, found } = (self.look)(look.clone()).await?;
        self.read.push(Watched { look, stamp });
        Ok(found.answer())
    }

    async fn file<E, S>(&mut self, file: &str) -> Result<Result<File, String>, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        let path = format!("{}/{file}", self.folder);
        let found = self.found(Look::Read { path }).await?;
        let found = found.and_then(|its| File::deserialize(its).map_err(|why| why.to_string()));
        Ok(found.map_err(|why| format!("{file}: {why}")))
    }

    async fn text<E, S>(&mut self, file: &str) -> Result<Text, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        Ok(match self.file(file).await? {
            Ok(File::Text(text)) => check_size(file, text.len()).map(|()| text.into()),
            Ok(_) => Err(format!("{file} isn't text, or it's too big")),
            Err(why) => Err(why),
        })
    }

    async fn whole_folder<E, S>(&mut self) -> Result<Result<Vec<String>, String>, E>
    where
        F: Fn(Look) -> S,
        S: Future<Output = Result<Seen, E>>,
    {
        let mut folders = vec![String::new()];
        let mut files = vec![];
        while let Some(within) = folders.pop() {
            let path = format!("{}/{within}", self.folder);
            let path = path.trim_end_matches('/').to_owned();
            let listed = self.found(Look::List { path }).await?;
            let listed = listed.and_then(|its| {
                let entries = Vec::<Entry>::deserialize(its);
                entries.map_err(|why| why.to_string())
            });
            let entries = match listed {
                Ok(entries) => entries,
                Err(why) => return Ok(Err(why)),
            };
            for Entry { name, folder } in entries {
                let path = format!("{within}{name}");
                match folder {
                    _ if !is_in_the_folder(&path) => {}
                    true => folders.push(format!("{path}/")),
                    false => files.push(path),
                }
            }
            if files.len() + folders.len() > MOST_FILES {
                return Ok(Err(too_many_files()));
            }
        }
        Ok(Ok(files))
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
        let mut first = BTreeMap::new();
        for file in [MANIFEST, CODE, SERVERS] {
            first.insert(file, looking.text(file).await?);
        }
        if first[MANIFEST].as_ref().is_ok_and(|its| supports_html(its)) {
            for file in [VIEW, VIEW_CODE] {
                first.insert(file, looking.text(file).await?);
            }
        }
        let mut problem = None;
        let mut files = BTreeMap::new();
        if problem.is_none()
            && let Ok(servers) = &first[SERVERS]
        {
            files.insert(SERVERS.to_owned(), servers.clone());
            let manifest = first[MANIFEST].as_deref().unwrap_or_default();
            let brought = Brought::by(manifest, servers);
            let all = match brought.is_whole_folder {
                true => looking.whole_folder().await?,
                false => Ok(brought.named.clone()),
            };
            let mut size = 0;
            for file in all.unwrap_or_else(|why| {
                problem = Some(why);
                vec![]
            }) {
                if files.contains_key(&file) {
                    continue;
                }
                let text: Arc<str> = match looking.file(&file).await? {
                    Ok(File::Text(text)) => text.into(),
                    Ok(File::NotText(_)) => continue,
                    Err(_) if !brought.is_whole_folder => continue,
                    Ok(File::TooBig(_)) => {
                        problem = Some(format!("{file} is too big"));
                        break;
                    }
                    Err(why) => {
                        problem = Some(why);
                        break;
                    }
                };
                size += text.len();
                let fits = check_size(&file, text.len());
                files.insert(file, text);
                problem = fits.err().or((size > Package::LARGEST).then(too_big));
                if problem.is_some() {
                    break;
                }
            }
        }
        Ok(Self {
            read: looking.read,
            files,
            first,
            problem,
        })
    }

    pub fn package(self) -> Result<Package, String> {
        match self.problem {
            Some(why) => Err(why),
            None => package(&self.first, self.files),
        }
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
