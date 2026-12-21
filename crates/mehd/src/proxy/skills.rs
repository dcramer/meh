use super::{At, Proxy};
use crate::{
    connectors::{Learned, given::Given},
    desk::Desk,
    log_error,
    mcp::{
        Answer,
        skills::{File, GET, SHEET, SKILLS, Served, is_a_program},
    },
};
use meh_link::shared::State;
use meh_proto::{event::EventKind, id::ThreadId, skills::short};
use serde_json::{Value, json};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

pub const TOOL: &str = "skill_read";
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const LONGEST_TEXT: usize = 100_000;
const SUM: usize = 16;

pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": "Get a skill that a connector keeps, before you follow it. Call it when a \
                        skill says so, or when the person names one you don't have. It's also \
                        saved as a file, so you can run what's in it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "skill": {
                    "type": "string",
                    "description": "Its whole name, such as sentry:debug-issue",
                },
                "file": {
                    "type": "string",
                    "description": "One of its other files. Leave it out for the skill itself",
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
    HasChanged,
    Because(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self::Because(why)
    }
}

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

fn others(its: &Served, path: &str) -> Result<String, String> {
    let all = its.files()?.into_iter().map(|file| file.path);
    let all: Vec<_> = all
        .filter(|other| other != path && other != SHEET)
        .collect();
    Ok(all.join(", "))
}

fn kept(place: &Path, file: &File) -> Option<Vec<u8>> {
    let content = fs::read(place).ok()?;
    file.is.check(&content).is_ok().then_some(content)
}

fn keep(place: &Path, content: &[u8]) -> io::Result<()> {
    fs::create_dir_all(place.parent().unwrap_or(place))?;
    let coming = place.with_extension(format!("{:x}.coming", rand::random::<u64>()));
    fs::write(&coming, content)?;
    let mode = if is_a_program(content) { 0o755 } else { 0o644 };
    fs::set_permissions(&coming, fs::Permissions::from_mode(mode))?;
    fs::rename(coming, place)
}

fn folder_in(place: &Path, its: &Served) -> Option<PathBuf> {
    let sum = its.sum()?;
    Some(place.join(format!("{}-{}", its.name(), &sum[..SUM])))
}

fn told(given: &Given, place: &Path, content: Vec<u8>, others: &str) -> String {
    let mut words = format!(
        "From the connector {}, over MCP. Saved as {}.",
        given.serving.name,
        place.display()
    );
    if !others.is_empty() {
        words.push_str(&format!(
            "\nIt also has these files, which aren't saved until you get each with {TOOL} and \
             \"file\": {others}"
        ));
    }
    match String::from_utf8(content) {
        Ok(text) if text.len() <= LONGEST_TEXT => words + "\n\n" + &text,
        Ok(_) => words + "\nIt's long, so read it there.",
        Err(_) => words + "\nIt isn't text.",
    }
}

impl Proxy {
    pub(super) async fn read_skill(&self, desk: &Desk, thread: ThreadId, params: &Value) -> Answer {
        let asked = &params["arguments"];
        let name = asked["skill"].as_str().unwrap_or_default().trim();
        let path = asked["file"].as_str().filter(|path| !path.is_empty());
        let reads = self.reads_skill(desk, thread, name, path.unwrap_or(SHEET));
        let read = timeout(ANSWERS_WITHIN, reads).await;
        let read = read.unwrap_or_else(|_| Err("the connector took too long to answer".into()));
        let (text, is_error) = match read {
            Ok(text) => (text, false),
            Err(why) => (why, true),
        };
        Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
    }

    async fn reads_skill(
        &self,
        desk: &Desk,
        thread: ThreadId,
        name: &str,
        path: &str,
    ) -> Result<String, String> {
        let name = name.trim_start_matches(['$', '/']);
        let project = desk.worker().project(thread);
        let project = project.map_err(|error| error.to_string())?;
        let given = desk.given_as(project, name);
        let given = given.ok_or_else(|| why_not(&desk.state(), name))?;
        let at = At::of(&given.serving);
        let Learned { skills, .. } = self
            .learned(desk, thread, &at)
            .await
            .map_err(|why| why.message)?;
        let known = skills.into_iter().find(|its| its.uri == given.uri);
        let known = known.filter(|its| given.is.covers(its.sum().as_deref()));
        let known = match known {
            Some(known) => Ok(known),
            None => self.asks_again(desk, thread, &given).await,
        };
        let read = match known {
            Ok(known) => match self.file_of(desk, thread, &given, &known, path).await {
                Err(Refused::HasChanged) => match self.asks_again(desk, thread, &given).await {
                    Ok(newer) => self.file_of(desk, thread, &given, &newer, path).await,
                    Err(why) => Err(why),
                },
                read => read,
            },
            Err(why) => Err(why),
        };
        match read {
            Ok(text) => {
                let key = (thread, given.called());
                self.changed_skills.lock().unwrap().remove(&key);
                Ok(text)
            }
            Err(Refused::Because(why)) => Err(why),
            Err(Refused::HasChanged) => {
                self.has_changed(desk, thread, &given).await;
                Err(format!(
                    "{} changed, so it's off until the person has looked at it. Tell them, and \
                     carry on without it if you can",
                    given.called()
                ))
            }
        }
    }

    async fn asks_again(
        &self,
        desk: &Desk,
        thread: ThreadId,
        given: &Given,
    ) -> Result<Served, Refused> {
        let at = At::of(&given.serving);
        let asked = json!({"uri": given.uri});
        let answer = self.request(desk, thread, &at, GET, asked).await;
        let mut answer = answer.map_err(|why| why.message)?;
        let its = Served::read(answer["skill"].take()).map_err(|_| Refused::HasChanged)?;
        let is_it = its.uri == given.uri && given.is.covers(its.sum().as_deref());
        is_it.then_some(its).ok_or(Refused::HasChanged)
    }

    async fn file_of(
        &self,
        desk: &Desk,
        thread: ThreadId,
        given: &Given,
        its: &Served,
        path: &str,
    ) -> Result<String, Refused> {
        let files = its.files()?;
        let others = others(its, path)?;
        let file = files.iter().find(|file| file.path == path);
        let file = file.ok_or_else(|| format!("it has no {path}. It has {SHEET}, {others}"))?;
        let place = desk.place_of_served(&given.serving);
        let place = place.map_err(|error| error.to_string())?;
        let folder = folder_in(&place, its).ok_or(Refused::HasChanged)?;
        let place = folder.join(&file.path);
        let content = match kept(&place, file) {
            Some(content) => content,
            None => {
                let at = At::of(&given.serving);
                let asked = json!({"uri": file.is.uri});
                let asked = self.request(desk, thread, &at, "resources/read", asked);
                let answer = asked.await.map_err(|why| why.message)?;
                let content = file.is.read_from(&answer);
                let content = content.map_err(|_| Refused::HasChanged)?;
                keep(&place, &content).map_err(|error| error.to_string())?;
                content
            }
        };
        if file.is.uri == its.uri {
            let sheet = std::str::from_utf8(&content).map_err(|_| "it isn't text".to_owned())?;
            its.check_sheet(sheet)?;
        }
        let others = if path == SHEET { others } else { String::new() };
        Ok(told(given, &place, content, &others))
    }

    async fn has_changed(&self, desk: &Desk, thread: ThreadId, given: &Given) {
        let at = At::of(&given.serving);
        self.works(thread, Self::look_up(desk.clone(), thread, at));
        let key = (thread, given.called());
        if self.changed_skills.lock().unwrap().insert(key) {
            let text = format!(
                "{} changed, so it's off until you've looked at it.",
                given.called()
            );
            let told = desk.worker().record(thread, EventKind::note(text)).await;
            log_error("couldn't say that a skill changed", told);
        }
    }
}
