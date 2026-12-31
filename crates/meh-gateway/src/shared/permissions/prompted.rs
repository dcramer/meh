use super::{GuardedAction, Prompt};
use meh_link::{
    api::{
        Index, Listed,
        permissions::{Asker, Question},
    },
    build::hex,
    text_sanitize::on_one_line,
};
use meh_proto::id::ThreadId;
use serde_json::json;
use sha2::{Digest, Sha256};

const LONGEST_TITLE: usize = 120;
const AN_AGENT: &str = "An agent";

pub fn sentence(words: &str) -> String {
    let words = words.trim();
    let mut rest = words.chars();
    let Some(first) = rest.next() else {
        return String::new();
    };
    let ends = if words.ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    };
    format!("{}{}{ends}", first.to_uppercase(), rest.as_str())
}

pub fn agent_name(index: &Index, listed: &Listed) -> String {
    let profile = index.state.profiles.get(&listed.summary.profile);
    let name = profile.map_or(AN_AGENT, |its| its.harness.short_name());
    on_one_line(name)
}

pub fn asker(index: &Index, thread: ThreadId) -> Asker {
    let listed = index.threads.get(&thread);
    let title = listed.map(|its| on_one_line(&its.summary.title));
    Asker {
        agent: listed.map_or_else(|| AN_AGENT.to_owned(), |its| agent_name(index, its)),
        thread_title: title
            .unwrap_or_default()
            .chars()
            .take(LONGEST_TITLE)
            .collect(),
    }
}

pub fn hash<A: GuardedAction>(action: &A, revision: u32, prompt: &Prompt) -> String {
    let scopes: Vec<_> = A::SCOPES.iter().map(|its| its.name()).collect();
    let Prompt {
        title,
        doing: _,
        done: _,
        declined: _,
        question,
        basis,
        card_says: _,
        target_artifact: _,
    } = prompt;
    let all = json!([
        A::NAME,
        action,
        scopes,
        revision,
        question.format(),
        title,
        question,
        basis
    ]);
    hex(Sha256::new_with_prefix(all.to_string()))
}

impl Prompt {
    pub fn asked_by(self, asker: Asker) -> Self {
        let question = Question {
            asker: Some(asker),
            ..self.question
        };
        Self { question, ..self }
    }
}
