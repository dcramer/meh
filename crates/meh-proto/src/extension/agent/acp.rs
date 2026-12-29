use super::{
    super::command::is_a_path,
    accounts::{is_clearable_env, is_free_for_a_folder},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const FOLDER: &str = "${FOLDER}";
const MOST_ARGS: usize = 16;
const MOST_ENV: usize = 16;
const MOST_SEED_FILES: usize = 8;
const LONGEST_VALUE: usize = 200;
const LONGEST_NAME: usize = 60;
const MAX_SEED_BYTES: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acp {
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clear_env: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_info_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seed_files: BTreeMap<String, String>,
}

fn is_plain_text(text: &str, max_len: usize) -> bool {
    !text.is_empty() && text.len() <= max_len && !text.chars().any(char::is_control)
}

impl Acp {
    pub(super) fn uses_folder_arg(&self) -> bool {
        self.args.iter().any(|arg| arg.contains(FOLDER))
    }

    pub(super) fn is_whole(&self) -> Result<(), String> {
        if self.args.is_empty() || self.args.len() > MOST_ARGS {
            return Err("acp: args needs at least one argument".to_owned());
        }
        for arg in &self.args {
            let rest = arg.replacen(FOLDER, "", 1);
            if !is_plain_text(arg, LONGEST_VALUE) || rest.contains("${") {
                return Err(format!("acp: invalid argument {arg}"));
            }
        }
        if self.env.len() > MOST_ENV {
            return Err("acp: too many env entries".to_owned());
        }
        for (name, value) in &self.env {
            if !is_free_for_a_folder(name) {
                return Err(format!("acp: env can't set {name}"));
            }
            if value.len() > LONGEST_VALUE || value.chars().any(char::is_control) {
                return Err(format!("acp: invalid env value for {name}"));
            }
        }
        if self.clear_env.len() > MOST_ENV {
            return Err("acp: too many clear_env entries".to_owned());
        }
        for name in &self.clear_env {
            if !is_clearable_env(name) {
                return Err(format!("acp: clear_env can't clear {name}"));
            }
        }
        if let Some(name) = &self.agent_info_name
            && (!is_plain_text(name, LONGEST_NAME) || name.trim() != name)
        {
            return Err("acp: invalid agent_info_name".to_owned());
        }
        if self.seed_files.len() > MOST_SEED_FILES {
            return Err("acp: too many seed_files".to_owned());
        }
        for (file, contents) in &self.seed_files {
            if !is_a_path(file) || file.contains('/') {
                return Err(format!(
                    "acp: seed_files entry {file} must be a single filename"
                ));
            }
            if contents.len() > MAX_SEED_BYTES {
                return Err(format!("acp: seed_files entry {file} is too large"));
            }
        }
        Ok(())
    }
}
