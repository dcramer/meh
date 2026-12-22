use crate::todos::service_icon;
use meh_client::{
    board::Board,
    harness::agent_icon,
    provider_keys::{
        self, FamilyRow, ModelRow, Ticked, WHAT_MODELS_ARE_FOR, agents, how_many_on, models,
    },
};
use meh_link::{api::provider_keys::KeysModels, shared::State};
use meh_proto::id::KeyId;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Keys {
    shown: Option<KeyId>,
    told: Value,
}

impl Keys {
    pub fn looks_at(&mut self, board: &mut Board, key: Option<KeyId>) {
        self.shown = key;
        self.told = Value::Null;
        self.looks_again(board);
    }

    pub fn looks_again(&self, board: &mut Board) {
        if let Some(key) = self.shown {
            board.looks_at_key(key);
        }
    }

    pub fn news(&mut self, board: &mut Board, now_ms: u64) -> Option<Value> {
        let key = self.shown?;
        board.wants_key(key);
        let said = said(board, key, now_ms);
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }
}

fn said(board: &Board, key: KeyId, now_ms: u64) -> Value {
    let state = &board.index.state;
    let seen = board.models_of_key(key);
    let listed = seen.answer.as_deref();
    let on = how_many_on(state, key, listed);
    let waits = board.waits_for_models(key);
    let agents = agents(state, key).into_iter().map(|its| {
        json!({
            "harness": its.agent.slug(),
            "name": its.agent.name(),
            "icon": agent_icon(its.agent),
            "detail": its.only,
            "is_on": its.is_on,
        })
    });
    json!({
        "heard": "key",
        "key": key,
        "credit": board.credit_says(key),
        "add_credit": provider_keys::add_credit(state, key),
        "agents": agents.collect::<Vec<_>>(),
        "on": format!("{on} on"),
        "needs_a_model": on == 0,
        "models_are_for": WHAT_MODELS_ARE_FOR,
        "models": listed
            .filter(|_| waits.is_none())
            .map(|listed| families(state, key, listed, now_ms)),
        "waits": waits.as_ref().map(|(why, _)| why),
        "is_coming": waits.is_some_and(|(_, is_coming)| is_coming),
    })
}

fn families(state: &State, key: KeyId, listed: &KeysModels, now_ms: u64) -> Value {
    let all = models(state, key, listed, now_ms);
    json!({
        "search": format!("Search {} models", all.count),
        "open_at_once": all.open_at_once,
        "families": all.families.iter().map(family).collect::<Vec<_>>(),
    })
}

fn family(its: &FamilyRow) -> Value {
    let (turns, on) = &its.turns;
    let ticked = match its.ticked {
        Ticked::None => "none",
        Ticked::Some => "some",
        Ticked::All => "all",
    };
    json!({
        "name": its.name,
        "says": (its.on > 0).then(|| format!("{} on", its.on)),
        "ticked": ticked,
        "turns": turns,
        "turns_on": on,
        "front": its.front.iter().map(model).collect::<Vec<_>>(),
        "older": its.older.iter().map(model).collect::<Vec<_>>(),
    })
}

fn model(its: &ModelRow) -> Value {
    json!({"id": its.id, "name": its.name, "says": its.says, "is_on": its.is_on})
}

pub fn icon(state: &State, provider: &str) -> String {
    service_icon(&provider_keys::provider_icon(state, provider), "key")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{list, listed_as, ways_to_pay};
    use meh_client::{
        board::Stores,
        mock::{Mock, Pacing, Scenario},
        provider_keys::turning_agent,
    };

    async fn board() -> Board {
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let (mut board, _) = Board::new(Stores::memory());
        board.index.beneath(|its| its.clone_from(&index));
        board
    }

    fn the_key(state: &State) -> KeyId {
        *state.keys.keys().next().expect("a key")
    }

    #[tokio::test]
    async fn a_key_is_one_profile_whichever_agent_uses_it() {
        let board = board().await;
        let (index, key) = (&board.index, the_key(&board.index.state));
        let all = list(index);
        let its: Vec<_> = all.iter().filter(|its| !its["key"].is_null()).collect();
        assert_eq!(its.len(), 1);
        assert_eq!(its[0]["icon"], "openrouter");
        assert_eq!(its[0]["devices"], json!([]));
        assert_eq!(its[0]["sign_in_button"], "Replace key");
        assert_eq!(its[0]["sign_in_method"], "provider");
        let removing = its[0]["remove_summary"].as_str().unwrap();
        assert!(removing.contains("in Claude Code and Codex"), "{removing}");
        for (id, _) in index.state.paid_with(key) {
            assert_eq!(json!(listed_as(&index.state, *id)), its[0]["id"]);
        }
    }

    #[tokio::test]
    async fn a_keys_page_says_who_may_use_it_and_waits_for_its_models() {
        let mut board = board().await;
        let key = the_key(&board.index.state);
        let mut keys = Keys::default();
        assert_eq!(keys.news(&mut board, 0), None);
        keys.looks_at(&mut board, Some(key));
        let said = keys.news(&mut board, 0).expect("its page");
        assert_eq!(said["on"], "2 on");
        assert_eq!(said["credit"], "Asking");
        assert_eq!(said["waits"], "Getting its models");
        assert_eq!(said["agents"][1]["is_on"], true);
        assert_eq!(keys.news(&mut board, 0), None, "nothing new");

        let codex = agents(&board.index.state, key).swap_remove(1);
        for change in turning_agent(&board.index.state, key, &codex, false) {
            board
                .index
                .beneath(|its| its.state.show(&change, 1).unwrap());
        }
        let said = keys.news(&mut board, 0).expect("the news");
        assert_eq!(said["agents"][1]["is_on"], false);
    }

    #[tokio::test]
    async fn a_second_key_needs_a_name() {
        let board = board().await;
        let ways = ways_to_pay(&board.index.state);
        let keys = ways["keys"].as_array().unwrap();
        let last = keys.last().unwrap();
        assert_eq!(last["title"], "Add another OpenRouter key");
        assert_eq!(last["needs_a_name"], true);
        assert_eq!(last["harness"], Value::Null);
        assert_eq!(keys[0]["harness"], "claude");
        assert_eq!(ways["plans"][0]["by"], "subscription");
    }
}
