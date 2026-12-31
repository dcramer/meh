use crate::{Accounts, model_service::Told, rpc::RpcError};
use meh_link::{icons::sum_of, release::Version};
use meh_proto::{
    event::ModelChoice,
    extension::{Api, OfferedModel},
    id::{ProfileId, ThreadId},
    profile::{Account, Harness},
    usage_totals::UsageTotals,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::PathBuf,
};

pub mod version {
    use meh_link::release::Version;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Version>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(version) => s.serialize_some(&version.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Version>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        Ok(text.and_then(|text| text.parse().ok()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub steer: bool,
    pub steers_at_once: bool,
    pub names_threads: bool,
    pub says_when_blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum NotSent {
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Never(String),
    #[error("nobody is signed in to pay for this")]
    NotSignedIn,
    #[error("the agent stopped before it got this")]
    Stopped,
    #[error("the agent stopped, and may have got this")]
    Unsure,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgramSpec {
    pub path: PathBuf,
    #[serde(with = "version")]
    pub version: Option<Version>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarSpec {
    pub node: PathBuf,
    pub script: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterSpec {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub keeps_in: PathBuf,
    #[serde(default)]
    pub in_a_sandbox: bool,
    #[serde(default)]
    pub protocol: u32,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ways: BTreeSet<String>,
    #[serde(default)]
    pub one_a_device: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cloud {
    pub project: String,
    pub location: String,
}

impl Cloud {
    pub fn of(account: &Account) -> Option<Self> {
        match account {
            Account::AgentPlatform { project, location } => Some(Self {
                project: project.clone(),
                location: location.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanSpec {
    pub name: String,
    pub api: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDelivery {
    #[default]
    Direct,
    HostProxy,
    SandboxProxy,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSpec {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub api: String,
    pub key: String,
    pub lent_as: String,
    pub models: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub apis: BTreeMap<Api, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<OfferedModel>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_oauth: bool,
    #[serde(default)]
    pub delivery: ProviderDelivery,
}

pub fn says_its_session(header: &str, of: &str) -> BTreeMap<String, String> {
    let id = sum_of(format!("a session of meh's\n{of}").as_bytes())[..32].to_owned();
    BTreeMap::from([(header.to_owned(), id)])
}

impl fmt::Debug for ProviderSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            name, api, models, ..
        } = self;
        write!(f, "ProviderSpec({name} at {api}, {models:?})")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignInSpec {
    pub home: Option<PathBuf>,
    pub api_key: Option<String>,
    pub plan: Option<PlanSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderSpec>,
    pub cloud: Option<Cloud>,
    pub as_it_is: bool,
    pub on_plan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_from: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<Account>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_in: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl SignInSpec {
    pub fn folder(&self, of: &dyn Accounts) -> PathBuf {
        let usual = || of.settings_folder();
        self.home.clone().unwrap_or_else(usual)
    }

    pub fn is_lent(&self) -> bool {
        self.api_key.is_some() || self.plan.is_some() || self.provider.is_some()
    }

    pub fn for_thread(mut self, thread: ThreadId) -> Self {
        if let Some(provider) = &mut self.provider {
            let names = std::mem::take(&mut provider.headers).into_keys();
            let its = names.flat_map(|name| says_its_session(&name, &thread.to_string()));
            provider.headers = its.collect();
        }
        self
    }

    pub fn paid_with(&self) -> Option<String> {
        let provider = self.provider.as_ref();
        let provider = provider.map(|its| {
            let identity = match its.is_oauth {
                true => its.lent_as.as_str(),
                false => its.key.as_str(),
            };
            (its.api.as_str(), identity)
        });
        let (api, key) = provider.or_else(|| Some(("", self.api_key.as_deref()?)))?;
        let offers = self.provider.iter().flat_map(|its| &its.offers);
        let offers = offers.map(|its| format!("\n{}", its.id));
        let all = format!("{api}\n{key}{}", offers.collect::<String>());
        Some(sum_of(all.as_bytes())[..16].to_owned())
    }

    pub fn env_hash(&self) -> String {
        let mut bytes = Vec::new();
        for (name, value) in meh_proto::profile::filter_profile_env(&self.env) {
            bytes.extend_from_slice(name.as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(0);
        }
        sum_of(&bytes)[..16].to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartSession {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    pub harness: Harness,
    pub program: ProgramSpec,
    #[serde(default)]
    pub sidecar: Option<SidecarSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterSpec>,
    #[serde(default)]
    pub sign_in: SignInSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_with: Option<String>,
    #[serde(default, skip_serializing_if = "Told::is_nothing")]
    pub told: Told,
    #[serde(skip)]
    pub models_file: Option<PathBuf>,
    pub folder: PathBuf,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub resume: Option<String>,
    #[serde(default)]
    pub counted: UsageTotals,
    #[serde(default)]
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<PathBuf>,
    pub instructions: String,
    #[serde(default)]
    pub tools: Value,
    #[serde(default)]
    pub servers: Vec<String>,
    #[serde(default)]
    pub skills: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenBack {
    Back,
    Read,
    CantSay,
}

impl From<RpcError> for NotSent {
    fn from(error: RpcError) -> Self {
        match error {
            RpcError::Closed => Self::Stopped,
            RpcError::Unanswered => Self::Unsure,
            error => Self::Refused(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_provider_paid_with_stays_stable_across_token_rotation() {
        let mut oauth = SignInSpec {
            provider: Some(ProviderSpec {
                api: "https://opencode.ai/inference/go/anthropic".into(),
                key: "oc_at_first".into(),
                lent_as: "provider/01KEY".into(),
                is_oauth: true,
                ..ProviderSpec::default()
            }),
            ..SignInSpec::default()
        };
        let first = oauth.paid_with();
        oauth.provider.as_mut().unwrap().key = "oc_at_second".into();
        assert_eq!(oauth.paid_with(), first);

        let mut static_key = SignInSpec {
            provider: Some(ProviderSpec {
                api: "https://opencode.ai/inference/go/anthropic".into(),
                key: "oc_sk_first".into(),
                lent_as: "provider/01KEY".into(),
                is_oauth: false,
                ..ProviderSpec::default()
            }),
            ..SignInSpec::default()
        };
        let first_static = static_key.paid_with();
        static_key.provider.as_mut().unwrap().key = "oc_sk_second".into();
        assert_ne!(static_key.paid_with(), first_static);
    }
}
