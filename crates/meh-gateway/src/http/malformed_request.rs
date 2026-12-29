#[cfg(test)]
mod tests;

use crate::{Core, Gateway, Result};
use meh_link::{
    api::{Report, gateway_rpc},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::DeviceId;
use serde::Deserialize;
use serde_json::Value;

const MOST_NAMED: usize = 20;
const LONGEST_NAME: usize = 40;

struct Unreadable {
    kind: String,
    why: String,
    asks: Option<u64>,
    answers: Option<u64>,
}

fn without_what_it_said(error: &serde_json::Error) -> String {
    let said = error.to_string();
    if said.starts_with("missing field") {
        return said;
    }
    let what = said.split(['"', '`']).next().unwrap_or_default().trim_end();
    match said.rsplit_once(", expected ") {
        Some((before, expected)) if before.len() >= what.len() => {
            format!("{what}, expected {expected}")
        }
        _ => what.to_owned(),
    }
}

impl Unreadable {
    fn new(said: &Value, error: &serde_json::Error) -> Self {
        let kind = said["report"].as_str().unwrap_or_default();
        let number = |of: &str, field: &str| said[field].as_u64().filter(|_| kind == of);
        Self {
            kind: kind.chars().take(LONGEST_NAME).collect(),
            why: without_what_it_said(error),
            asks: number("ask", "ask"),
            answers: number("answer", "order"),
        }
    }
}

fn read(said: Vec<Value>) -> (Vec<Report>, Vec<Unreadable>) {
    let (mut reports, mut unreadable) = (vec![], vec![]);
    for said in said {
        match Report::deserialize(&said) {
            Ok(report) => reports.push(report),
            Err(error) => unreadable.push(Unreadable::new(&said, &error)),
        }
    }
    (reports, unreadable)
}

fn takes(core: &mut Core, worker: DeviceId, link: u64, unreadable: Vec<Unreadable>) {
    for its in unreadable {
        let Some(link) = core.links.get_mut(worker).filter(|its| its.id == link) else {
            return;
        };
        let is_new = link.unreadable.len() < MOST_NAMED && link.unreadable.insert(its.kind.clone());
        if is_new {
            let (kind, why) = (&its.kind, &its.why);
            tracing::error!(device = %worker, kind, why, "couldn't read what a device reported");
        }
        let failure = |whose: &str| {
            let why = format!("{whose} meh needs an update first");
            RpcError::new(RpcErrorKind::TooOld, why)
        };
        if let Some(ask) = its.asks {
            let result = Err(failure("this device's"));
            core.view()
                .send(worker, gateway_rpc::Answered { ask, result });
        }
        if let Some(order) = its.answers {
            core.links
                .answers(worker, order, Err(failure("that device's")));
        }
    }
}

impl Gateway {
    pub fn hears(&self, worker: DeviceId, link: u64, said: Vec<Value>) -> Result<bool> {
        let (reports, unreadable) = read(said);
        let is_linked = self.report(worker, link, reports)?;
        if is_linked && !unreadable.is_empty() {
            self.with(|core| takes(core, worker, link, unreadable));
        }
        Ok(is_linked)
    }
}
