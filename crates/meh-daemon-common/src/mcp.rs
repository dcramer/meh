use crate::rpc;
use meh_link::dns_guard::{was_kept_from_cloud_metadata, was_kept_from_nearby};
use protocol_version::{Greeted, Speaks};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub mod events;
mod header_mapping;
mod http;
mod json_limits;
mod prompts;
mod protocol_version;
mod redaction;
pub mod skills;
mod stderr_tail;
mod stdio;
#[cfg(test)]
mod tests;

pub use http::{Address, BEARER, Room, Token, answer_of_the_gateway, gateway_lost, gateway_reply};
pub use protocol_version::Era;
pub use redaction::Hidden;
pub use stderr_tail::Words;
pub use stdio::{Program, Run, Start};

const APPS: &str = "io.modelcontextprotocol/ui";
pub const PAGE: &str = "text/html;profile=mcp-app";
#[cfg(any(test, feature = "test"))]
pub const TEST_MCP_SERVER_SCRIPT: &str = include_str!("../tests/data/mcp.sh");

#[cfg(any(test, feature = "test"))]
pub fn test_mcp_server_script_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../meh-daemon-common/tests/data/mcp.sh")
}

const PASSED_ON: [&str; 7] = [
    "resources/list",
    "resources/templates/list",
    "resources/read",
    "prompts/list",
    "prompts/get",
    "completion/complete",
    skills::GET,
];

const LARGEST_ANSWER: usize = 32 * 1024 * 1024;
const STOPPED: &str = "it stopped";
const NO_REASON: &str = "it returned an error without a reason";
const TOO_LONG: &str = "it took too long";
const TOO_LARGE: &str = "its response was over the 32 MB limit";

const MAY_HAVE_HAPPENED: &str = "It may have happened anyway, so check before you call it again";

type Elicit = dyn Fn(Value) -> meh_harness::Work<Value> + Send + Sync;

#[derive(Clone, Default)]
pub struct Elicitation(Option<Arc<Elicit>>);

impl Elicitation {
    pub fn new<F: Future<Output = Value> + Send + 'static>(
        ask: impl Fn(Value) -> F + Send + Sync + 'static,
    ) -> Self {
        Self(Some(Arc::new(move |params| Box::pin(ask(params)))))
    }

    async fn request(&self, params: Value) -> Value {
        match &self.0 {
            Some(ask) => ask(params).await,
            None => meh_harness::elicitation::decline_result(),
        }
    }
}

pub type Answer = Result<Value, Refusal>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    NotLetIn,
    NoProgram,
    Down,
    Answered,
    Ended,
    #[default]
    Other,
}

impl Cause {
    pub fn says_it_works(self) -> Option<bool> {
        match self {
            Self::Answered => Some(true),
            Self::NotLetIn | Self::NoProgram | Self::Down => Some(false),
            Self::Ended | Self::Other => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
    pub cause: Cause,
    pub printed: String,
    pub wants_a_new_greeting: bool,
    pub may_have_happened: bool,
    pub was_kept_from_nearby: bool,
    pub retry_after: Option<Duration>,
}

impl Refusal {
    pub fn not_connected(host: &str, why: &(dyn std::error::Error + 'static)) -> Self {
        let was_kept_from_nearby = was_kept_from_nearby(why);
        let message = match was_kept_from_nearby {
            true => {
                format!("{host} now points to your gateway's local network, so meh didn't connect")
            }
            false if was_kept_from_cloud_metadata(why) => format!(
                "{host} leads to where a cloud keeps a machine's own keys, and meh never connects \
                 there"
            ),
            false => format!("couldn't reach {host}"),
        };
        Self {
            was_kept_from_nearby,
            ..Self::because(Cause::Down, message)
        }
    }

    fn because(cause: Cause, message: String) -> Self {
        Self {
            cause,
            ..message.into()
        }
    }

    pub fn not_let_in(message: String) -> Self {
        Self::because(Cause::NotLetIn, message)
    }

    pub fn no_answer(message: &str) -> Self {
        Self {
            may_have_happened: true,
            ..message.into()
        }
    }

    pub fn for_whoever_called(mut self) -> Self {
        if std::mem::take(&mut self.may_have_happened) {
            self.message = format!("{}. {MAY_HAVE_HAPPENED}", self.message);
        }
        self
    }

    pub fn to_send(self) -> Value {
        let Self {
            code,
            message,
            cause,
            ..
        } = self.for_whoever_called();
        json!({"code": code, "message": message, "data": {"cause": cause}})
    }

    pub fn took_too_long(printed: String) -> Self {
        Self {
            printed,
            ..Self::because(Cause::Down, TOO_LONG.to_owned())
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self {
            code: rpc::INTERNAL,
            message,
            cause: Cause::default(),
            printed: String::new(),
            wants_a_new_greeting: false,
            may_have_happened: false,
            was_kept_from_nearby: false,
            retry_after: None,
        }
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

struct Trouble {
    refusal: Refusal,
    data: Box<Value>,
    status: Option<u16>,
    is_from_the_server: bool,
    may_have_happened: bool,
}

impl Trouble {
    fn no_answer(refusal: impl Into<Refusal>) -> Self {
        Self {
            may_have_happened: true,
            ..Self::from(refusal)
        }
    }
}

impl<T: Into<Refusal>> From<T> for Trouble {
    fn from(refusal: T) -> Self {
        Self {
            refusal: refusal.into(),
            data: Box::default(),
            status: None,
            is_from_the_server: false,
            may_have_happened: false,
        }
    }
}

pub fn is_passed_on(method: &str) -> bool {
    PASSED_ON.contains(&method)
}

pub fn check(params: &Value) -> Result<(), Refusal> {
    let is_one = |part: &Value| part.is_object() || part.is_null();
    let what = match (is_one(params), is_one(&params["_meta"])) {
        (true, true) => return Ok(()),
        (false, _) => "params",
        (true, false) => "_meta",
    };
    Err(Refusal {
        code: rpc::INVALID_PARAMS,
        ..format!("{what} has to be an object").into()
    })
}

pub enum Place {
    Program(Start),
    Web(Address),
}

impl Place {
    fn credentials(&self) -> Hidden {
        match self {
            Self::Program(_) => Hidden::default(),
            Self::Web(address) => address.credentials(),
        }
    }
}

enum Link {
    Program(stdio::Program),
    Web(http::Web),
}

impl Link {
    async fn open(place: &Place) -> Result<Self, Refusal> {
        Ok(match place {
            Place::Program(start) => Self::Program(stdio::Program::start(start).await?),
            Place::Web(address) => Self::Web(http::Web::new(address)?),
        })
    }

    async fn end(&self) {
        if let Self::Program(program) = self {
            program.end().await;
        }
    }

    async fn end_after(&self, why: Trouble) -> Trouble {
        match self {
            Self::Program(program) => program.end_after(why).await,
            Self::Web(_) => why,
        }
    }
}

pub struct Listed {
    pub tools: Vec<Value>,
    pub fresh_for_ms: Option<u64>,
    pub skills: Option<skills::Found>,
    pub events: Option<Vec<events::EventDescriptor>>,
}

pub struct Client {
    hidden: Hidden,
    credentials: Hidden,
    link: Link,
    speaks: Speaks,
    is_out_of_date: AtomicBool,
    hello: Value,
    tools: Mutex<Option<Vec<Value>>>,
    events: Mutex<Vec<Value>>,
}

struct UnseenChange<'a>(Option<&'a Client>);

impl Drop for UnseenChange<'_> {
    fn drop(&mut self) {
        if let Some(client) = self.0 {
            client.set_tools_changed(true);
        }
    }
}

impl Client {
    pub async fn connect(
        place: &Place,
        hidden: Hidden,
        known: Option<Era>,
    ) -> Result<Self, Refusal> {
        let greeted = protocol_version::greet(place, known).await;
        let (link, Greeted { speaks, mut hello }) =
            greeted.map_err(|why| why.for_whoever_asked(&hidden))?;
        speaks.listen_for_new_tools(&link, &hello);
        let credentials = place.credentials();
        credentials.leave(&mut hello);
        Ok(Self {
            hidden,
            credentials,
            link,
            speaks,
            is_out_of_date: AtomicBool::new(false),
            hello,
            tools: Mutex::default(),
            events: Mutex::default(),
        })
    }

    pub fn hello(&self) -> &Value {
        &self.hello
    }

    pub fn era(&self) -> Era {
        self.speaks.era
    }

    pub async fn request(&self, method: &str, params: Value) -> Answer {
        self.request_with(method, params, Elicitation::default())
            .await
    }

    pub async fn request_with(
        &self,
        method: &str,
        params: Value,
        elicitation: Elicitation,
    ) -> Answer {
        let prompted = Arc::new(AtomicBool::new(false));
        let hidden = self.hidden.clone();
        let invoked = prompted.clone();
        let elicitation = Elicitation::new(move |mut form| {
            invoked.store(true, Ordering::Relaxed);
            hidden.leave(&mut form);
            let handler = elicitation.clone();
            async move { handler.request(form).await }
        });
        let mut answer = self.ask(method, params.clone(), elicitation.clone()).await;
        let headers_differ = |why: &Trouble| why.refusal.code == protocol_version::HEADERS_DIFFER;
        if answer.as_ref().is_err_and(headers_differ) && !prompted.load(Ordering::Relaxed) {
            match method {
                "tools/call" => drop(self.list_tools().await?),
                its if events::is_about_an_event(its) => drop(self.list_events().await?),
                _ => return answer.map_err(|why| why.for_whoever_asked(&self.hidden)),
            }
            answer = self.ask(method, params, elicitation).await;
        }
        answer.map_err(|why| {
            let may_have_happened = method == "tools/call" && why.may_have_happened;
            let mut refusal = why.for_whoever_asked(&self.hidden);
            refusal.may_have_happened = may_have_happened;
            if prompted.load(Ordering::Relaxed) {
                refusal.wants_a_new_greeting = false;
            }
            refusal
        })
    }

    async fn ask(
        &self,
        method: &str,
        params: Value,
        elicitation: Elicitation,
    ) -> Result<Value, Trouble> {
        let described = self.described(method, &params["name"]);
        let sent = self
            .speaks
            .send(&self.link, method, params, described.as_ref(), elicitation);
        let answer = sent.await.map(|mut answer| {
            self.credentials.leave(&mut answer);
            answer
        });
        answer.map_err(|mut why| {
            if self.speaks.is_out_of_date(&why) {
                self.is_out_of_date.store(true, Ordering::Relaxed);
                why.refusal.wants_a_new_greeting = true;
            }
            why
        })
    }

    fn puts_parameters_in_headers(&self) -> bool {
        matches!(self.link, Link::Web(_)) && self.speaks.puts_parameters_in_headers()
    }

    fn described(&self, method: &str, name: &Value) -> Option<Value> {
        if !self.puts_parameters_in_headers() {
            return None;
        }
        let called = |its: &&Value| its["name"] == *name;
        match method {
            "tools/call" => {
                let tools = self.tools.lock().unwrap();
                tools.iter().flatten().find(called).cloned()
            }
            its if events::is_about_an_event(its) => {
                let events = self.events.lock().unwrap();
                events.iter().find(called).cloned()
            }
            _ => None,
        }
    }

    pub fn known_tools(&self) -> Option<Vec<Value>> {
        let known = self.tools.lock().unwrap().clone();
        known.filter(|_| !self.tools_changed())
    }

    pub fn tools_changed(&self) -> bool {
        matches!(&self.link, Link::Program(program) if program.tools_changed())
    }

    fn set_tools_changed(&self, changed: bool) {
        if let Link::Program(program) = &self.link {
            program.set_tools_changed(changed);
        }
    }

    pub async fn list_tools(&self) -> Result<Listed, Refusal> {
        let mut unseen = UnseenChange(self.tools_changed().then_some(self));
        self.set_tools_changed(false);
        let mut listed = self.list_every_page().await?;
        unseen.0 = None;
        let mut its = skills::Listing::of(&self.hello);
        while let Some(params) = its.asks() {
            let answer = self.ask(skills::LIST, params, Elicitation::default()).await;
            its.hears(answer.map_err(|why| why.for_whoever_asked(&self.hidden)));
        }
        listed.skills = its.found();
        Ok(listed)
    }

    pub async fn list_events(&self) -> Result<Vec<events::EventDescriptor>, Refusal> {
        if !events::are_served(&self.hello) {
            return Ok(vec![]);
        }
        let (mut listing, mut next) = (events::Listing::default(), Some(json!({})));
        while let Some(params) = next {
            let page = self.ask(events::LIST, params, Elicitation::default()).await;
            next = listing.reads(page.map_err(|why| why.for_whoever_asked(&self.hidden))?)?;
        }
        let listed = listing.ends();
        *self.events.lock().unwrap() = listed.iter().map(|event| event.as_tool()).collect();
        Ok(listed)
    }

    async fn list_every_page(&self) -> Result<Listed, Refusal> {
        let (mut tools, mut size, mut values, mut cursor) = (vec![], 0, 0, Value::Null);
        let mut fresh_for_ms: Option<u64> = None;
        for _ in 0..100 {
            let params = if cursor.is_null() {
                json!({})
            } else {
                json!({"cursor": cursor})
            };
            let reply = self.ask("tools/list", params, Elicitation::default()).await;
            let mut reply = reply.map_err(|why| why.for_whoever_asked(&self.hidden))?;
            let its = self.speaks.fresh_for_ms(&reply);
            fresh_for_ms = fresh_for_ms.into_iter().chain(its).min();
            if let Value::Array(more) = reply["tools"].take() {
                for tool in &more {
                    let tool = tool.to_string();
                    size += tool.len();
                    values += json_limits::count(tool.as_bytes())?;
                }
                tools.extend(more);
            }
            if size > LARGEST_ANSWER {
                return Err(TOO_LARGE.into());
            }
            if values > json_limits::MOST {
                return Err(json_limits::TOO_MANY.into());
            }
            cursor = reply["nextCursor"].take();
            if !cursor.is_string() {
                break;
            }
        }
        if self.puts_parameters_in_headers() {
            tools.retain(|tool| {
                let checked = header_mapping::check(tool);
                if let Err(why) = &checked {
                    tracing::warn!(
                        target: meh_telemetry::OTHERS,
                        "a tool is left out, {}: its x-mcp-header {why}",
                        tool["name"]
                    );
                }
                checked.is_ok()
            });
        }
        *self.tools.lock().unwrap() = Some(tools.clone());
        Ok(Listed {
            tools,
            fresh_for_ms,
            skills: None,
            events: None,
        })
    }

    pub async fn end(&self) {
        self.speaks.end(&self.link).await;
    }

    pub fn has_a_session(&self) -> bool {
        matches!(&self.link, Link::Web(web) if web.has_a_session())
    }

    pub fn is_closed(&self) -> bool {
        match &self.link {
            Link::Program(program) => program.is_closed() || self.should_greet_again(),
            Link::Web(_) => self.should_greet_again(),
        }
    }

    fn should_greet_again(&self) -> bool {
        let has_forgotten_us = matches!(&self.link, Link::Web(web) if web.is_lost());
        has_forgotten_us || self.is_out_of_date.load(Ordering::Relaxed)
    }

    pub fn use_token(&self, token: Option<Token>) {
        if let Some(token) = &token {
            for sent in token.as_its_sent() {
                self.hidden.also(&sent);
                self.credentials.also(&sent);
            }
        }
        if let Link::Web(web) = &self.link {
            web.use_token(token);
        }
    }
}
