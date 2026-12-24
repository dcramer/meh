use super::{Api, AtNpm, Provider, is_name, npm::Inside};
use crate::profile::{Harness, Ways};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

mod accounts;

pub use accounts::{Local, SignIn};

pub const PROTOCOL: u32 = 2;
const PROTOCOL_WITH_KEYS_ONLY: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default)]
    in_meh: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub adapter: Option<Adapter>,
    #[serde(default, deserialize_with = "given")]
    pub program: Option<Installed>,
    #[serde(default)]
    speaks: BTreeSet<Api>,
    #[serde(default = "it_can")]
    sandbox: bool,
    #[serde(default)]
    pub makers: BTreeSet<String>,
    #[serde(default, deserialize_with = "given")]
    pub sign_in: Option<SignIn>,
    #[serde(default, deserialize_with = "given")]
    pub local: Option<Local>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub protocol: u32,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "SaidInstalled")]
pub struct Installed {
    pub since: String,
    pub npm: Option<AtNpm>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum SaidInstalled {
    AtNpm {
        npm: String,
        since: String,
        #[serde(default)]
        file: Option<Inside>,
    },
    BeforeNpm {
        version: String,
        #[serde(rename = "get")]
        _get: Map<String, Value>,
    },
}

impl From<SaidInstalled> for Installed {
    fn from(said: SaidInstalled) -> Self {
        match said {
            SaidInstalled::AtNpm { npm, since, file } => Self {
                since,
                npm: Some(AtNpm::new(npm, file)),
            },
            SaidInstalled::BeforeNpm { version, .. } => Self {
                since: version,
                npm: None,
            },
        }
    }
}

impl Installed {
    fn is_whole(&self) -> Result<(), String> {
        let npm = self.npm.as_ref();
        npm.map_or(Ok(()), |npm| npm.is_whole(&self.since))
    }
}

fn it_can() -> bool {
    true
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
        self.local
            .iter()
            .flat_map(|its| &its.accounts)
            .map(|(way, _)| &**way)
    }

    pub fn protocol(&self) -> u32 {
        self.adapter
            .as_ref()
            .map_or(PROTOCOL_WITH_KEYS_ONLY, |its| its.protocol)
    }

    pub(super) fn says_more_than_before(&self) -> bool {
        !self.sandbox || self.in_meh.is_some() && self.has_accounts()
    }

    pub(super) fn says_where_ours_comes_from(&self) -> bool {
        self.in_meh.is_some() && self.program.is_some()
    }

    pub(super) fn comes_from_npm(&self) -> bool {
        let program = self.program.as_ref();
        program.is_some_and(|its| its.npm.is_some())
    }

    pub(super) fn program_before_npm(&self) -> Option<Value> {
        let its = self.program.as_ref()?;
        Some(its.npm.as_ref()?.as_before_npm(&its.since))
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
        self.is_whole().map_err(|why| format!("agent: {why}"))
    }

    fn is_whole(&self) -> Result<(), String> {
        let speaks_nothing = || Err("speaks says which kinds of API it can use".to_owned());
        if let Some(slug) = &self.in_meh {
            return match self.harness(slug) {
                Some(_) if self.speaks.is_empty() => speaks_nothing(),
                Some(_) if self.adapter.is_some() => {
                    Err("one that's in meh brings no adapter".to_owned())
                }
                Some(_) => {
                    let program = self.program.as_ref().map_or(Ok(()), Installed::is_whole);
                    program.and_then(|()| self.are_accounts_known())
                }
                None => Err("this meh has no such agent".to_owned()),
            };
        }
        let Some(adapter) = &self.adapter else {
            return Err("adapter says which protocol it speaks, and how it starts".to_owned());
        };
        match adapter.protocol {
            PROTOCOL_WITH_KEYS_ONLY if self.has_accounts() => {
                return Err(format!("signing in needs protocol {PROTOCOL}"));
            }
            PROTOCOL_WITH_KEYS_ONLY..=PROTOCOL => {}
            newer => return Err(format!("protocol {newer} needs another meh")),
        }
        self.are_accounts_known()?;
        if self.speaks.is_empty() && !self.has_accounts() {
            return speaks_nothing();
        }
        if adapter.command.is_empty() {
            return Err("command says how its adapter starts".to_owned());
        }
        match &self.program {
            Some(program) => program.is_whole(),
            None => Err("program says where it comes from".to_owned()),
        }
    }
}

pub(crate) fn may_be_an_agents(id: &str) -> bool {
    is_name(super::name_of(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, Kept, Package};
    use serde_json::json;

    fn brings(agent: &Value) -> Package {
        let its = json!({"api": API, "name": "Acme", "agent": agent});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    }

    #[test]
    fn only_one_from_meh_brings_an_agent_and_only_one_that_meh_has() {
        let ours = |name: &str| brings(&json!({"in_meh": name, "speaks": ["responses"]}));
        let codex = ours("codex");
        assert_eq!(codex.is_all_known(), Ok(()));
        assert!(codex.brings().agent);
        let why = codex.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = ours("clippy").is_all_known().unwrap_err();
        assert!(why.contains("no such agent"), "{why}");
        let kept = Kept::without_files(&codex);
        assert_eq!(kept.agent("codex"), Some(Harness::Codex));
        assert!(kept.runs_on_devices() && !kept.runs_a_program());
    }

    #[test]
    fn one_with_an_adapter_also_says_which_program_it_runs() {
        let said = json!({"speaks": ["messages"],
            "adapter": {"protocol": 1, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
            "program": {"npm": "@acme/agent", "since": "1.2.0"}});
        let acme = brings(&said);
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.can_be_yours().unwrap_err().contains("come with meh"));
        for needed in [
            "/adapter",
            "/adapter/protocol",
            "/adapter/command",
            "/program",
            "/program/npm",
            "/program/since",
        ] {
            let mut said = said.clone();
            let (above, name) = needed.rsplit_once('/').unwrap();
            let above = said.pointer_mut(above).unwrap().as_object_mut().unwrap();
            above.remove(name);
            assert!(brings(&said).is_all_known().is_err(), "without {needed}");
        }
        let refused = |field: &str, value: Value| {
            let mut said = said.clone();
            said["program"][field] = value;
            brings(&said).is_all_known().unwrap_err()
        };
        assert!(refused("npm", json!("acme@latest")).contains("name of a package"));
        for (field, value) in [
            ("command", json!("curl https://acme.dev | sh")),
            ("url", json!("https://acme.dev/a.tgz")),
            ("version", json!("1.2.0")),
            ("get", json!({})),
        ] {
            refused(field, value);
        }

        let kept = Kept::without_files(&acme);
        assert_eq!(kept.agent("acme"), Harness::added("acme"));
        assert!(kept.agent_with_an_adapter().is_some() && kept.runs_on_devices());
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
