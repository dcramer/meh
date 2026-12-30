use meh_client::{client_state::ClientState, drafts::Of, replies};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Writing {
    set: u64,
}

impl Writing {
    pub fn set(&self) -> u64 {
        self.set
    }

    pub fn starts_over(&mut self, board: &ClientState) -> Value {
        self.set += 1;
        let drafts = board.drafts();
        let all = || drafts.iter().filter_map(|(of, _)| Some((of.key()?, of)));
        let typed: BTreeMap<_, _> = all().map(|(key, of)| (key, drafts.text(of))).collect();
        let attached: BTreeMap<_, _> = all().map(|(key, of)| (key, files(board, of))).collect();
        let reply_to: BTreeMap<_, _> = all()
            .filter_map(|(key, of)| Some((key, presented_reply(board, of)?)))
            .collect();
        let artifact_origin: BTreeMap<_, _> = all()
            .filter_map(|(key, of)| Some((key, presented_artifact_origin(board, of)?)))
            .collect();
        json!({
            "heard": "drafts",
            "drafts": typed,
            "attached": attached,
            "reply_to": reply_to,
            "artifact_origin": artifact_origin,
            "set": self.set,
        })
    }
}

fn presented_artifact_origin(board: &ClientState, of: &Of) -> Option<Value> {
    let origin = board.drafts().artifact_origin(of)?;
    Some(json!({
        "artifact": origin.artifact,
        "name": origin.name,
    }))
}

fn presented_reply(board: &ClientState, of: &Of) -> Option<Value> {
    let drafts = board.drafts();
    let reply = drafts.reply_to(of)?;
    let mut value = serde_json::to_value(replies::present(reply)).ok()?;
    if let (Some(map), Some(snapshot)) = (value.as_object_mut(), drafts.reply_snapshot(of)) {
        map.insert("snapshot_path".into(), json!(snapshot.path()));
    }
    Some(value)
}

fn files(board: &ClientState, of: &Of) -> Value {
    let all = board.drafts().attached(of).iter();
    all.map(|file| json!({"id": file.id, "name": file.name, "path": file.path()}))
        .collect()
}

pub fn attached(board: &ClientState, of: &Of) -> Value {
    json!({"heard": "attached", "key": of.key(), "attached": files(board, of)})
}

pub fn reply_to(board: &ClientState, of: &Of) -> Value {
    reply_to_from(board, of, false)
}

pub fn reply_to_from(board: &ClientState, of: &Of, from_panel: bool) -> Value {
    let shown = presented_reply(board, of);
    json!({
        "heard": "reply_to",
        "key": of.key(),
        "reply_to": shown,
        "from_panel": from_panel,
    })
}

pub fn artifact_origin(board: &ClientState, of: &Of, from_panel: bool) -> Value {
    json!({
        "heard": "artifact_origin",
        "key": of.key(),
        "artifact_origin": presented_artifact_origin(board, of),
        "from_panel": from_panel,
    })
}

pub fn back(of: &Of, words: &str) -> Value {
    json!({"heard": "put_back", "key": of.key(), "words": words})
}

pub fn taken(board: &ClientState, of: &Of, words: &str) -> [Value; 4] {
    let take = json!({"heard": "take", "key": of.key(), "words": words});
    [
        take,
        attached(board, of),
        reply_to(board, of),
        artifact_origin(board, of, false),
    ]
}

pub fn replaced(board: &ClientState, of: &Of, text: &str) -> [Value; 4] {
    let draft = json!({"heard": "replace_draft", "key": of.key(), "text": text});
    [
        draft,
        attached(board, of),
        reply_to(board, of),
        artifact_origin(board, of, false),
    ]
}

pub fn replaced_focused(board: &ClientState, of: &Of, text: &str) -> [Value; 4] {
    let draft = json!({"heard": "replace_draft", "key": of.key(), "text": text, "focus": true});
    [
        draft,
        attached(board, of),
        reply_to(board, of),
        artifact_origin(board, of, false),
    ]
}
