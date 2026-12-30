use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MOST_PROGRAMS: usize = 8;
const MOST_EXTRA_PATHS: usize = 8;
const LONGEST_PROGRAM: usize = 64;
const LONGEST_PATH: usize = 200;
const LONGEST_URL: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discover {
    pub programs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
}

fn is_program_name(name: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
    !name.is_empty()
        && name.len() <= LONGEST_PROGRAM
        && !name.starts_with(['.', '-'])
        && name.chars().all(is_fine)
}

fn is_extra_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("~/") else {
        return false;
    };
    if path.len() > LONGEST_PATH
        || rest.is_empty()
        || rest.ends_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return false;
    }
    rest.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn is_https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
        && url.len() <= LONGEST_URL
        && !url.contains(|c: char| c.is_whitespace() || c.is_control())
}

fn is_version(text: &str) -> bool {
    let parts: Vec<_> = text.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

impl Discover {
    pub(super) fn is_whole(&self) -> Result<(), String> {
        if self.programs.is_empty() || self.programs.len() > MOST_PROGRAMS {
            return Err("discover: programs needs 1 to 8 executable names".to_owned());
        }
        let mut seen = BTreeSet::new();
        for name in &self.programs {
            if !is_program_name(name) {
                return Err(format!("discover: invalid program name {name}"));
            }
            if !seen.insert(name.as_str()) {
                return Err(format!("discover: duplicate program {name}"));
            }
        }
        if self.extra_paths.len() > MOST_EXTRA_PATHS {
            return Err("discover: too many extra_paths entries".to_owned());
        }
        let mut seen_paths = BTreeSet::new();
        for path in &self.extra_paths {
            if !is_extra_path(path) {
                return Err(format!(
                    "discover: extra_paths entry {path} must start with ~/"
                ));
            }
            if !seen_paths.insert(path.as_str()) {
                return Err(format!("discover: duplicate extra_paths entry {path}"));
            }
        }
        if let Some(from) = &self.from
            && !is_https_url(from)
        {
            return Err("discover: from must be an https address".to_owned());
        }
        if let Some(since) = &self.since
            && !is_version(since)
        {
            return Err("discover: since must be a major.minor.patch version".to_owned());
        }
        Ok(())
    }
}
