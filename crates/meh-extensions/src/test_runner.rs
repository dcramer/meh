pub mod edge_cases;
mod id_aliases;
pub mod mock_host;
pub mod page;
pub mod report;
mod ui_actions;

use crate::{
    Action, Ask, CacheAsk, Call, Drew, Extension, MemoryCache, Of, WidgetStep,
    cache::now_ms,
    shown,
    ts_strip::strip_types,
    wasm_runtime::{
        Budget, CallOutcome, CompiledSnapshot, DEFAULT_FUEL, MAX_TEST_DURATION, WasmSandbox,
    },
};
use id_aliases::IdAliases;
use meh_proto::{
    extension::{Package, PageId, TEST},
    ui::select::SelectAction,
};
use mock_host::{Effects, MockFixture, MockHost, MockResponses, PendingRequest};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
use ui_actions::{UiAction, format_drawn, format_rows, parse_drawn};

const ALL_WORK: u64 = 20 * DEFAULT_FUEL;
const MAX_TEST_CACHES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub name: String,
    pub failed: Option<String>,
}

pub struct TestRunner {
    it: Extension,
    test: CompiledSnapshot,
    unread: Option<String>,
    budget: Arc<Budget>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sample {
    pub text: String,
    pub data: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Panel,
    Artifact,
    Page,
    Settings,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Artifact => "artifact",
            Self::Page => "page",
            Self::Settings => "settings",
        }
    }
}

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Deserialize)]
#[serde(tag = "does", rename_all = "snake_case")]
enum Tries {
    Glance {
        #[serde(flatten)]
        of: Given,
    },
    Widget {
        step: WidgetStep,
    },
    Tool {
        #[serde(flatten)]
        of: Given,
        tool: String,
        #[serde(default)]
        args: Value,
        #[serde(default)]
        mode: String,
        #[serde(default)]
        idempotency_key: Option<String>,
    },
    Draws {
        #[serde(flatten)]
        of: Given,
        #[serde(default, deserialize_with = "that_is_there")]
        at: Option<Value>,
        #[serde(default)]
        reload: bool,
    },
    Steps {
        #[serde(flatten)]
        of: Given,
        #[serde(default)]
        at: Value,
        data: Value,
        step: UiAction,
    },
    Runs {
        #[serde(flatten)]
        of: Given,
        action: Value,
    },
    GoesOn {
        answers: MockResponses,
    },
    CacheOpen,
    CacheGet {
        id: u32,
        key: String,
    },
    CacheSet {
        id: u32,
        key: String,
        value: Value,
        #[serde(default)]
        ttl_ms: Option<u64>,
    },
    CacheAdd {
        id: u32,
        key: String,
        value: Value,
        #[serde(default)]
        ttl_ms: Option<u64>,
    },
    CacheDelete {
        id: u32,
        key: String,
    },
    CacheClear {
        id: u32,
        #[serde(default)]
        prefix: Option<String>,
    },
}

#[derive(Deserialize)]
struct Given {
    part: Part,
    #[serde(default)]
    page: Option<PageId>,
    #[serde(default)]
    given: Value,
    #[serde(default)]
    has_a_function: bool,
    #[serde(default)]
    cache: Option<u32>,
}

#[derive(Default)]
struct TestCaches {
    next_id: u32,
    handles: BTreeMap<u32, Arc<Mutex<MemoryCache>>>,
}

impl TestCaches {
    fn open(&mut self) -> Result<u32, String> {
        if self.handles.len() >= MAX_TEST_CACHES {
            return Err(format!("a test can open at most {MAX_TEST_CACHES} caches"));
        }
        self.next_id += 1;
        let id = self.next_id;
        self.handles
            .insert(id, Arc::new(Mutex::new(MemoryCache::new())));
        Ok(id)
    }

    fn get(&self, id: u32) -> Result<Arc<Mutex<MemoryCache>>, String> {
        self.handles
            .get(&id)
            .cloned()
            .ok_or_else(|| "that cache handle isn't open".to_owned())
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Said {
    Needs {
        needs: Vec<PendingRequest>,
    },
    Missing {
        missing: String,
    },
    Glance {
        glance: Value,
    },
    Widget {
        widget: Value,
    },
    Drew {
        text: String,
        data: Value,
        rows: Vec<String>,
        requests: Vec<String>,
    },
    Opens {
        #[serde(skip_serializing_if = "Option::is_none")]
        opens: Option<Value>,
    },
    Did {
        effects: Effects,
        changes: Value,
    },
    Tool {
        result: Value,
        effects: Effects,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved: Option<Value>,
    },
}

struct Going<'a> {
    host: Arc<MockHost<'a>>,
    names: IdAliases,
    run: Pin<Box<dyn Future<Output = Result<Said, String>> + 'a>>,
}

impl Going<'_> {
    fn goes_on(&mut self) -> Option<Result<Said, String>> {
        let ran = self
            .run
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        if let Some(missing) = self.host.is_missing() {
            return Some(Ok(Said::Missing { missing }));
        }
        match ran {
            Poll::Ready(said) => Some(said),
            Poll::Pending => None,
        }
    }
}

impl TestRunner {
    pub fn of(package: &Package, test: &str) -> Result<Self, String> {
        let it = Self::within(
            Budget::new(ALL_WORK, *MAX_TEST_DURATION),
            package,
            Some(test),
        )?;
        it.unread.clone().map_or(Ok(it), Err)
    }

    fn within(budget: Budget, package: &Package, test: Option<&str>) -> Result<Self, String> {
        let budget = Arc::new(budget);
        Self::around(Self::main(package, &budget)?, budget, test)
    }

    fn main(package: &Package, budget: &Arc<Budget>) -> Result<Extension, String> {
        let mut it = Extension::own(package)?;
        it.ready = Some(it.loads(Some(budget.clone()))?.ready());
        Ok(it)
    }

    fn around(it: Extension, budget: Arc<Budget>, test: Option<&str>) -> Result<Self, String> {
        let loads = |test: &str| {
            let test = strip_types(test, TEST)?;
            WasmSandbox::around_a_test(&test, &it.code, budget.clone()).map(|its| its.ready())
        };
        let (test, unread) = match test.map(loads) {
            Some(Ok(test)) => (test, None),
            Some(Err(why)) => (loads("").map_err(|_| why.clone())?, Some(why)),
            None => (loads("")?, None),
        };
        Ok(Self {
            it,
            test,
            unread,
            budget,
        })
    }

    fn lacks(&self, part: Part, page: Option<PageId>) -> Option<String> {
        match (part, page) {
            (Part::Page, Some(id)) => self.it.has_parts(&[], &[id.as_str()], &[], &[]).err(),
            _ => self.it.has_parts(&[part.name()], &[], &[], &[]).err(),
        }
    }

    fn has(&self) -> Result<Vec<String>, String> {
        shown(&self.runs(&json!({"call": "has"}))?)
    }

    fn samples(&self) -> Result<Map<String, Value>, String> {
        let samples = shown(&self.runs(&json!({"call": "samples"}))?);
        samples.map_err(|_| format!("samples has to be an object ({TEST})"))
    }

    pub fn tests(&self) -> Result<Vec<Ran>, String> {
        let all = self.has()?.into_iter().enumerate().map(|(at, name)| {
            let failed = match self.budget.is_spent() {
                true => Some("It wasn't run: those before it took all the time.".to_owned()),
                false => self.runs(&json!({"call": "test", "at": at})).err(),
            };
            Ran { name, failed }
        });
        Ok(all.collect())
    }

    pub fn sample(
        &self,
        part: Part,
        page: Option<PageId>,
        but: &Value,
        steps: &Value,
    ) -> Result<Sample, String> {
        let mut call = json!({"call": "sample", "part": part, "but": but, "steps": steps});
        if let Some(page) = page {
            call["page"] = json!(page);
        }
        shown(&self.runs(&call)?)
    }

    fn runs(&self, call: &Value) -> Result<String, String> {
        let mut sandbox = self.test.starts()?;
        let mut going = None;
        let mut caches = TestCaches::default();
        let mut outcome = sandbox.call(call)?;
        loop {
            outcome = match outcome {
                CallOutcome::Said(words) => return Ok(words),
                CallOutcome::Failed(why) => return Err(why),
                CallOutcome::Asks(asks) if asks.is_empty() => {
                    return Err("The extension never finished.".to_owned());
                }
                CallOutcome::Asks(asks) => {
                    let all = asks.into_iter();
                    sandbox.answers(
                        all.map(|ask| (ask.id, self.tries(&ask.words, &mut going, &mut caches))),
                    )?
                }
            };
        }
    }

    fn tries<'a>(
        &'a self,
        words: &str,
        last: &mut Option<Going<'a>>,
        caches: &mut TestCaches,
    ) -> Result<Value, String> {
        let mut going = match shown(words)? {
            Tries::CacheOpen => {
                let id = caches.open()?;
                return Ok(json!({ "id": id }));
            }
            Tries::CacheGet { id, key } => {
                let handle = caches.get(id)?;
                let mut cache = handle.lock().unwrap();
                return cache.run(&CacheAsk::CacheGet { key }, None, now_ms());
            }
            Tries::CacheSet {
                id,
                key,
                value,
                ttl_ms,
            } => {
                let handle = caches.get(id)?;
                let mut cache = handle.lock().unwrap();
                cache.run(&CacheAsk::CacheSet { key, value, ttl_ms }, None, now_ms())?;
                return Ok(json!({}));
            }
            Tries::CacheAdd {
                id,
                key,
                value,
                ttl_ms,
            } => {
                let handle = caches.get(id)?;
                let mut cache = handle.lock().unwrap();
                return cache.run(&CacheAsk::CacheAdd { key, value, ttl_ms }, None, now_ms());
            }
            Tries::CacheDelete { id, key } => {
                let handle = caches.get(id)?;
                let mut cache = handle.lock().unwrap();
                cache.run(&CacheAsk::CacheDelete { key }, None, now_ms())?;
                return Ok(json!({}));
            }
            Tries::CacheClear { id, prefix } => {
                let handle = caches.get(id)?;
                let mut cache = handle.lock().unwrap();
                cache.run(&CacheAsk::CacheClear { prefix }, None, now_ms())?;
                return Ok(json!({}));
            }
            Tries::GoesOn { answers } => {
                let going = last.take().ok_or("there's nothing to go on with")?;
                going.host.knows(answers);
                going
            }
            Tries::Draws { of, at, reload } => {
                let at = at.map(|at| IdAliases::of(&mut of.given.clone()).known(at));
                self.starts(of, caches, |part, page, host| {
                    Box::pin(self.draws(part, page, host, at, reload))
                })?
            }
            Tries::Runs { of, action } => {
                let action = IdAliases::of(&mut of.given.clone()).known(action);
                self.starts(of, caches, |part, _, host| {
                    Box::pin(self.clicks(part, host, action))
                })?
            }
            Tries::Glance { of } => self.starts(of, caches, |part, page, host| {
                Box::pin(self.glances(part, page, host))
            })?,
            Tries::Widget { step } => {
                let widget = self.it.render_widget(&step)?;
                return Ok(json!(Said::Widget {
                    widget: serde_json::to_value(widget).map_err(|err| err.to_string())?,
                }));
            }
            Tries::Tool {
                of,
                tool,
                args,
                mode,
                idempotency_key,
            } => {
                let args = IdAliases::of(&mut of.given.clone()).known(args);
                self.starts(of, caches, |_, _, host| {
                    Box::pin(self.runs_tool(host, tool, args, mode, idempotency_key))
                })?
            }
            Tries::Steps { of, at, data, step } => {
                let names = IdAliases::of(&mut of.given.clone());
                let drawn = parse_drawn(&data)?;
                let taken = step.takes(of.part, &at, &drawn).or_else(|why| {
                    let step: UiAction = shown(&names.known(&step).to_string())?;
                    step.takes(of.part, &at, &drawn)
                        .map_err(|_| names.back(&why))
                });
                match taken? {
                    SelectAction::Opens(opens) => return Ok(json!(Said::Opens { opens })),
                    SelectAction::Does(action) => self.starts(of, caches, |part, _, host| {
                        Box::pin(self.clicks(part, host, action))
                    })?,
                }
            }
        };
        if let Some(said) = going.goes_on() {
            let mut said = json!(said.map_err(|why| going.names.back(&why))?);
            if let Some(names) = going.names.of_real() {
                said["names"] = names;
            }
            return Ok(said);
        }
        let needs = going.host.needs();
        *last = Some(going);
        Ok(json!(Said::Needs { needs }))
    }

    fn starts<'a>(
        &'a self,
        mut of: Given,
        caches: &TestCaches,
        run: impl FnOnce(
            Part,
            Option<PageId>,
            Arc<MockHost<'a>>,
        ) -> Pin<Box<dyn Future<Output = Result<Said, String>> + 'a>>,
    ) -> Result<Going<'a>, String> {
        let names = IdAliases::of(&mut of.given);
        let given = MockFixture::read(of.part, of.given)?;
        let cache = of.cache.map(|id| caches.get(id)).transpose()?;
        self.it.forgets();
        let host = MockHost::of(&self.it, given, of.has_a_function);
        let host = Arc::new(host.for_part(of.part, cache));
        let run = run(of.part, of.page, host.clone());
        Ok(Going { host, names, run })
    }

    async fn draws(
        &self,
        part: Part,
        page: Option<PageId>,
        host: Arc<MockHost<'_>>,
        at: Option<Value>,
        reload: bool,
    ) -> Result<Said, String> {
        let from_the_start = at.clone().unwrap_or_default();
        let its_at = from_the_start.clone();
        let known = host.given().known_to(&self.it)?;
        let call = match (part, &known) {
            (Part::Panel, _) => Call::Panel { at: from_the_start },
            (Part::Artifact, _) => Call::Artifact { at: from_the_start },
            (Part::Settings, _) => Call::Settings { at },
            (Part::Page, mock_host::ResolvedFixture::Project(_)) => Call::Page {
                page,
                at: from_the_start,
                reload,
            },
            (Part::Page, _) => Call::PageOfAccount {
                page,
                at: from_the_start,
                reload,
            },
        };
        let of = match (part, &known) {
            (Part::Panel, mock_host::ResolvedFixture::Thread(its)) => {
                Of::Thread(self.it.its_with_resources(its))
            }
            _ => self.whose(&known),
        };
        let Drew { said, drawn } = self.it.draw(of, &call, |ask| host.answer(ask)).await?;
        Ok(Said::Drew {
            text: format_drawn(part, &its_at, &drawn),
            data: shown(&said)?,
            rows: format_rows(&drawn.view),
            requests: host.requests(),
        })
    }

    async fn glances(
        &self,
        part: Part,
        page: Option<PageId>,
        host: Arc<MockHost<'_>>,
    ) -> Result<Said, String> {
        let known = host.given().known_to(&self.it)?;
        let asks = |ask| host.answer(ask);
        let glance = match (part, &known) {
            (Part::Panel, _) => {
                let of = self.whose(&known);
                let gave = self.it.run(of, &Call::Glance, asks).await?;
                shown::<Option<crate::Glance>>(&gave)?;
                shown(&gave)?
            }
            (Part::Artifact, _) => {
                let of = self.whose(&known);
                let gave = self.it.run(of, &Call::ArtifactGlance, asks).await?;
                shown::<Option<crate::Glance>>(&gave)?;
                shown(&gave)?
            }
            (Part::Page, mock_host::ResolvedFixture::Project(its)) => {
                let gave = self.it.page_glance(its, page, asks).await?;
                json!(gave)
            }
            (Part::Page, mock_host::ResolvedFixture::Account(its)) => {
                let gave = self.it.page_glance_of_account(its, page, asks).await?;
                json!(gave)
            }
            _ => {
                return Err(
                    "render.glance needs a thread, artifact, project, or account".to_owned(),
                );
            }
        };
        Ok(Said::Glance { glance })
    }

    async fn clicks(
        &self,
        part: Part,
        host: Arc<MockHost<'_>>,
        action: Value,
    ) -> Result<Said, String> {
        let Action { does, about } = Action::of(action)?;
        let known = host.given().known_to(&self.it)?;
        let call = match part {
            Part::Settings => Call::ClickInSettings { does, about },
            Part::Artifact => Call::ClickInArtifact { does, about },
            Part::Panel | Part::Page => Call::Click {
                does,
                about: about.unwrap_or_default(),
            },
        };
        let (of, asks) = (self.whose(&known), |ask: Ask| host.answer(ask));
        let said = self.it.run(of, &call, asks).await?;
        if let Ok(Some(feedback)) = shown::<Option<crate::ActionFeedback>>(&said) {
            let feedback = feedback.normalized()?;
            host.record_feedback(feedback);
        }
        let effects = host.effects();
        effects.are_done()?;
        let changes = effects.change();
        Ok(Said::Did { effects, changes })
    }

    async fn runs_tool(
        &self,
        host: Arc<MockHost<'_>>,
        tool: String,
        args: Value,
        mode: String,
        idempotency_key: Option<String>,
    ) -> Result<Said, String> {
        let known = host.given().known_to(&self.it)?;
        let mut artifact = match known {
            mock_host::ResolvedFixture::Artifact(its) => Some(its),
            _ => None,
        };
        if let Some(ref mut art) = artifact {
            art.idempotency_key = idempotency_key.clone();
        }
        let hosts = self.it.is.hosts.clone();
        let asks = |ask: Ask| host.answer(ask);
        let result = if mode == "describe" {
            let hint = self
                .it
                .describe_tool(&tool, args, artifact.as_deref(), hosts, asks)
                .await?;
            serde_json::to_value(hint).map_err(|err| err.to_string())?
        } else {
            let out = self
                .it
                .run_tool(
                    &tool,
                    args,
                    artifact.as_deref(),
                    hosts,
                    idempotency_key,
                    asks,
                )
                .await?;
            serde_json::to_value(out).map_err(|err| err.to_string())?
        };
        let effects = host.effects();
        effects.are_done()?;
        let saved = effects.saved.last().cloned();
        Ok(Said::Tool {
            result,
            effects,
            saved,
        })
    }

    fn whose<'a>(&'a self, known: &'a mock_host::ResolvedFixture) -> Of<'a> {
        match known {
            mock_host::ResolvedFixture::Thread(its) => Of::Thread(self.it.its(its)),
            mock_host::ResolvedFixture::Project(its) => Of::Project(its),
            mock_host::ResolvedFixture::Account(its) => Of::Account(its),
            mock_host::ResolvedFixture::Artifact(its) => Of::Artifact(its),
        }
    }
}

#[cfg(test)]
pub mod bundled_tests;
#[cfg(test)]
mod tests;
