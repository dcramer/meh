use meh_proto::{
    extension::{ExtensionId, NotAnExtension},
    id::ConnectorId,
};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum ToolOwner {
    Connector(ConnectorId),
    Extension(ExtensionId),
}

impl ToolOwner {
    pub fn connector(self) -> Option<ConnectorId> {
        match self {
            Self::Connector(id) => Some(id),
            Self::Extension(_) => None,
        }
    }

    pub fn extension(self) -> Option<ExtensionId> {
        match self {
            Self::Extension(id) => Some(id),
            Self::Connector(_) => None,
        }
    }
}

impl From<ConnectorId> for ToolOwner {
    fn from(id: ConnectorId) -> Self {
        Self::Connector(id)
    }
}

impl From<ExtensionId> for ToolOwner {
    fn from(id: ExtensionId) -> Self {
        Self::Extension(id)
    }
}

impl fmt::Display for ToolOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connector(id) => id.fmt(f),
            Self::Extension(id) => id.fmt(f),
        }
    }
}

impl FromStr for ToolOwner {
    type Err = NotAnExtension;

    fn from_str(text: &str) -> Result<Self, NotAnExtension> {
        match text.parse() {
            Ok(id) => Ok(Self::Connector(id)),
            Err(_) => text.parse().map(Self::Extension),
        }
    }
}

impl TryFrom<String> for ToolOwner {
    type Error = NotAnExtension;

    fn try_from(text: String) -> Result<Self, NotAnExtension> {
        text.parse()
    }
}

impl From<ToolOwner> for String {
    fn from(its: ToolOwner) -> Self {
        its.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connector_is_said_as_it_always_was_and_never_taken_for_an_extension() {
        let connector = ConnectorId::made_at(1);
        let its = ToolOwner::from(connector);
        let said = serde_json::to_string(&its).unwrap();
        assert_eq!(said, serde_json::to_string(&connector).unwrap());
        assert_eq!(serde_json::from_str::<ToolOwner>(&said).unwrap(), its);
        for id in ["sentry", "own:toy"] {
            let its: ToolOwner = id.parse().unwrap();
            assert!(its.connector().is_none() && its.extension().is_some());
            assert_eq!(its.to_string(), id);
        }
        assert!("A".parse::<ToolOwner>().is_err());
    }
}
