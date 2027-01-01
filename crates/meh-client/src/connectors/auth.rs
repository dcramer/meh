use crate::{formatting, servers};
use meh_link::{
    api::{
        FoundServer, Index,
        connectors::{self as api, CANT_SIGN_IN, ConnectorState, Key},
    },
    shared::{AccountSummary, Connector, McpServer},
};
use std::collections::BTreeSet;

const SIGNED_OUT: &str = "Signed out";
const CANT_RENEW: &str = "This build of meh can't renew it";

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    SignIn,
    SignInAgain,
    SignOut,
    SwitchAccount,
    AddKey,
    SetKey(String),
    ChangeKey(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WayIn {
    pub words: String,
    pub about: String,
    pub acts: Vec<Act>,
    pub needs_you: bool,
    pub in_a_list: Option<&'static str>,
}

impl WayIn {
    fn says(words: impl Into<String>, acts: impl Into<Vec<Act>>) -> Self {
        Self {
            words: words.into(),
            acts: acts.into(),
            ..Self::default()
        }
    }

    fn asks(words: impl Into<String>, act: Act) -> Self {
        Self {
            needs_you: true,
            ..Self::says(words, [act])
        }
    }

    fn signs_in(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| matches!(act, Act::SignIn | Act::SignInAgain | Act::SignOut))
    }

    fn takes_a_first_key(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| *act == Act::AddKey)
    }

    fn sets_a_key(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| matches!(act, Act::SetKey(_) | Act::ChangeKey(_)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyShown {
    pub name: String,
    pub shown_as: String,
    pub is_set: bool,
}

pub(super) fn key_named(state: Option<&ConnectorState>, name: &str) -> KeyShown {
    let (shown_as, is_set) = match state.map(|state| &state.way_in) {
        Some(api::WayIn::Keys { each }) => {
            let key = each.iter().find(|key| key.name == name);
            (key.map(|key| &key.shown_as), key.is_some())
        }
        Some(api::WayIn::WantsKey {
            name: its,
            shown_as,
        }) => ((its == name).then_some(shown_as), false),
        _ => (None, false),
    };
    KeyShown {
        name: name.to_owned(),
        shown_as: servers::quoted(shown_as.map_or(name, |its| its)),
        is_set,
    }
}

pub(super) fn in_the_menu(state: &ConnectorState, way: &WayIn) -> Vec<Act> {
    let keys = state.can.iter();
    let keys = keys.filter(|act| matches!(act, api::Act::SetKey { .. }));
    let is_in_its_row = keys.count() == 1 && way.sets_a_key();
    let acts = state.can.iter().filter_map(|act| match act {
        api::Act::SignIn => (!way.signs_in()).then_some(Act::SignIn),
        api::Act::SetKey { name } => (!is_in_its_row).then(|| Act::SetKey(name.clone())),
        api::Act::AddKey { .. } => (!way.takes_a_first_key()).then_some(Act::AddKey),
        api::Act::SignOut | api::Act::SwitchAccount | api::Act::Unknown => None,
    });
    acts.collect()
}

pub(super) fn way_in(
    index: &Index,
    connector: &Connector,
    account: Option<&AccountSummary>,
    state: &ConnectorState,
    now: u64,
) -> WayIn {
    let is_http = matches!(connector.server, McpServer::Http { .. });
    let way = match &state.way_in {
        api::WayIn::SignedIn { who, .. } if state.can.contains(&api::Act::SignIn) => {
            return expired(state, account, who.as_deref());
        }
        api::WayIn::SignedIn { who, since_ms } => {
            let way = signed_in(state, who.as_deref(), *since_ms, now);
            return match cant_sign_in(account) {
                true => WayIn {
                    about: CANT_RENEW.to_owned(),
                    ..way
                },
                false => way,
            };
        }
        api::WayIn::Expired { who } => {
            return expired(state, account, who.as_deref());
        }
        api::WayIn::Keys { each } => return with_keys(index, each, now),
        api::WayIn::WantsKey { name, shown_as } => {
            return WayIn {
                about: servers::quoted(shown_as),
                ..WayIn::asks("No key yet", Act::SetKey(name.clone()))
            };
        }
        api::WayIn::NotSignedIn | api::WayIn::SignedOut if cant_sign_in(account) => {
            WayIn::says(CANT_SIGN_IN, [])
        }
        api::WayIn::SignedOut => WayIn {
            in_a_list: Some(SIGNED_OUT),
            ..WayIn::says(SIGNED_OUT, [Act::SignIn])
        },
        api::WayIn::NotSignedIn => WayIn::asks("Not signed in", Act::SignIn),
        api::WayIn::TurnedAway => WayIn::asks("Needs sign-in", Act::SignIn),
        api::WayIn::Nothing if !is_http => WayIn::says("No key", [Act::AddKey]),
        api::WayIn::Nothing if state.has_answered => WayIn::says("No sign-in needed", []),
        api::WayIn::Nothing => WayIn::says("No sign-in", []),
        api::WayIn::Unknown => WayIn::says("Needs a newer meh", []),
    };
    match state.may_still_be_live {
        true => WayIn {
            about: may_still_be_live(connector, account),
            ..way
        },
        false => way,
    }
}

pub(super) fn cant_sign_in(account: Option<&AccountSummary>) -> bool {
    account.is_some_and(|account| !account.can_sign_in)
}

fn may_still_be_live(connector: &Connector, account: Option<&AccountSummary>) -> String {
    let account_at = account.map(|account| account.at.clone());
    let host = account_at.or_else(|| servers::host_alone(&connector.server));
    let place = host.unwrap_or_else(|| connector.name.clone());
    format!("Its access at {place} may still be live")
}

fn session_acts(state: &ConnectorState) -> Vec<Act> {
    let acts = state.can.iter().filter_map(|act| match act {
        api::Act::SignIn => Some(Act::SignInAgain),
        api::Act::SignOut => Some(Act::SignOut),
        api::Act::SwitchAccount => Some(Act::SwitchAccount),
        _ => None,
    });
    acts.collect()
}

fn expired(state: &ConnectorState, account: Option<&AccountSummary>, who: Option<&str>) -> WayIn {
    WayIn {
        about: match cant_sign_in(account) {
            true => CANT_SIGN_IN.to_owned(),
            false => who.unwrap_or_default().to_owned(),
        },
        needs_you: true,
        ..WayIn::says("Its sign-in expired", session_acts(state))
    }
}

fn signed_in(state: &ConnectorState, who: Option<&str>, since_ms: Option<u64>, now: u64) -> WayIn {
    let since = since_ms.map(|since| formatting::day(since, now));
    WayIn {
        about: since.map_or_else(String::new, |since| format!("Since {since}")),
        in_a_list: Some("Signed in"),
        ..WayIn::says(
            match who {
                Some(who) => format!("Signed in as {who}"),
                None => "Signed in".to_owned(),
            },
            session_acts(state),
        )
    }
}

fn with_keys(index: &Index, each: &[Key], now: u64) -> WayIn {
    let names: Vec<_> = each
        .iter()
        .map(|key| servers::quoted(&key.shown_as))
        .collect();
    let origins: BTreeSet<_> = each.iter().map(|key| origin(index, key, now)).collect();
    let mut about = vec![formatting::all(&names)];
    if let Some(origin) = origins.first().filter(|_| origins.len() == 1) {
        about.extend(origin.clone());
    }
    let (words, acts) = match each {
        [key] => (
            "Uses a key".to_owned(),
            vec![Act::ChangeKey(key.name.clone())],
        ),
        _ => (format!("Uses {} keys", each.len()), vec![]),
    };
    WayIn {
        about: about.join(", "),
        in_a_list: Some("Uses a key"),
        ..WayIn::says(words, acts)
    }
}

fn origin(index: &Index, key: &Key, now: u64) -> Option<String> {
    let day = key.since_ms.map(|since| formatting::day(since, now));
    let from = key.from.as_deref().map(FoundServer::program);
    let on = key.on.and_then(|on| index.state.devices.get(&on));
    let from = match (from, on) {
        (Some(from), Some(on)) => format!("from {} on {}", servers::readable(from), on.name),
        (Some(from), None) => format!("from {}", servers::readable(from)),
        (None, Some(on)) => format!("from {}", on.name),
        (None, None) => return day.map(|day| format!("since {day}")),
    };
    Some(match day {
        Some(day) => format!("{from}, {day}"),
        None => from,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{is, remote},
        *,
    };
    use meh_link::{
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::{id::DeviceId, profile::Harness};
    use std::sync::LazyLock;

    const NOW: u64 = 1_797_300_000_000;
    const DAY: u64 = 24 * 60 * 60 * 1000;

    static FORGE: LazyLock<DeviceId> = LazyLock::new(|| DeviceId::made_at(1));

    fn command() -> McpServer {
        McpServer::Command {
            command: "tickets".into(),
            args: vec![],
            secrets: vec![],
        }
    }

    fn with_forge() -> Index {
        let mut index = Index::default();
        let device = Introduction {
            id: *FORGE,
            key: DeviceKey::generate().public(),
            name: "forge".into(),
            kind: DeviceKind::Computer,
        };
        index.state.add_device(device);
        index
    }

    fn shown(server: McpServer, state: &ConnectorState) -> WayIn {
        let connector = Connector {
            name: "Linear".into(),
            server,
            used_in: meh_link::shared::ProjectScope::default(),
        };
        way_in(&with_forge(), &connector, None, state, NOW)
    }

    fn can(way_in: api::WayIn, can: &[api::Act]) -> ConnectorState {
        let can = can.to_vec();
        ConnectorState { can, ..is(way_in) }
    }

    fn said(way: &WayIn) -> (&str, &str) {
        (&way.words, &way.about)
    }

    #[test]
    fn someone_signed_in_is_named_and_dated_only_if_thats_known() {
        let since = NOW - 11 * DAY;
        let session = |who: Option<&str>, since_ms| {
            let who = who.map(str::to_owned);
            let way_in = api::WayIn::SignedIn { who, since_ms };
            shown(remote(false), &can(way_in, &[api::Act::SignOut]))
        };
        let day = format!("Since {}", formatting::day(since, NOW));
        let dana = session(Some("dana@acme.dev"), Some(since));
        assert_eq!(said(&dana), ("Signed in as dana@acme.dev", &*day));
        let nobody = session(None, Some(since));
        assert_eq!(said(&nobody), ("Signed in", &*day));
        assert_eq!(said(&session(None, None)), ("Signed in", ""));
        assert_eq!(nobody.acts, [Act::SignOut]);
        assert_eq!(nobody.in_a_list, Some("Signed in"));
    }

    #[test]
    fn one_that_works_can_be_moved_to_another_account() {
        let both = [api::Act::SignOut, api::Act::SwitchAccount];
        let session = api::WayIn::SignedIn {
            who: None,
            since_ms: None,
        };
        let way = shown(remote(false), &can(session, &both));
        assert_eq!(way.acts, [Act::SignOut, Act::SwitchAccount]);
        assert!(!way.needs_you);
    }

    #[test]
    fn one_that_no_longer_lets_you_in_can_be_signed_in_to_again() {
        let both = [api::Act::SignIn, api::Act::SignOut];
        let who = Some("dana@acme.dev".to_owned());
        let since_ms = None;
        let session = api::WayIn::SignedIn {
            who: who.clone(),
            since_ms,
        };
        for way_in in [session, api::WayIn::Expired { who }] {
            let way = shown(remote(false), &can(way_in, &both));
            assert_eq!(said(&way), ("Its sign-in expired", "dana@acme.dev"));
            assert_eq!(way.acts, [Act::SignInAgain, Act::SignOut]);
            assert!(way.needs_you && way.in_a_list.is_none());
        }
    }

    #[test]
    fn access_that_may_still_be_live_is_said_until_theres_a_new_sign_in() {
        let open = |way_in| ConnectorState {
            may_still_be_live: true,
            ..is(way_in)
        };
        let about = "Its access at mcp.linear.app may still be live";
        let way = shown(remote(false), &open(api::WayIn::SignedOut));
        assert_eq!(said(&way), (SIGNED_OUT, about));
        assert_eq!((way.needs_you, way.in_a_list), (false, Some(SIGNED_OUT)));
        assert_eq!(way.acts, [Act::SignIn]);
        let way = shown(remote(false), &open(api::WayIn::NotSignedIn));
        assert_eq!(said(&way), ("Not signed in", about));
        assert!(way.needs_you && way.in_a_list.is_none());
        let (who, since_ms) = (None, None);
        let way = shown(remote(false), &open(api::WayIn::SignedIn { who, since_ms }));
        assert_eq!(said(&way), ("Signed in", ""));
    }

    fn key(name: &str) -> Key {
        Key {
            name: format!("Linear {name}"),
            shown_as: name.into(),
            ..Key::default()
        }
    }

    #[test]
    fn a_key_says_where_its_from() {
        let since_ms = Some(NOW - 11 * DAY);
        let day = formatting::day(NOW - 11 * DAY, NOW);
        let typed = Key {
            since_ms,
            ..key("Authorization")
        };
        let brought = Key {
            from: Some(FoundServer::settings_of(Harness::ClaudeCode)),
            on: Some(*FORGE),
            ..typed.clone()
        };
        let gone = Key {
            on: Some(DeviceId::made_at(9)),
            ..brought.clone()
        };
        let say = |key: &Key| {
            let each = vec![key.clone()];
            let way = shown(remote(false), &is(api::WayIn::Keys { each }));
            assert_eq!(way.words, "Uses a key");
            assert_eq!(way.acts, [Act::ChangeKey("Linear Authorization".into())]);
            way.about
        };
        let all = [say(&typed), say(&brought), say(&gone)];
        let expected = [
            format!("Authorization, since {day}"),
            format!("Authorization, from Claude Code on forge, {day}"),
            format!("Authorization, from Claude Code, {day}"),
        ];
        assert_eq!(all, expected);
        assert_eq!(say(&key("Authorization")), "Authorization");
    }

    #[test]
    fn several_keys_say_where_theyre_from_only_if_its_the_same_place() {
        let from = |name: &str| Key {
            from: Some("Codex's settings".into()),
            ..key(name)
        };
        let say = |each| shown(command(), &is(api::WayIn::Keys { each }));
        let same = say(vec![from("KEY"), from("SITE")]);
        assert_eq!(said(&same), ("Uses 2 keys", "KEY and SITE, from Codex"));
        assert!(same.acts.is_empty(), "the menu has a line for each");
        let mixed = say(vec![from("KEY"), key("SITE")]);
        assert_eq!(mixed.about, "KEY and SITE");
    }

    #[test]
    fn a_key_thats_missing_is_asked_for() {
        let [name, shown_as] = ["KEY"; 2].map(str::to_owned);
        let missing = shown(command(), &is(api::WayIn::WantsKey { name, shown_as }));
        assert_eq!(said(&missing), ("No key yet", "KEY"));
        assert_eq!(missing.acts, [Act::SetKey("KEY".into())]);
        assert!(missing.needs_you && missing.in_a_list.is_none());
    }

    #[test]
    fn one_without_a_sign_in_or_key_says_so_and_leaves_the_list_empty() {
        let nothing = is(api::WayIn::Nothing);
        let unheard = ConnectorState {
            has_answered: false,
            ..nothing.clone()
        };
        let ways = [
            shown(remote(false), &nothing),
            shown(remote(false), &unheard),
            shown(command(), &nothing),
        ];
        assert_eq!(
            ways.each_ref().map(|way| &*way.words),
            ["No sign-in needed", "No sign-in", "No key"]
        );
        assert!(ways.iter().all(|way| way.in_a_list.is_none()));
    }

    #[test]
    fn the_menu_has_what_the_row_doesnt() {
        let set = |name: &str| api::Act::SetKey { name: name.into() };
        let as_a = api::KeyGoes::Header;
        let add = api::Act::AddKey { as_a };
        let menu = |way_in, acts: &[api::Act]| {
            let state = can(way_in, acts);
            in_the_menu(&state, &shown(remote(false), &state))
        };
        let both = [api::Act::SignIn, add.clone()];
        let all = menu(api::WayIn::Nothing, &both);
        assert_eq!(all, [Act::SignIn, Act::AddKey]);
        assert_eq!(menu(api::WayIn::NotSignedIn, &both), [Act::AddKey]);
        let each = vec![key("KEY")];
        let one = [set("KEY"), add.clone()];
        assert_eq!(menu(api::WayIn::Keys { each }, &one), [Act::AddKey]);
        let each = vec![key("KEY"), key("SITE")];
        let several = [set("KEY"), set("SITE"), add];
        let sets = ["KEY", "SITE"].map(|name| Act::SetKey(name.into()));
        let mut all = sets.to_vec();
        all.push(Act::AddKey);
        assert_eq!(menu(api::WayIn::Keys { each }, &several), all);
    }
}
