use crate::rpc;
use era::{Greeted, Speaks};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

mod era;
mod hidden;
mod http;
mod last_words;
mod mirrored;
pub mod skills;
mod stdio;
#[cfg(test)]
mod tests;
mod values;

pub use era::Era;
pub use hidden::Hidden;
pub use http::{
    Address, BEARER, Room, Token, answer_of_the_gateway, gateway_lost, is_about_the_gateway,
    same_place_only,
};
pub use last_words::{Words, shortened};
pub use stdio::{Program, Run, Start};

const APPS: &str = "io.modelcontextprotocol/ui";
pub const PAGE: &str = "text/html;profile=mcp-app";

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
const NO_REASON: &str = "it refused without saying why";
const TOO_LONG: &str = "it took too long";
const TOO_LARGE: &str = "it sent more than 32 MB at once, which meh doesn't take";

const MAY_HAVE_HAPPENED: &str = "It may have happened anyway, so check before you call it again";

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
}

impl Refusal {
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
    fn open(place: &Place) -> Result<Self, Refusal> {
        Ok(match place {
            Place::Program(start) => Self::Program(stdio::Program::start(start)?),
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
}

pub struct Client {
    hidden: Hidden,
    credentials: Hidden,
    link: Link,
    speaks: Speaks,
    is_out_of_date: AtomicBool,
    hello: Value,
    tools: Mutex<Option<Vec<Value>>>,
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
        let greeted = era::greet(place, known).await;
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
        })
    }

    pub fn hello(&self) -> &Value {
        &self.hello
    }

    pub fn era(&self) -> Era {
        self.speaks.era
    }

    pub async fn request(&self, method: &str, params: Value) -> Answer {
        let mut answer = self.ask(method, params.clone()).await;
        let headers_differ = |why: &Trouble| why.refusal.code == era::HEADERS_DIFFER;
        if method == "tools/call" && answer.as_ref().is_err_and(headers_differ) {
            self.list_tools().await?;
            answer = self.ask(method, params).await;
        }
        answer.map_err(|why| {
            let may_have_happened = method == "tools/call" && why.may_have_happened;
            Refusal {
                may_have_happened,
                ..why.for_whoever_asked(&self.hidden)
            }
        })
    }

    async fn ask(&self, method: &str, params: Value) -> Result<Value, Trouble> {
        let tool = (method == "tools/call" && self.puts_parameters_in_headers())
            .then(|| self.tool(&params["name"]))
            .flatten();
        let sent = self.speaks.send(&self.link, method, params, tool.as_ref());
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

    fn tool(&self, name: &Value) -> Option<Value> {
        let tools = self.tools.lock().unwrap();
        let mut tools = tools.iter().flatten();
        tools.find(|tool| tool["name"] == *name).cloned()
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
            let answer = self.ask(skills::LIST, params).await;
            its.hears(answer.map_err(|why| why.for_whoever_asked(&self.hidden)));
        }
        listed.skills = its.found();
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
            let reply = self.ask("tools/list", params).await;
            let mut reply = reply.map_err(|why| why.for_whoever_asked(&self.hidden))?;
            let its = self.speaks.fresh_for_ms(&reply);
            fresh_for_ms = fresh_for_ms.into_iter().chain(its).min();
            if let Value::Array(more) = reply["tools"].take() {
                for tool in &more {
                    let tool = tool.to_string();
                    size += tool.len();
                    values += values::count(tool.as_bytes())?;
                }
                tools.extend(more);
            }
            if size > LARGEST_ANSWER {
                return Err(TOO_LARGE.into());
            }
            if values > values::MOST {
                return Err(values::TOO_MANY.into());
            }
            cursor = reply["nextCursor"].take();
            if !cursor.is_string() {
                break;
            }
        }
        if self.puts_parameters_in_headers() {
            tools.retain(|tool| {
                let checked = mirrored::check(tool);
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
