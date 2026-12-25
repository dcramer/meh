use super::{Kit, Part, Pretend, Sample, names::Names, pretend::PretendWork, steps::read};
use crate::ThreadInList;
use meh_link::api::{
    views::PageFiles,
    worked::{Details, Work, Worked},
};
use meh_proto::{
    extension::{Sampled, TEST},
    id::ThreadId,
    ui::{View, WorkOf},
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

fn filled<T: DeserializeOwned>(all: [&Map<String, Value>; 2], more: Value) -> Result<T, String> {
    let Value::Object(mut its) = more else {
        return Err("it isn't an object".to_owned());
    };
    for (name, value) in all.into_iter().flatten() {
        its.insert(name.clone(), value.clone());
    }
    serde_json::from_value(its.into()).map_err(|why| why.to_string())
}

impl Pretend {
    fn work(&self) -> (&[PretendWork], &[ThreadInList]) {
        match self {
            Self::Thread(its) => (&its.work, its.subthreads.as_deref().unwrap_or_default()),
            Self::Project(its) => (&its.work, its.threads.as_deref().unwrap_or_default()),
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

    fn done_by(&self, WorkOf { thread, below }: &WorkOf) -> Result<Option<Work>, String> {
        let (work, listed) = self.work();
        let Ok(id) = thread.parse::<ThreadId>() else {
            return Ok(None);
        };
        let its = work.iter().find(|its| its.thread == id);
        let listed = listed.iter().find(|its| its.id == id);
        let known = listed.map(|its| json!({"title": its.title, "state": its.state}));
        let known = known.or_else(|| self.itself(id));
        if its.is_none() && known.is_none() {
            return Ok(None);
        }
        let known = known.as_ref().and_then(Value::as_object);
        let nothing = Map::new();
        let work = its.map_or(&nothing, |its| &its.work);
        let mut base = json!({"thread": thread, "title": "A thread", "state": "quiet", "waits": [],
            "pull_requests": [], "from_ms": 0, "spans": [], "parts": []});
        if let Some(below) = below {
            base["below"] = json!(below);
        }
        filled([known.unwrap_or(&nothing), work], base).map(Some)
    }

    fn details(&self) -> Result<Map<String, Value>, String> {
        let nothing = Map::new();
        let all = self.work().0.iter().map(|its| {
            let base = json!({"thread": its.thread, "plan": [], "parts": []});
            let details: Details = filled([&nothing, &its.details], base)?;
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
    ) -> Result<Option<Sampled>, String> {
        let Some(PageFiles { html, code }) = self.it.page_files()? else {
            return Ok(None);
        };
        let taps = serde_json::from_value(given["taps"].clone()).unwrap_or_default();
        let (given, names) = Pretend::sample(part, given)?;
        let View::Html(its) = read(&names.known(data))?.view else {
            return Ok(None);
        };
        let wrong = |why| format!("samples.{}.work in {TEST}: {why}", part.name());
        let items = its.threads.map(|all| {
            let all = all.iter().filter_map(|its| given.done_by(its).transpose());
            all.collect::<Result<Vec<_>, _>>()
        });
        let threads = items.transpose().map_err(wrong)?;
        let threads = threads.map(|items| json!(Worked { items, omitted: 0 }));
        let of = match (part, &given) {
            (Part::Page, Pretend::Account(_)) => "page of its account",
            (part, _) => part.name(),
        };
        let page = Sampled {
            of: of.to_owned(),
            html,
            code,
            data: its.data,
            threads,
            details: given.details().map_err(wrong)?,
            taps,
        };
        back(&names, &page).map(Some)
    }
}

fn back(names: &Names, page: &Sampled) -> Result<Sampled, String> {
    let its = json!({"data": page.data, "threads": page.threads, "details": page.details});
    let its: Value =
        serde_json::from_str(&names.back(&its.to_string())).map_err(|why| why.to_string())?;
    Ok(Sampled {
        data: its["data"].clone(),
        threads: Some(its["threads"].clone()).filter(|its| !its.is_null()),
        details: its["details"].as_object().cloned().unwrap_or_default(),
        ..page.clone()
    })
}
