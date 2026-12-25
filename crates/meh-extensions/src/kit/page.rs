use super::{Kit, Part, Pretend, Sample, names::Names, pretend::PretendActivity, steps::read};
use crate::{ThreadInList, shown};
use meh_link::api::{
    thread_activity::{ThreadActivities, ThreadActivity, ThreadDetails},
    views::PageFiles,
};
use meh_proto::{
    extension::{Package, SampledPage, TEST},
    id::ThreadId,
    ui::{ThreadRef, View},
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

fn defaults_of_activity() -> Value {
    let files = json!([{"path": "", "added": 0, "removed": 0}]);
    let step = json!({"kind": "other", "target": ""});
    let run = json!({"id": "", "state": "done", "started_ms": 0});
    let with = |base: &Value, more: Value| {
        let (mut its, more) = (base.clone(), more);
        if let (Some(its), Value::Object(more)) = (its.as_object_mut(), more) {
            its.extend(more);
        }
        its
    };
    let subagent = with(&run, json!({"current_step": step}));
    let counts = json!([{"kind": "other", "count": 1, "last": step}]);
    let group = with(
        &run,
        json!({"step_counts": counts, "current_step": step, "files": files, "subagents": [subagent]}),
    );
    json!({
        "title": "A thread", "state": "quiet", "started_ms": 0,
        "question": {"text": "", "choices": []},
        "waiting_on": [],
        "pull_requests": [{"number": 1, "url": "", "state": "open", "status": "open"}],
        "plan": {"done": 0, "in_progress": 0, "total": 0},
        "intervals": [{"state": "working", "started_ms": 0}],
        "groups": [group],
    })
}

fn defaults_of_details() -> Value {
    let files = json!([{"path": "", "added": 0, "removed": 0}]);
    let steps = json!([{"id": "", "kind": "other", "target": "", "started_ms": 0}]);
    let subagent = json!({"id": "", "state": "done", "started_ms": 0, "steps": steps});
    let group = json!({"id": "", "state": "done", "started_ms": 0, "steps": steps, "files": files,
        "subagents": [subagent]});
    json!({
        "plan": [{"text": "", "status": "pending"}],
        "question": {"text": "", "choices": []},
        "groups": [group],
    })
}

fn fill(value: &mut Value, defaults: &Value, index: usize) {
    match (value, defaults) {
        (Value::Array(items), Value::Array(of)) => {
            for (index, item) in items.iter_mut().enumerate() {
                of.iter().for_each(|of| fill(item, of, index));
            }
        }
        (Value::Object(fields), Value::Object(defaults)) => {
            for (name, default) in defaults {
                if let Some(its) = fields.get_mut(name) {
                    fill(its, default, 0);
                    continue;
                }
                let its = match default {
                    Value::Object(last) if name == "last" => {
                        let mut last = last.clone();
                        last.extend(
                            fields
                                .get("kind")
                                .map(|kind| ("kind".to_owned(), kind.clone())),
                        );
                        last.into()
                    }
                    Value::Object(_) => continue,
                    Value::Array(_) => json!([]),
                    _ if name == "id" => json!((index + 1).to_string()),
                    _ => default.clone(),
                };
                fields.insert(name.clone(), its);
            }
        }
        _ => {}
    }
}

fn with_defaults<T: DeserializeOwned>(
    fields: [&Map<String, Value>; 2],
    base: Value,
    defaults: &Value,
) -> Result<T, String> {
    let mut its = base;
    if let Some(its) = its.as_object_mut() {
        let given = fields.into_iter().flatten();
        its.extend(given.map(|(name, value)| (name.clone(), value.clone())));
    }
    fill(&mut its, defaults, 0);
    serde_json::from_value(its).map_err(|why| why.to_string())
}

impl Pretend {
    fn activity(&self) -> (&[PretendActivity], &[ThreadInList]) {
        match self {
            Self::Thread(its) => (&its.activity, its.subthreads.as_deref().unwrap_or_default()),
            Self::Project(its) => (&its.activity, its.threads.as_deref().unwrap_or_default()),
            Self::Account(_) => (&[], &[]),
        }
    }

    fn itself(&self, id: ThreadId) -> Option<Value> {
        match self {
            Self::Thread(its) if its.id == Some(id) => {
                Some(json!({"title": its.title.as_deref().unwrap_or("A thread")}))
            }
            _ => None,
        }
    }

    fn activity_of(
        &self,
        ThreadRef { thread, parent }: &ThreadRef,
    ) -> Result<Option<ThreadActivity>, String> {
        let (activity, listed) = self.activity();
        let Ok(id) = thread.parse::<ThreadId>() else {
            return Ok(None);
        };
        let its = activity.iter().find(|its| its.thread == id);
        let listed = listed.iter().find(|its| its.id == id);
        let known = listed.map(|its| json!({"title": its.title, "state": its.state}));
        let known = known.or_else(|| self.itself(id));
        if its.is_none() && known.is_none() {
            return Ok(None);
        }
        let known = known.as_ref().and_then(Value::as_object);
        let nothing = Map::new();
        let fields = its.map_or(&nothing, |its| &its.fields);
        let mut base = json!({"thread": thread});
        if let Some(parent) = parent {
            base["parent"] = json!(parent);
        }
        let fields = [known.unwrap_or(&nothing), fields];
        with_defaults(fields, base, &defaults_of_activity()).map(Some)
    }

    fn details(&self) -> Result<Map<String, Value>, String> {
        let nothing = Map::new();
        let all = self.activity().0.iter().map(|its| {
            let base = json!({"thread": its.thread});
            let fields = [&nothing, &its.details];
            let details: ThreadDetails = with_defaults(fields, base, &defaults_of_details())?;
            Ok((its.thread.to_string(), json!(details)))
        });
        all.collect()
    }
}

impl Kit {
    pub(super) fn page(
        &self,
        part: Part,
        given: Value,
        Sample { data, .. }: &Sample,
    ) -> Result<Option<SampledPage>, String> {
        let Some(PageFiles { html, code }) = self.it.page_files()? else {
            return Ok(None);
        };
        let clicks = serde_json::from_value(given["clicks"].clone()).unwrap_or_default();
        let (given, names) = Pretend::sample(part, given)?;
        let View::Html(its) = read(&names.known(data))?.view else {
            return Ok(None);
        };
        let wrong = |why| format!("samples.{}.activity in {TEST}: {why}", part.name());
        let items = its.threads.map(|all| {
            let all = all
                .iter()
                .filter_map(|its| given.activity_of(its).transpose());
            all.collect::<Result<Vec<_>, _>>()
        });
        let threads = items.transpose().map_err(wrong)?;
        let threads = threads.map(|items| json!(ThreadActivities { items, omitted: 0 }));
        let place = match (part, &given) {
            (Part::Page, Pretend::Account(_)) => "page of its account",
            (part, _) => part.name(),
        };
        let page = SampledPage {
            place: place.to_owned(),
            html,
            code,
            data: its.data,
            threads,
            details: given.details().map_err(wrong)?,
            clicks,
        };
        with_mock_names(&names, &page).map(Some)
    }
}

#[derive(Clone, Debug, Default)]
pub struct PageState {
    pub at: Option<Value>,
    pub actions: Vec<Value>,
}

pub fn render_sample(
    package: &Package,
    test: &str,
    place: &str,
    PageState { at, actions }: &PageState,
) -> Result<Option<SampledPage>, String> {
    let kit = Kit::of(package, test)?;
    let part = match place {
        "panel" => Part::Panel,
        _ => Part::Page,
    };
    let given = kit.samples()?.remove(part.name()).unwrap_or_default();
    let mut call = json!({"call": "sample", "part": part, "actions": actions});
    if let Some(at) = at {
        call["at"] = at.clone();
    }
    let sample = shown(&kit.runs(&call)?)?;
    kit.page(part, given, &sample)
}

fn with_mock_names(names: &Names, page: &SampledPage) -> Result<SampledPage, String> {
    let its = json!({"data": page.data, "threads": page.threads, "details": page.details});
    let its: Value =
        serde_json::from_str(&names.back(&its.to_string())).map_err(|why| why.to_string())?;
    Ok(SampledPage {
        data: its["data"].clone(),
        threads: Some(its["threads"].clone()).filter(|its| !its.is_null()),
        details: its["details"].as_object().cloned().unwrap_or_default(),
        ..page.clone()
    })
}
