use meh_proto::id::{DeviceId, ThreadId};
use serde::{Deserialize, Serialize};

pub const MOST_UNREAD_SHOWN: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Files,
    Key,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub name: String,
    pub word: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<String>,
}

impl std::fmt::Debug for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Evidence({}, {} lines)", self.word, self.text.len())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub title: String,
    #[serde(default)]
    pub of: Option<String>,
    #[serde(default)]
    pub did: Option<String>,
    #[serde(default)]
    pub icon: Icon,
    pub on: DeviceId,
    #[serde(default)]
    pub thread: Option<ThreadId>,
    #[serde(default)]
    pub evidence: Vec<Evidence>,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlagEntry {
    pub id: String,
    pub at_ms: u64,
    #[serde(default)]
    pub read_ms: Option<u64>,
    pub times: u32,
    pub flag: Flag,
}

impl Flag {
    pub fn forgets_places(&mut self) -> bool {
        let had = self.evidence.len();
        self.evidence.retain(|its| its.at_ms.is_none());
        self.evidence.len() < had
    }
}

impl FlagEntry {
    pub fn without_evidence(mut self) -> Self {
        self.flag.evidence.clear();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_logged_of_evidence_never_has_its_text_or_where_it_was() {
        let evidence = Evidence {
            name: "192.0.2.7".into(),
            word: "Signed in".into(),
            at_ms: Some(5),
            text: vec!["+ secret".into()],
        };
        assert_eq!(format!("{evidence:?}"), "Evidence(Signed in, 1 lines)");
    }

    #[test]
    fn an_older_app_reads_an_icon_it_doesnt_know() {
        let icon: Icon = serde_json::from_str("\"wrench\"").unwrap();
        assert_eq!(icon, Icon::Unknown);
    }
}
