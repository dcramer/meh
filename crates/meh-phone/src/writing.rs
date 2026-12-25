use meh_client::{board::Board, drafts::Of};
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

    pub fn starts_over(&mut self, board: &Board) -> Value {
        self.set += 1;
        let drafts = board.drafts();
        let all = || drafts.iter().filter_map(|(of, _)| Some((of.key()?, of)));
        let typed: BTreeMap<_, _> = all().map(|(key, of)| (key, drafts.text(of))).collect();
        let attached: BTreeMap<_, _> = all().map(|(key, of)| (key, files(board, of))).collect();
        let goals: Vec<_> = all()
            .filter(|(_, of)| drafts.is_goal(of))
            .map(|(key, _)| key)
            .collect();
        json!({
            "heard": "drafts",
            "drafts": typed,
            "attached": attached,
            "goals": goals,
            "set": self.set,
        })
    }
}

fn files(board: &Board, of: &Of) -> Value {
    let all = board.drafts().attached(of).iter();
    all.map(|file| json!({"id": file.id, "name": file.name, "path": file.path()}))
        .collect()
}

pub fn attached(board: &Board, of: &Of) -> Value {
    json!({"heard": "attached", "key": of.key(), "attached": files(board, of)})
}

pub fn back(of: &Of, words: &str) -> Value {
    json!({"heard": "put_back", "key": of.key(), "words": words})
}

pub fn goal(board: &Board, of: &Of) -> Value {
    json!({"heard": "goal", "key": of.key(), "on": board.drafts().is_goal(of)})
}

pub fn taken(board: &Board, of: &Of, words: &str) -> [Value; 3] {
    let take = json!({"heard": "take", "key": of.key(), "words": words});
    [take, attached(board, of), goal(board, of)]
}
