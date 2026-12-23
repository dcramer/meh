use super::{
    At, Proxy, ToolCall, agents_side, as_objects,
    instructions::{self, Said},
    is_for, names, skills,
};
use crate::{
    connectors::{Learned, Source},
    desk::Desk,
    log_error,
    mcp::{Answer, Refusal},
    rpc,
    store::connector_names::Names,
};
use meh_link::servers::CONNECTORS;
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
    hello: Value,
    parts: Vec<Part>,
    tools: Vec<Named>,
    prompts: Prompts,
    reads_skills: bool,
    lists_skills: bool,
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
    at: At,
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
    all: Vec<(At, Learned)>,
    locked_out: Vec<String>,
}

struct Called<'a> {
    part: &'a Part,
    name: Value,
    tool: Option<&'a Value>,
}

impl Together {
    fn of(all: AllStarted, began_with: &mut Names, has_skills: bool) -> Self {
        names::keep_ours(began_with);
        let AllStarted { all, locked_out } = all;
        let all: Vec<_> = all
            .into_iter()
            .map(|(at, its)| (names::kept(&at.name, at.leads(), began_with), at, its))
            .collect();
        let said = all.iter().map(|(prefix, at, its)| Said {
            name: &at.name,
            prefix: prefix.clone(),
            words: its.hello["instructions"].as_str().unwrap_or_default(),
        });
        let instructions = instructions::together(&said.collect::<Vec<_>>(), &locked_out);
        let mut capabilities = Map::from_iter([("tools".to_owned(), json!({}))]);
        let (mut parts, mut tools) = (vec![], vec![]);
        let mut taken = BTreeSet::from(skills::NAMES.map(str::to_owned));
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
                let name = names::in_one_server(&prefix, at.leads(), name, &mut taken);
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
        let reads_skills = has_skills || parts.iter().any(|part| skills::are_in(&part.can));
        Self {
            hello,
            parts,
            tools,
            prompts: Prompts::default(),
            reads_skills,
            lists_skills: reads_skills && names::are_ours_kept(began_with),
        }
    }

    fn tools(&self) -> Value {
        let tools = self.tools.iter().filter(|tool| is_for(&tool.is, "model"));
        let tools = tools.map(|tool| {
            let mut is = as_objects::tool(&tool.is);
            is["name"] = json!(tool.name);
            is
        });
        let reads = self.reads_skills.then(skills::tool);
        let lists = self.lists_skills.then(skills::listed::tool);
        json!({"tools": tools.chain(reads).chain(lists).collect::<Vec<_>>()})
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
        let name = names::in_one_server(&part.prefix, part.at.leads(), name, &mut taken);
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

impl Proxy {
    pub(super) async fn together(&self, desk: &Desk, thread: ThreadId) -> Arc<Together> {
        let started = {
            let mut all = self.together.lock().unwrap();
            all.entry(thread).or_default().clone()
        };
        let starts = started.get_or_init(|| async {
            let all = self.starts(desk, thread).await;
            let kept = desk.worker().connector_names(thread);
            let kept = log_error("couldn't read a thread's connectors", kept).unwrap_or_default();
            let mut began_with = kept.clone();
            let project = desk.worker().project(thread);
            let has_skills = project.is_ok_and(|project| !desk.skills_offered(project).is_empty());
            let new = Together::of(all, &mut began_with, has_skills);
            if began_with != kept {
                let added = desk.worker().add_connector_names(thread, &began_with);
                log_error("couldn't save a thread's connectors", added);
            }
            let all: Vec<_> = self.together.lock().unwrap().values().cloned().collect();
            let mut others = all.iter().filter_map(|its| its.get());
            let same = others.find(|other| ***other == new).cloned();
            same.unwrap_or_else(|| Arc::new(new))
        });
        starts.await.clone()
    }

    async fn starts(&self, desk: &Desk, thread: ThreadId) -> AllStarted {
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
                let started = match learned {
                    Ok(learned) => Ok((at, learned)),
                    Err(why) => {
                        let is_locked_out = serving.is_about_its_sign_in(&why);
                        let proxy = desk.proxy();
                        proxy.tell_why_its_missing(&desk, thread, &at, why).await;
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

    fn calls_our_list(desk: &Desk, thread: ThreadId, method: &str, params: &Value) -> bool {
        let is_so_called = method == "tools/call" && params["name"] == skills::listed::LIST;
        is_so_called && {
            let kept = desk.worker().connector_names(thread);
            let kept = log_error("couldn't read a thread's connectors", kept);
            kept.is_some_and(|kept| names::are_ours_kept(&kept))
        }
    }

    pub(super) async fn connectors(
        &self,
        desk: &Desk,
        thread: ThreadId,
        call_id: Option<&str>,
        method: &str,
        mut params: Value,
    ) -> Answer {
        if method == "ping" {
            return Ok(json!({}));
        }
        if Self::calls_our_list(desk, thread, method, &params) {
            return Self::list_skills(desk, thread, &params);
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
            "tools/call" if skills::NAMES.iter().any(|name| params["name"] == *name) => {
                Box::pin(self.load_skill(desk, thread, &params)).await
            }
            "tools/call" => {
                let Called { part, name, tool } = its.called(&params["name"])?;
                params["name"] = name;
                let mark = |result: &mut Value| part.marks_whats_inside(result.get_mut("content"));
                self.call_tool(
                    desk,
                    thread,
                    ToolCall {
                        id: call_id,
                        at: &part.at,
                        tool,
                        mark: Some(&mark),
                    },
                    params,
                )
                .await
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
                let all = all.map(|(name, mut is)| {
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

    async fn prompts(&self, desk: &Desk, thread: ThreadId, its: &Together) -> Vec<(String, Value)> {
        let all = self.listed((desk, thread), its, "prompts", ("prompts/list", "prompts"));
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
        desk: &Desk,
        thread: ThreadId,
        its: &'a Together,
        asked: &Value,
    ) -> Result<(&'a Part, Value), Refusal> {
        let asked = asked.as_str().unwrap_or("that");
        if let Some(known) = its.known_prompt(asked) {
            return Ok(known);
        }
        self.prompts(desk, thread, its).await;
        its.known_prompt(asked).ok_or_else(|| Refusal {
            code: rpc::INVALID_PARAMS,
            ..format!("there's no prompt called {asked}").into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{connectors::Serving, mcp::Listed};
    use meh_link::shared::{Connector, McpServer, UsedIn};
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
            let serving = Serving::connector(ConnectorId::made_at(id), &connector);
            let listed = Listed {
                tools: vec![],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"prompts": {}}});
            (
                At::of(&serving),
                Learned::new(&serving, &hello, listed, None),
            )
        });
        let began = AllStarted {
            all: began.collect(),
            ..AllStarted::default()
        };
        Together::of(began, &mut Names::new(), false)
    }

    #[test]
    fn a_connectors_tool_and_mehs_never_share_a_name_and_one_from_before_keeps_its_own() {
        let connector = Connector {
            name: "Skill".into(),
            server: McpServer::Command {
                command: "skill".into(),
                args: vec![],
                secrets: vec![],
            },
            used_in: UsedIn::default(),
        };
        let serving = Serving::connector(ConnectorId::made_at(1), &connector);
        let named = |mut began_with: Names| {
            let listed = Listed {
                tools: vec![json!({"name": "list"}), json!({"name": "read"})],
                fresh_for_ms: None,
                skills: None,
            };
            let hello = json!({"capabilities": {"tools": {}}});
            let learned = Learned::new(&serving, &hello, listed, None);
            let began = AllStarted {
                all: vec![(At::of(&serving), learned)],
                ..AllStarted::default()
            };
            let tools = Together::of(began, &mut began_with, true).tools();
            let tools = tools["tools"].as_array().unwrap().iter();
            let names = tools.map(|tool| tool["name"].as_str().unwrap().to_owned());
            (names.collect::<Vec<_>>(), began_with)
        };
        let (new, kept) = named(Names::new());
        assert_eq!(
            new,
            ["skill-2_list", "skill-2_read", "skill_load", "skill_list"]
        );
        assert!(names::are_ours_kept(&kept));
        let before = Names::from([("skill".to_owned(), serving.leads())]);
        let (old, kept) = named(before);
        let lists = old.iter().filter(|name| *name == "skill_list").count();
        assert_eq!((&*old[0], lists), ("skill_list", 1), "{old:?}");
        assert!(!names::are_ours_kept(&kept));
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
