use meh_proto::id::{DeviceId, KeyId, ProfileId};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProfileInfo {
    pub id: ProfileId,
    pub name: String,
    pub agent: String,
    pub harness: String,
    pub icon: String,
    pub account: String,
    pub group: Option<String>,
    pub env: Vec<ProfileEnvVar>,
    pub needs: Option<String>,
    pub says: String,
    pub is_low: bool,
    pub needs_you: bool,
    pub lacks_a_model: bool,
    pub key: Option<KeyId>,
    pub provider: Option<String>,
    pub same: Vec<ProfileId>,
    pub sign_in_button: Option<String>,
    pub sign_in_on: Option<DeviceId>,
    pub sign_in_method: Option<SignInMethod>,
    pub is_oauth_provider: bool,
    pub can_sign_in_again: bool,
    pub devices: Vec<ProfileDevice>,
    pub devices_say: String,
    pub remove_summary: String,
    pub limits: Option<ProfileLimits>,
    pub agent_update: Option<AgentUpdateInfo>,
    pub has_update: bool,
    pub aloud: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProfileEnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SignInMethod {
    Subscription,
    Plan,
    Key,
    Cloud,
    Provider,
    ProviderOauth,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProfileDevice {
    pub id: DeviceId,
    pub name: String,
    pub icon: String,
    pub signed_in: bool,
    pub can_sign_in: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProfileLimits {
    pub windows: Vec<LimitWindow>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LimitWindow {
    pub name: String,
    pub left: Option<f64>,
    pub says_left: Option<String>,
    pub low: bool,
    pub resets: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct AgentUpdateInfo {
    pub name: String,
    pub title: String,
    pub checked: String,
    pub action: Option<AgentUpdateAction>,
    pub behind: Vec<AgentUpdateBehind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AgentUpdateAction {
    Check,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct AgentUpdateBehind {
    pub device: DeviceId,
    pub name: String,
    pub version: String,
    pub words: String,
    pub went_wrong: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct AgentChoice {
    pub harness: String,
    pub name: String,
    pub icon: String,
    pub site_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct BillingOptions {
    pub plans: Vec<PlanChoice>,
    pub oauth_providers: Vec<OAuthProviderChoice>,
    pub key_names: Option<String>,
    pub keys: Vec<KeyChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PlanChoice {
    pub harness: String,
    pub icon: String,
    pub method: SignInMethod,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct OAuthProviderChoice {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub needs_a_name: bool,
    pub allows_key: bool,
    pub says: String,
    pub agents: Vec<ProviderAgent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct KeyChoice {
    pub id: String,
    pub harness: Option<String>,
    pub name: String,
    pub title: String,
    pub icon: String,
    pub starts: String,
    pub needs_a_name: bool,
    pub says: String,
    pub agents: Vec<ProviderAgent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ProviderAgent {
    pub harness: String,
    pub name: String,
    pub icon: String,
}
