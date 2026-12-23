use super::{Answer, LARGEST_ANSWER, Refusal, TOO_LARGE};
use crate::{
    packs::{NOT_TEXT, is_a_name, is_a_sum, stays_inside, sum_of},
    rpc,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    build::{pack, unpack_at_most},
    pairing::Bytes,
};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Mutex,
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

pub const SKILLS: &str = "io.modelcontextprotocol/skills";
pub const LIST: &str = "skills/list";
pub const GET: &str = "skills/get";
const PART_OF_A_SUM: usize = 12;
pub const DIFFERS: &str = "meh/skill_differs";
pub const SHEET: &str = "SKILL.md";

const MOST_PAGES: usize = 100;
const MOST_FILES: usize = 512;
const MOST_BYTES: u64 = 16 * 1024 * 1024;
const LARGEST_WRITTEN: usize = 2 * MOST_BYTES as usize;
const LONGEST_NAME: usize = 64;
const SUM: usize = 6;
const MOST_LISTED: usize = 100;
const MOST_ADDRESSES: usize = 200;
pub const MOST_SKILLS: usize = MOST_LISTED + MOST_ADDRESSES;
const LOOKED_UP_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Served {
    pub uri: String,
    pub frontmatter: Map<String, Value>,
    pub resources: Resources,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Resources {
    Fixed(Vec<Resource>),
    Changing(Changing),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Changing {
    Dynamic,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Resource {
    pub uri: String,
    pub digest: String,
    pub size: u64,
}

#[derive(Debug, PartialEq)]
pub struct File<'a> {
    pub path: String,
    pub is: &'a Resource,
}

impl Resource {
    fn read_from(&self, answer: &Value) -> Result<Vec<u8>, String> {
        let all = answer["contents"].as_array().map_or(&[][..], Vec::as_slice);
        let its = all.iter().find(|content| content["uri"] == *self.uri);
        let its = its.ok_or("the server sent no such file")?;
        let content = match (its["text"].as_str(), its["blob"].as_str()) {
            (Some(text), _) => text.as_bytes().to_vec(),
            (None, Some(blob)) => STANDARD.decode(blob).map_err(|_| "it can't be read")?,
            (None, None) => return Err("the server sent an empty answer".to_owned()),
        };
        Ok(content)
    }

    fn check(&self, content: &[u8]) -> Result<(), String> {
        let is_it = content.len() as u64 == self.size
            && self.digest.strip_prefix("sha256:") == Some(&*sum_of(content));
        is_it
            .then_some(())
            .ok_or_else(|| "it isn't what the server listed".to_owned())
    }
}

impl Served {
    pub fn read(entry: Value) -> Result<Self, String> {
        let its: Self =
            serde_json::from_value(entry).map_err(|error| format!("it can't be read: {error}"))?;
        let name = its.name();
        if !is_a_name(name) {
            return Err("it has no name that fits a folder".to_owned());
        }
        let (_, last) = its.root()?.rsplit_once(['/', ':']).unwrap_or_default();
        if last != name {
            return Err(format!("{} doesn't end with its name", its.uri));
        }
        if its.about().is_empty() {
            return Err("it doesn't say what it's for".to_owned());
        }
        its.check_files()?;
        Ok(its)
    }

    pub fn at(uri: &str, mut answer: Value) -> Result<Self, Refusal> {
        let its = Self::read(answer["skill"].take())?;
        match its.uri == uri {
            true => Ok(its),
            false => Err(format!("it sent {} instead", its.uri).into()),
        }
    }

    fn check_files(&self) -> Result<(), String> {
        let Resources::Fixed(all) = &self.resources else {
            return Ok(());
        };
        let bytes = all
            .iter()
            .try_fold(0u64, |sum, file| sum.checked_add(file.size));
        if all.len() > MOST_FILES || bytes.is_none_or(|bytes| bytes > MOST_BYTES) {
            return Err(format!(
                "it has more than {MOST_FILES} files or {} MB",
                MOST_BYTES >> 20
            ));
        }
        let has_a_sum = |file: &Resource| file.digest.strip_prefix("sha256:").is_some_and(is_a_sum);
        if !all.iter().all(has_a_sum) {
            return Err("a file has no SHA-256".to_owned());
        }
        let files = self.files()?;
        let paths: BTreeMap<_, _> = files.iter().map(|file| (&file.path, ())).collect();
        if paths.len() != files.len() {
            return Err("a file is listed twice".to_owned());
        }
        match files.iter().any(|file| file.is.uri == self.uri) {
            true => Ok(()),
            false => Err(format!("{SHEET} isn't among its files")),
        }
    }

    fn said(&self, key: &str) -> &str {
        self.frontmatter
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        self.said("name")
    }

    pub fn about(&self) -> &str {
        self.said("description").trim()
    }

    fn root(&self) -> Result<&str, String> {
        let root = self.uri.strip_suffix(SHEET);
        let root = root.and_then(|root| root.strip_suffix('/'));
        root.ok_or_else(|| format!("{} isn't a {SHEET}", self.uri))
    }

    pub fn files(&self) -> Result<Vec<File<'_>>, String> {
        let Resources::Fixed(all) = &self.resources else {
            return Ok(vec![]);
        };
        let root = self.root()?;
        let files = all.iter().map(|is| {
            let path = is
                .uri
                .strip_prefix(root)
                .and_then(|path| path.strip_prefix('/'));
            let path = path.and_then(|path| percent_decode_str(path).decode_utf8().ok());
            let path = path.filter(|path| stays_inside(path));
            let path = path.ok_or_else(|| format!("{} isn't in its folder", is.uri))?;
            Ok(File {
                path: path.into_owned(),
                is,
            })
        });
        files.collect()
    }

    pub fn marks_of_files(&self) -> BTreeMap<String, String> {
        let files = self.files().unwrap_or_default().into_iter();
        let mark = |digest: &str| {
            let sum = digest.rsplit(':').next().unwrap_or_default();
            sum[..sum.len().min(PART_OF_A_SUM)].to_owned()
        };
        files
            .map(|file| (file.path, mark(&file.is.digest)))
            .collect()
    }

    pub fn sum(&self) -> Option<String> {
        let Resources::Fixed(all) = &self.resources else {
            return None;
        };
        let mut all: Vec<_> = all.iter().collect();
        all.sort();
        let what = (&self.uri, &self.frontmatter, all);
        Some(sum_of(&serde_json::to_vec(&what).ok()?))
    }

    pub fn file(&self, path: &str) -> Result<&Resource, String> {
        let its = self.files()?.into_iter().find(|file| file.path == path);
        its.map(|file| file.is)
            .ok_or_else(|| format!("it has no {path}"))
    }

    pub fn file_from(&self, path: &str, answer: &Value) -> Result<Vec<u8>, String> {
        let file = self.file(path)?;
        let content = file.read_from(answer)?;
        self.check(file, &content)?;
        Ok(content)
    }

    fn check(&self, file: &Resource, content: &[u8]) -> Result<(), String> {
        file.check(content)?;
        match file.uri == self.uri {
            true => self.check_sheet(std::str::from_utf8(content).map_err(|_| NOT_TEXT)?),
            false => Ok(()),
        }
    }

    fn check_sheet(&self, sheet: &str) -> Result<(), String> {
        let differs = || format!("its {SHEET} says something else than the server's list");
        let sheet = sheet.trim_start_matches('\u{feff}');
        let mut lines = sheet.split_inclusive('\n');
        if lines.next().map(str::trim_end) != Some("---") {
            return Err(differs());
        }
        let header: String = lines.take_while(|line| line.trim_end() != "---").collect();
        let header: Value = serde_saphyr::from_str(&header).map_err(|_| differs())?;
        match is_the_same(&header, &Value::Object(self.frontmatter.clone())) {
            true => Ok(()),
            false => Err(differs()),
        }
    }

    fn whole_path(&self) -> String {
        let root = self.root().unwrap_or_default();
        let path = root.split_once(':').map_or(root, |(_, path)| path);
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join("-")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Whole {
    entry: Served,
    files: BTreeMap<String, Bytes>,
}

#[derive(Debug)]
pub enum NotWhole {
    IsAnother(String),
    IsBroken(String),
    Because(Refusal),
}

impl From<Refusal> for NotWhole {
    fn from(why: Refusal) -> Self {
        Self::Because(why)
    }
}

impl From<NotWhole> for String {
    fn from(why: NotWhole) -> Self {
        match why {
            NotWhole::IsAnother(why) | NotWhole::IsBroken(why) => why,
            NotWhole::Because(why) => why.message,
        }
    }
}

impl Whole {
    pub async fn fetch<F: Future<Output = Answer>>(
        entry: &Served,
        read: impl Fn(Value) -> F,
    ) -> Result<Self, NotWhole> {
        let files = entry.files().map_err(NotWhole::IsAnother)?;
        let (left, got) = (Mutex::new(files.iter()), Mutex::new(BTreeMap::new()));
        let one_by_one = async || {
            loop {
                let next = left.lock().unwrap().next();
                let Some(file) = next else { return Ok(()) };
                let isnt_it = |why| NotWhole::IsAnother(format!("{}: {why}", file.path));
                let answer = match read(json!({"uri": file.is.uri})).await {
                    Err(why) if isnt_there(&why) => return Err(isnt_it("it isn't there".into())),
                    answer => answer?,
                };
                let content = entry.file_from(&file.path, &answer).map_err(isnt_it)?;
                let mut got = got.lock().unwrap();
                got.insert(file.path.clone(), Bytes(content));
            }
        };
        tokio::try_join!(one_by_one(), one_by_one(), one_by_one(), one_by_one())?;
        Ok(Self {
            entry: entry.clone(),
            files: got.into_inner().unwrap(),
        })
    }

    pub fn written(&self) -> io::Result<Vec<u8>> {
        pack(&serde_json::to_vec(self)?)
    }

    pub fn read(written: &[u8], sum: &str) -> io::Result<Self> {
        let its: Self = serde_json::from_slice(&unpack_at_most(written, LARGEST_WRITTEN)?)?;
        its.check(sum).map_err(io::Error::other)?;
        Ok(its)
    }

    fn check(&self, sum: &str) -> Result<(), String> {
        let entry = Served::read(serde_json::to_value(&self.entry).map_err(|e| e.to_string())?)?;
        if entry.sum().as_deref() != Some(sum) {
            return Err("it's another version".to_owned());
        }
        let files = entry.files()?;
        if files.len() != self.files.len() {
            return Err("it has other files than its server listed".to_owned());
        }
        files.iter().try_for_each(|file| {
            let content = self.files.get(&file.path);
            let content = content.ok_or_else(|| format!("it lacks {}", file.path))?;
            entry.check(file.is, &content.0)
        })
    }

    pub fn entry(&self) -> &Served {
        &self.entry
    }

    pub fn is_at(&self, uri: &str) -> bool {
        self.entry.uri == uri
    }

    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        let files = self.files.iter();
        files.map(|(path, content)| (path.as_str(), content.0.as_slice()))
    }

    pub fn file(&self, path: &str) -> Result<&[u8], String> {
        let its = self
            .files
            .get(path)
            .ok_or_else(|| format!("it has no {path}"))?;
        Ok(&its.0)
    }
}

fn is_the_same(written: &Value, listed: &Value) -> bool {
    match (written, listed) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_the_same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            let has = |(key, a): (&String, &Value)| b.get(key).is_some_and(|b| is_the_same(a, b));
            a.len() == b.len() && a.iter().all(has)
        }
        _ => written == listed,
    }
}

pub fn each_with_a_name(all: &[Served]) -> BTreeMap<String, &Served> {
    let mut named = BTreeMap::new();
    for its in all {
        let is_shared = all
            .iter()
            .filter(|other| other.name() == its.name())
            .count()
            > 1;
        let whole = match is_shared {
            true => its.whole_path(),
            false => its.name().to_owned(),
        };
        let is_free = |name: &str| {
            let is_anothers = is_shared && all.iter().any(|other| other.name() == name);
            is_a_name(name) && !is_anothers && !named.contains_key(name)
        };
        let name = match is_free(&whole) {
            true => whole,
            false => {
                let sum = &sum_of(its.uri.as_bytes())[..SUM];
                format!("{:.1$}-{sum}", its.name(), LONGEST_NAME - SUM - 1)
            }
        };
        named.insert(name, its);
    }
    named
}

pub fn are_served(hello: &Value) -> bool {
    hello["capabilities"]["extensions"][SKILLS].is_object()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub all: Vec<Served>,
    pub gone: BTreeSet<String>,
    cut: BTreeSet<String>,
    lacks_others: bool,
}

impl Found {
    pub fn before(all: Vec<Served>, has_more: bool) -> Self {
        Self {
            all,
            lacks_others: has_more,
            ..Self::default()
        }
    }

    pub fn has_more(&self) -> bool {
        let is_there = |uri: &String| self.all.iter().any(|its| its.uri == *uri);
        self.lacks_others || !self.cut.iter().all(is_there)
    }
}

pub struct Listing {
    most: usize,
    seen: usize,
    all: BTreeMap<String, Served>,
    cut: BTreeSet<String>,
    lacks_others: bool,
    size: usize,
    pages: usize,
    next: Option<Value>,
    has_failed: bool,
}

impl Listing {
    pub fn of(hello: &Value) -> Self {
        Self::up_to(MOST_LISTED, hello)
    }

    pub fn of_gateway(hello: &Value) -> Self {
        Self::up_to(MOST_SKILLS, hello)
    }

    fn up_to(most: usize, hello: &Value) -> Self {
        Self {
            most,
            seen: 0,
            all: BTreeMap::new(),
            cut: BTreeSet::new(),
            lacks_others: false,
            size: 0,
            pages: 0,
            next: are_served(hello).then(|| json!({})),
            has_failed: false,
        }
    }

    pub fn asks(&mut self) -> Option<Value> {
        self.next.take()
    }

    pub fn hears(&mut self, answer: Result<Value, Refusal>) {
        let read = answer.and_then(|page| self.reads(page));
        if let Err(why) = read {
            tracing::warn!("exception.message" = %why.message, "a connector didn't list its skills");
            self.has_failed = true;
        }
    }

    fn reads(&mut self, mut page: Value) -> Result<(), Refusal> {
        if let Value::Array(more) = page["skills"].take() {
            self.size += more
                .iter()
                .map(|entry| entry.to_string().len())
                .sum::<usize>();
            if self.size > LARGEST_ANSWER {
                return Err(TOO_LARGE.into());
            }
            more.into_iter().for_each(|entry| self.takes(entry));
        }
        self.pages += 1;
        let next = page["nextCursor"].take();
        let has_room = self.pages < MOST_PAGES && self.seen < self.most;
        self.lacks_others |= next.is_string() && !has_room;
        let goes_on = next.is_string() && has_room;
        self.next = goes_on.then(|| json!({"cursor": next}));
        Ok(())
    }

    fn takes(&mut self, entry: Value) {
        if self.seen == self.most {
            match entry["uri"].as_str() {
                Some(uri) => drop(self.cut.insert(uri.to_owned())),
                None => self.lacks_others = true,
            }
            return;
        }
        self.seen += 1;
        match Served::read(entry) {
            Ok(its) => drop(self.all.insert(its.uri.clone(), its)),
            Err(why) => {
                self.lacks_others = true;
                tracing::warn!(
                    target: meh_telemetry::OTHERS,
                    "a connector's skill is left out: {why}"
                );
            }
        }
    }

    pub fn found(self) -> Option<Found> {
        (!self.has_failed).then(|| Found {
            all: self.all.into_values().collect(),
            gone: BTreeSet::new(),
            cut: self.cut,
            lacks_others: self.lacks_others,
        })
    }
}

pub fn isnt_there(why: &Refusal) -> bool {
    [rpc::INVALID_PARAMS, rpc::NOT_FOUND].contains(&why.code)
}

pub struct LookUps<'a> {
    addresses: &'a BTreeSet<String>,
    before: Vec<Served>,
    found: Found,
    left: Vec<String>,
    until: Instant,
}

impl<'a> LookUps<'a> {
    pub fn of(addresses: &'a BTreeSet<String>, listed: Option<Found>, before: Found) -> Self {
        let found = listed.unwrap_or_else(|| before.clone());
        let there: BTreeSet<_> = found.all.iter().map(|its| its.uri.clone()).collect();
        let left = addresses.difference(&there).take(MOST_ADDRESSES);
        Self {
            left: left.cloned().collect(),
            until: Instant::now() + LOOKED_UP_WITHIN,
            addresses,
            before: before.all,
            found,
        }
    }

    pub fn asks(&mut self) -> Option<String> {
        self.left.pop()
    }

    pub async fn hears(&mut self, uri: &str, answer: impl Future<Output = Answer>) {
        let answer = timeout_at(self.until, answer).await;
        let answer = answer.unwrap_or_else(|_| Err(Refusal::took_too_long(String::new())));
        match answer.and_then(|answer| Served::at(uri, answer)) {
            Ok(its) => self.found.all.push(its),
            Err(why) if isnt_there(&why) => drop(self.found.gone.insert(uri.to_owned())),
            Err(_) => {
                let its = self.before.iter().find(|its| its.uri == uri);
                self.found.all.extend(its.cloned());
            }
        }
    }

    pub fn found(mut self) -> Found {
        let all = &mut self.found.all;
        all.sort_by_key(|its| !self.addresses.contains(&its.uri));
        self.found
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    pub const REFUNDS: &str = "---\nname: refunds\ndescription: \"Refunds: how to\"\n\
                               metadata:\n  version: 1.0\n---\nRead `more/a b.md`.";

    #[derive(Clone, Default)]
    pub struct Files {
        all: Arc<Mutex<BTreeMap<String, String>>>,
        listed: Arc<Mutex<BTreeMap<String, String>>>,
    }

    impl Files {
        pub fn with_refunds() -> Self {
            let its = Self::default();
            its.put("skill://refunds/SKILL.md", REFUNDS);
            its.put("skill://refunds/more/a%20b.md", "More.");
            its
        }

        pub fn put(&self, uri: &str, content: &str) {
            let mut all = self.all.lock().unwrap();
            all.insert(uri.to_owned(), content.to_owned());
        }

        pub fn lists(&self, uri: &str, content: &str) {
            let mut listed = self.listed.lock().unwrap();
            listed.insert(uri.to_owned(), content.to_owned());
        }

        pub fn has_none(&self) {
            self.all.lock().unwrap().clear();
        }

        fn entry(&self) -> Value {
            let mut all = self.all.lock().unwrap().clone();
            all.extend(self.listed.lock().unwrap().clone());
            let mut its = refunds("skill://refunds");
            its["resources"] = all.iter().map(|(uri, it)| resource(uri, it)).collect();
            its
        }

        pub fn answer(&self, asked: &Value) -> Option<Value> {
            let uri = asked["params"]["uri"].as_str().unwrap_or_default();
            Some(match asked["method"].as_str()? {
                "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {
                    "tools": {}, "resources": {}, "extensions": {SKILLS: {}}},
                    "serverInfo": {"name": "tracker", "version": "1"}}),
                "tools/list" => json!({"tools": []}),
                LIST if self.all.lock().unwrap().is_empty() => json!({"skills": []}),
                LIST => json!({"skills": [self.entry()]}),
                GET if self.all.lock().unwrap().is_empty() => return None,
                GET => json!({"skill": self.entry()}),
                "resources/read" => json!({"contents": [
                    {"uri": uri, "text": self.all.lock().unwrap().get(uri)?}]}),
                _ => return None,
            })
        }
    }

    pub fn resource(uri: &str, content: &str) -> Value {
        json!({"uri": uri, "digest": format!("sha256:{}", sum_of(content.as_bytes())),
            "size": content.len()})
    }

    pub fn refunds(root: &str) -> Value {
        json!({
            "uri": format!("{root}/SKILL.md"),
            "frontmatter": {"name": "refunds", "description": "Refunds: how to",
                "metadata": {"version": 1}},
            "resources": [
                resource(&format!("{root}/SKILL.md"), REFUNDS),
                resource(&format!("{root}/more/a%20b.md"), "More."),
            ],
        })
    }

    pub fn whole() -> (String, Whole) {
        let entry = read("skill://refunds");
        let files = [("SKILL.md", REFUNDS), ("more/a b.md", "More.")];
        let files = files.map(|(path, text)| (path.to_owned(), Bytes(text.into())));
        let sum = entry.sum().unwrap();
        let files = files.into();
        (sum, Whole { entry, files })
    }

    fn read(root: &str) -> Served {
        Served::read(refunds(root)).unwrap()
    }

    #[test]
    fn a_skill_is_known_by_what_its_server_lists() {
        for root in [
            "skill://refunds",
            "skill://acme/billing/refunds",
            "github://acme/skills/refunds",
        ] {
            let its = read(root);
            assert_eq!((its.name(), its.about()), ("refunds", "Refunds: how to"));
            let paths = its.files().unwrap().into_iter().map(|file| file.path);
            assert_eq!(paths.collect::<Vec<_>>(), ["SKILL.md", "more/a b.md"]);
            assert_eq!(serde_json::to_value(&its).unwrap(), refunds(root));
        }
        let mut dynamic = refunds("skill://refunds");
        dynamic["resources"] = json!("dynamic");
        let dynamic = Served::read(dynamic).unwrap();
        assert!(dynamic.sum().is_none());
    }

    #[tokio::test]
    async fn a_whole_skill_has_exactly_the_files_its_server_lists() {
        let (sum, its) = whole();
        let written = its.written().unwrap();
        let again = Whole::read(&written, &sum).unwrap();
        assert!(again.files().eq(its.files()));
        assert_eq!(again.file("more/a b.md").unwrap(), b"More.");
        assert!(again.file("more").is_err());
        assert!(Whole::read(&written, "another").is_err());
        assert!(Whole::read(&written[..written.len() / 2], &sum).is_err());

        type Edit = fn(&mut BTreeMap<String, Bytes>);
        let edits: [Edit; 3] = [
            |files| drop(files.remove("more/a b.md")),
            |files| drop(files.insert("../key".into(), Bytes(vec![]))),
            |files| drop(files.insert("more/a b.md".into(), Bytes(b"Less.".into()))),
        ];
        for edit in edits {
            let (_, mut its) = whole();
            edit(&mut its.files);
            assert!(Whole::read(&its.written().unwrap(), &sum).is_err());
        }

        let served = Files::with_refunds();
        let fetches = async || {
            let read = async |params| {
                let asked = json!({"method": "resources/read", "params": params});
                served.answer(&asked).ok_or_else(|| Refusal::from("busy"))
            };
            Whole::fetch(&its.entry, read).await
        };
        assert!(fetches().await.unwrap().files().eq(its.files()));
        served.put("skill://refunds/more/a%20b.md", "Less.");
        assert!(matches!(fetches().await, Err(NotWhole::IsAnother(_))));
        served.has_none();
        assert!(matches!(fetches().await, Err(NotWhole::Because(_))));
    }

    fn hello() -> Value {
        json!({"capabilities": {"extensions": {SKILLS: {}}}})
    }

    #[tokio::test]
    async fn one_that_isnt_listed_is_looked_up_and_kept_only_while_its_there() {
        let at = |root: &str| format!("{root}/SKILL.md");
        let [listed, new, gone, down] = [
            "skill://a/refunds",
            "skill://b/refunds",
            "skill://c/refunds",
            "skill://d/refunds",
        ];
        let addresses: BTreeSet<_> = [listed, new, gone, down].map(at).into();
        let before = Found::before(vec![read(gone), read(down)], true);
        let mut listed_now = Listing::up_to(2, &hello());
        listed_now.asks();
        let all = ["skill://refunds", listed, new].map(refunds);
        listed_now.hears(Ok(json!({"skills": all})));
        let listed_now = listed_now.found().unwrap();
        assert!(listed_now.has_more(), "there was no room for the last");
        let mut its = LookUps::of(&addresses, Some(listed_now), before.clone());
        while let Some(uri) = its.asks() {
            assert_ne!(uri, at(listed), "the server listed it");
            let answer = match uri {
                _ if uri == at(new) => Ok(json!({"skill": refunds(new)})),
                _ if uri == at(gone) => Err(Refusal {
                    code: rpc::INVALID_PARAMS,
                    ..Refusal::from("no such skill")
                }),
                _ => Err(Refusal::from("busy")),
            };
            its.hears(&uri, async { answer }).await;
        }
        let found = its.found();
        assert!(!found.has_more(), "the last was asked for by its address");
        let found: Vec<_> = found.all.iter().map(|its| &*its.uri).collect();
        let (last, first) = found.split_last().unwrap();
        assert_eq!(*last, at("skill://refunds"), "nobody asked for it");
        let first: BTreeSet<_> = first.iter().map(|uri| (*uri).to_owned()).collect();
        assert_eq!(first, [listed, new, down].map(at).into());
        let none = BTreeSet::new();
        let not_listed = LookUps::of(&none, None, before).found();
        assert!(not_listed.has_more(), "it stays as it was");
        let other = json!({"skill": refunds(new)});
        assert!(Served::at(&at(listed), other).is_err(), "it's another one");
    }

    #[test]
    fn one_that_breaks_the_rules_is_left_out() {
        let root = "skill://refunds";
        let sheet = || resource(&format!("{root}/SKILL.md"), REFUNDS);
        let with = |resources: Value| {
            let mut its = refunds(root);
            its["resources"] = resources;
            its
        };
        let mut large = sheet();
        large["size"] = json!(MOST_BYTES + 1);
        let mut unsigned = sheet();
        unsigned["digest"] = json!("sha256:abc");
        let files = (0..MOST_FILES).map(|n| resource(&format!("{root}/{n}"), ""));
        let mut missing = refunds(root);
        missing.as_object_mut().unwrap().remove("resources");
        for broken in [
            missing,
            with(json!("later")),
            with(json!([])),
            with(json!([large])),
            with(json!([unsigned])),
            with(json!([sheet(), sheet()])),
            with(json!([sheet(), resource("skill://refunds/../out", "")])),
            with(json!([sheet(), resource("skill://refunds/%2e%2e/out", "")])),
            with(json!([
                sheet(),
                resource("skill://refunds//etc/passwd", "")
            ])),
            with(json!([sheet(), resource("skill://others/SKILL.md", "")])),
            with(files.chain([sheet()]).collect()),
            refunds("skill://another"),
            json!({"uri": "skill://refunds/SKILL.md"}),
        ] {
            assert!(Served::read(broken.clone()).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_file_is_only_used_if_its_the_one_that_was_listed() {
        let its = read("skill://refunds");
        let sheet = its.files().unwrap()[0].is;
        assert!(sheet.check(REFUNDS.as_bytes()).is_ok());
        assert!(
            sheet
                .check(REFUNDS.replace("Read", "Rm -").as_bytes())
                .is_err()
        );
        assert!(its.check_sheet(REFUNDS).is_ok());
        for other in [
            REFUNDS.replace("how to", "all of them"),
            REFUNDS.replace("---\nRead", "allowed-tools: Bash\n---\nRead"),
            "Refund it.".to_owned(),
        ] {
            assert!(its.check_sheet(&other).is_err(), "{other}");
        }
    }

    #[test]
    fn what_was_agreed_to_ends_when_any_of_it_changes() {
        let its = read("skill://refunds");
        let mut moved = refunds("skill://refunds");
        moved["resources"].as_array_mut().unwrap().reverse();
        assert_eq!(Served::read(moved).unwrap().sum(), its.sum());
        let changes: [fn(&mut Value); 3] = [
            |its| its["resources"][1] = resource("skill://refunds/more/a%20b.md", "Else."),
            |its| drop(its["resources"].as_array_mut().unwrap().pop()),
            |its| its["frontmatter"]["license"] = json!("MIT"),
        ];
        for change in changes {
            let mut changed = refunds("skill://refunds");
            change(&mut changed);
            assert_ne!(Served::read(changed).unwrap().sum(), its.sum());
        }
    }

    #[test]
    fn two_with_one_name_are_told_apart_by_where_they_are() {
        let names = |roots: &[&str]| {
            let all: Vec<_> = roots.iter().map(|root| read(root)).collect();
            each_with_a_name(&all).into_keys().collect::<Vec<_>>()
        };
        assert_eq!(names(&["skill://acme/refunds"]), ["refunds"]);
        assert_eq!(
            names(&[
                "skill://acme/billing/refunds",
                "skill://acme/support/refunds"
            ]),
            ["acme-billing-refunds", "acme-support-refunds"]
        );
        let long = format!("skill://{}/refunds", "a".repeat(80));
        let all = names(&[
            "skill://refunds",
            &long,
            "skill://a/b/refunds",
            "skill://a-b/refunds",
        ]);
        assert_eq!(all.len(), 4, "{all:?}");
        assert!(
            all.iter().all(|name| is_a_name(name) && name != "refunds"),
            "{all:?}"
        );
    }

    #[test]
    fn a_server_is_only_asked_if_it_says_it_has_skills() {
        let mut none = Listing::of(&json!({"capabilities": {"resources": {}}}));
        assert_eq!((none.asks(), none.found()), (None, Some(Found::default())));

        let hello = hello();
        let mut its = Listing::of(&hello);
        assert_eq!(its.asks(), Some(json!({})));
        its.hears(Ok(
            json!({"skills": [refunds("skill://refunds"), {}], "nextCursor": "2"}),
        ));
        assert_eq!(its.asks(), Some(json!({"cursor": "2"})));
        its.hears(Ok(json!({"skills": [refunds("skill://more/refunds")]})));
        assert_eq!(its.asks(), None);
        let found = its.found().unwrap();
        assert!(found.has_more(), "one can't be read");
        assert_eq!(found.all.len(), 2);

        let numbered = |some: std::ops::Range<usize>| -> Vec<_> {
            let some = some
                .rev()
                .map(|n| refunds(&format!("skill://{n:03}/refunds")));
            some.collect()
        };
        let mut long = Listing::of(&hello);
        long.asks();
        long.hears(Ok(json!({"skills": numbered(60..120), "nextCursor": "2"})));
        assert!(long.asks().is_some());
        long.hears(Ok(json!({"skills": numbered(0..60), "nextCursor": "3"})));
        assert_eq!(long.asks(), None, "there's no room for more");
        let found = long.found().unwrap();
        assert!(found.has_more());
        let found = found.all;
        assert_eq!(found.len(), MOST_LISTED);
        assert_eq!(
            found[0].uri, "skill://020/refunds/SKILL.md",
            "its first ones"
        );

        let mut gateways = Listing::of_gateway(&hello);
        gateways.asks();
        gateways.hears(Ok(json!({"skills": numbered(0..MOST_SKILLS)})));
        let found = gateways.found().unwrap();
        assert_eq!((found.all.len(), found.has_more()), (MOST_SKILLS, false));

        let mut full = Listing::of(&hello);
        full.asks();
        let mut page = numbered(1..MOST_LISTED);
        page.push(json!({}));
        full.hears(Ok(json!({"skills": page, "nextCursor": "2"})));
        assert_eq!(full.asks(), None, "what can't be read takes up room too");

        let mut down = Listing::of(&hello);
        down.asks();
        down.hears(Err("down".into()));
        assert_eq!((down.asks(), down.found()), (None, None));
    }
}
