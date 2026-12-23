use super::{
    super::{account::is_public_host, command::is_a_path},
    Agent,
};
use crate::profile::{Ends, Harness, Site, Ways};
use serde::Deserialize;
use std::collections::BTreeMap;

const FOLDER: &str = "${FOLDER}";
const LONGEST_WORDS: usize = 60;
const LONGEST_ARGUMENT: usize = 200;
const MOST: usize = 16;
const ANYONE_SIGNS_IN_AT: &str = "accounts.google.com";
const KEPT_BY_OTHERS: [&str; 4] = ["meh", "gemini", "config", "local"];
const MEANS_MORE: [&str; 30] = [
    "APPDATA",
    "BROWSER",
    "CARGO_HOME",
    "COMSPEC",
    "EDITOR",
    "ENV",
    "HOME",
    "IFS",
    "JAVA_TOOL_OPTIONS",
    "LANG",
    "LANGUAGE",
    "LOCALAPPDATA",
    "LOGNAME",
    "OLDPWD",
    "PAGER",
    "PATH",
    "PATHEXT",
    "PWD",
    "RUSTUP_HOME",
    "SHELL",
    "SYSTEMROOT",
    "TEMP",
    "TERM",
    "TMP",
    "TMPDIR",
    "TZ",
    "USER",
    "USERPROFILE",
    "VISUAL",
    "ZDOTDIR",
];
const BEGIN_WHAT_MEANS_MORE: [&str; 19] = [
    "ANTHROPIC_",
    "BASH_",
    "CURL_",
    "DYLD_",
    "GEMINI_",
    "GIT_",
    "GOOGLE_",
    "LC_",
    "LD_",
    "MEH_",
    "NODE_",
    "NPM_",
    "OPENAI_",
    "OPENSSL_",
    "PYTHON",
    "SSH_",
    "SSL_",
    "SUDO_",
    "XDG_",
];

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignsIn {
    at: At,
    with: Vec<String>,
    out: Vec<String>,
    #[serde(default)]
    pub folder_in: Option<String>,
    #[serde(default)]
    pub leaves: Vec<String>,
    #[serde(default)]
    pub one_a_device: bool,
    #[serde(default, deserialize_with = "super::given")]
    pub for_sandboxes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct At {
    name: String,
    hosts: Vec<String>,
    code: Code,
    #[serde(default)]
    refuses_with: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Code {
    PasteWhenAsked(String),
    ShownThere,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keeps {
    pub usual: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Way {
    name: String,
    on_a_plan: bool,
}

fn is_words(text: &str) -> bool {
    let is_fine = |c: char| !c.is_control() && !c.is_whitespace() || c == ' ';
    (1..=LONGEST_WORDS).contains(&text.chars().count())
        && text.trim() == text
        && text.chars().all(is_fine)
}

fn is_free_for_a_folder(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_';
    (1..=LONGEST_WORDS).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.bytes().all(is_fine)
        && !name.ends_with("_PROXY")
        && !MEANS_MORE.contains(&name)
        && !BEGIN_WHAT_MEANS_MORE
            .iter()
            .any(|its| name.starts_with(its))
        && !Harness::IN_MEH.iter().any(|ours| {
            let rest = name.strip_prefix(&*ours.slug().to_ascii_uppercase());
            rest.is_some_and(|rest| rest.starts_with('_'))
        })
}

fn is_one_of_ours(host: &str) -> bool {
    let is_within = |host: &str, other: &str| {
        let before = host.strip_suffix(other);
        before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
    };
    let ours = Harness::IN_MEH.into_iter().filter_map(Ways::as_built);
    let mut ours = ours.flat_map(|its| its.site).flat_map(|site| site.hosts);
    ours.any(|ours| {
        let is_theirs = ours != ANYONE_SIGNS_IN_AT;
        is_theirs && (is_within(host, &ours) || is_within(&ours, host))
    })
}

fn are_arguments(all: &[String], what: &str) -> Result<(), String> {
    let is_plain = |arg: &String| {
        let rest = arg.replacen(FOLDER, "", 1);
        !arg.is_empty()
            && arg.len() <= LONGEST_ARGUMENT
            && !rest.contains("${")
            && !arg.contains(char::is_control)
    };
    if all.is_empty() || all.len() > MOST {
        return Err(format!("{what} needs its arguments"));
    }
    match all.iter().all(is_plain) {
        true => Ok(()),
        false => Err(format!("meh fills in only {FOLDER} in {what}")),
    }
}

impl At {
    fn is_all_known(&self) -> Result<(), String> {
        if !is_words(&self.name) {
            return Err("name says where people sign in, such as Acme".to_owned());
        }
        if self.hosts.is_empty() || self.hosts.len() > MOST {
            return Err("hosts says where its page is".to_owned());
        }
        for host in &self.hosts {
            if !is_public_host(host) {
                return Err(format!("{host} isn't a host, such as acme.dev"));
            }
            if is_one_of_ours(host) {
                return Err(format!("{host} belongs to an agent that's in meh"));
            }
        }
        let asked = match &self.code {
            Code::PasteWhenAsked(asked) => Some(asked),
            Code::ShownThere => None,
        };
        let mut said = self.refuses_with.iter().chain(asked);
        let is_said = |text: &String| (4..=LONGEST_ARGUMENT).contains(&text.trim().len());
        match self.refuses_with.len() <= MOST && said.all(is_said) {
            true => Ok(()),
            false => Err("what its program says needs at least 4 letters".to_owned()),
        }
    }

    fn site(&self) -> Site {
        Site {
            name: self.name.clone(),
            hosts: self.hosts.clone(),
            ends: match self.code.clone() {
                Code::PasteWhenAsked(asked_for_with) => Ends::WithACodeToPaste { asked_for_with },
                Code::ShownThere => Ends::WithACodeToEnterThere,
            },
            refuses_with: self.refuses_with.clone(),
        }
    }
}

impl SignsIn {
    pub fn with(&self, folder: &str) -> Vec<String> {
        filled_in(&self.with, folder)
    }

    pub fn out(&self, folder: &str) -> Vec<String> {
        filled_in(&self.out, folder)
    }

    fn has_a_folder(&self) -> bool {
        let is_told = |args: &[String]| args.iter().any(|arg| arg.contains(FOLDER));
        self.folder_in.is_some() || is_told(&self.with) && is_told(&self.out)
    }

    fn is_all_known(&self) -> Result<(), String> {
        let at = self.at.is_all_known();
        at.map_err(|why| format!("at: {why}"))?;
        are_arguments(&self.with, "with")?;
        are_arguments(&self.out, "out")?;
        if let Some(name) = &self.folder_in
            && !is_free_for_a_folder(name)
        {
            return Err(format!(
                "folder_in can't be {name}, only a variable of its own, such as ACME_HOME"
            ));
        }
        if !self.has_a_folder() && !self.one_a_device {
            return Err(format!(
                "it needs a folder for each account: folder_in, or {FOLDER} in with and out. \
                 If its program has only one account on a device, say one_a_device"
            ));
        }
        if !self.leaves.iter().all(|path| is_a_path(path)) || self.leaves.len() > MOST {
            return Err("leaves has files in its folder, such as auth.json".to_owned());
        }
        if !self.leaves.is_empty() && !self.has_a_folder() {
            return Err("leaves is only for a folder that meh gives it".to_owned());
        }
        let Some(file) = &self.for_sandboxes else {
            return Ok(());
        };
        if !is_a_path(file) || file.contains('/') {
            return Err("for_sandboxes is one file in its folder, such as auth.json".to_owned());
        }
        match self.has_a_folder() && !self.one_a_device {
            true => Ok(()),
            false => Err("for_sandboxes needs a folder for each account".to_owned()),
        }
    }
}

fn filled_in(args: &[String], folder: &str) -> Vec<String> {
    let all = args.iter().map(|arg| arg.replacen(FOLDER, folder, 1));
    all.collect()
}

impl Keeps {
    fn is_all_known(&self) -> Result<(), String> {
        let name = self.usual.strip_prefix('.').unwrap_or_default();
        let is_one = is_a_path(name) && !name.contains('/') && !name.starts_with('.');
        let mut taken = Harness::IN_MEH.iter().map(|ours| ours.slug());
        let mut taken = taken.by_ref().chain(KEPT_BY_OTHERS);
        match is_one && !taken.any(|taken| taken.eq_ignore_ascii_case(name)) {
            true => Ok(()),
            false => Err("usual is its own folder in the home folder, such as .acme".into()),
        }
    }
}

impl Agent {
    pub(super) fn has_accounts(&self) -> bool {
        self.signs_in.is_some() || self.keeps.is_some() || self.as_it_is.is_some()
    }

    pub fn file_for_sandboxes(&self) -> Option<&str> {
        self.signs_in.as_ref()?.for_sandboxes.as_deref()
    }

    pub fn signs_in_for_sandboxes(&self) -> bool {
        self.file_for_sandboxes().is_some()
    }

    pub(super) fn are_accounts_known(&self) -> Result<(), String> {
        if let Some(its) = &self.signs_in {
            its.is_all_known()
                .map_err(|why| format!("signs_in: {why}"))?;
        }
        if let Some(its) = &self.keeps {
            its.is_all_known().map_err(|why| format!("keeps: {why}"))?;
        }
        if self.as_it_is.is_some() != self.keeps.is_some() {
            return Err("as_it_is and keeps need each other".to_owned());
        }
        if self.signs_in.is_none() && self.as_it_is.is_some() {
            return Err("as_it_is needs signs_in, which is how people add a profile".to_owned());
        }
        let is_named = |(way, its): (&String, &Way)| is_words(way) && is_words(&its.name);
        let is_known = |all: &BTreeMap<String, Way>| {
            (1..=MOST).contains(&all.len()) && all.iter().all(is_named)
        };
        match self.as_it_is.as_ref().is_none_or(is_known) {
            true => Ok(()),
            false => Err("as_it_is: each way needs a name, such as Acme Cloud".to_owned()),
        }
    }

    pub(super) fn ways_it_says(&self) -> Ways {
        let there = self.as_it_is.iter().flatten();
        let there = there.map(|(way, its)| (way.clone(), its.name.clone(), its.on_a_plan));
        let site = self.signs_in.as_ref().map(|its| its.at.site());
        Ways::said(site, self.signs_in_for_sandboxes(), there)
    }
}

#[cfg(test)]
mod tests;
