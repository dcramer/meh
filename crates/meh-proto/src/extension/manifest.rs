use super::{FOR_AN_OLDER_MEH, MANIFEST, MIN_API};
use serde_json::Value;

const CLIENTS: &str = "extensions";
const OURS: &str = "tools.meh";

pub fn is_too_old(ours: &Value) -> bool {
    ours["api"].as_u64().is_some_and(|api| api < MIN_API.into())
}

pub struct Manifest {
    whole: Value,
    pub ours: Value,
}

impl Manifest {
    pub fn read(text: &str) -> Result<Self, String> {
        let cant = |why: &dyn std::fmt::Display| format!("{MANIFEST} can't be read: {why}");
        let mut whole: Value = serde_json::from_str(text).map_err(|error| cant(&error))?;
        let clients = whole.get_mut(CLIENTS).and_then(Value::as_object_mut);
        let clients = clients.ok_or_else(|| cant(&"missing field `extensions`"))?;
        let ours = clients.remove(OURS);
        let ours = ours.ok_or_else(|| cant(&"missing field `tools.meh`"))?;
        match is_too_old(&ours) {
            true => Err(FOR_AN_OLDER_MEH.to_owned()),
            false => Ok(Self { whole, ours }),
        }
    }

    pub fn written_for(mut self, api: u32) -> Option<String> {
        self.ours["api"] = api.into();
        let clients = self.whole.get_mut(CLIENTS)?.as_object_mut()?;
        clients.insert(OURS.to_owned(), self.ours);
        Some(self.whole.to_string())
    }
}

fn says(ours: &Value, path: &str) -> Option<String> {
    let its = ours.pointer(path)?.as_str()?;
    (!its.trim().is_empty()).then(|| its.to_owned())
}

pub fn as_written(text: &str) -> Value {
    let whole: Value = serde_json::from_str(text).unwrap_or_default();
    whole[CLIENTS][OURS].clone()
}

pub fn first_that_says(text: &str, what: &str) -> Option<String> {
    let ours = as_written(text);
    let mut all = ["", "/panel", "/artifact", "/page", "/server/screens"].into_iter();
    all.find_map(|part| says(&ours, &format!("{part}/{what}")))
        .or_else(|| {
            let pages = ours.get("pages")?.as_object()?;
            pages.values().find_map(|page| {
                let its = page.get(what)?.as_str()?;
                (!its.trim().is_empty()).then(|| its.to_owned())
            })
        })
}

pub fn its_provider_says(text: &str, what: &str) -> Option<String> {
    says(&as_written(text), &format!("/provider/{what}"))
}

pub fn display(text: &str) -> Value {
    as_written(text).get("display").cloned().unwrap_or_default()
}
