use super::{
    At, Proxy, agents_side, as_objects,
    instructions::{self, Said},
    is_for, names,
};
use crate::{
    connectors::{Learned, Source},
    desk::Desk,
    mcp::{Answer, Refusal},
    rpc,
};
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};
use tracing::Instrument;

pub const CONNECTORS: &str = "connectors";
const STARTS_WITHIN: Duration = Duration::from_secs(60);
const LISTS_WITHIN: Duration = Duration::from_secs(30);
const MOST_PAGES: usize = 100;
const LISTED: [(&str, &str, &str); 2] = [
    ("resources/list", "resources", "uri"),
    (
        "resources/templates/list",
        "resourceTemplates",
        "uriTemplate",
    ),
];

pub type Started = Arc<tokio::sync::OnceCell<Arc<Together>>>;

#[derive(PartialEq)]
pub struct Together {
    hello: Value,
    parts: Vec<Part>,
    tools: Vec<Named>,
}

#[derive(PartialEq)]
struct Part {
    at: At,
    scheme: String,
    can: Value,
}

#[derive(PartialEq)]
struct Named {
    name: String,
    part: usize,
    is: Value,
}

struct Called<'a> {
    part: &'a Part,
    name: Value,
    tool: Option<&'a Value>,
}

impl Together {
    fn of(all: Vec<(At, Learned)>) -> Self {
        let said = all.iter().map(|(at, its)| Said {
            name: &at.name,
            prefix: names::prefix(&at.name),
            words: its.hello["instructions"].as_str().unwrap_or_default(),
        });
        let instructions = instructions::together(&said.collect::<Vec<_>>());
        let mut capabilities = Map::from_iter([("tools".to_owned(), json!({}))]);
        let (mut parts, mut tools) = (vec![], vec![]);
        let (mut taken, mut schemes) = (BTreeSet::new(), BTreeSet::new());
        for (part, (at, its)) in all.into_iter().enumerate() {
            let can = its.hello["capabilities"].clone();
            for (what, how) in can.as_object().into_iter().flatten() {
                let all = capabilities.entry(what.clone()).or_insert(json!({}));
                if let (Some(all), Some(how)) = (all.as_object_mut(), how.as_object()) {
                    all.extend(how.clone());
                }
            }
            let named = its.tools.into_iter().map(|is| {
                let name = is["name"].as_str().unwrap_or_default();
                let name = names::in_one_server(&at.name, at.leads(), name, &mut taken);
                Named { name, part, is }
            });
            tools.extend(named);
            let mut scheme = names::scheme(&at.name);
            while !schemes.insert(scheme.clone()) {
                scheme.push('2');
            }
            parts.push(Part { at, scheme, can });
        }
        let hello = json!({"capabilities": capabilities, "instructions": instructions});
        Self {
            hello,
            parts,
            tools,
        }
    }

    fn tools(&self) -> Value {
        let tools = self.tools.iter().filter(|tool| is_for(&tool.is, "model"));
        let tools = tools.map(|tool| {
            let mut is = as_objects::tool(&tool.is);
            is["name"] = json!(tool.name);
            is
        });
        json!({"tools": tools.collect::<Vec<_>>()})
    }

    fn called(&self, name: &Value) -> Result<Called<'_>, Refusal> {
        let mut tools = self.tools.iter().filter(|tool| is_for(&tool.is, "model"));
        let name = name.as_str().unwrap_or("that");
        if let Some(tool) = tools.find(|tool| tool.name == name) {
            return Ok(Called {
                part: &self.parts[tool.part],
                name: tool.is["name"].clone(),
                tool: Some(&tool.is),
            });
        }
        let added_since = self.parts.iter().filter_map(|part| {
            let its = name.strip_prefix(&names::prefix(&part.at.name))?;
            Some((part, its.strip_prefix('_')?))
        });
        let (part, name) = added_since
            .min_by_key(|(_, its)| its.len())
            .ok_or_else(|| format!("there's no tool called {name}"))?;
        Ok(Called {
            part,
            name: json!(name),
            tool: None,
        })
    }

    fn that_have(&self, what: &str) -> impl Iterator<Item = &Part> {
        let have = self.parts.iter();
        have.filter(move |part| part.can[what].is_object())
    }

    fn at_address<'a>(&self, address: &'a str) -> Result<(&Part, &'a str), Refusal> {
        for part in self.that_have("resources") {
            let its = address.strip_prefix(&*part.scheme);
            if let Some(its) = its.and_then(|rest| rest.strip_prefix('+')) {
                return Ok((part, its));
            }
        }
        let mut all = self.that_have("resources");
        match (all.next(), all.next()) {
            (Some(only), None) => Ok((only, address)),
            _ => Err(Refusal {
                code: rpc::NOT_FOUND,
                ..format!("start {address} with its connector's name and a +, as in the list")
                    .into()
            }),
        }
    }
}

impl Part {
    fn marks(&self, address: &mut Value) {
        if let Some(text) = address.as_str() {
            *address = json!(format!("{}+{text}", self.scheme));
        }
    }

    fn marks_whats_inside(&self, content: Option<&mut Value>) {
        let content = content.and_then(Value::as_array_mut);
        for block in content.into_iter().flatten() {
            let address = match block["type"].as_str() {
                Some("resource_link") => block.get_mut("uri"),
                Some("resource") => block["resource"].get_mut("uri"),
                _ => None,
            };
            if let Some(address) = address {
                self.marks(address);
            }
        }
    }
}

impl Proxy {
    pub(super) async fn together(&self, desk: &Desk, thread: ThreadId) -> Arc<Together> {
        let started = {
            let mut all = self.together.lock().unwrap();
            all.entry(thread).or_default().clone()
        };
        let starts = started.get_or_init(|| async {
            let new = Together::of(self.starts(desk, thread).await);
            let all: Vec<_> = self.together.lock().unwrap().values().cloned().collect();
            let mut others = all.iter().filter_map(|its| its.get());
            let same = others.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        starts.await.clone()
    }

    async fn starts(&self, desk: &Desk, thread: ThreadId) -> Vec<(At, Learned)> {
        let servers = desk.servers(thread).into_iter();
        let servers = servers.filter(|its| !matches!(its.source, Source::Extension { .. }));
        let mut starting = JoinSet::new();
        for (order, serving) in servers.enumerate() {
            let (desk, at) = (desk.clone(), At::of(&serving));
            let starts = async move {
                let learned = desk.proxy().learned(&desk, thread, &at);
                let too_long =
                    |_| Err("it took too long. It's there once this agent starts again".into());
                let learned = timeout(STARTS_WITHIN, learned).await;
                let learned = learned.unwrap_or_else(too_long);
                if let Err(why) = &learned {
                    desk.proxy().didnt_start(&desk, thread, &at.name, why).await;
                }
                learned.ok().map(|learned| (order, (at, learned)))
            };
            starting.spawn(starts.in_current_span());
        }
        let all = starting.join_all().await.into_iter().flatten();
        all.collect::<BTreeMap<_, _>>().into_values().collect()
    }

    pub(super) async fn connectors(
        &self,
        desk: &Desk,
        thread: ThreadId,
        method: &str,
        mut params: Value,
    ) -> Answer {
        if method == "ping" {
            return Ok(json!({}));
        }
        let its = self.together(desk, thread).await;
        if let Some((method, key, address)) = LISTED.into_iter().find(|(name, ..)| *name == method)
        {
            let lists = |part: &Part, item: &mut Value| part.marks(&mut item[address]);
            let all = self.lists((desk, thread), &its, "resources", (method, key), lists);
            return Ok(json!({key: all.await}));
        }
        match method {
            "initialize" => Ok(agents_side::greeting(&params, &its.hello, CONNECTORS)),
            "tools/list" => Ok(its.tools()),
            "tools/call" => {
                let Called { part, name, tool } = its.called(&params["name"])?;
                params["name"] = name;
                let mut answer = self.call_tool(desk, thread, &part.at, params, tool).await?;
                part.marks_whats_inside(answer.get_mut("content"));
                Ok(answer)
            }
            "resources/read" => {
                let address = params["uri"].as_str().unwrap_or_default().to_owned();
                let (part, address) = its.at_address(&address)?;
                params["uri"] = json!(address);
                let mut answer = self.request(desk, thread, &part.at, method, params).await?;
                let read = answer["contents"].as_array_mut();
                for item in read.into_iter().flatten() {
                    part.marks(&mut item["uri"]);
                }
                Ok(answer)
            }
            "prompts/list" => {
                let all = self.prompts(desk, thread, &its).await.into_iter();
                let all = all.map(|(name, _, mut is)| {
                    is["name"] = json!(name);
                    is
                });
                Ok(json!({"prompts": all.collect::<Vec<_>>()}))
            }
            "prompts/get" => {
                let (part, name) = self.prompt(desk, thread, &its, &params["name"]).await?;
                params["name"] = name;
                let mut answer = self.request(desk, thread, &part.at, method, params).await?;
                for message in answer["messages"].as_array_mut().into_iter().flatten() {
                    let mut content = json!([message["content"].take()]);
                    part.marks_whats_inside(Some(&mut content));
                    message["content"] = content[0].take();
                }
                Ok(answer)
            }
            "completion/complete" => {
                let part = match params["ref"]["type"].as_str() {
                    Some("ref/prompt") => {
                        let asked = &params["ref"]["name"];
                        let (part, name) = self.prompt(desk, thread, &its, asked).await?;
                        params["ref"]["name"] = name;
                        part
                    }
                    _ => {
                        let address = params["ref"]["uri"].as_str().unwrap_or_default();
                        let address = address.to_owned();
                        let (part, address) = its.at_address(&address)?;
                        params["ref"]["uri"] = json!(address);
                        part
                    }
                };
                self.request(desk, thread, &part.at, method, params).await
            }
            _ => Err(super::unsupported(method)),
        }
    }

    async fn lists(
        &self,
        (desk, thread): (&Desk, ThreadId),
        its: &Together,
        what: &str,
        (method, key): (&'static str, &'static str),
        changes: impl Fn(&Part, &mut Value),
    ) -> Vec<Value> {
        let all = self.listed((desk, thread), its, what, (method, key)).await;
        let all = all.into_iter().flat_map(|(part, items)| {
            let changes = &changes;
            items.into_iter().map(move |mut item| {
                changes(part, &mut item);
                item
            })
        });
        all.collect()
    }

    async fn listed<'a>(
        &self,
        (desk, thread): (&Desk, ThreadId),
        its: &'a Together,
        what: &str,
        (method, key): (&'static str, &'static str),
    ) -> Vec<(&'a Part, Vec<Value>)> {
        let mut asking = JoinSet::new();
        let parts: Vec<_> = its.that_have(what).collect();
        for (order, part) in parts.iter().enumerate() {
            let (desk, at) = (desk.clone(), part.at.clone());
            let asks = async move {
                let pages = desk.proxy().every_page(&desk, thread, &at, method, key);
                let pages = timeout(LISTS_WITHIN, pages).await;
                match pages.unwrap_or_else(|_| Err("it took too long".into())) {
                    Ok(items) => Some((order, items)),
                    Err(why) => {
                        let why = &why.message;
                        tracing::warn!("exception.message" = %why, "a connector didn't answer {method}");
                        None
                    }
                }
            };
            asking.spawn(asks.in_current_span());
        }
        let all: BTreeMap<_, _> = asking.join_all().await.into_iter().flatten().collect();
        let all = all.into_iter().map(|(order, items)| (parts[order], items));
        all.collect()
    }

    async fn every_page(
        &self,
        desk: &Desk,
        thread: ThreadId,
        at: &At,
        method: &str,
        key: &str,
    ) -> Result<Vec<Value>, Refusal> {
        let (mut all, mut params) = (vec![], json!({}));
        for _ in 0..MOST_PAGES {
            let mut page = self.request(desk, thread, at, method, params).await?;
            if let Value::Array(items) = page[key].take() {
                all.extend(items);
            }
            let next = page["nextCursor"].take();
            if !next.is_string() {
                break;
            }
            params = json!({"cursor": next});
        }
        Ok(all)
    }

    async fn prompts<'a>(
        &self,
        desk: &Desk,
        thread: ThreadId,
        its: &'a Together,
    ) -> Vec<(String, &'a Part, Value)> {
        let mut taken = BTreeSet::new();
        let all = self.listed((desk, thread), its, "prompts", ("prompts/list", "prompts"));
        let mut named = vec![];
        for (part, items) in all.await {
            for item in items {
                let name = item["name"].as_str().unwrap_or_default();
                let at = &part.at;
                let name = names::in_one_server(&at.name, at.leads(), name, &mut taken);
                named.push((name, part, item));
            }
        }
        named
    }

    async fn prompt<'a>(
        &self,
        desk: &Desk,
        thread: ThreadId,
        its: &'a Together,
        asked: &Value,
    ) -> Result<(&'a Part, Value), Refusal> {
        let asked = asked.as_str().unwrap_or("that");
        let mut all = self.prompts(desk, thread, its).await.into_iter();
        let found = all.find(|(name, ..)| name == asked);
        let found = found.map(|(_, part, mut is)| (part, is["name"].take()));
        found.ok_or_else(|| Refusal {
            code: rpc::INVALID_PARAMS,
            ..format!("there's no prompt called {asked}").into()
        })
    }
}
