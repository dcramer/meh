use super::{
    Core, Gateway, Result,
    asked::{Asked, LARGEST, refused, too_big},
    kept::{self, Source},
};
use crate::{
    mcp::{Address, Cause, Client, Place, Refusal},
    secrets::{connector_secret, connector_sign_in, signs_in},
};
use meh_link::{api::CallService, shared::McpServer};
use meh_proto::{
    extension::service_name,
    id::{ConnectorId, DeviceId, ThreadId},
    known::Known,
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const TAKES_AT_MOST: Duration = Duration::from_secs(45);
const TOOLS_HOLD_FOR: Duration = Duration::from_secs(300);
const LARGEST_INPUT: usize = 64 * 1024;
const WHERE: &str = "Settings, under Connectors";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Way {
    name: String,
    url: String,
    secrets: BTreeMap<String, String>,
    token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Call {
    tool: String,
    input: String,
}

struct Open {
    client: Client,
    tools: Vec<Value>,
    since: Instant,
}

pub struct Service {
    way: Way,
    open: tokio::sync::Mutex<Option<Open>>,
}

impl Open {
    async fn to(way: &Way) -> std::result::Result<Self, Refusal> {
        let place = Place::Web(Address {
            url: way.url.clone(),
            secrets: way.secrets.clone(),
            token: way.token.clone(),
            settings: WHERE,
        });
        let client = Client::connect(&place, None).await?;
        let tools = client.list_tools().await?.tools;
        Ok(Self {
            client,
            tools,
            since: Instant::now(),
        })
    }

    fn is_good(&self) -> bool {
        !self.client.is_closed() && self.since.elapsed() < TOOLS_HOLD_FOR
    }

    fn only_reads(&self, tool: &str) -> std::result::Result<(), Refusal> {
        let found = self.tools.iter().find(|it| it["name"] == tool);
        let found = found.ok_or_else(|| format!("it has no tool called {tool}"))?;
        if found["annotations"]["readOnlyHint"] == true {
            Ok(())
        } else {
            Err(format!("it doesn't say that {tool} only reads").into())
        }
    }
}

impl Service {
    async fn call(&self, call: &Call) -> std::result::Result<Value, Refusal> {
        let mut open = self.open.lock().await;
        let mut is_retry = false;
        loop {
            let it = match open.take().filter(Open::is_good) {
                Some(it) => it,
                None => Open::to(&self.way).await?,
            };
            let it = open.insert(it);
            it.only_reads(&call.tool)?;
            let input: Value = serde_json::from_str(&call.input).unwrap_or_default();
            let params = json!({"name": call.tool, "arguments": input});
            let answer = it.client.request("tools/call", params).await;
            if it.client.is_closed() && !is_retry {
                is_retry = true;
                continue;
            }
            return answer;
        }
    }

    async fn answer(&self, call: &Call) -> kept::Result<Arc<str>> {
        let name = &self.way.name;
        let called = tokio::time::timeout(TAKES_AT_MOST, self.call(call)).await;
        let called = called.map_err(|_| refused(format!("{name} took too long")))?;
        let said = called.and_then(what_it_said).map_err(|refusal| {
            refused(match refusal.cause {
                Cause::NotLetIn => format!("{name} doesn't let you in. Sign in again in {WHERE}"),
                _ => format!("{name}: {}", refusal.message),
            })
        })?;
        let said = said.to_string();
        if said.len() > LARGEST {
            return Err(too_big());
        }
        Ok(said.into())
    }
}

fn what_it_said(mut answer: Value) -> std::result::Result<Value, Refusal> {
    let content = answer["content"].as_array().into_iter().flatten();
    let texts = content.filter_map(|part| part["text"].as_str());
    let text = texts.collect::<Vec<_>>().join("\n");
    if answer["isError"] == true {
        return Err(text.into());
    }
    let data = answer["structuredContent"].take();
    if !data.is_null() {
        return Ok(data);
    }
    let parsed = serde_json::from_str(&text).ok();
    let parsed = parsed.filter(|it: &Value| it.is_object() || it.is_array());
    Ok(parsed.unwrap_or(Value::String(text)))
}

impl Source for Service {
    type Key = Call;
    type Value = Arc<str>;

    async fn peek(&self, calls: &[Call]) -> kept::Result<BTreeMap<Call, kept::Result<String>>> {
        let now = format!("at {}", crate::now_ms());
        let marks = calls.iter().map(|call| (call.clone(), Ok(now.clone())));
        Ok(marks.collect())
    }

    async fn read(&self, calls: &[Call]) -> kept::Result<BTreeMap<Call, kept::Result<Arc<str>>>> {
        let mut answers = BTreeMap::new();
        for call in calls {
            answers.insert(call.clone(), self.answer(call).await);
        }
        Ok(answers)
    }
}

type Held = (Way, Arc<Asked<Service>>);

#[derive(Default)]
pub struct Services(Mutex<BTreeMap<ConnectorId, Held>>);

impl Services {
    pub fn is_broken(&self) -> bool {
        let all = self.0.lock();
        all.is_ok_and(|all| all.values().any(|(_, it)| it.is_broken())) || self.0.is_poisoned()
    }

    fn at(&self, id: ConnectorId, way: Way) -> Arc<Asked<Service>> {
        let mut all = self.0.lock().unwrap();
        if let Some((was, it)) = all.get(&id)
            && *was == way
        {
            return it.clone();
        }
        let service = Service {
            way: way.clone(),
            open: tokio::sync::Mutex::default(),
        };
        let it = Arc::new(Asked::of(service));
        all.insert(id, (way, it.clone()));
        it
    }

    pub fn keep_only(&self, is_there: impl Fn(ConnectorId) -> bool) {
        self.0.lock().unwrap().retain(|id, _| is_there(*id));
    }
}

impl Core {
    fn way_to(&self, thread: ThreadId, host: &str) -> kept::Result<(ConnectorId, Way)> {
        let state = &self.index.state;
        let name = service_name(host);
        let project = self.index.threads.get(&thread).map(|it| it.project);
        let found = project.and_then(|project| state.service(project, host));
        let Some((id, connector)) = found else {
            let mut all = state.connectors.values();
            return Err(refused(
                match all.any(|it| it.server.host() == Some(host)) {
                    true => format!("this project can't use {name}, because of its group"),
                    false => format!("{name} isn't in {WHERE}"),
                },
            ));
        };
        let McpServer::Http { url, secrets, .. } = &connector.server else {
            return Err(refused(format!("{name} runs on your devices")));
        };
        if !super::sign_in::is_private(url) {
            return Err(refused(format!("{name} isn't encrypted")));
        }
        let secrets = secrets.iter().map(|(header, secret)| {
            let value = self.secret_to_lend(&connector_secret(id, secret));
            let missing = || refused(format!("{secret} isn't set. Set it in {WHERE}"));
            Ok((header.clone(), value.ok_or_else(missing)?))
        });
        let token = match signs_in(connector) {
            true => {
                let token = self.secret_to_lend(&connector_sign_in(id));
                let missing = || refused(format!("{name} isn't signed in. Sign in in {WHERE}"));
                Some(token.ok_or_else(missing)?)
            }
            false => None,
        };
        let way = Way {
            name: name.to_owned(),
            url: url.clone(),
            secrets: secrets.collect::<kept::Result<_>>()?,
            token,
        };
        Ok((id, way))
    }
}

fn call_of(tool: String, input: Map<String, Value>) -> kept::Result<Call> {
    let input = Value::Object(input).to_string();
    if input.len() > LARGEST_INPUT {
        return Err(refused("that's too much to send at once"));
    }
    Ok(Call { tool, input })
}

impl Gateway {
    #[tracing::instrument(
        name = "extension.call",
        skip_all,
        fields(meh.extension = call.by.id, meh.service = call.service, meh.tool = call.tool)
    )]
    pub async fn call_service(
        &self,
        device: DeviceId,
        thread: ThreadId,
        call: CallService,
    ) -> Result<Known<Value>> {
        self.agreed_to_ask(device, thread, Some(&call.by), &call.service)?;
        let found = {
            let core = self.core();
            let services = &self.0.services;
            services.keep_only(|id| core.index.state.connectors.contains_key(&id));
            core.way_to(thread, &call.service)
        };
        let (id, way) = found?;
        let at_most = Duration::from_secs(call.at_most_s);
        let service = self.0.services.at(id, way);
        let call = call_of(call.tool, call.input)?;
        let known = service.get(&call, at_most).await?;
        Ok(Known {
            is: serde_json::from_str(&known.is).unwrap_or_default(),
            as_of_ms: known.as_of_ms,
            trouble: known.trouble,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_comes_before_words_and_an_error_is_one() {
        let said = |answer: Value| what_it_said(answer).map_err(|it| it.message);
        let words = |text: &str| json!([{"type": "text", "text": text}]);
        let both = json!({"content": words("one"), "structuredContent": {"a": 1}});
        assert_eq!(said(both), Ok(json!({"a": 1})));
        assert_eq!(said(json!({"content": words("[1]")})), Ok(json!([1])));
        assert_eq!(said(json!({"content": words("12")})), Ok(json!("12")));
        let failed = json!({"content": words("no such project"), "isError": true});
        assert_eq!(said(failed), Err("no such project".to_owned()));
    }
}
