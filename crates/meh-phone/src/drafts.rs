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
            .filter_map(|(key, of)| Some((key, replies::present(drafts.reply_to(of)?))))
            .collect();
        json!({
            "heard": "drafts",
            "drafts": typed,
            "attached": attached,
            "reply_to": reply_to,
            "set": self.set,
        })
    }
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
    let shown = board.drafts().reply_to(of).map(replies::present);
    json!({
        "heard": "reply_to",
        "key": of.key(),
        "reply_to": shown,
        "from_panel": from_panel,
    })
}

pub fn back(of: &Of, words: &str) -> Value {
    json!({"heard": "put_back", "key": of.key(), "words": words})
}

pub fn taken(board: &ClientState, of: &Of, words: &str) -> [Value; 3] {
    let take = json!({"heard": "take", "key": of.key(), "words": words});
    [take, attached(board, of), reply_to(board, of)]
}

pub fn replaced(board: &ClientState, of: &Of, text: &str) -> [Value; 3] {
    let draft = json!({"heard": "replace_draft", "key": of.key(), "text": text});
    [draft, attached(board, of), reply_to(board, of)]
}
