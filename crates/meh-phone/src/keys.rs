use crate::usage::windows;
use meh_client::{
    board::Board,
    find::is_many,
    harness::agent_icon,
    limits, now_ms,
    provider_keys::{
        self, FamilyRow, ModelRow, Ticked, WHAT_MODELS_ARE_FOR, about_agent, agents, credit_says,
        how_many_on, models, no_agent_has_a_model, turning_agent, waits_for_models,
    },
    query::LiveQuery,
};
use meh_link::{
    api::{
        Index,
        provider_keys::{GetKeysCredit, GetKeysModels, KeysModels},
        settings::Change,
    },
    shared::State,
    stops::what_turning_off_stops,
};
use meh_proto::id::KeyId;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
pub struct Turn {
    key: KeyId,
    harness: String,
    on: bool,
    #[serde(default)]
    sure: bool,
}

#[derive(Default)]
pub struct Keys {
    shown: Option<Shown>,
    told: Value,
}

struct Shown {
    key: KeyId,
    models: LiveQuery<GetKeysModels>,
    credit: LiveQuery<GetKeysCredit>,
}

impl Keys {
    pub fn looks_at(&mut self, board: &Board, key: Option<KeyId>) {
        self.shown = key.map(|key| Shown {
            key,
            models: board.shows(GetKeysModels { key, agent: None }),
            credit: board.shows(GetKeysCredit { key }),
        });
        self.told = Value::Null;
    }

    pub fn looks_again(&self) {
        if let Some(shown) = &self.shown {
            shown.models.asks_again();
            shown.credit.asks_again();
        }
    }

    pub fn news(&mut self, board: &Board, is_looked_at: bool, now_ms: u64) -> Option<Value> {
        let said = said(board, self.shown.as_ref()?, is_looked_at, now_ms);
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }
}

pub fn turns(board: &mut Board, turn: Turn) -> Option<Value> {
    let Turn {
        key,
        harness,
        on,
        sure,
    } = turn;
    let (changes, asks) = turning(&board.index, key, &harness, on);
    let asks = asks.filter(|_| !sure);
    if asks.is_none() {
        for change in changes {
            board.change(change);
        }
    }
    asks
}

fn turning(index: &Index, key: KeyId, agent: &str, on: bool) -> (Vec<Change>, Option<Value>) {
    let mut all = agents(&index.state, key).into_iter();
    let its = all.find(|its| its.agent.slug() == agent);
    let Some(its) = its.filter(|its| !its.is_turned_off) else {
        return (vec![], None);
    };
    let changes = turning_agent(&index.state, key, &its, on);
    let mut stops = changes
        .iter()
        .filter_map(|change| what_turning_off_stops(index, change, now_ms()));
    let asks = provider_keys::asks_to_turn_off(&index.state, key, its.agent);
    let asks = stops.next().map(|says| json!({"asks": asks, "says": says}));
    (changes, asks)
}

fn said(board: &Board, shown: &Shown, is_looked_at: bool, now_ms: u64) -> Value {
    let (state, key) = (&board.index.state, shown.key);
    let models = shown.models.seen(is_looked_at);
    let listed = models.here().map(|its| &**its);
    let waits = waits_for_models(state, key, &models);
    let agents = agents(state, key).into_iter().map(|its| {
        let about = about_agent(&board.index, &its);
        json!({
            "harness": its.agent.slug(),
            "name": its.agent.name(),
            "icon": agent_icon(its.agent),
            "detail": match its.is_turned_off {
                true => Some("Removed".to_owned()),
                false => about,
            },
            "is_on": its.is_on,
            "is_turned_off": its.is_turned_off,
        })
    });
    json!({
        "heard": "key",
        "key": key,
        "credit": credit_says(state, key, &shown.credit.seen(is_looked_at)),
        "limits": limits_of(&board.index, key, now_ms),
        "add_credit": provider_keys::add_credit(state, key),
        "agents": agents.collect::<Vec<_>>(),
        "on": how_many_on(state, key),
        "needs_a_model": no_agent_has_a_model(&board.index, key),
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
        "search": is_many(all.count).then(|| format!("Search {} models", all.count)),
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
        "says": (!its.says.is_empty()).then_some(&its.says),
        "ticked": ticked,
        "turns": turns,
        "turns_on": on,
        "can_turn": !turns.is_empty(),
        "front": its.front.iter().map(model).collect::<Vec<_>>(),
        "older": its.older.iter().map(model).collect::<Vec<_>>(),
    })
}

fn model(its: &ModelRow) -> Value {
    json!({"id": its.id, "name": its.name, "says": its.says, "is_on": its.is_on, "can_turn": its.can_turn})
}

fn limits_of(index: &Index, key: KeyId, now_ms: u64) -> Option<Value> {
    let (id, profile) = index.state.paid_with(key).next()?;
    if index.state.pays_per_use(profile) {
        return None;
    }
    let its = limits::limits(index, *id, &[], now_ms);
    let windows = windows(&its);
    let note = windows.is_empty().then_some(its.about);
    Some(json!({"windows": windows, "note": note}))
}

pub fn icon(state: &State, provider: &str) -> String {
    provider_keys::provider_icon(state, provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{list, listed_as, ways_to_pay};
    use meh_client::{
        board::Stores,
        mock::{Mock, Pacing, Scenario},
    };
    use meh_proto::extension::{Kept, Package};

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
        assert_eq!(keys.news(&board, true, 0), None);
        keys.looks_at(&board, Some(key));
        let said = keys.news(&board, true, 0).expect("its page");
        assert_eq!(said["on"], "2 on");
        assert_eq!(said["credit"], "Asking");
        assert_eq!(said["waits"], "Getting its models");
        assert_eq!(said["agents"][1]["is_on"], true);
        assert_eq!(keys.news(&board, true, 0), None, "nothing new");

        let codex = agents(&board.index.state, key).swap_remove(1);
        for change in turning_agent(&board.index.state, key, &codex, false) {
            board
                .index
                .beneath(|its| its.state.show(&change, 1).unwrap());
        }
        let said = keys.news(&board, true, 0).expect("the news");
        assert_eq!(said["agents"][1]["is_on"], false);
    }

    #[tokio::test]
    async fn a_plans_limits_show_with_its_key_and_one_billed_for_use_has_none() {
        let mut board = board().await;
        let key = the_key(&board.index.state);
        assert_eq!(limits_of(&board.index, key, 0), None);

        let manifest = meh_bundle::manifest("opencode-go");
        let plan = Kept::without_files(&Package::new(manifest, ""));
        board.index.beneath(|its| {
            its.state.extensions.insert("openrouter".to_owned(), plan);
        });
        let its = limits_of(&board.index, key, 0).unwrap();
        assert_eq!(its["note"], "Its limits aren't known yet.");
        assert_eq!(its["windows"], json!([]));
    }

    #[tokio::test]
    async fn an_agent_thats_turned_off_everywhere_isnt_turned_on_from_a_phone() {
        let mut board = board().await;
        let key = the_key(&board.index.state);
        let off = Change::TurnExtension {
            extension: "codex".to_owned(),
            on: false,
        };
        board.index.beneath(|its| its.state.show(&off, 1).unwrap());
        let mut keys = Keys::default();
        keys.looks_at(&board, Some(key));
        let said = keys.news(&board, true, 0).expect("its page");
        let codex = &said["agents"][1];
        assert_eq!(codex["is_turned_off"], true);
        assert_eq!(codex["detail"], "Removed");
        assert_eq!(turning(&board.index, key, "codex", true), (vec![], None));
    }

    #[tokio::test]
    async fn turning_off_an_agent_that_works_asks_first() {
        let mut index = board().await.index;
        let key = the_key(&index.state);
        let working = {
            let mut all = index.threads.iter();
            let its = all.find(|(_, its)| its.status.is_busy());
            *its.expect("a working thread").0
        };
        let (id, agent) = {
            let (id, its) = index.state.paid_with(key).next().unwrap();
            (*id, its.harness.slug())
        };
        let (changes, asks) = turning(&index, key, agent, false);
        assert_eq!((changes.len(), asks), (1, None));
        index.beneath(|its| {
            its.threads.get_mut(&working).unwrap().summary.profile = id;
        });
        let (_, asks) = turning(&index, key, agent, false);
        let says = asks.unwrap()["says"].as_str().unwrap().to_owned();
        assert!(says.starts_with("1 working thread will stop."), "{says}");
        assert_eq!(turning(&index, key, agent, true).1, None);
    }

    #[tokio::test]
    async fn an_agent_that_never_used_a_key_doesnt_make_it_look_refused() {
        let mut index = board().await.index;
        let key = the_key(&index.state);
        index.beneath(|its| {
            let paid: Vec<_> = its.state.paid_with(key).map(|(id, _)| *id).collect();
            for info in its.workers.values_mut() {
                info.agents.profiles.retain(|id| *id != paid[1]);
            }
        });
        let all = list(&index);
        let its = all.iter().find(|its| !its["key"].is_null()).unwrap();
        assert_eq!(its["needs"], Value::Null);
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
