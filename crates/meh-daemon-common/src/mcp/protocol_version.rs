use super::{
    APPS, Cause, Elicitation, Link, PAGE, Place, Refusal, STOPPED, TOO_LONG, Trouble,
    events::{self, EVENTS},
    header_mapping,
    redaction::Hidden,
    skills::SKILLS,
};
use crate::rpc;
use meh_cards::card_meta::{CARD, LARGEST_FILE};
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{pin::pin, time::Duration};
use tokio::time::{sleep, timeout};

const NEWEST: &str = "2026-07-28";
const OFFERED: &str = "2025-06-18";
const WITH_A_HANDSHAKE: [&str; 4] = ["2025-11-25", OFFERED, "2025-03-26", "2024-11-05"];
const STARTING: Duration = Duration::from_secs(120);
const PROBING: Duration = Duration::from_secs(5);
pub const GREETING: Duration = Duration::from_secs(95);
const ANSWERING: Duration = Duration::from_secs(10);
const A_MOMENT: Duration = Duration::from_secs(1);
const OF_THE_PROTOCOL: &str = "io.modelcontextprotocol/";
pub const HEADERS_DIFFER: i64 = -32020;
const NEEDS_MORE_OF_US: i64 = -32021;
const UNKNOWN_VERSION: i64 = -32022;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Era {
    Handshake,
    Stateless,
}

pub struct Speaks {
    pub era: Era,
    version: Option<String>,
}

pub struct Greeted {
    pub speaks: Speaks,
    pub hello: Value,
}

enum Greeting {
    Done(Greeted),
    Refused(Trouble),
    Failed(Trouble),
}

enum Probed {
    Stateless(Greeted),
    Refused(Trouble),
    Handshake,
}

pub async fn greet(place: &Place, known: Option<Era>) -> Result<(Link, Greeted), Trouble> {
    if known == Some(Era::Handshake) {
        return greet_before_asking(place).await;
    }
    let link = Link::open(place).await?;
    let why = match ask_before_greeting(&link).await {
        Greeting::Done(greeted) => return Ok((link, greeted)),
        Greeting::Refused(why) => return Err(link.end_after(why).await),
        Greeting::Failed(why) => why,
    };
    match link {
        Link::Web(_) => Err(why),
        Link::Program(broken_by_the_question) => {
            broken_by_the_question.end().await;
            greet_before_asking(place).await
        }
    }
}

async fn greet_before_asking(place: &Place) -> Result<(Link, Greeted), Trouble> {
    let link = Link::open(place).await?;
    let greeted = timeout(STARTING, greet_and_only_ask_if_refused(&link)).await;
    match greeted.unwrap_or_else(|_| Err(TOO_LONG.into())) {
        Ok(greeted) => Ok((link, greeted)),
        Err(why) => Err(link.end_after(why).await),
    }
}

async fn greet_and_only_ask_if_refused(link: &Link) -> Result<Greeted, Trouble> {
    let why = match shake_hands(link).await {
        Ok(greeted) => return Ok(greeted),
        Err(why) => why,
    };
    let speaks = Speaks::newest();
    let question = speaks.send(
        link,
        "server/discover",
        json!({}),
        None,
        Elicitation::default(),
    );
    let answer = timeout(ANSWERING, question).await;
    match answer.map_or(Probed::Handshake, read_probe) {
        Probed::Stateless(greeted) => Ok(greeted),
        Probed::Refused(why) => Err(why),
        Probed::Handshake => Err(why),
    }
}

async fn ask_before_greeting(link: &Link) -> Greeting {
    let speaks = Speaks::newest();
    let mut question = pin!(speaks.send(
        link,
        "server/discover",
        json!({}),
        None,
        Elicitation::default()
    ));
    let mut stopped = pin!(stops(link));
    let in_time = tokio::select! {
        biased;
        answer = &mut question => Some(answer),
        () = &mut stopped => return Greeting::Failed(stopped_early()),
        () = sleep(PROBING) => None,
    };
    let mut is_unanswered = in_time.is_none();
    match in_time.map_or(Probed::Handshake, read_probe) {
        Probed::Stateless(greeted) => return Greeting::Done(greeted),
        Probed::Refused(why) => return Greeting::Refused(why),
        Probed::Handshake => {}
    }
    let limit = match link {
        Link::Program(_) => GREETING,
        Link::Web(_) => STARTING - PROBING,
    };
    let mut handshake = pin!(shake_hands(link));
    let mut too_long = pin!(sleep(limit));
    let why = loop {
        tokio::select! {
            biased;
            answer = &mut question, if is_unanswered => {
                is_unanswered = false;
                if let Probed::Stateless(greeted) = read_probe(answer) {
                    return Greeting::Done(greeted);
                }
            }
            greeted = &mut handshake => match greeted {
                Ok(greeted) => return Greeting::Done(greeted),
                Err(why) => break why,
            },
            () = &mut stopped => return Greeting::Failed(stopped_early()),
            () = &mut too_long => return Greeting::Failed(TOO_LONG.into()),
        }
    };
    if is_unanswered
        && let Ok(answer) = timeout(A_MOMENT, question).await
        && let Probed::Stateless(greeted) = read_probe(answer)
    {
        return Greeting::Done(greeted);
    }
    Greeting::Failed(why)
}

fn stopped_early() -> Trouble {
    Refusal::because(Cause::Down, STOPPED.to_owned()).into()
}

async fn stops(link: &Link) {
    match link {
        Link::Program(program) => {
            program.exits().await;
            sleep(A_MOMENT).await;
        }
        Link::Web(_) => std::future::pending().await,
    }
}

async fn shake_hands(link: &Link) -> Result<Greeted, Trouble> {
    let mut speaks = Speaks {
        era: Era::Handshake,
        version: None,
    };
    let asked = json!({
        "protocolVersion": OFFERED,
        "capabilities": capabilities(),
        "clientInfo": who_we_are(),
    });
    let hello = speaks
        .send(link, "initialize", asked, None, Elicitation::default())
        .await?;
    speaks.version = hello["protocolVersion"].as_str().map(str::to_owned);
    match link {
        Link::Program(program) => program.notify("notifications/initialized", json!({}))?,
        Link::Web(web) => {
            let headers = speaks.headers("notifications/initialized", &Value::Null, None)?;
            web.notify(headers, "notifications/initialized").await?;
        }
    }
    Ok(Greeted { speaks, hello })
}

fn read_probe(probed: Result<Value, Trouble>) -> Probed {
    let versions = match &probed {
        Ok(hello) => &hello["supportedVersions"],
        Err(why) if why.refusal.code == UNKNOWN_VERSION => &why.data["supported"],
        Err(why) if is_only_said_by_newer_servers(why.refusal.code) => &Value::Null,
        Err(_) => return Probed::Handshake,
    };
    let versions: Vec<_> = versions.as_array().into_iter().flatten().collect();
    match probed {
        Ok(hello) if versions.iter().any(|version| *version == NEWEST) => {
            Probed::Stateless(Greeted {
                speaks: Speaks::newest(),
                hello,
            })
        }
        Ok(_) if versions.is_empty() => Probed::Handshake,
        _ if versions
            .iter()
            .any(|version| WITH_A_HANDSHAKE.iter().any(|ours| *version == ours)) =>
        {
            Probed::Handshake
        }
        Err(why) if versions.is_empty() || versions.iter().any(|version| *version == NEWEST) => {
            Probed::Refused(why)
        }
        _ => {
            let versions = versions.iter().filter_map(|version| version.as_str());
            let versions: Vec<_> = versions.filter(|version| is_a_date(version)).collect();
            let versions = match versions[..] {
                [] => "in another version".to_owned(),
                _ => versions.join(" and "),
            };
            Probed::Refused(
                format!("it only supports MCP {versions}, which meh doesn't support").into(),
            )
        }
    }
}

fn is_a_date(version: &str) -> bool {
    version.len() == NEWEST.len() && version.chars().all(|c| c.is_ascii_digit() || c == '-')
}

fn is_only_said_by_newer_servers(code: i64) -> bool {
    matches!(code, HEADERS_DIFFER | NEEDS_MORE_OF_US | UNKNOWN_VERSION)
}

fn capabilities() -> Value {
    json!({"elicitation": {"form": {}}, "extensions": {
        APPS: {"mimeTypes": [PAGE]},
        CARD: {"largestFile": LARGEST_FILE},
        SKILLS: {},
        EVENTS: {},
    }})
}

fn who_we_are() -> Value {
    json!({"name": "meh", "version": meh_link::release::VERSION})
}

impl Speaks {
    fn newest() -> Self {
        Self {
            era: Era::Stateless,
            version: Some(NEWEST.to_owned()),
        }
    }

    pub async fn send(
        &self,
        link: &Link,
        method: &str,
        params: Value,
        described: Option<&Value>,
        elicitation: Elicitation,
    ) -> Result<Value, Trouble> {
        super::check(&params)?;
        let mut params = self.with_our_protocol(params);
        let handshake = self.era == Era::Handshake;
        let handler = if handshake {
            elicitation.clone()
        } else {
            Elicitation::default()
        };
        for round in 0..=16 {
            let sent = match link {
                Link::Program(program) => {
                    program
                        .request(method, params.clone(), handshake.then_some(&handler))
                        .await
                }
                Link::Web(web) => {
                    let headers = self.headers(method, &params, described)?;
                    let stop = handshake && method != "initialize";
                    Box::pin(web.request(headers, method, params.clone(), stop, &handler)).await
                }
            };
            let mut result = sent?;
            if handshake || result["resultType"] != "input_required" {
                return self.read(result);
            }
            let Some(requests) = result["inputRequests"].as_object() else {
                return self.read(result);
            };
            if round == 16 {
                return Err("it asked for input too many times".into());
            }
            if method != "tools/call"
                || requests.is_empty()
                || requests
                    .values()
                    .any(|one| one["method"] != "elicitation/create")
                || result
                    .get("requestState")
                    .is_some_and(|state| !state.is_string())
            {
                return self.read(result);
            }
            let mut responses = json!({});
            for (key, request) in requests {
                let response = elicitation.request(request["params"].clone()).await;
                if response["action"] == "cancel" {
                    return Err(Trouble::no_answer("the tool call was cancelled"));
                }
                responses[key] = response;
            }
            params["inputResponses"] = responses;
            if let Some(state) = result.get_mut("requestState") {
                params["requestState"] = state.take();
            } else if let Some(all) = params.as_object_mut() {
                all.remove("requestState");
            }
        }
        unreachable!()
    }

    pub async fn end(&self, link: &Link) {
        if let (Link::Web(web), Ok(headers)) = (link, self.with_version()) {
            web.end(headers).await;
        }
        link.end().await;
    }

    fn with_our_protocol(&self, mut params: Value) -> Value {
        if self.era == Era::Stateless {
            let ours = [
                ("protocolVersion", json!(self.version)),
                ("clientInfo", who_we_are()),
                ("clientCapabilities", capabilities()),
            ];
            for (key, value) in ours {
                params["_meta"][format!("{OF_THE_PROTOCOL}{key}")] = value;
            }
        }
        params
    }

    fn with_version(&self) -> Result<HeaderMap, Trouble> {
        let mut headers = HeaderMap::new();
        if let Some(version) = &self.version {
            let version = HeaderValue::try_from(version);
            let version = version.map_err(|_| "its MCP version is invalid")?;
            headers.insert("MCP-Protocol-Version", version);
        }
        Ok(headers)
    }

    fn headers(
        &self,
        method: &str,
        params: &Value,
        described: Option<&Value>,
    ) -> Result<HeaderMap, Trouble> {
        let mut headers = self.with_version()?;
        if self.era == Era::Handshake {
            return Ok(headers);
        }
        headers.insert("Mcp-Method", header_mapping::encoded(method));
        let subject = match method {
            "tools/call" | "prompts/get" => params["name"].as_str(),
            "resources/read" => params["uri"].as_str(),
            its if events::is_about_an_event(its) => params["name"].as_str(),
            _ => None,
        };
        if let Some(subject) = subject {
            headers.insert("Mcp-Name", header_mapping::encoded(subject));
        }
        if let Some(described) = described {
            headers.extend(header_mapping::headers(described, &params["arguments"])?);
        }
        Ok(headers)
    }

    fn read(&self, mut result: Value) -> Result<Value, Trouble> {
        if !result.is_object() && !result.is_null() {
            return Err("its result isn't an object".into());
        }
        let Some(all) = result
            .as_object_mut()
            .filter(|_| self.era == Era::Stateless)
        else {
            return Ok(result);
        };
        match all.remove("resultType") {
            None => {}
            Some(kind) if kind == "complete" => {}
            Some(kind) if kind == "input_required" => {
                let wanted = all.get("inputRequests").and_then(Value::as_object);
                let wanted = wanted.into_iter().flat_map(|all| all.values());
                let wanted: Vec<_> = wanted.filter_map(|one| one["method"].as_str()).collect();
                let wanted = match wanted[..] {
                    [] => "to be asked again".to_owned(),
                    _ => wanted.join(" and "),
                };
                return Err(format!("it requires input that meh doesn't support: {wanted}").into());
            }
            Some(kind) => {
                return Err(format!("it returned an unsupported result type: {kind}").into());
            }
        }
        if let Some(meta) = all.get_mut("_meta").and_then(Value::as_object_mut) {
            let who = meta.remove(&format!("{OF_THE_PROTOCOL}serverInfo"));
            let is_empty = meta.is_empty();
            if is_empty {
                all.remove("_meta");
            }
            if let Some(who) = who
                && all.contains_key("supportedVersions")
            {
                all.insert("serverInfo".to_owned(), who);
            }
        }
        Ok(result)
    }

    pub fn listen_for_new_tools(&self, link: &Link, hello: &Value) {
        let Link::Program(program) = link else {
            return;
        };
        if self.era == Era::Stateless && hello["capabilities"]["tools"]["listChanged"] == true {
            let wanted = json!({"notifications": {"toolsListChanged": true}});
            program.listen(self.with_our_protocol(wanted));
        }
    }

    pub fn fresh_for_ms(&self, result: &Value) -> Option<u64> {
        let said = result["ttlMs"].as_u64().unwrap_or(0);
        (self.era == Era::Stateless).then_some(said)
    }

    pub fn puts_parameters_in_headers(&self) -> bool {
        self.era == Era::Stateless
    }

    pub fn is_out_of_date(&self, why: &Trouble) -> bool {
        let code = why.refusal.code;
        match self.era {
            Era::Handshake => is_only_said_by_newer_servers(code),
            Era::Stateless if code == UNKNOWN_VERSION => true,
            Era::Stateless => {
                let turned_away = matches!(why.status, Some(400 | 404 | 405));
                let has_a_meaning = is_only_said_by_newer_servers(code)
                    || events::is_a_code_of_events(code)
                    || matches!(code, -32700 | -32603..=-32600);
                turned_away && !(why.is_from_the_server && has_a_meaning)
            }
        }
    }
}

impl Trouble {
    pub fn for_whoever_asked(self, hidden: &Hidden) -> Refusal {
        let mut refusal = self.refusal;
        refusal.message = hidden.out_of(&refusal.message);
        if is_only_said_by_newer_servers(refusal.code) {
            refusal.code = rpc::INTERNAL;
        }
        if self.is_from_the_server && refusal.cause == Cause::Other {
            refusal.cause = Cause::Answered;
        }
        refusal
    }
}
