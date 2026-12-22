mod answer;
mod asked;

use self::{
    answer::{Read, Told},
    asked::Asked,
};
use super::{At, Proxy};
use crate::{
    connectors::given::Given,
    desk::{
        Desk,
        skills::kept::{Held, Kept},
    },
    log_error,
    mcp::{
        Answer, Cause, Refusal, is_about_the_gateway,
        skills::{DIFFERS, GET, Resource, SHEET, SKILLS, Served},
    },
    rpc,
};
use meh_link::{api::mcp::AskConnector, shared::State};
use meh_proto::{event::EventKind, id::ThreadId, skills::short};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io, sync::Arc, time::Duration};
use tokio::{
    sync::Semaphore,
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use tracing::Instrument;

pub const TOOL: &str = "skill_read";
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const LOOKS_WITHIN: Duration = Duration::from_secs(10);
const AT_ONCE: usize = 4;

pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": "Get a skill that a connector keeps, before you follow it. Call it when a \
                        skill says so, or when the person names one you don't have. Its files \
                        are saved in a folder, so you can run what's in it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "skill": {
                    "type": "string",
                    "description": "Its whole name, such as sentry:debug-issue",
                },
                "files": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Its other files to get before you read or run them: a file, \
                                    such as [\"reference.md\"], a whole folder, such as \
                                    [\"scripts/\"], or [\".\"] for all. Always get a script's \
                                    whole folder before you run it, since it may need the files \
                                    beside it. Leave this out for the skill itself",
                },
            },
            "required": ["skill"],
        },
        "annotations": {"readOnlyHint": true},
    })
}

pub fn are_in(can: &Value) -> bool {
    can["extensions"][SKILLS].is_object()
}

enum Refused {
    HasChanged(&'static str),
    Because(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self::Because(why)
    }
}

impl From<io::Error> for Refused {
    fn from(why: io::Error) -> Self {
        Self::Because(why.to_string())
    }
}

const OTHER_FILES: &str = "its files changed";
const GONE: &str = "its connector doesn't have it any more";
const NOT_AS_LISTED: &str = "a file isn't what its connector lists";

fn why_not(state: &State, name: &str) -> String {
    let short = short(name);
    let mut agreed = state.agreed_skills.values().flat_map(|its| its.values());
    match agreed.any(|its| its.name == short && !its.is_on()) {
        true => format!(
            "{name} changed, so it's off until the person has looked at it. They can turn it on \
             in Settings, under Connectors"
        ),
        false => format!(
            "no skill called {name} is on. The person can turn skills on in Settings, under \
             Connectors"
        ),
    }
}

fn there_is_a_newer_one(given: &Given) -> String {
    format!(
        "{} changed since you read it, and the person said yes to the new version. Get it again \
         without \"files\", and follow that one",
        given.called()
    )
}

fn isnt_there(why: &Refusal) -> bool {
    [rpc::INVALID_PARAMS, rpc::NOT_FOUND].contains(&why.code)
}

struct Reading<'a> {
    desk: &'a Desk,
    thread: ThreadId,
    given: Given,
    held: Held,
    kept: Arc<Kept>,
}

type Fetched = (String, Result<Vec<u8>, Refused>);

impl Reading<'_> {
    async fn request(&self, method: &str, params: Value) -> Answer {
        let at = At::of(&self.given.serving);
        let proxy = self.desk.proxy();
        let asks = proxy.request(self.desk, self.thread, &at, method, params);
        Box::pin(asks).await
    }

    async fn asks(&self) -> Result<Served, Refusal> {
        let asked = self.request(GET, json!({"uri": self.given.uri}));
        let answer = timeout(LOOKS_WITHIN, asked).await;
        let mut answer = answer.map_err(|_| Refusal::took_too_long(String::new()))??;
        let its = Served::read(answer["skill"].take())?;
        match its.uri == self.given.uri {
            true => Ok(its),
            false => Err(format!("it sent {} instead", its.uri).into()),
        }
    }

    fn is_out_of_reach(&self, why: &Refusal) -> bool {
        let has_no_way = || self.given.serving.is_a_service() && self.desk.way().is_none();
        why.cause == Cause::Down || is_about_the_gateway(why) || has_no_way()
    }

    async fn loads(&self) -> Result<Served, Refused> {
        let its = match self.asks().await {
            Ok(its) if self.given.is.covers(its.sum().as_deref()) => {
                self.kept.keep_entry(&its)?;
                its
            }
            Ok(_) => return Err(Refused::HasChanged(OTHER_FILES)),
            Err(why) if isnt_there(&why) => return Err(Refused::HasChanged(GONE)),
            Err(why) if self.is_out_of_reach(&why) => {
                let sums = self.given.is.sums.iter();
                let mut before = sums.filter_map(|sum| self.kept.entry(sum));
                before.next().ok_or(why.message)?
            }
            Err(why) => return Err(why.message.into()),
        };
        self.held.holds(&its)?;
        Ok(its)
    }

    fn fetches(&self, its: &Served, lacking: &BTreeSet<String>) -> JoinSet<Fetched> {
        let room = Arc::new(Semaphore::new(AT_ONCE));
        let mut fetching = JoinSet::new();
        let files = its.files().unwrap_or_default().into_iter();
        for file in files.filter(|file| lacking.contains(&file.path)) {
            let (desk, thread, kept) = (self.desk.clone(), self.thread, self.kept.clone());
            let (at, is, room) = (At::of(&self.given.serving), file.is.clone(), room.clone());
            let sheet_of = (file.path == SHEET).then(|| its.clone());
            let fetch = async move {
                let _one_of_a_few = room.acquire_owned().await;
                let content = fetch(&desk, thread, &at, &kept, &is).await;
                let content = content.and_then(|content| is_its_sheet(content, sheet_of));
                (file.path, content)
            };
            fetching.spawn(fetch.in_current_span());
        }
        fetching
    }

    async fn reads(&self, asked: &Asked) -> Result<Told, Refused> {
        let until = Instant::now() + ANSWERS_WITHIN;
        let was_loaded =
            |its: &Served| its.uri == self.given.uri && self.held.place(its).join(SHEET).is_file();
        let before = self.held.entry().filter(was_loaded);
        let before = before.filter(|_| !asked.is_for_the_skill_itself());
        let loads = before.is_none();
        let its = match before {
            Some(its) if !self.given.is.covers(its.sum().as_deref()) => {
                return Err(there_is_a_newer_one(&self.given).into());
            }
            Some(its) => its,
            None => self.loads().await?,
        };
        let files = its.files()?;
        let mut wanted = asked.finds(&files);
        if loads {
            wanted.paths.insert(SHEET.to_owned());
        }
        let mut there = self.held.checked(&its)?;
        let needed = wanted.paths.union(&there.damaged);
        let lacking: BTreeSet<_> = needed
            .filter(|path| !there.there.contains(*path))
            .cloned()
            .collect();
        let mut fetching = self.fetches(&its, &lacking);
        let mut why_not = None;
        while let Ok(Some(fetched)) = timeout_at(until, fetching.join_next()).await {
            let (path, content) = fetched.map_err(|error| error.to_string())?;
            let content = match content {
                Ok(content) => content,
                Err(Refused::Because(why)) => {
                    why_not.get_or_insert(why);
                    continue;
                }
                Err(changed) => return Err(changed),
            };
            if let Some(file) = files.iter().find(|file| file.path == path) {
                self.held.put(&its, file, &content)?;
                there.there.insert(path);
            }
        }
        let place = self.held.place(&its);
        let read = Read {
            given: &self.given,
            all: files.iter().map(|file| file.path.clone()).collect(),
            there: there.there,
            loads,
            wanted,
            why_not,
            place,
        };
        Ok(read.told()?)
    }

    async fn is_newer_and_agreed_to(&self) -> bool {
        let held = self.held.entry().and_then(|its| its.sum());
        let now = self.asks().await.ok().and_then(|its| its.sum());
        now != held && self.given.is.covers(now.as_deref())
    }

    async fn turns_it_off(&self, why: &str) {
        let Given {
            serving, uri, is, ..
        } = &self.given;
        let asked = AskConnector {
            thread: self.thread,
            connector: serving.leads(),
        };
        let what = json!({"uri": uri, "sums": is.sums, "why": why});
        let told = match self.desk.way() {
            Some(way) => way.connector(asked, DIFFERS, what).await.map(drop),
            None => Err("this device isn't connected to the gateway".into()),
        };
        log_error(
            "couldn't tell the gateway that a skill changed",
            told.map_err(String::from),
        );
        if !serving.is_a_service() {
            let (desk, at) = (self.desk.clone(), At::of(serving));
            let looks = Proxy::look_up(desk, self.thread, at);
            self.desk.proxy().works(self.thread, looks);
        }
    }
}

async fn fetch(
    desk: &Desk,
    thread: ThreadId,
    at: &At,
    kept: &Kept,
    is: &Resource,
) -> Result<Vec<u8>, Refused> {
    if let Some(content) = kept.file(is) {
        return Ok(content);
    }
    let asked = desk
        .proxy()
        .request(desk, thread, at, "resources/read", json!({"uri": is.uri}));
    let answer = match asked.await {
        Err(why) if isnt_there(&why) => return Err(Refused::HasChanged(NOT_AS_LISTED)),
        answer => answer.map_err(|why| why.message)?,
    };
    let content = is.read_from(&answer);
    let content = content.map_err(|_| Refused::HasChanged(NOT_AS_LISTED))?;
    log_error("couldn't keep a skill's file", kept.keep(is, &content));
    Ok(content)
}

fn is_its_sheet(content: Vec<u8>, of: Option<Served>) -> Result<Vec<u8>, Refused> {
    let Some(its) = of else { return Ok(content) };
    let sheet = std::str::from_utf8(&content).map_err(|_| Refused::HasChanged(NOT_AS_LISTED))?;
    match its.check_sheet(sheet) {
        Ok(()) => Ok(content),
        Err(_) => Err(Refused::HasChanged(NOT_AS_LISTED)),
    }
}

impl Proxy {
    pub(super) async fn read_skill(&self, desk: &Desk, thread: ThreadId, params: &Value) -> Answer {
        let asked = Asked::read(&params["arguments"]);
        let (text, is_error) = match self.reads_skill(desk, thread, &asked).await {
            Ok(told) => (told.words, told.lacks_something),
            Err(why) => (why, true),
        };
        Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
    }

    async fn reads_skill(
        &self,
        desk: &Desk,
        thread: ThreadId,
        asked: &Asked,
    ) -> Result<Told, String> {
        let project = desk.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let given = desk.given_as(project, &asked.skill);
        let given = given.ok_or_else(|| why_not(&desk.state(), &asked.skill))?;
        let kept = desk.keeps_skills_of(&given.serving);
        let reading = Reading {
            desk,
            thread,
            held: desk.skill_held_by(thread, &given),
            kept: Arc::new(kept.map_err(|error| error.to_string())?),
            given,
        };
        let key = (thread, reading.given.called());
        match Box::pin(reading.reads(asked)).await {
            Ok(told) => {
                self.changed_skills.lock().unwrap().remove(&key);
                Ok(told)
            }
            Err(Refused::Because(why)) => Err(why),
            Err(Refused::HasChanged(_)) if reading.is_newer_and_agreed_to().await => {
                Err(there_is_a_newer_one(&reading.given))
            }
            Err(Refused::HasChanged(why)) => {
                reading.turns_it_off(why).await;
                let called = &reading.given.called();
                if self.changed_skills.lock().unwrap().insert(key) {
                    let text = format!("{called} is off until you've looked at it: {why}.");
                    let told = desk.worker().record(thread, EventKind::note(text)).await;
                    log_error("couldn't say that a skill changed", told);
                }
                Err(format!(
                    "{called} is off until the person has looked at it, since {why}. Tell them, \
                     and carry on without it if you can"
                ))
            }
        }
    }
}
