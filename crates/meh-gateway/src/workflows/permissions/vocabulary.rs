use super::refused;
use crate::{
    GatewayError, Keep, Result, View, While,
    shared::permissions::{AskedBy, Leads, Look, Outcome},
};
use meh_link::{
    api::{
        Index, Scope,
        settings::{SetHeardAs, SetWord},
    },
    shared::{
        setting::Setting as _,
        vocabulary::{LONGEST, MOST_HEARD_AS, MOST_WORDS, VocabularyEntry, is_same, typed},
    },
    text_sanitize::on_one_line,
};
use meh_proto::{formatting, id::ThreadId, thread::ThreadTarget};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const ALIASES: &[&str] = &[
    "speech",
    "vocabulary",
    "vocab",
    "dictation",
    "override",
    "overrides",
    "pronunciation",
];
const MOST_OPS: usize = 200;
const EMPTY: &str = "give at least one of add, remove_words, or remove_heard_as";
const TOO_MANY_OPS: &str = "change at most 200 speech word entries at once";
const IS_ARCHIVED: &str = "this thread is archived";
const FROM_UNATTENDED: &str = "an unattended automation run cannot change speech words";
const SANDBOXED_NO_WORDS: &str = "a sandboxed thread cannot access or change speech words";
const GROUPED_NO_WORDS: &str = "speech words are shared across all groups and cannot be accessed from a grouped device or project";
const SPACE_DELETING: &str = "that space is being deleted";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetWords {
    #[serde(default)]
    add: Vec<AddWord>,
    #[serde(default)]
    remove_words: Vec<String>,
    #[serde(default)]
    remove_heard_as: Vec<RemoveHeardAs>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddWord {
    word: String,
    #[serde(default)]
    heard_as: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveHeardAs {
    word: String,
    heard_as: Vec<String>,
}

impl SetWords {
    fn op_count(&self) -> usize {
        let adds: usize = self.add.iter().map(|entry| 1 + entry.heard_as.len()).sum();
        let removes: usize = self
            .remove_heard_as
            .iter()
            .map(|entry| entry.heard_as.len())
            .sum();
        adds + self.remove_words.len() + removes
    }
}

pub fn names_vocabulary(about: &str) -> bool {
    let without_repositories = about.split_whitespace().filter(|its| !its.contains('/'));
    let mut words =
        without_repositories.flat_map(|its| its.split(|its: char| !its.is_alphanumeric()));
    words.any(|word| ALIASES.contains(&word.to_lowercase().as_str()))
}

pub fn may_access(view: &View, thread: ThreadId) -> Result<()> {
    may_access_index(view.index(), thread)
}

fn may_access_index(index: &Index, thread: ThreadId) -> Result<()> {
    let listed = index.threads.get(&thread).ok_or(GatewayError::NoThread)?;
    if let ThreadTarget::Space(space_id) = listed.target {
        let space = index
            .spaces
            .get(&space_id)
            .ok_or_else(|| refused("that space was deleted"))?;
        if space.deleting {
            return Err(refused(SPACE_DELETING));
        }
        if space.group.is_some() {
            return Err(refused(GROUPED_NO_WORDS));
        }
    }
    if listed.summary.is_sandboxed {
        return Err(refused(SANDBOXED_NO_WORDS));
    }
    let device_ungrouped = index
        .state
        .devices
        .get(&listed.worker)
        .is_some_and(|device| device.group.is_none());
    let target_ungrouped = index
        .state
        .group_of(listed.target)
        .is_none_or(Option::is_none);
    if !device_ungrouped || !target_ungrouped {
        return Err(refused(GROUPED_NO_WORDS));
    }
    Ok(())
}

pub fn listed_for_agents(view: &View, _: AskedBy) -> Vec<Value> {
    let mut words: Vec<_> = view.index().state.words.iter().collect();
    words.sort_by_key(|(word, _)| word.to_lowercase());
    words
        .into_iter()
        .map(|(word, entry)| json!({"word": word, "heard_as": entry.heard_as}))
        .collect()
}

pub fn limits() -> Value {
    json!({
        "max_words": MOST_WORDS,
        "max_heard_as": MOST_HEARD_AS,
        "max_chars": LONGEST,
    })
}

pub async fn set(look: Look, by: AskedBy, with: SetWords) -> Result<Leads> {
    let ops = with.op_count();
    if ops == 0 {
        return Err(refused(EMPTY));
    }
    if ops > MOST_OPS {
        return Err(refused(TOO_MANY_OPS));
    }
    let (summary, total) = look.gateway().with(|core| {
        let worker = {
            let view = core.view();
            let index = view.index();
            let listed = index
                .threads
                .get(&by.thread)
                .ok_or(GatewayError::NoThread)?;
            if listed.summary.archived.is_some() {
                return Err(refused(IS_ARCHIVED));
            }
            if listed.is_hidden_automation() {
                return Err(refused(FROM_UNATTENDED));
            }
            may_access_index(index, by.thread)?;
            let worker = listed.worker;
            let device = index
                .state
                .devices
                .get(&worker)
                .ok_or(GatewayError::NotPaired)?;
            if device.suspended.is_some() {
                return Err(GatewayError::Suspended);
            }
            if !view.device_may(worker, Scope::Work) {
                return Err(GatewayError::NotPaired);
            }
            worker
        };
        core.save_by(Some(worker), While::ItsTheGateway, Keep::ForSure, |step| {
            let before = step.settings().clone();
            let now_ms = step.now_ms();
            step.edit(|state| {
                for entry in &with.remove_heard_as {
                    let wanted_word = on_one_line(&entry.word);
                    let Some(word) = find_word(&state.words, &wanted_word) else {
                        continue;
                    };
                    for raw_heard in &entry.heard_as {
                        let wanted_heard = on_one_line(raw_heard);
                        let Some(heard) = state
                            .words
                            .get(&word)
                            .and_then(|of| find_heard(&of.heard_as, &wanted_heard))
                        else {
                            continue;
                        };
                        SetHeardAs {
                            word: word.clone(),
                            heard,
                            on: false,
                        }
                        .apply(state, now_ms)?;
                    }
                }

                for raw_word in &with.remove_words {
                    let wanted = on_one_line(raw_word);
                    let Some(word) = find_word(&state.words, &wanted) else {
                        continue;
                    };
                    SetWord { word, on: false }.apply(state, now_ms)?;
                }

                for entry in &with.add {
                    let word = typed(&entry.word)?;
                    SetWord {
                        word: word.clone(),
                        on: true,
                    }
                    .apply(state, now_ms)?;
                    for raw_heard in &entry.heard_as {
                        let heard = typed(raw_heard)?;
                        SetHeardAs {
                            word: word.clone(),
                            heard,
                            on: true,
                        }
                        .apply(state, now_ms)?;
                    }
                }

                Ok(())
            })?;

            let total = step.settings().words.len();
            let diff = net_diff(&before.words, &step.settings().words);
            for line in diff.audit_lines(&before) {
                step.log(line);
            }
            Ok((diff.summary_parts(), total))
        })
    })?;
    let says = if summary.is_empty() {
        format!("those speech words are already set that way ({total}/{MOST_WORDS} words)")
    } else {
        format!(
            "updated speech words: {} ({total}/{MOST_WORDS} words)",
            summary.join(", ")
        )
    };
    Ok(Leads::IsDone(Outcome {
        says,
        renews_agent: false,
        awaits: None,
    }))
}

struct NetDiff {
    added_words: Vec<String>,
    removed_words: Vec<String>,
    added_heard_as: Vec<(String, String)>,
    removed_heard_as: Vec<(String, String)>,
}

impl NetDiff {
    fn audit_lines(&self, before: &meh_link::shared::State) -> Vec<String> {
        let mut lines = vec![];
        for (word, heard) in &self.removed_heard_as {
            lines.push(
                SetHeardAs {
                    word: word.clone(),
                    heard: heard.clone(),
                    on: false,
                }
                .describe(before),
            );
        }
        for word in &self.removed_words {
            lines.push(
                SetWord {
                    word: word.clone(),
                    on: false,
                }
                .describe(before),
            );
        }
        for word in &self.added_words {
            lines.push(
                SetWord {
                    word: word.clone(),
                    on: true,
                }
                .describe(before),
            );
        }
        for (word, heard) in &self.added_heard_as {
            lines.push(
                SetHeardAs {
                    word: word.clone(),
                    heard: heard.clone(),
                    on: true,
                }
                .describe(before),
            );
        }
        lines
    }

    fn summary_parts(&self) -> Vec<String> {
        let mut parts = vec![];
        if !self.added_words.is_empty() {
            parts.push(format!(
                "added {}",
                formatting::count(self.added_words.len() as u64, "word")
            ));
        }
        if !self.added_heard_as.is_empty() {
            parts.push(format!(
                "added {}",
                formatting::count(self.added_heard_as.len() as u64, "override")
            ));
        }
        if !self.removed_words.is_empty() {
            parts.push(format!(
                "removed {}",
                formatting::count(self.removed_words.len() as u64, "word")
            ));
        }
        if !self.removed_heard_as.is_empty() {
            parts.push(format!(
                "removed {}",
                formatting::count(self.removed_heard_as.len() as u64, "override")
            ));
        }
        parts
    }
}

fn net_diff(
    before: &BTreeMap<String, VocabularyEntry>,
    after: &BTreeMap<String, VocabularyEntry>,
) -> NetDiff {
    let mut diff = NetDiff {
        added_words: vec![],
        removed_words: vec![],
        added_heard_as: vec![],
        removed_heard_as: vec![],
    };
    for (word, entry) in before {
        match after.get(word) {
            None => diff.removed_words.push(word.clone()),
            Some(now) => {
                for heard in entry.heard_as.difference(&now.heard_as) {
                    diff.removed_heard_as.push((word.clone(), heard.clone()));
                }
            }
        }
    }
    for (word, now) in after {
        let before_heard = match before.get(word) {
            None => {
                diff.added_words.push(word.clone());
                None
            }
            Some(entry) => Some(&entry.heard_as),
        };
        for heard in &now.heard_as {
            if before_heard.is_none_or(|had| !had.contains(heard)) {
                diff.added_heard_as.push((word.clone(), heard.clone()));
            }
        }
    }
    diff
}

fn find_word<V>(all: &BTreeMap<String, V>, wanted: &str) -> Option<String> {
    if all.contains_key(wanted) {
        return Some(wanted.to_owned());
    }
    all.keys().find(|it| is_same(it, wanted)).cloned()
}

fn find_heard(all: &BTreeSet<String>, wanted: &str) -> Option<String> {
    if all.contains(wanted) {
        return Some(wanted.to_owned());
    }
    all.iter().find(|it| is_same(it, wanted)).cloned()
}
