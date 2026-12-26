use super::{
    McpProxy, ServerTarget, ToolCall, agents_side,
    instructions::{self, Said},
    is_visible_to, legacy_skills, names, structured_output,
};
use crate::{
    log_error,
    mcp::{Answer, Refusal},
    mcp_servers::server_names::assign_name,
    mcp_servers::{ServerCapabilities, ServerSource},
    outpost::Outpost,
    rpc,
    store::connector_names::Names,
};
use meh_link::servers::CONNECTORS_BEFORE;
use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};
use tracing::Instrument;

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
    longest: usize,
    hello: Value,
    parts: Vec<Part>,
    tools: Vec<Named>,
    prompts: Prompts,
}

#[derive(Default)]
struct Prompts(Mutex<BTreeMap<String, (usize, Value)>>);

impl PartialEq for Prompts {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(PartialEq)]
struct Part {
    at: ServerTarget,
    prefix: String,
    scheme: String,
    can: Value,
}

#[derive(PartialEq)]
struct Named {
    name: String,
    part: usize,
    is: Value,
}

#[derive(Default)]
struct AllStarted {
    all: Vec<(ServerTarget, ServerCapabilities)>,
    locked_out: Vec<String>,
}

struct Called<'a> {
    part: &'a Part,
    name: Value,
    tool: Option<&'a Value>,
}

impl Together {
    fn of(server: &str, all: AllStarted, began_with: &mut Names) -> Self {
        let longest = names::longest_in(server);
        let AllStarted { all, locked_out } = all;
        let all: Vec<_> = all
            .into_iter()
            .map(|(at, its)| (assign_name(&at.name, at.route_key(), began_with), at, its))
            .collect();
        let said = all.iter().map(|(prefix, at, its)| Said {
            name: &at.name,
            prefix: prefix.clone(),
            words: its.hello["instructions"].as_str().unwrap_or_default(),
        });
        let instructions = instructions::together(&said.collect::<Vec<_>>(), &locked_out);
        let mut capabilities = Map::from_iter([("tools".to_owned(), json!({}))]);
        let (mut parts, mut tools) = (vec![], vec![]);
        let mut taken = legacy_skills::reserved_tool_names(server);
        let mut schemes = BTreeSet::new();
        for (part, (prefix, at, its)) in all.into_iter().enumerate() {
            let can = its.hello["capabilities"].clone();
            for (what, how) in can.as_object().into_iter().flatten() {
                let all = capabilities.entry(what.clone()).or_insert(json!({}));
                if let (Some(all), Some(how)) = (all.as_object_mut(), how.as_object()) {
                    all.extend(how.clone());
                }
            }
            let named = its.tools.into_iter().map(|is| {
                let name = is["name"].as_str().unwrap_or_default();
                let name = names::in_one_server(longest, &prefix, at.route_key(), name, &mut taken);
                Named { name, part, is }
            });
            tools.extend(named);
            let mut scheme = names::scheme(&prefix);
            while !schemes.insert(scheme.clone()) {
                scheme.push('2');
            }
            parts.push(Part {
                at,
                prefix,
                scheme,
                can,
            });
        }
        let hello = json!({"capabilities": capabilities, "instructions": instructions});
        Self {
            longest,
            hello,
            parts,
            tools,
            prompts: Prompts::default(),
        }
    }

    fn tools(&self) -> Value {
        let tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.is, "model"));
        let tools = tools.map(|tool| {
            let mut is = structured_output::normalize_tool(&tool.is);
            is["name"] = json!(tool.name);
            is
        });
        json!({"tools": tools.collect::<Vec<_>>()})
    }

    fn called(&self, name: &Value) -> Result<Called<'_>, Refusal> {
        let mut tools = self
            .tools
            .iter()
            .filter(|tool| is_visible_to(&tool.is, "model"));
        let name = name.as_str().unwrap_or("that");
        if let Some(tool) = tools.find(|tool| tool.name == name) {
            return Ok(Called {
                part: &self.parts[tool.part],
                name: tool.is["name"].clone(),
                tool: Some(&tool.is),
            });
        }
        let added_since = self.parts.iter().filter_map(|part| {
            let its = name.strip_prefix(&*part.prefix)?;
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

    fn names_a_prompt(&self, part: &Part, name: &Value) -> String {
        let at = self.parts.iter().position(|one| one == part);
        let is = (at.expect("it's one of them"), name.clone());
        let mut known = self.prompts.0.lock().unwrap();
        if let Some((before, _)) = known.iter().find(|(_, its)| **its == is) {
            return before.clone();
        }
        let mut taken = known.keys().cloned().collect();
        let name = name.as_str().unwrap_or_default();
        let name = names::in_one_server(
            self.longest,
            &part.prefix,
            part.at.route_key(),
            name,
            &mut taken,
        );
        known.insert(name.clone(), is);
        name
    }

    fn known_prompt(&self, name: &str) -> Option<(&Part, Value)> {
        let known = self.prompts.0.lock().unwrap();
        let (part, name) = known.get(name)?;
        Some((&self.parts[*part], name.clone()))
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

impl McpProxy {
    async fn together(&self, outpost: &Outpost, thread: ThreadId, server: &str) -> Arc<Together> {
        let started = {
            let mut all = self.together.lock().unwrap();
            let key = (thread, server.to_owned());
            all.entry(key).or_default().clone()
        };
        let starts = started.get_or_init(|| async {
            let all = self.starts(outpost, thread).await;
            let kept = outpost.worker().connector_names(thread);
            let kept = log_error("couldn't read a thread's connectors", kept).unwrap_or_default();
            let mut began_with = kept.clone();
            let new = Together::of(server, all, &mut began_with);
            if began_with != kept {
                let added = outpost.worker().add_connector_names(thread, &began_with);
                log_error("couldn't save a thread's connectors", added);
            }
            let all: Vec<_> = self.together.lock().unwrap().values().cloned().collect();
            let mut others = all.iter().filter_map(|its| its.get());
            let same = others.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        starts.await.clone()
    }

    async fn starts(&self, outpost: &Outpost, thread: ThreadId) -> AllStarted {
        let servers = outpost.servers(thread).into_iter();
        let servers = servers.filter(|its| !matches!(its.source, ServerSource::Extension { .. }));
        let mut starting = JoinSet::new();
        for (order, serving) in servers.enumerate() {
            let (outpost, at) = (outpost.clone(), ServerTarget::for_config(&serving));
            let starts = async move {
                let learned = outpost.mcp_proxy().get_capabilities(&outpost, thread, &at);
                let too_long =
                    |_| Err("it took too long. It's there once this agent starts again".into());
                let learned = timeout(STARTS_WITHIN, learned).await;
                let learned = learned.unwrap_or_else(too_long);
                let started = match learned {
                    Ok(learned) => Ok((at, learned)),
                    Err(why) => {
                        let is_locked_out = serving.is_sign_in_error(&why);
                        let proxy = outpost.mcp_proxy();
                        proxy.report_server_error(&outpost, thread, &at, why).await;
                        Err(is_locked_out.then_some(at.name))
                    }
                };
                (order, started)
            };
            starting.spawn(starts.in_current_span());
        }
        let in_order: BTreeMap<_, _> = starting.join_all().await.into_iter().collect();
        let mut started = AllStarted::default();
        for one in in_order.into_values() {
            match one {
                Ok(its) => started.all.push(its),
                Err(locked_out) => started.locked_out.extend(locked_out),
            }
        }
        started
    }

    pub(super) async fn connectors(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        (call_id, server): (Option<&str>, &str),
        method: &str,
        mut params: Value,
    ) -> Answer {
        if method == "ping" {
            return Ok(json!({}));
        }
        if server == CONNECTORS_BEFORE
            && method == "tools/call"
            && let Some(said) = self
                .handle_legacy_skill_call(outpost, thread, &params)
                .await
        {
            return said;
        }
        let its = self.together(outpost, thread, server).await;
        if let Some((method, key, address)) = LISTED.into_iter().find(|(name, ..)| *name == method)
        {
            let lists = |part: &Part, item: &mut Value| part.marks(&mut item[address]);
            let all = self.lists((outpost, thread), &its, "resources", (method, key), lists);
            return Ok(json!({key: all.await}));
        }
        match method {
            "initialize" => Ok(agents_side::greeting(&params, &its.hello, server)),
            "tools/list" => Ok(its.tools()),
            "tools/call" => {
                let Called { part, name, tool } = its.called(&params["name"])?;
                params["name"] = name;
                let mark = |result: &mut Value| part.marks_whats_inside(result.get_mut("content"));
                self.call_tool(
                    outpost,
                    thread,
                    ToolCall {
                        id: call_id,
                        target: &part.at,
                        tool,
                        rewrite_result: Some(&mark),
                    },
                    params,
                )
                .await
            }
            "resources/read" => {
                let address = params["uri"].as_str().unwrap_or_default().to_owned();
                let (part, address) = its.at_address(&address)?;
                params["uri"] = json!(address);
                let mut answer = self
                    .request(outpost, thread, &part.at, method, params)
                    .await?;
                let read = answer["contents"].as_array_mut();
                for item in read.into_iter().flatten() {
                    part.marks(&mut item["uri"]);
                }
                Ok(answer)
            }
            "prompts/list" => {
                let all = self.prompts(outpost, thread, &its).await.into_iter();
                let all = all.map(|(name, mut is)| {
                    is["name"] = json!(name);
                    is
                });
                Ok(json!({"prompts": all.collect::<Vec<_>>()}))
            }
            "prompts/get" => {
                let (part, name) = self.prompt(outpost, thread, &its, &params["name"]).await?;
                params["name"] = name;
                let mut answer = self
                    .request(outpost, thread, &part.at, method, params)
                    .await?;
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
                        let (part, name) = self.prompt(outpost, thread, &its, asked).await?;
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
                self.request(outpost, thread, &part.at, method, params)
                    .await
            }
            _ => Err(super::unsupported_method(method)),
        }
    }

    async fn lists(
        &self,
        (outpost, thread): (&Outpost, ThreadId),
        its: &Together,
        what: &str,
        (method, key): (&'static str, &'static str),
        changes: impl Fn(&Part, &mut Value),
    ) -> Vec<Value> {
        let all = self
            .listed((outpost, thread), its, what, (method, key))
            .await;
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
        (outpost, thread): (&Outpost, ThreadId),
        its: &'a Together,
        what: &str,
        (method, key): (&'static str, &'static str),
    ) -> Vec<(&'a Part, Vec<Value>)> {
        let mut asking = JoinSet::new();
        let parts: Vec<_> = its.that_have(what).collect();
        for (order, part) in parts.iter().enumerate() {
            let (outpost, at) = (outpost.clone(), part.at.clone());
            let asks = async move {
                let pages = outpost
                    .mcp_proxy()
                    .every_page(&outpost, thread, &at, method, key);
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
        outpost: &Outpost,
        thread: ThreadId,
        at: &ServerTarget,
        method: &str,
        key: &str,
    ) -> Result<Vec<Value>, Refusal> {
        let (mut all, mut params) = (vec![], json!({}));
        for _ in 0..MOST_PAGES {
            let mut page = self.request(outpost, thread, at, method, params).await?;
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

    async fn prompts(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        its: &Together,
    ) -> Vec<(String, Value)> {
        let all = self.listed(
            (outpost, thread),
            its,
            "prompts",
            ("prompts/list", "prompts"),
        );
        let all = all.await;
        let mut named = vec![];
        for (part, items) in all {
            for item in items {
                named.push((its.names_a_prompt(part, &item["name"]), item));
            }
        }
        named
    }

    async fn prompt<'a>(
        &self,
        outpost: &Outpost,
        thread: ThreadId,
        its: &'a Together,
        asked: &Value,
    ) -> Result<(&'a Part, Value), Refusal> {
        let asked = asked.as_str().unwrap_or("that");
        if let Some(known) = its.known_prompt(asked) {
            return Ok(known);
        }
        self.prompts(outpost, thread, its).await;
        its.known_prompt(asked).ok_or_else(|| Refusal {
            code: rpc::INVALID_PARAMS,
            ..format!("there's no prompt called {asked}").into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mcp::Listed, mcp_servers::ServerConfig};
    use meh_link::{
        servers::CONNECTORS,
        shared::{Connector, McpServer, UsedIn},
    };
    use meh_proto::id::ConnectorId;

    fn all(names: [&str; 2]) -> Together {
        let began = [1, 2].into_iter().zip(names).map(|(id, name)| {
            let connector = Connector {
                name: name.to_owned(),
                server: McpServer::Command {
                    command: "notes".into(),
                    args: vec![],
                    secrets: vec![],
                },
                used_in: UsedIn::default(),
            };
            let serving = ServerConfig::from_connector(ConnectorId::made_at(id), &connector);
            let listed = Listed {
                tools: vec![],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"prompts": {}}});
            (
                ServerTarget::for_config(&serving),
                ServerCapabilities::new(&serving, &hello, listed, None),
            )
        });
        let began = AllStarted {
            all: began.collect(),
            ..AllStarted::default()
        };
        Together::of(CONNECTORS, began, &mut Names::new())
    }

    #[test]
    fn a_running_agent_finds_each_tool_by_the_name_it_was_given() {
        let connector = Connector {
            name: "Skill".into(),
            server: McpServer::Command {
                command: "skill".into(),
                args: vec![],
                secrets: vec![],
            },
            used_in: UsedIn::default(),
        };
        let serving = ServerConfig::from_connector(ConnectorId::made_at(1), &connector);
        let long = "finds_everything_there_is_to_find_out";
        let named = |server: &str, mut began_with: Names| {
            let listed = Listed {
                tools: vec![json!({"name": "load"}), json!({"name": long})],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"tools": {}}});
            let learned = ServerCapabilities::new(&serving, &hello, listed, None);
            let began = AllStarted {
                all: vec![(ServerTarget::for_config(&serving), learned)],
                ..AllStarted::default()
            };
            let its = Together::of(server, began, &mut began_with);
            its.tools
                .into_iter()
                .map(|its| its.name)
                .collect::<Vec<_>>()
        };
        let whole = format!("skill_{long}");
        assert_eq!(whole.len(), 43);
        let now = named(CONNECTORS, Names::new());
        assert_eq!((&*now[0], now[1].len()), ("skill_load", 39));
        let kept = || Names::from([("skill".to_owned(), serving.leads())]);
        let before = named(CONNECTORS_BEFORE, kept());
        assert!(
            before[0].starts_with("skill_load_"),
            "ours had it: {before:?}"
        );
        assert_eq!(before[1], whole);
        let ours = Names::from([("skill".to_owned(), "meh".to_owned())]);
        let before = named(CONNECTORS_BEFORE, ours);
        assert_eq!(before[0], "skill-2_load");
    }

    #[test]
    fn a_prompts_name_stays_with_its_connector_when_the_other_doesnt_answer() {
        let its = all(["a", "a_b"]);
        let [first, second] = [&its.parts[0], &its.parts[1]];
        let own = its.names_a_prompt(first, &json!("b_c"));
        let other = its.names_a_prompt(second, &json!("c"));
        assert_eq!(own, "a_b_c");
        assert_ne!(other, own);
        assert_eq!(its.names_a_prompt(second, &json!("c")), other);
        let (part, name) = its.known_prompt("a_b_c").unwrap();
        assert!(part == first && name == "b_c");
        assert!(its.known_prompt("a_d").is_none());
    }
}
