use super::SIGNED_OUT;
use crate::{servers, words};
use meh_link::{
    api::{ConnectorKey, ConnectorSignIn, FoundServer, Index},
    shared::{Connector, McpServer},
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeSet;

const LONGEST_SCOPE: usize = 60;
const LONGEST_MAILBOX: usize = 64;
const LONGEST_DOMAIN: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    SignIn,
    SignInAgain,
    SignOut,
    AddKey,
    SetKey(String),
    ChangeKey(String),
    PasteToken,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WayIn {
    pub words: String,
    pub about: String,
    pub scopes: Vec<String>,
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

    pub fn signs_in(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| matches!(act, Act::SignIn | Act::SignInAgain | Act::SignOut))
    }

    pub fn takes_a_first_key(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| matches!(act, Act::AddKey | Act::PasteToken))
    }

    pub fn sets_a_key(&self) -> bool {
        let mut acts = self.acts.iter();
        acts.any(|act| matches!(act, Act::SetKey(_) | Act::ChangeKey(_)))
    }
}

pub(super) struct Known {
    pub wants_sign_in: Option<&'static str>,
    pub is_refused: bool,
    pub has_answered: bool,
}

pub(super) fn way_in(
    index: &Index,
    id: ConnectorId,
    connector: &Connector,
    known: &Known,
    now: u64,
) -> WayIn {
    let server = &connector.server;
    if let McpServer::Http { sign_in: true, .. } = server
        && let Some(its) = index.sign_ins.get(&id)
    {
        return signed_in(its, known, now);
    }
    if !servers::secrets(server).is_empty() && known.wants_sign_in.is_none() {
        return with_a_key(index, id, server, now);
    }
    let way = match (known.wants_sign_in, server) {
        (Some(SIGNED_OUT), _) => WayIn {
            in_a_list: Some(SIGNED_OUT),
            ..WayIn::says(SIGNED_OUT, [Act::SignIn])
        },
        (Some(why), _) if servers::takes_a_token(server) => WayIn::asks(why, Act::PasteToken),
        (Some(why), _) => WayIn::asks(why, Act::SignIn),
        (None, McpServer::Command { .. }) => WayIn::says("No key", [Act::AddKey]),
        (None, McpServer::Http { .. }) => WayIn::says(
            match known.has_answered {
                true => "No sign-in needed",
                false => "No sign-in",
            },
            [],
        ),
    };
    match index.may_still_be_let_in.contains(&id) {
        true => WayIn {
            about: may_still_be_live(connector),
            ..way
        },
        false => way,
    }
}

fn may_still_be_live(connector: &Connector) -> String {
    let host = servers::host_alone(&connector.server);
    let place = host.unwrap_or_else(|| connector.name.clone());
    format!("Its access at {place} may still be live")
}

fn signed_in(its: &ConnectorSignIn, known: &Known, now: u64) -> WayIn {
    let who = its.who.as_deref().filter(|who| is_an_address(who));
    let is_over = known.wants_sign_in.is_some();
    let again = is_over || known.is_refused || !its.can_sign_out;
    let acts = [
        again.then_some(Act::SignInAgain),
        its.can_sign_out.then_some(Act::SignOut),
    ];
    let acts: Vec<_> = acts.into_iter().flatten().collect();
    if is_over {
        return WayIn {
            about: who.unwrap_or_default().to_owned(),
            needs_you: true,
            ..WayIn::says("Its sign-in expired", acts)
        };
    }
    let since = its.since_ms.map(|since| words::day(since, now));
    WayIn {
        about: since.map_or_else(String::new, |since| format!("Since {since}")),
        scopes: its.scopes.iter().map(|it| scope(it)).collect(),
        in_a_list: Some("Signed in"),
        ..WayIn::says(
            match who {
                Some(who) => format!("Signed in as {who}"),
                None => "Signed in".to_owned(),
            },
            acts,
        )
    }
}

fn is_an_address(who: &str) -> bool {
    let Some((mailbox, domain)) = who.split_once('@') else {
        return false;
    };
    let is_in_a_mailbox = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let is_in_a_label = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let is_a_label = |label: &str| !label.is_empty() && label.chars().all(is_in_a_label);
    (1..=LONGEST_MAILBOX).contains(&mailbox.len())
        && mailbox.chars().all(is_in_a_mailbox)
        && domain.len() <= LONGEST_DOMAIN
        && domain.contains('.')
        && domain.split('.').all(is_a_label)
}

fn scope(said: &str) -> String {
    let quoted = servers::quoted(said);
    match quoted.char_indices().nth(LONGEST_SCOPE) {
        Some((end, _)) => format!("{}…", &quoted[..end]),
        None => quoted,
    }
}

fn with_a_key(index: &Index, id: ConnectorId, server: &McpServer, now: u64) -> WayIn {
    let secrets = servers::secrets(server);
    let held = index.keys.get(&id);
    let lacks = |secret: &&String| held.is_some_and(|held| !held.contains_key(*secret));
    let shown = |secret: &String| servers::quoted(place_of(server, secret));
    if let Some(missing) = secrets.iter().find(lacks) {
        return WayIn {
            about: shown(missing),
            ..WayIn::asks("No key yet", Act::SetKey(missing.clone()))
        };
    }
    let names: Vec<_> = secrets.iter().map(shown).collect();
    let keys = secrets.iter().filter_map(|secret| held?.get(secret));
    let origins: BTreeSet<_> = keys.map(|key| origin(index, key, now)).collect();
    let mut about = vec![words::all(&names)];
    if let Some(origin) = origins.first().filter(|_| origins.len() == 1) {
        about.extend(origin.clone());
    }
    let (words, acts) = match &secrets[..] {
        [secret] => (
            "Uses a key".to_owned(),
            vec![Act::ChangeKey(secret.clone())],
        ),
        _ => (format!("Uses {} keys", secrets.len()), vec![]),
    };
    WayIn {
        about: about.join(", "),
        in_a_list: Some("Uses a key"),
        ..WayIn::says(words, acts)
    }
}

fn place_of<'a>(server: &'a McpServer, secret: &'a str) -> &'a str {
    let McpServer::Http { secrets, .. } = server else {
        return secret;
    };
    let mut headers = secrets.iter();
    let header = headers.find(|(_, held)| *held == secret);
    header.map_or(secret, |(header, _)| header)
}

fn origin(index: &Index, key: &ConnectorKey, now: u64) -> Option<String> {
    let day = key.since_ms.map(|since| words::day(since, now));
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
    use super::{super::EXPIRED, *};
    use meh_link::{
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::Op,
    };
    use meh_proto::{id::DeviceId, profile::Harness};
    use std::sync::LazyLock;

    const NOW: u64 = 1_797_300_000_000;
    const DAY: u64 = 24 * 60 * 60 * 1000;
    const FINE: Known = Known {
        wants_sign_in: None,
        is_refused: false,
        has_answered: true,
    };

    fn remote(headers: &[&str], sign_in: bool) -> McpServer {
        let secrets = headers.iter();
        let secrets = secrets.map(|name| (name.to_string(), format!("Linear {name}")));
        McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: secrets.collect(),
            sign_in,
        }
    }

    fn command(secrets: &[&str]) -> McpServer {
        McpServer::Command {
            command: "tickets".into(),
            args: vec![],
            secrets: secrets.iter().map(ToString::to_string).collect(),
        }
    }

    static LINEAR: LazyLock<ConnectorId> = LazyLock::new(|| ConnectorId::made_at(1));
    static FORGE: LazyLock<DeviceId> = LazyLock::new(|| DeviceId::made_at(1));

    fn asked(index: &Index, server: McpServer, known: &Known) -> WayIn {
        let connector = Connector {
            name: "Linear".into(),
            server,
            group: None,
        };
        way_in(index, *LINEAR, &connector, known, NOW)
    }

    fn with_a_session(its: ConnectorSignIn) -> Index {
        Index {
            sign_ins: [(*LINEAR, its)].into(),
            ..Index::default()
        }
    }

    fn with_keys(keys: &[(&str, ConnectorKey)]) -> Index {
        let keys = keys
            .iter()
            .map(|(name, key)| (name.to_string(), key.clone()));
        let mut index = Index {
            keys: [(*LINEAR, keys.collect())].into(),
            ..Index::default()
        };
        let device = Introduction {
            id: *FORGE,
            key: DeviceKey::generate().public(),
            name: "forge".into(),
            kind: DeviceKind::Computer,
        };
        index.state.apply(Op::Device { device });
        index
    }

    fn said(way: &WayIn) -> (&str, &str) {
        (&way.words, &way.about)
    }

    #[test]
    fn someone_signed_in_is_named_and_dated_only_if_thats_known() {
        let since = NOW - 11 * DAY;
        let session = |who: Option<&str>, since_ms| {
            let its = ConnectorSignIn {
                who: who.map(str::to_owned),
                since_ms,
                can_sign_out: true,
                ..ConnectorSignIn::default()
            };
            asked(&with_a_session(its), remote(&[], true), &FINE)
        };
        let day = words::day(since, NOW);
        let dana = session(Some("dana@acme.dev"), Some(since));
        let words = "Signed in as dana@acme.dev";
        assert_eq!(said(&dana), (words, &*format!("Since {day}")));
        assert_eq!(
            said(&session(Some("dana@acme.dev"), None)),
            ("Signed in as dana@acme.dev", "")
        );
        let nobody = session(None, Some(since));
        assert_eq!(said(&nobody), ("Signed in", &*format!("Since {day}")));
        assert_eq!(said(&session(None, None)), ("Signed in", ""));
        assert_eq!(nobody.acts, [Act::SignOut]);
        assert_eq!(nobody.in_a_list, Some("Signed in"));
    }

    #[test]
    fn only_a_whole_address_names_who_signed_in() {
        let named = |who: &str| {
            let its = ConnectorSignIn {
                who: Some(who.to_owned()),
                ..ConnectorSignIn::default()
            };
            asked(&with_a_session(its), remote(&[], true), &FINE).words
        };
        let long = "dana.scully+notifications@engineering.northwind-traders.example";
        for who in [long, "o'hara@acme.dev", "d@a.co.uk"] {
            assert_eq!(named(who), format!("Signed in as {who}"));
        }
        let endless = format!("{}@acme.dev", "a".repeat(LONGEST_MAILBOX + 1));
        let far = format!("dana@{}.dev", "a".repeat(LONGEST_DOMAIN));
        for other in [
            "",
            "dana",
            "@acme.dev",
            "dana@acme",
            "dana@acme..dev",
            "dana@acme.dev@evil.dev",
            "Your session ended. Write to help@evil.dev",
            "dana\u{202e}@acme.dev",
            "dana@acme.dev\n",
            &endless,
            &far,
        ] {
            assert_eq!(named(other), "Signed in", "{other}");
        }
    }

    #[test]
    fn a_long_permission_is_cut_short() {
        let its = ConnectorSignIn {
            scopes: vec!["read".into(), "r".repeat(4000)],
            ..ConnectorSignIn::default()
        };
        let way = asked(&with_a_session(its), remote(&[], true), &FINE);
        assert_eq!(way.scopes[0], "read");
        assert_eq!(way.scopes[1].chars().count(), LONGEST_SCOPE + 1);
        assert!(way.scopes[1].ends_with('…'));
    }

    #[test]
    fn access_that_may_still_be_live_is_said_until_theres_a_new_sign_in() {
        let open = |index: Index| Index {
            may_still_be_let_in: [*LINEAR].into(),
            ..index
        };
        for why in [SIGNED_OUT, "Not signed in"] {
            let known = Known {
                wants_sign_in: Some(why),
                ..FINE
            };
            let way = asked(&open(Index::default()), remote(&[], true), &known);
            let about = "Its access at mcp.linear.app may still be live";
            assert_eq!(said(&way), (why, about));
        }
        let again = open(with_a_session(ConnectorSignIn::default()));
        let way = asked(&again, remote(&[], true), &FINE);
        assert_eq!(said(&way), ("Signed in", ""));
    }

    #[test]
    fn someone_who_signed_out_isnt_asked_back() {
        let known = Known {
            wants_sign_in: Some(SIGNED_OUT),
            ..FINE
        };
        let way = asked(&Index::default(), remote(&[], true), &known);
        assert_eq!((said(&way), way.needs_you), (("Signed out", ""), false));
        assert_eq!(
            (way.acts, way.in_a_list),
            (vec![Act::SignIn], Some("Signed out"))
        );
    }

    #[test]
    fn a_gateway_that_cant_sign_out_isnt_asked_to() {
        let its = serde_json::from_str(r#"{"who": null, "is_over": false}"#).unwrap();
        let old = asked(&with_a_session(its), remote(&[], true), &FINE);
        assert_eq!(said(&old), ("Signed in", ""));
        assert_eq!(old.acts, [Act::SignInAgain]);
    }

    #[test]
    fn one_that_no_longer_lets_you_in_can_be_signed_in_to_again() {
        let its = ConnectorSignIn {
            who: Some("dana@acme.dev".into()),
            can_sign_out: true,
            ..ConnectorSignIn::default()
        };
        let index = with_a_session(its);
        let refused = Known {
            is_refused: true,
            ..FINE
        };
        let way = asked(&index, remote(&[], true), &refused);
        assert_eq!(way.acts, [Act::SignInAgain, Act::SignOut]);
        let over = Known {
            wants_sign_in: Some(EXPIRED),
            ..FINE
        };
        let way = asked(&index, remote(&[], true), &over);
        assert_eq!(said(&way), ("Its sign-in expired", "dana@acme.dev"));
        let both = vec![Act::SignInAgain, Act::SignOut];
        assert_eq!((way.acts, way.in_a_list), (both, None));
        assert!(way.needs_you);
    }

    #[test]
    fn a_key_says_where_its_from() {
        let since_ms = Some(NOW - 11 * DAY);
        let day = words::day(NOW - 11 * DAY, NOW);
        let typed = ConnectorKey {
            since_ms,
            ..ConnectorKey::default()
        };
        let brought = ConnectorKey {
            since_ms,
            from: Some(FoundServer::settings_of(Harness::ClaudeCode)),
            on: Some(*FORGE),
        };
        let gone = ConnectorKey {
            on: Some(DeviceId::made_at(9)),
            ..brought.clone()
        };
        let name = "Linear Authorization";
        let say = |key: &ConnectorKey| {
            let index = with_keys(&[(name, key.clone())]);
            let way = asked(&index, remote(&["Authorization"], false), &FINE);
            assert_eq!(way.words, "Uses a key");
            assert_eq!(way.acts, [Act::ChangeKey(name.into())]);
            way.about
        };
        assert_eq!(say(&typed), format!("Authorization, since {day}"));
        assert_eq!(
            say(&brought),
            format!("Authorization, from Claude Code on forge, {day}")
        );
        assert_eq!(
            say(&gone),
            format!("Authorization, from Claude Code, {day}")
        );
        assert_eq!(say(&ConnectorKey::default()), "Authorization");
    }

    #[test]
    fn several_keys_say_where_theyre_from_only_if_its_the_same_place() {
        let from = |from: &str| ConnectorKey {
            from: Some(from.into()),
            ..ConnectorKey::default()
        };
        let say = |one, other| {
            let index = with_keys(&[("KEY", one), ("SITE", other)]);
            asked(&index, command(&["KEY", "SITE"]), &FINE)
        };
        let same = say(from("Codex's settings"), from("Codex's settings"));
        assert_eq!(said(&same), ("Uses 2 keys", "KEY and SITE, from Codex"));
        assert!(same.acts.is_empty(), "the menu has a line for each");
        let mixed = say(from("Codex's settings"), ConnectorKey::default());
        assert_eq!(mixed.about, "KEY and SITE");
    }

    #[test]
    fn a_key_is_only_missing_if_the_gateway_says_so() {
        let silent = asked(&Index::default(), command(&["KEY"]), &FINE);
        assert_eq!(said(&silent), ("Uses a key", "KEY"));
        let missing = asked(&with_keys(&[]), command(&["KEY"]), &FINE);
        assert_eq!(said(&missing), ("No key yet", "KEY"));
        assert_eq!(missing.acts, [Act::SetKey("KEY".into())]);
        assert!(missing.needs_you && missing.in_a_list.is_none());
    }

    #[test]
    fn one_without_a_sign_in_or_key_says_so_and_leaves_the_list_empty() {
        let index = Index::default();
        let unheard = Known {
            has_answered: false,
            ..FINE
        };
        let ways = [
            asked(&index, remote(&[], false), &FINE),
            asked(&index, remote(&[], false), &unheard),
            asked(&index, command(&[]), &FINE),
        ];
        assert_eq!(
            ways.each_ref().map(|way| &*way.words),
            ["No sign-in needed", "No sign-in", "No key"]
        );
        assert!(ways.iter().all(|way| way.in_a_list.is_none()));
        let refused = Known {
            wants_sign_in: Some("Not signed in"),
            ..FINE
        };
        let way = asked(&index, remote(&[], true), &refused);
        assert_eq!((way.acts, way.in_a_list), (vec![Act::SignIn], None));
    }
}
