use super::{HOUR_MS, store, updated::logs_at};
use crate::{
    gateway::{Result, Step, shared::mismatches::FoundHere},
    packs::is_a_name,
};
use meh_link::{
    api::{
        News,
        mismatches::{FoundMismatch, Mismatch, NumberedMismatch, Was},
    },
    seen,
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const JOINS_WITHIN_MS: u64 = HOUR_MS;
const LONGEST_PATH: usize = 200;
const MOST_AT_ONCE: usize = 100;
pub(super) const ABOUT: &str = "mismatch ";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Noted {
    pub(super) found: FoundMismatch,
    began_ms: u64,
    number: u64,
}

fn about(what: &Mismatch, on: DeviceId) -> Option<String> {
    let its = match what {
        Mismatch::Files { from, name, .. } => format!("files {from} {name}"),
        Mismatch::Copy { from, name } => {
            let name = name.as_deref().unwrap_or_default();
            format!("copy {from} {name}")
        }
        Mismatch::Unknown => return None,
    };
    Some(format!("{ABOUT}{on} {its}"))
}

fn on_a_line(path: &str) -> String {
    let path = seen::on_one_line(path);
    path.chars().take(LONGEST_PATH).collect()
}

fn fit_to_show(what: Mismatch) -> Option<Mismatch> {
    match what {
        Mismatch::Files {
            from,
            name,
            files,
            has_more,
        } if is_a_name(&name) => {
            let files = files.iter().map(|(path, was)| (on_a_line(path), *was));
            let mut its = Mismatch::of_files(from, &name, files);
            if let Mismatch::Files { has_more: its, .. } = &mut its {
                *its |= has_more;
            }
            Some(its)
        }
        Mismatch::Copy { ref name, .. } if name.as_deref().is_none_or(is_a_name) => Some(what),
        _ => None,
    }
}

fn joined(before: Mismatch, now: &Mismatch) -> Mismatch {
    let mut all = before;
    let (
        Mismatch::Files { has_more, .. },
        Mismatch::Files {
            files,
            has_more: more,
            ..
        },
    ) = (&mut all, now)
    else {
        return all;
    };
    *has_more |= more;
    let files: BTreeMap<String, Was> = files.clone();
    all.add(files);
    all
}

fn log(step: &mut Step, on: DeviceId, number: Option<u64>, what: Mismatch) -> Result<bool> {
    let Some(about) = about(&what, on) else {
        return Ok(false);
    };
    let last = store::last_noted(step.tx(), &about)?;
    if let (Some(number), Some(last)) = (number, &last)
        && number <= last.number
    {
        return Ok(false);
    }
    let (at_ms, cleared_ms) = (logs_at(step), step.index().notifications.cleared_ms);
    let joins =
        |last: &Noted| last.found.at_ms > cleared_ms && last.began_ms + JOINS_WITHIN_MS > at_ms;
    let noted = match last {
        Some(last) if joins(&last) => Noted {
            found: FoundMismatch {
                at_ms,
                what: joined(last.found.what, &what),
                ..last.found
            },
            number: number.unwrap_or(last.number),
            ..last
        },
        last => Noted {
            found: FoundMismatch {
                id: format!("{about} {at_ms}"),
                at_ms,
                on,
                what,
            },
            began_ms: at_ms,
            number: number.or(last.map(|last| last.number)).unwrap_or_default(),
        },
    };
    store::note(step.tx(), &about, &noted)?;
    Ok(true)
}

fn log_all(
    step: &mut Step,
    all: impl Iterator<Item = (DeviceId, Option<u64>, Mismatch)>,
) -> Result<()> {
    let mut is_news = false;
    for (on, number, what) in all {
        let from = match &what {
            Mismatch::Files { from, .. } | Mismatch::Copy { from, .. } => from,
            Mismatch::Unknown => continue,
        };
        if !step.settings().has_source(from) {
            continue;
        }
        if let Some(what) = fit_to_show(what) {
            is_news |= log(step, on, number, what)?;
        }
    }
    if is_news {
        let at_ms = logs_at(step);
        step.show(News::UpdatesFinished { at_ms });
    }
    Ok(())
}

pub fn found_here(step: &mut Step, all: Vec<FoundHere>) -> Result<()> {
    log_all(step, all.into_iter().map(|its| (its.on, None, its.what)))
}

pub fn found_on(step: &mut Step, device: DeviceId, all: Vec<NumberedMismatch>) -> Result<()> {
    let all = all.into_iter().take(MOST_AT_ONCE);
    log_all(step, all.map(|its| (device, Some(its.number), its.what)))
}
