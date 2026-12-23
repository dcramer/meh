use super::{
    Api, Download, Packed, Provider, command::are_downloads, is_name, program::is_exact_version,
};
use crate::profile::{Harness, Ways};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};

mod accounts;

pub use accounts::{Keeps, SignsIn, Way};

pub const PROTOCOL: u32 = 2;
const PROTOCOL_WITH_KEYS_ONLY: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default)]
    in_meh: Option<String>,
    #[serde(default)]
    speaks: BTreeSet<Api>,
    #[serde(default)]
    pub makers: BTreeSet<String>,
    #[serde(default)]
    protocol: Option<u32>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub get: BTreeMap<String, Download>,
    #[serde(default, deserialize_with = "given")]
    pub signs_in: Option<SignsIn>,
    #[serde(default, deserialize_with = "given")]
    pub keeps: Option<Keeps>,
    #[serde(default, deserialize_with = "given")]
    as_it_is: Option<BTreeMap<String, Way>>,
}

fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

impl Agent {
    pub fn harness(&self, id: &str) -> Option<Harness> {
        match &self.in_meh {
            Some(slug) => Harness::IN_MEH.into_iter().find(|of| of.slug() == slug),
            None => Harness::added(id),
        }
    }

    pub fn ways(&self) -> Ways {
        let in_meh = self.in_meh.as_ref();
        let of = in_meh.and_then(|slug| Harness::IN_MEH.into_iter().find(|of| of.slug() == slug));
        of.and_then(Ways::as_built)
            .unwrap_or_else(|| self.ways_it_says())
    }

    pub fn set_up_there(&self) -> impl Iterator<Item = &str> {
        self.as_it_is.iter().flatten().map(|(way, _)| &**way)
    }

    pub fn protocol(&self) -> u32 {
        self.protocol.unwrap_or(PROTOCOL_WITH_KEYS_ONLY)
    }

    pub(super) fn needs_a_newer_api(&self) -> bool {
        self.protocol() > PROTOCOL_WITH_KEYS_ONLY || self.has_accounts()
    }

    pub fn has_an_adapter(&self) -> bool {
        self.in_meh.is_none()
    }

    pub fn uses_keys(&self) -> bool {
        !self.speaks.is_empty()
    }

    pub fn speaks(&self, api: Api) -> bool {
        self.speaks.contains(&api)
    }

    pub(super) fn all_it_speaks(&self) -> impl Iterator<Item = Api> {
        self.speaks.iter().copied()
    }

    pub fn speaks_with(&self, provider: &Provider) -> bool {
        let mut all = self.speaks.iter();
        all.any(|api| provider.apis.contains_key(api))
    }

    pub fn runs(&self, apis: &BTreeSet<Api>, maker: Option<&str>) -> bool {
        let is_its = |maker| self.makers.contains(maker);
        !self.speaks.is_disjoint(apis) && (self.makers.is_empty() || maker.is_some_and(is_its))
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        let has_a_program = !self.version.is_empty() || !self.get.is_empty();
        if let Some(slug) = &self.in_meh {
            let brings_its_own =
                self.protocol.is_some() || !self.command.is_empty() || self.has_accounts();
            return match self.harness(slug) {
                Some(_) if self.speaks.is_empty() => {
                    Err("speaks says which kinds of API it can use".to_owned())
                }
                Some(_) if !brings_its_own && !has_a_program => Ok(()),
                Some(_) => Err("one that's in meh brings no program".to_owned()),
                None => Err("this meh has no such agent".to_owned()),
            };
        }
        match self.protocol {
            Some(PROTOCOL_WITH_KEYS_ONLY) if self.has_accounts() => {
                return Err(format!("signing in needs protocol {PROTOCOL}"));
            }
            Some(PROTOCOL_WITH_KEYS_ONLY..=PROTOCOL) => {}
            Some(newer) => return Err(format!("protocol {newer} needs another meh")),
            None => return Err(format!("protocol says which one it speaks, {PROTOCOL}")),
        }
        self.are_accounts_known()?;
        if self.speaks.is_empty() && !self.has_accounts() {
            return Err("speaks says which kinds of API it can use".to_owned());
        }
        if self.command.is_empty() {
            return Err("command says how its adapter starts".to_owned());
        }
        if !is_exact_version(&self.version) {
            return Err("version needs an exact one, such as 1.2.3".to_owned());
        }
        are_downloads(&self.get)?;
        let is_whole = |its: &Download| matches!(its.packed(), Some(Packed::TarGz(_)));
        match self.get.values().all(is_whole) {
            true => Ok(()),
            false => Err("get needs a .tar.gz, with file for its program".to_owned()),
        }
    }
}

pub(crate) fn may_be_an_agents(id: &str) -> bool {
    is_name(super::name_of(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{Kept, Package};
    use serde_json::{Value, json};

    #[test]
    fn only_one_from_meh_brings_an_agent_and_only_one_that_meh_has() {
        let brings = |api: u32, agent: &str| {
            let its = json!({"api": api, "agent": {"in_meh": agent, "speaks": ["responses"]}});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let codex = brings(5, "codex");
        assert_eq!(codex.is_all_known(), Ok(()));
        assert!(codex.brings().agent);
        let why = codex.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = brings(4, "codex").is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 5"#), "{why}");
        let why = brings(5, "clippy").is_all_known().unwrap_err();
        assert!(why.contains("no such agent"), "{why}");
        let kept = Kept::without_files(&codex).with_files_of(&codex);
        assert_eq!(kept.agent("codex"), Some(Harness::Codex));
        assert!(kept.runs_on_devices() && !kept.runs_a_program());
        assert_eq!(kept.as_known_to(4), None);
        assert_eq!(
            kept.as_known_to(5).unwrap().agent("codex"),
            kept.agent("codex")
        );
    }

    #[test]
    fn an_older_meh_doesnt_get_one_that_brings_an_agent_with_an_adapter() {
        let system = json!({"url": "https://acme.dev/it.tar.gz", "sha256": "0".repeat(64),
            "file": "acme/acme"});
        let brings = |api: u32, without: &str| {
            let mut agent = json!({"speaks": ["messages"], "protocol": 1, "command": "node",
                "args": ["${PLUGIN_ROOT}/adapter.mjs"], "version": "1.2.0",
                "get": {"linux-x64": system}});
            agent.as_object_mut().unwrap().remove(without);
            let its = json!({"api": api, "name": "Acme", "agent": agent});
            Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
        };
        let acme = brings(7, "");
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.can_be_yours().unwrap_err().contains("come with meh"));
        assert!(
            brings(6, "")
                .is_all_known()
                .unwrap_err()
                .contains(r#""api": 7"#)
        );
        for needed in ["protocol", "command", "version", "get"] {
            assert!(
                brings(7, needed).is_all_known().is_err(),
                "without {needed}"
            );
        }
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert_eq!(kept.agent("acme"), Harness::added("acme"));
        assert!(kept.agent_with_an_adapter().is_some() && kept.runs_on_devices());
        assert_eq!(kept.as_known_to(6), None);
        assert_eq!(
            kept.as_known_to(7).unwrap().agent("acme"),
            kept.agent("acme")
        );
    }

    #[test]
    fn an_agent_runs_a_model_if_it_speaks_its_api_and_takes_its_maker() {
        let agent = |its: Value| serde_json::from_value::<Agent>(its).unwrap();
        let picky =
            agent(json!({"in_meh": "claude", "speaks": ["messages"], "makers": ["anthropic"]}));
        let any = agent(json!({"in_meh": "codex", "speaks": ["responses", "messages"]}));
        let both = BTreeSet::from([Api::Messages, Api::ChatCompletions]);
        let other = BTreeSet::from([Api::ChatCompletions]);
        assert!(picky.runs(&both, Some("anthropic")) && any.runs(&both, None));
        assert!(!picky.runs(&both, Some("openai")) && !picky.runs(&both, None));
        assert!(!picky.runs(&other, Some("anthropic")) && !any.runs(&other, Some("openai")));
    }
}
