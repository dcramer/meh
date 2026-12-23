use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

const OWN: &str = "own:";
const LONGEST_NAME: usize = 40;
const READY: &str = "ready";
const LONGEST: usize = OWN.len() + LONGEST_NAME;

pub fn is_name(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=LONGEST_NAME).contains(&name.len()) && name.bytes().all(is_fine)
}

pub fn own_id(name: &str) -> String {
    format!("{OWN}{name}")
}

pub fn is_own(id: &str) -> bool {
    id.starts_with(OWN)
}

pub fn name_of(id: &str) -> &str {
    id.strip_prefix(OWN).unwrap_or(id)
}

pub fn ready_tag(id: &str) -> String {
    format!("{}:{READY}", name_of(id))
}

pub fn tags_which(tag: &str) -> Option<&str> {
    let (name, tag) = tag.split_once(':')?;
    (tag == READY).then_some(name)
}

pub fn is_from_an_extension(tag: &str) -> bool {
    tag.contains(':')
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct ExtensionId([u8; LONGEST]);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not the ID of an extension")]
pub struct NotAnExtension;

impl ExtensionId {
    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|byte| *byte == 0);
        let its = &self.0[..end.unwrap_or(LONGEST)];
        str::from_utf8(its).unwrap_or_default()
    }
}

impl FromStr for ExtensionId {
    type Err = NotAnExtension;

    fn from_str(id: &str) -> Result<Self, NotAnExtension> {
        if !is_name(name_of(id)) {
            return Err(NotAnExtension);
        }
        let mut its = [0; LONGEST];
        its[..id.len()].copy_from_slice(id.as_bytes());
        Ok(Self(its))
    }
}

impl TryFrom<String> for ExtensionId {
    type Error = NotAnExtension;

    fn try_from(id: String) -> Result<Self, NotAnExtension> {
        id.parse()
    }
}

impl From<ExtensionId> for String {
    fn from(id: ExtensionId) -> Self {
        id.as_str().to_owned()
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ExtensionId({self})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::own_id;

    #[test]
    fn it_reads_as_it_was_written_and_takes_only_a_name() {
        let longest = own_id(&"a".repeat(LONGEST_NAME));
        for id in ["sentry", "own:toy", &longest] {
            let its: ExtensionId = id.parse().unwrap();
            assert_eq!(its.to_string(), id);
            let json = serde_json::to_string(&its).unwrap();
            assert_eq!(serde_json::from_str::<ExtensionId>(&json).unwrap(), its);
        }
        let too_long = own_id(&"a".repeat(LONGEST_NAME + 1));
        for id in ["", "own:", "Toy", "a/b", "own:own:toy", &too_long] {
            assert_eq!(id.parse::<ExtensionId>(), Err(NotAnExtension), "{id}");
        }
    }
}
