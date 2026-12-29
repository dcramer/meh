use super::{
    super::{
        account::{is_public_host, is_within},
        command::is_a_path,
    },
    Agent,
};
use crate::profile::{self, AuthMethods, BillingKind, Harness, OAuthFlow, OAuthSite};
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
pub struct SignIn {
    at: At,
    #[serde(default)]
    ways: Option<Vec<BillingKind>>,
    #[serde(default)]
    login_args: Vec<String>,
    #[serde(default)]
    logout_args: Vec<String>,
    #[serde(default)]
    pub home_env: Option<String>,
    #[serde(default)]
    pub watched_files: Vec<String>,
    #[serde(default)]
    pub single_account: bool,
    #[serde(default, deserialize_with = "super::given")]
    pub sandbox_file: Option<String>,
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
pub struct Local {
    #[serde(default)]
    pub home: String,
    pub accounts: BTreeMap<String, Way>,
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

pub(super) fn is_free_for_a_folder(name: &str) -> bool {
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

pub(super) fn is_clearable_env(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_';
    (1..=LONGEST_WORDS).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.bytes().all(is_fine)
        && !MEANS_MORE.contains(&name)
        && !name.starts_with("MEH_")
}

fn is_one_of_ours(host: &str) -> bool {
    let ours = Harness::IN_MEH.into_iter().filter_map(Agent::built_in);
    let mut ours = ours
        .flat_map(|its| &its.sign_in)
        .flat_map(|its| &its.at.hosts);
    ours.any(|ours| {
        let is_theirs = ours != ANYONE_SIGNS_IN_AT;
        is_theirs && (is_within(host, ours) || is_within(ours, host))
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
    fn is_all_known(&self, is_in_meh: bool) -> Result<(), String> {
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
            if !is_in_meh && is_one_of_ours(host) {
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

    fn site(&self) -> OAuthSite {
        OAuthSite {
            name: self.name.clone(),
            hosts: self.hosts.clone(),
            ends: match self.code.clone() {
                Code::PasteWhenAsked(asked_for_with) => {
                    OAuthFlow::WithACodeToPaste { asked_for_with }
                }
                Code::ShownThere => OAuthFlow::WithACodeToEnterThere,
            },
            refuses_with: self.refuses_with.clone(),
        }
    }
}

impl SignIn {
    pub fn login(&self, folder: &str) -> Vec<String> {
        filled_in(&self.login_args, folder)
    }

    pub fn logout(&self, folder: &str) -> Vec<String> {
        filled_in(&self.logout_args, folder)
    }

    pub(super) fn login_uses_folder(&self) -> bool {
        self.login_args.iter().any(|arg| arg.contains(FOLDER))
    }

    pub(super) fn has_a_folder(&self) -> bool {
        let is_told = |args: &[String]| args.iter().any(|arg| arg.contains(FOLDER));
        self.home_env.is_some()
            || is_told(&self.login_args)
                && (self.logout_args.is_empty() || is_told(&self.logout_args))
    }

    fn is_known_in_meh(&self) -> Result<(), String> {
        let at = self.at.is_all_known(true);
        at.map_err(|why| format!("at: {why}"))?;
        let has_its_own = [
            (!self.login_args.is_empty(), "login_args"),
            (!self.logout_args.is_empty(), "logout_args"),
            (self.home_env.is_some(), "home_env"),
            (!self.watched_files.is_empty(), "watched_files"),
            (self.single_account, "single_account"),
        ];
        if let Some((_, what)) = has_its_own.into_iter().find(|(is_said, _)| *is_said) {
            return Err(format!("{what} is only for one with an adapter"));
        }
        let mut ways = self.ways.iter().flatten();
        if ways.any(|its| *its == BillingKind::Key) {
            return Err("ways can't have key, which isn't a sign-in".to_owned());
        }
        self.is_a_file_for_sandboxes()
    }

    fn is_known_with_an_adapter(&self, allows_no_logout: bool) -> Result<(), String> {
        let at = self.at.is_all_known(false);
        at.map_err(|why| format!("at: {why}"))?;
        if self.ways.is_some() {
            return Err("ways is only for one that's in meh".to_owned());
        }
        are_arguments(&self.login_args, "login_args")?;
        if !allows_no_logout || !self.logout_args.is_empty() {
            are_arguments(&self.logout_args, "logout_args")?;
        }
        if let Some(name) = &self.home_env
            && !is_free_for_a_folder(name)
        {
            return Err(format!(
                "home_env can't be {name}, only a variable of its own, such as ACME_HOME"
            ));
        }
        if !self.has_a_folder() && !self.single_account {
            return Err(format!(
                "it needs a folder for each account: home_env, or {FOLDER} in login_args and logout_args. \
                 If its program has only one account on a device, say single_account"
            ));
        }
        if !self.watched_files.iter().all(|path| is_a_path(path)) || self.watched_files.len() > MOST
        {
            return Err("watched_files has files in its folder, such as auth.json".to_owned());
        }
        if !self.watched_files.is_empty() && !self.has_a_folder() {
            return Err("watched_files is only for a folder that meh gives it".to_owned());
        }
        self.is_a_file_for_sandboxes()?;
        let has_one_for_each = self.has_a_folder() && !self.single_account;
        match self.sandbox_file.is_none() || has_one_for_each {
            true => Ok(()),
            false => Err("sandbox_file needs a folder for each account".to_owned()),
        }
    }

    fn is_a_file_for_sandboxes(&self) -> Result<(), String> {
        let is_one = |file: &String| is_a_path(file) && !file.contains('/');
        match self.sandbox_file.as_ref().is_none_or(is_one) {
            true => Ok(()),
            false => Err("sandbox_file is one file in its folder, such as auth.json".to_owned()),
        }
    }
}

fn filled_in(args: &[String], folder: &str) -> Vec<String> {
    let all = args.iter().map(|arg| arg.replacen(FOLDER, folder, 1));
    all.collect()
}

impl Local {
    fn is_all_known(&self, is_in_meh: bool) -> Result<(), String> {
        match is_in_meh {
            true if !self.home.is_empty() => {
                return Err("home is only for one with an adapter".to_owned());
            }
            true => {}
            false => self.has_a_home_of_its_own()?,
        }
        let is_named = |(way, its): (&String, &Way)| is_words(way) && is_words(&its.name);
        match (1..=MOST).contains(&self.accounts.len()) && self.accounts.iter().all(is_named) {
            true => Ok(()),
            false => Err("accounts: each needs a name, such as Acme Cloud".to_owned()),
        }
    }

    fn has_a_home_of_its_own(&self) -> Result<(), String> {
        let name = self.home.strip_prefix('.').unwrap_or_default();
        let is_one = is_a_path(name) && !name.contains('/') && !name.starts_with('.');
        let mut taken = Harness::IN_MEH.iter().map(|ours| ours.slug());
        let mut taken = taken.by_ref().chain(KEPT_BY_OTHERS);
        match is_one && !taken.any(|taken| taken.eq_ignore_ascii_case(name)) {
            true => Ok(()),
            false => Err("home is its own folder in the home folder, such as .acme".to_owned()),
        }
    }
}

impl Agent {
    pub(super) fn has_accounts(&self) -> bool {
        self.sign_in.is_some() || self.local.is_some()
    }

    pub fn file_for_sandboxes(&self) -> Option<&str> {
        self.sign_in.as_ref()?.sandbox_file.as_deref()
    }

    pub fn runs_in_a_sandbox(&self) -> bool {
        self.sandbox
    }

    pub fn signs_in_for_sandboxes(&self) -> bool {
        self.file_for_sandboxes().is_some()
    }

    pub(super) fn are_accounts_known(&self, allows_no_logout: bool) -> Result<(), String> {
        let is_in_meh = self.in_meh.is_some();
        let sign_in = self.sign_in.as_ref().map_or(Ok(()), |its| match is_in_meh {
            true => its.is_known_in_meh(),
            false => its.is_known_with_an_adapter(allows_no_logout),
        });
        sign_in.map_err(|why| format!("sign_in: {why}"))?;
        if !self.sandbox && self.signs_in_for_sandboxes() {
            return Err("it has a sandbox_file, or it can't run in a sandbox".to_owned());
        }
        let local = self.local.as_ref();
        let local = local.map_or(Ok(()), |its| its.is_all_known(is_in_meh));
        local.map_err(|why| format!("local: {why}"))?;
        match self.local.is_some() && self.sign_in.is_none() {
            true => Err("local needs sign_in, which is how people add a profile".to_owned()),
            false => Ok(()),
        }
    }

    pub(crate) fn ways_it_says(&self) -> AuthMethods {
        let there = self.local.iter().flat_map(|its| &its.accounts);
        let there = there.map(|(way, its)| {
            let (name, is_on_a_plan) = (its.name.clone(), its.on_a_plan);
            (way.clone(), profile::Way { name, is_on_a_plan })
        });
        let ways = self.sign_in.as_ref().map(|its| {
            let one = || vec![BillingKind::Subscription];
            its.ways.clone().unwrap_or_else(one)
        });
        AuthMethods {
            site: self.sign_in.as_ref().map(|its| its.at.site()),
            signs_in_with: ways.unwrap_or_default(),
            takes_its_makers_key: self.in_meh.is_some(),
            gets_keys_through_meh: self.sandbox,
            signs_in_apart: self.signs_in_for_sandboxes(),
            set_up_there: there.collect(),
        }
    }
}

#[cfg(test)]
mod tests;
