use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SettingsSummary {
    pub notify_finished: bool,
    pub devices_needs_you: bool,
    pub profiles_needs_you: bool,
    pub connectors_needs_you: bool,
    pub skills_needs_you: bool,
    pub skills_say: String,
    pub extensions_needs_you: bool,
    pub search_devices: bool,
    pub search_profiles: bool,
    pub search_connectors: bool,
    pub search_skills: bool,
    pub search_extensions: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SpeechWord {
    pub word: String,
    pub heard_as: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ConversationView {
    Transcript,
    Summary,
}
