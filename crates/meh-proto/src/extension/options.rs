use serde::Deserialize;
use std::collections::BTreeMap;

pub type Options = BTreeMap<String, Choice>;

const MOST: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choice {
    pub name: String,
    #[serde(default)]
    pub about: String,
}

pub(super) fn are_named(options: &Options) -> Result<(), String> {
    if options.len() > MOST {
        return Err(format!("options: {MOST} at most"));
    }
    let is_plain = |id: &str| {
        let mut letters = id.bytes();
        (1..=40).contains(&id.len()) && letters.all(|it| it.is_ascii_lowercase() || it == b'_')
    };
    for (id, option) in options {
        if !is_plain(id) {
            let why = "is lowercase letters and underscores, 40 at most";
            return Err(format!("options: the name of a field {why}, not {id}"));
        }
        if option.name.trim().is_empty() {
            return Err(format!("options: {id} needs a name"));
        }
    }
    Ok(())
}
