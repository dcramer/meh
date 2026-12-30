use super::{API, MANIFEST, needs_api};
use serde_json::{Map, Value};

pub const ONE_SHAPE: u32 = 11;
const CLIENTS: &str = "extensions";
const OURS: &str = "tools.meh";
const OLD_DISPLAY: &str = "tools.meh.display";
const SINCE: [&str; 2] = ["server", "display"];
const GONE: &str = "tags";
const OLD_SCOPES: &str = "may";
const IN_A_PANEL: [&str; 4] = ["name", "icon", "opens", "draws"];
const IN_SCREENS: [&str; 2] = ["name", "icon"];
const AS_AN_OLDER_ENGINE_LOADS_IT: &str = include_str!("manifest_compat/older.js");

enum Said {
    Alike,
    As(&'static str),
    AsAPart,
}

struct Moved {
    within: &'static str,
    old: &'static str,
    new: &'static str,
    said: Said,
}

const fn moved(within: &'static str, old: &'static str, new: &'static str) -> Moved {
    let said = Said::Alike;
    Moved {
        within,
        old,
        new,
        said,
    }
}

const fn said(old: &'static str, new: &'static str, said: Said) -> Moved {
    Moved {
        within: "",
        old,
        new,
        said,
    }
}

const MOVED: [Moved; 37] = [
    said("settings", "settings", Said::AsAPart),
    moved("", "settings_writes", "settings/writes"),
    said("sends_threads", "settings/exports", Said::As("sentry")),
    moved("", "opens", "panel/opens"),
    moved("", "needs", "server/platform"),
    moved("", "programs", "server/requires"),
    moved("", "checks", "server/check"),
    moved("", "screens", "server/screens"),
    said("on_device", "server/runs_on", Said::As("host")),
    moved("", "commands", "account/commands"),
    moved("account/who", "at", "pointer"),
    moved("agent", "protocol", "adapter/protocol"),
    moved("agent", "command", "adapter/command"),
    moved("agent", "args", "adapter/args"),
    moved("agent", "version", "program/version"),
    moved("agent", "get", "program/get"),
    moved("agent", "signs_in", "sign_in"),
    moved("agent/sign_in", "with", "login_args"),
    moved("agent/sign_in", "out", "logout_args"),
    moved("agent/sign_in", "folder_in", "home_env"),
    moved("agent/sign_in", "leaves", "watched_files"),
    moved("agent/sign_in", "one_a_device", "single_account"),
    moved("agent/sign_in", "for_sandboxes", "sandbox_file"),
    moved("agent", "keeps", "local"),
    moved("agent/local", "usual", "home"),
    moved("agent", "as_it_is", "local/accounts"),
    moved("provider/apis/*", "at", "url"),
    moved("provider/apis/*", "sends", "headers"),
    moved("provider/models", "at", "url"),
    moved("provider/models", "sends", "headers"),
    moved("provider/check", "at", "url"),
    moved("provider/check", "sends", "headers"),
    moved("provider/credit", "at", "url"),
    moved("provider/credit", "sends", "headers"),
    moved("provider/limits", "at", "url"),
    moved("provider/limits", "sends", "headers"),
    moved("provider", "session", "session_header"),
];

type Fields = Map<String, Value>;

fn each_at<'a>(its: &'a mut Value, path: &str) -> Vec<&'a mut Fields> {
    let Some(fields) = its.as_object_mut() else {
        return vec![];
    };
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    match first {
        "" => vec![fields],
        "*" => {
            let all = fields.values_mut();
            all.flat_map(|its| each_at(its, rest)).collect()
        }
        name => {
            let its = fields.get_mut(name);
            its.map(|its| each_at(its, rest)).unwrap_or_default()
        }
    }
}

fn takes(fields: &mut Fields, path: &str) -> Option<Value> {
    let Some((part, name)) = path.split_once('/') else {
        return fields.remove(path);
    };
    fields.get_mut(part)?.as_object_mut()?.remove(name)
}

impl Moved {
    fn path(&self) -> String {
        match self.within {
            "" => self.new.replace('/', "."),
            within => format!("{within}/{}", self.new).replace('/', "."),
        }
    }

    fn old_path(&self) -> String {
        match self.within {
            "" => self.old.to_owned(),
            within => format!("{within}/{}", self.old).replace('/', "."),
        }
    }

    fn is_the_same(&self) -> bool {
        self.old == self.new
    }

    fn renews(&self, fields: &mut Fields) -> Result<(), String> {
        let is_new = !self.is_the_same() && takes(fields, self.new).is_some();
        let renewed = self.moves(fields);
        match is_new {
            true => Err(needs_api(&self.path(), ONE_SHAPE)),
            false => renewed,
        }
    }

    fn moves(&self, fields: &mut Fields) -> Result<(), String> {
        let Some(value) = fields.remove(self.old) else {
            return Ok(());
        };
        let is_off = value == false && self.within.is_empty();
        let value = match (&self.said, value) {
            _ if is_off => return Ok(()),
            (Said::Alike, value) => value,
            (Said::As(word), Value::Bool(true)) => Value::from(*word),
            (Said::AsAPart, Value::Bool(true)) => Fields::new().into(),
            (Said::As(_) | Said::AsAPart, _) => {
                let how = needs_api(&self.path(), ONE_SHAPE);
                return Err(format!("{how}. Before, {} is true or false", self.old));
            }
        };
        let Some((part, name)) = self.new.split_once('/') else {
            fields.insert(self.new.to_owned(), value);
            return Ok(());
        };
        if matches!(part, "panel" | "settings" | "account") && !fields.contains_key(part) {
            let is_empty = part == "panel" || value.as_object().is_some_and(Fields::is_empty);
            return match is_empty {
                true => Ok(()),
                false if part == "account" => {
                    Err(format!("{MANIFEST}: {} need an account", self.old))
                }
                false => Err(format!("{MANIFEST}: {} needs {part}", self.old)),
            };
        }
        let part = fields.entry(part).or_insert_with(|| Fields::new().into());
        if let Some(part) = part.as_object_mut() {
            part.insert(name.to_owned(), value);
        }
        Ok(())
    }

    fn goes_back(&self, fields: &mut Fields) -> Option<()> {
        let Some(value) = takes(fields, self.new) else {
            return Some(());
        };
        let value = match (&self.said, value) {
            (Said::Alike, value) => value,
            (Said::As(word), value) if value == *word => true.into(),
            (Said::AsAPart, Value::Object(its)) if its.is_empty() => true.into(),
            (Said::As(_), Value::Null) => Value::Null,
            (Said::As(_) | Said::AsAPart, _) => return None,
        };
        fields.insert(self.old.to_owned(), value);
        Some(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NormalizedManifest {
    pub ours: Value,
    pub mistake: Option<String>,
}

fn only_known(part: Option<&mut Value>, known: &[&str]) {
    if let Some(its) = part.and_then(Value::as_object_mut) {
        its.retain(|name, _| known.contains(&&**name));
    }
}

fn leaves_out_nulls(its: &mut Value) {
    if let Some(fields) = its.as_object_mut() {
        fields.retain(|_, its| !its.is_null());
        fields.values_mut().for_each(leaves_out_nulls);
    }
}

fn leaves_out_what_says_nothing(ours: &mut Value) {
    leaves_out_nulls(ours);
    let is_empty = |its: &Value| its.as_array().is_some_and(Vec::is_empty);
    if let Some(fields) = ours.as_object_mut() {
        fields.retain(|_, its| !is_empty(its));
    }
}

fn renewed(mut ours: Value, display: Option<Value>) -> NormalizedManifest {
    let mut mistakes = vec![];
    if let Some(its) = ours.as_object_mut() {
        its.retain(|name, value| name != GONE && !value.is_null());
        for name in SINCE {
            if its.remove(name).is_some() {
                mistakes.push(needs_api(name, ONE_SHAPE));
            }
        }
        if let Some(scopes) = its.remove(OLD_SCOPES)
            && its.insert("scopes".to_owned(), scopes).is_some()
        {
            mistakes.push(format!("{MANIFEST}: may and scopes are the same. Say one"));
        }
    }
    for moved in &MOVED {
        let all = each_at(&mut ours, moved.within).into_iter();
        mistakes.extend(all.filter_map(|fields| moved.renews(fields).err()));
    }
    only_known(ours.get_mut("panel"), &IN_A_PANEL);
    only_known(ours.pointer_mut("/server/screens"), &IN_SCREENS);
    if let (Some(its), Some(display)) = (ours.as_object_mut(), display) {
        its.insert("display".to_owned(), display);
    }
    let mistake = mistakes.into_iter().next();
    NormalizedManifest { ours, mistake }
}

fn is_only_new(ours: &mut Value, display: Option<&Value>) -> Result<(), String> {
    let was = |old: &str, new: &str| {
        let since = format!(r#"since "api": {ONE_SHAPE}"#);
        Err(format!("{MANIFEST}: {old} is {new} {since}"))
    };
    if display.is_some() {
        return was(OLD_DISPLAY, "display in tools.meh");
    }
    for moved in MOVED.iter().filter(|moved| !moved.is_the_same()) {
        let mut all = each_at(ours, moved.within).into_iter();
        if all.any(|fields| fields.contains_key(moved.old)) {
            return was(&moved.old_path(), &moved.path());
        }
    }
    Ok(())
}

pub fn read_block(ours: Value) -> Result<NormalizedManifest, String> {
    read_both(ours, None)
}

fn read_both(mut ours: Value, display: Option<Value>) -> Result<NormalizedManifest, String> {
    let api = ours["api"].as_u64().unwrap_or_default();
    if api < ONE_SHAPE.into() {
        return Ok(renewed(ours, display));
    }
    if api <= API.into() {
        is_only_new(&mut ours, display.as_ref())?;
    }
    let mistake = None;
    Ok(NormalizedManifest { ours, mistake })
}

pub struct Manifest {
    whole: Value,
    pub said: NormalizedManifest,
}

impl Manifest {
    pub fn read(text: &str) -> Result<Self, String> {
        let cant = |why: &dyn std::fmt::Display| format!("{MANIFEST} can't be read: {why}");
        let mut whole: Value = serde_json::from_str(text).map_err(|error| cant(&error))?;
        let clients = whole.get_mut(CLIENTS).and_then(Value::as_object_mut);
        let clients = clients.ok_or_else(|| cant(&"missing field `extensions`"))?;
        let ours = clients.remove(OURS);
        let ours = ours.ok_or_else(|| cant(&"missing field `tools.meh`"))?;
        let display = clients.remove(OLD_DISPLAY);
        Ok(Self {
            said: read_both(ours, display)?,
            whole,
        })
    }

    pub fn written_for(mut self, api: u32) -> Option<String> {
        let mut ours = self.said.ours;
        ours["api"] = api.into();
        let mut display = None;
        if api < ONE_SHAPE {
            for moved in MOVED.iter().rev() {
                let mut all = each_at(&mut ours, moved.within).into_iter();
                all.try_for_each(|fields| moved.goes_back(fields))?;
            }
            for part in ["/server", "/agent/adapter", "/agent/program"] {
                let (above, name) = part.rsplit_once('/')?;
                let Some(fields) = ours.pointer_mut(above).and_then(Value::as_object_mut) else {
                    continue;
                };
                let is_left = |its: &Value| its.as_object().is_none_or(|its| !its.is_empty());
                if fields.remove(name).as_ref().is_some_and(is_left) {
                    return None;
                }
            }
            display = ours.as_object_mut()?.remove("display");
            leaves_out_what_says_nothing(&mut ours);
        }
        let clients = self.whole.get_mut(CLIENTS)?.as_object_mut()?;
        clients.insert(OURS.to_owned(), ours);
        clients.extend(display.map(|its| (OLD_DISPLAY.to_owned(), its)));
        Some(self.whole.to_string())
    }
}

fn anything_in(text: &str) -> Value {
    if let Ok(manifest) = Manifest::read(text) {
        return manifest.said.ours;
    }
    as_written(text)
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
    let ours = anything_in(text);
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
    says(&anything_in(text), &format!("/provider/{what}"))
}

pub fn display(text: &str) -> Value {
    let ours = anything_in(text);
    ours.get("display").cloned().unwrap_or_default()
}

pub fn account_once_saved(mut account: Value) -> Value {
    let who = MOVED
        .iter()
        .filter(|moved| moved.within.starts_with("account/"));
    for moved in who {
        let within = moved.within.split_once('/').map_or("", |(_, rest)| rest);
        for fields in each_at(&mut account, within) {
            if let Some(value) = fields.remove(moved.old) {
                fields.entry(moved.new).or_insert(value);
            }
        }
    }
    account
}

pub fn as_an_older_engine_loads_it(code: &str) -> String {
    let line = AS_AN_OLDER_ENGINE_LOADS_IT.trim_end_matches('\n');
    match code.starts_with(line) {
        true => code.to_owned(),
        false => format!("{line}{code}"),
    }
}

#[cfg(test)]
mod tests;
