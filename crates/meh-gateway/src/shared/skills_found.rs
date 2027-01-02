use super::flags::Raised;
use crate::Step;
use meh_daemon_common::packs::is_a_name;
use meh_link::{
    api::{
        flags::{Evidence, Flag, Icon},
        mismatches::{MOST_FILES, Mismatch, Was},
    },
    shared::SkillOrigin,
    text_sanitize,
};
use meh_proto::id::{DeviceId, ThreadId};

const LONGEST_PATH: usize = 200;
const MOST_LINES: usize = 20;
const LONGEST_LINE: usize = 200;
const MOST_TEXT: usize = 8 * 1024;

fn shortened(text: String, most: usize) -> String {
    text.chars().take(most).collect()
}

fn source(step: &Step, from: &SkillOrigin) -> Option<String> {
    let its = step.index().skill_source(from)?;
    Some(its.name.clone())
}

fn runs(step: &Step, on: DeviceId, thread: ThreadId) -> bool {
    let listed = step.index().threads.get(&thread);
    listed.is_some_and(|listed| listed.worker == on)
}

fn word(was: Was) -> &'static str {
    match was {
        Was::Missing => "Missing",
        Was::Added => "Added",
        Was::Changed | Was::Unknown => "Changed",
    }
}

fn text_to_show(lines: &[String], left: &mut usize) -> Vec<String> {
    let mut shown = vec![];
    for line in lines.iter().take(MOST_LINES) {
        let line = shortened(text_sanitize::line(line), LONGEST_LINE);
        let Some(after) = left.checked_sub(line.len()) else {
            break;
        };
        *left = after;
        shown.push(line);
    }
    shown
}

pub fn flag_of(step: &Step, on: DeviceId, what: Mismatch) -> Option<Raised> {
    let (from, name) = match &what {
        Mismatch::Files { from, name, .. } => (from.clone(), Some(name.clone())),
        Mismatch::Copy { from, name } => (from.clone(), name.clone()),
        Mismatch::Unknown => return None,
    };
    if !step.settings().has_source(&from) || !name.as_deref().is_none_or(is_a_name) {
        return None;
    }
    let of = source(step, &from);
    let known = name.as_deref().unwrap_or_default();
    let flag = Flag {
        title: String::new(),
        of,
        did: None,
        icon: Icon::Files,
        on,
        thread: None,
        evidence: vec![],
        has_more: false,
    };
    let (kind, flag) = match what {
        Mismatch::Files {
            files,
            has_more,
            text,
            thread,
            was_put_back,
            ..
        } => {
            let mut left = MOST_TEXT;
            let evidence = files.iter().take(MOST_FILES).map(|(path, was)| Evidence {
                name: shortened(text_sanitize::on_one_line(path), LONGEST_PATH),
                word: word(*was).to_owned(),
                at_ms: None,
                text: match (was, text.get(path)) {
                    (Was::Changed, Some(lines)) => text_to_show(lines, &mut left),
                    _ => vec![],
                },
            });
            let flag = Flag {
                title: format!("The skill {known} was changed"),
                did: was_put_back.then(|| "Restored".to_owned()),
                thread: thread.filter(|thread| runs(step, on, *thread)),
                evidence: evidence.collect(),
                has_more: has_more || files.len() > MOST_FILES,
                ..flag
            };
            ("files", flag)
        }
        _ => {
            let title = match &name {
                Some(name) => format!("A damaged copy of the skill {name} wasn't used"),
                None => "A damaged copy of skills wasn't used".to_owned(),
            };
            ("copy", Flag { title, ..flag })
        }
    };
    Some(Raised {
        about: format!("{kind} {on} {from} {known}"),
        goes_on: true,
        is_read: false,
        flag,
    })
}
