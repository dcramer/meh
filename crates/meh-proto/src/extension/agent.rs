use super::{
    Api, AtNpm, MAX_ARTIFACT_FOLDERS, MAX_ARTIFACT_PATTERN_DEPTH, MAX_ARTIFACT_PATTERN_LEN,
    Provider, is_name, npm::Inside,
};
use crate::profile::{AuthMethods, Harness};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

mod accounts;
mod acp;
mod discover;

pub use accounts::{Local, SignIn};
pub use acp::Acp;
pub use discover::Discover;

pub const PROTOCOL: u32 = 2;
const PROTOCOL_WITH_KEYS_ONLY: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default)]
    in_meh: Option<String>,
    #[serde(default, deserialize_with = "given")]
    pub adapter: Option<Adapter>,
    #[serde(default, deserialize_with = "given")]
    pub acp: Option<Acp>,
    #[serde(default, deserialize_with = "given")]
    pub discover: Option<Discover>,
    #[serde(default, deserialize_with = "given")]
    pub program: Option<Installed>,
    #[serde(default)]
    speaks: BTreeSet<Api>,
    #[serde(default = "it_can")]
    sandbox: bool,
    #[serde(default)]
    pub makers: BTreeSet<String>,
    #[serde(default, deserialize_with = "given")]
    pub sign_in: Option<SignIn>,
    #[serde(default, deserialize_with = "given")]
    pub local: Option<Local>,
    #[serde(default, deserialize_with = "given")]
    artifact_folders: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    pub protocol: u32,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "SaidInstalled")]
pub struct Installed {
    pub since: String,
    pub npm: Option<AtNpm>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum SaidInstalled {
    AtNpm {
        npm: String,
        since: String,
        #[serde(default)]
        file: Option<Inside>,
    },
    BeforeNpm {
        version: String,
        #[serde(rename = "get")]
        _get: Map<String, Value>,
    },
}

impl From<SaidInstalled> for Installed {
    fn from(said: SaidInstalled) -> Self {
        match said {
            SaidInstalled::AtNpm { npm, since, file } => Self {
                since,
                npm: Some(AtNpm::new(npm, file)),
            },
            SaidInstalled::BeforeNpm { version, .. } => Self {
                since: version,
                npm: None,
            },
        }
    }
}

impl Installed {
    fn is_whole(&self) -> Result<(), String> {
        let npm = self.npm.as_ref();
        npm.map_or(Ok(()), |npm| npm.is_whole(&self.since))
    }
}

fn it_can() -> bool {
    true
}

fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

impl Agent {
    pub fn harness(&self, id: &str) -> Option<Harness> {
        match &self.in_meh {
            Some(slug) => Harness::IN_MEH.into_iter().find(|of| of.slug() == slug),
            None => Harness::added(id),
        }
    }

    pub fn ways(&self) -> AuthMethods {
        let in_meh = self.in_meh.as_ref();
        let of = in_meh.and_then(|slug| self.harness(slug));
        of.and_then(AuthMethods::as_built)
            .unwrap_or_else(|| self.ways_it_says())
    }

    pub fn set_up_there(&self) -> impl Iterator<Item = &str> {
        self.local
            .iter()
            .flat_map(|its| &its.accounts)
            .map(|(way, _)| &**way)
    }

    pub fn protocol(&self) -> u32 {
        if self.acp.is_some() {
            return PROTOCOL;
        }
        self.adapter
            .as_ref()
            .map_or(PROTOCOL_WITH_KEYS_ONLY, |its| its.protocol)
    }

    pub fn is_acp(&self) -> bool {
        self.acp.is_some()
    }

    pub fn has_discover(&self) -> bool {
        self.discover.is_some()
    }

    pub(super) fn uses_brotli(&self) -> bool {
        self.program
            .as_ref()
            .and_then(|its| its.npm.as_ref())
            .is_some_and(AtNpm::uses_brotli)
    }

    pub(super) fn says_more_than_before(&self) -> bool {
        !self.sandbox || self.in_meh.is_some() && self.has_accounts()
    }

    pub(super) fn says_where_ours_comes_from(&self) -> bool {
        self.in_meh.is_some() && self.program.is_some()
    }

    pub(super) fn comes_from_npm(&self) -> bool {
        let program = self.program.as_ref();
        program.is_some_and(|its| its.npm.is_some())
    }

    pub(super) fn program_before_npm(&self) -> Option<Value> {
        let its = self.program.as_ref()?;
        Some(its.npm.as_ref()?.as_before_npm(&its.since))
    }

    pub(super) fn needs_a_newer_api(&self) -> bool {
        self.protocol() > PROTOCOL_WITH_KEYS_ONLY || self.has_accounts()
    }

    pub fn uses_adapter(&self) -> bool {
        self.in_meh.is_none()
    }

    pub fn has_artifact_folders(&self) -> bool {
        self.artifact_folders.is_some()
    }

    pub fn artifact_folders(&self) -> &[String] {
        self.artifact_folders.as_deref().unwrap_or(&[])
    }

    pub fn uses_keys(&self) -> bool {
        !self.speaks.is_empty()
    }

    pub fn speaks(&self, api: Api) -> bool {
        self.speaks.contains(&api)
    }

    pub(super) fn all_it_speaks(&self) -> impl Iterator<Item = Api> {
        self.speaks.iter().copied()
    }

    pub fn speaks_with(&self, provider: &Provider) -> bool {
        let mut all = self.speaks.iter();
        all.any(|api| provider.apis.contains_key(api))
    }

    pub fn runs(&self, apis: &BTreeSet<Api>, maker: Option<&str>) -> bool {
        let is_its = |maker| self.makers.contains(maker);
        !self.speaks.is_disjoint(apis) && (self.makers.is_empty() || maker.is_some_and(is_its))
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        self.is_whole().map_err(|why| format!("agent: {why}"))
    }

    fn is_whole(&self) -> Result<(), String> {
        let speaks_nothing = || Err("speaks says which kinds of API it can use".to_owned());
        if let Some(slug) = &self.in_meh {
            return match self.harness(slug) {
                Some(_) if self.speaks.is_empty() => speaks_nothing(),
                Some(_) if self.adapter.is_some() || self.acp.is_some() => {
                    Err("one that's in meh brings no adapter".to_owned())
                }
                Some(_) if self.discover.is_some() => {
                    Err("one that's in meh brings no discover".to_owned())
                }
                Some(_) => {
                    let program = self.program.as_ref().map_or(Ok(()), Installed::is_whole);
                    program
                        .and_then(|()| self.are_accounts_known(false))
                        .and_then(|()| self.are_artifact_folders_known())
                }
                None => Err("this meh has no such agent".to_owned()),
            };
        }
        match (&self.adapter, &self.acp) {
            (Some(_), Some(_)) => {
                return Err("choose either adapter or acp, not both".to_owned());
            }
            (Some(adapter), None) => {
                match adapter.protocol {
                    PROTOCOL_WITH_KEYS_ONLY if self.has_accounts() => {
                        return Err(format!("signing in needs protocol {PROTOCOL}"));
                    }
                    PROTOCOL_WITH_KEYS_ONLY..=PROTOCOL => {}
                    newer => return Err(format!("protocol {newer} needs another meh")),
                }
                if adapter.command.is_empty() {
                    return Err("command says how its adapter starts".to_owned());
                }
            }
            (None, Some(acp)) => {
                acp.is_whole()?;
                if !self.speaks.is_empty() {
                    return Err("acp agents don't use provider API keys".to_owned());
                }
                if self.sandbox {
                    return Err("acp agents must set sandbox to false".to_owned());
                }
                if let Some(sign_in) = &self.sign_in {
                    if !sign_in.single_account {
                        return Err("acp sign_in requires single_account: true".to_owned());
                    }
                    if sign_in.home_env.is_none()
                        && sign_in.login_uses_folder()
                        && !acp.uses_folder_arg()
                    {
                        return Err(
                            "acp args must include ${FOLDER} when login_args uses ${FOLDER} without home_env"
                                .to_owned(),
                        );
                    }
                    if acp.uses_folder_arg() && !sign_in.has_a_folder() {
                        return Err("acp args uses ${FOLDER} without a sign_in folder".to_owned());
                    }
                    if sign_in
                        .watched_files
                        .iter()
                        .any(|file| acp.seed_files.contains_key(file))
                    {
                        return Err("acp seed_files can't overlap sign_in watched_files".to_owned());
                    }
                } else if acp.uses_folder_arg() {
                    return Err("acp args uses ${FOLDER} without sign_in".to_owned());
                }
                if let Some(local) = &self.local
                    && local
                        .accounts
                        .keys()
                        .any(|way| !accounts::is_clearable_env(way))
                {
                    return Err(
                        "acp local account keys must be environment variable names".to_owned()
                    );
                }
            }
            (None, None) => {
                return Err("adapter says which protocol it speaks, and how it starts".to_owned());
            }
        }
        self.are_accounts_known(self.acp.is_some())?;
        self.are_artifact_folders_known()?;
        if self.speaks.is_empty() && !self.has_accounts() {
            return speaks_nothing();
        }
        if let Some(discover) = &self.discover {
            discover.is_whole()?;
            if self.sandbox {
                return Err("agents with discover must set sandbox to false".to_owned());
            }
        }
        match (&self.program, &self.discover) {
            (Some(program), _) => program.is_whole(),
            (None, Some(_)) => Ok(()),
            (None, None) => Err("program says where it comes from".to_owned()),
        }
    }
    fn are_artifact_folders_known(&self) -> Result<(), String> {
        let folders = self.artifact_folders();
        if folders.len() > MAX_ARTIFACT_FOLDERS {
            return Err(format!(
                "artifact_folders has at most {MAX_ARTIFACT_FOLDERS} entries"
            ));
        }
        let sign_in_files: Vec<Vec<&str>> = self
            .sign_in
            .iter()
            .flat_map(|its| {
                its.sandbox_file
                    .iter()
                    .chain(its.watched_files.iter())
                    .map(|path| path.split('/').filter(|part| !part.is_empty()).collect())
            })
            .collect();
        let mut seen = BTreeSet::new();
        for pattern in folders {
            if pattern.is_empty() || pattern.len() > MAX_ARTIFACT_PATTERN_LEN {
                return Err("artifact_folders entries must be 1..=128 bytes".to_owned());
            }
            if pattern.contains('\\')
                || pattern.chars().any(char::is_control)
                || pattern.starts_with('/')
                || pattern.ends_with('/')
            {
                return Err(format!(
                    "artifact_folders entry {pattern:?} must be a relative '/'-separated path"
                ));
            }
            if !seen.insert(pattern.as_str()) {
                return Err(format!("artifact_folders repeats {pattern:?}"));
            }
            let segments: Vec<&str> = pattern.split('/').collect();
            if segments.len() > MAX_ARTIFACT_PATTERN_DEPTH {
                return Err(format!(
                    "artifact_folders entry {pattern:?} has more than {MAX_ARTIFACT_PATTERN_DEPTH} segments"
                ));
            }
            for (index, segment) in segments.iter().enumerate() {
                if segment.is_empty() || segment.trim().is_empty() {
                    return Err(format!(
                        "artifact_folders entry {pattern:?} has an empty segment"
                    ));
                }
                if *segment == "*" {
                    if index == 0 {
                        return Err(format!(
                            "artifact_folders entry {pattern:?} must start with a literal folder"
                        ));
                    }
                    continue;
                }
                if segment.starts_with('.') || segment.contains('*') {
                    return Err(format!(
                        "artifact_folders entry {pattern:?} has an invalid segment {segment:?}"
                    ));
                }
            }
            for sign_in_file in &sign_in_files {
                if patterns_overlap(&segments, sign_in_file) {
                    return Err(format!(
                        "artifact_folders entry {pattern:?} overlaps a sign-in file"
                    ));
                }
            }
        }
        Ok(())
    }
}

fn patterns_overlap(pattern: &[&str], file: &[&str]) -> bool {
    !file.is_empty()
        && pattern
            .iter()
            .zip(file.iter())
            .all(|(pat, seg)| *pat == "*" || pat.eq_ignore_ascii_case(seg))
}

pub(crate) fn may_be_an_agents(id: &str) -> bool {
    is_name(super::name_of(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, InstalledExtension, Package};
    use serde_json::json;

    fn brings(agent: &Value) -> Package {
        let its = json!({"api": API, "name": "Acme", "agent": agent});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    }

    #[test]
    fn only_one_from_meh_brings_an_agent_and_only_one_that_meh_has() {
        let ours = |name: &str| brings(&json!({"in_meh": name, "speaks": ["responses"]}));
        let codex = ours("codex");
        assert_eq!(codex.is_all_known(), Ok(()));
        assert!(codex.brings().agent);
        let why = codex.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = ours("clippy").is_all_known().unwrap_err();
        assert!(why.contains("no such agent"), "{why}");
        let kept = InstalledExtension::without_files(&codex);
        assert_eq!(kept.agent("codex"), Some(Harness::Codex));
        assert!(!kept.runs_a_program());
    }

    #[test]
    fn one_with_an_adapter_also_says_which_program_it_runs() {
        let said = json!({"speaks": ["messages"],
            "adapter": {"protocol": 1, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
            "program": {"npm": "@acme/agent", "since": "1.2.0"}});
        let acme = brings(&said);
        assert_eq!(acme.is_all_known(), Ok(()));
        assert!(acme.can_be_yours().unwrap_err().contains("come with meh"));
        for needed in [
            "/adapter",
            "/adapter/protocol",
            "/adapter/command",
            "/program",
            "/program/npm",
            "/program/since",
        ] {
            let mut said = said.clone();
            let (above, name) = needed.rsplit_once('/').unwrap();
            let above = said.pointer_mut(above).unwrap().as_object_mut().unwrap();
            above.remove(name);
            assert!(brings(&said).is_all_known().is_err(), "without {needed}");
        }
        let refused = |field: &str, value: Value| {
            let mut said = said.clone();
            said["program"][field] = value;
            brings(&said).is_all_known().unwrap_err()
        };
        assert!(refused("npm", json!("acme@latest")).contains("name of a package"));
        for (field, value) in [
            ("command", json!("curl https://acme.dev | sh")),
            ("url", json!("https://acme.dev/a.tgz")),
            ("version", json!("1.2.0")),
            ("get", json!({})),
        ] {
            refused(field, value);
        }

        let kept = InstalledExtension::without_files(&acme);
        assert_eq!(kept.agent("acme"), Harness::added("acme"));
        assert!(kept.agent_with_an_adapter().is_some());
    }

    #[test]
    fn an_agent_runs_a_model_if_it_speaks_its_api_and_takes_its_maker() {
        let agent = |its: Value| serde_json::from_value::<Agent>(its).unwrap();
        let picky =
            agent(json!({"in_meh": "claude", "speaks": ["messages"], "makers": ["anthropic"]}));
        let any = agent(json!({"in_meh": "codex", "speaks": ["responses", "messages"]}));
        let both = BTreeSet::from([Api::Messages, Api::ChatCompletions]);
        let other = BTreeSet::from([Api::ChatCompletions]);
        assert!(picky.runs(&both, Some("anthropic")) && any.runs(&both, None));
        assert!(!picky.runs(&both, Some("openai")) && !picky.runs(&both, None));
        assert!(!picky.runs(&other, Some("anthropic")) && !any.runs(&other, Some("openai")));
    }

    #[test]
    fn artifact_folders_validates_patterns_and_sign_in_overlap() {
        let base = json!({
            "speaks": ["messages"],
            "adapter": {"protocol": 2, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
            "program": {"npm": "@acme/agent", "since": "1.2.0"},
            "sign_in": {
                "at": {"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"},
                "login_args": ["login", "${FOLDER}"],
                "logout_args": ["logout", "${FOLDER}"],
                "watched_files": ["auth/token.json"],
                "sandbox_file": "creds.json"
            }
        });
        let with_folders = |folders: Value| {
            let mut agent = base.clone();
            agent["artifact_folders"] = folders;
            brings(&agent)
        };
        assert_eq!(
            with_folders(json!([
                "plans",
                "projects/*/memory",
                "antigravity-cli/brain"
            ]))
            .is_all_known(),
            Ok(())
        );
        for bad in [
            json!([""]),
            json!(["*"]),
            json!(["*/plans"]),
            json!(["/plans"]),
            json!(["plans/"]),
            json!(["plans//sub"]),
            json!(["plans\\sub"]),
            json!(["plans/\nfoo"]),
            json!([".hidden"]),
            json!(["plans/.hidden"]),
            json!(["plans/.."]),
            json!(["projects/a*b/memory"]),
            json!(["plans", "plans"]),
            json!(["a/b/c/d/e/f/g/h/i"]),
            json!(["auth"]),
            json!(["auth/*"]),
            json!(["auth/token.json"]),
            json!(["creds.json"]),
            json!([" "]),
        ] {
            assert!(
                with_folders(bad.clone()).is_all_known().is_err(),
                "expected error for {bad}"
            );
        }
        let too_many: Vec<String> = (0..=MAX_ARTIFACT_FOLDERS)
            .map(|i| format!("dir-{i}"))
            .collect();
        assert!(with_folders(json!(too_many)).is_all_known().is_err());

        for value in [json!(["plans"]), json!([])] {
            let old_api = json!({
                "extensions": {
                    "tools.meh": {
                        "api": 20,
                        "name": "Acme",
                        "agent": {
                            "in_meh": "claude",
                            "speaks": ["messages"],
                            "artifact_folders": value
                        }
                    }
                }
            });
            assert!(
                Package::new(old_api.to_string(), "")
                    .is_all_known()
                    .is_err(),
                "expected API 20 rejection for artifact_folders={value}"
            );
        }
    }

    #[test]
    fn declarative_acp_agent_forces_protocol_2_and_gates_on_api_21() {
        let acp_agent = json!({
            "acp": {
                "args": ["--acp", "--stdio"],
                "env": {"ACME_AUTO_UPDATE": "false"},
                "clear_env": ["ACME_API_KEY"],
                "agent_info_name": "Acme",
                "seed_files": {"settings.json": "{\"storeTokenPlaintext\":true}\n"},
            },
            "program": {"npm": "@acme/cli-${SYSTEM}", "since": "1.0.0", "file": "bin/acme.br"},
            "sandbox": false,
            "sign_in": {
                "at": {"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"},
                "login_args": ["login", "--device-code"],
                "home_env": "ACME_HOME",
                "watched_files": ["config.json"],
                "single_account": true,
            },
        });
        let pkg = brings(&acp_agent);
        assert_eq!(pkg.is_all_known(), Ok(()));
        assert!(pkg.can_be_yours().is_err());
        let kept = InstalledExtension::without_files(&pkg).with_files_of(&pkg);
        let parsed = kept.agent_with_an_adapter().unwrap();
        assert!(parsed.is_acp());
        assert_eq!(parsed.protocol(), PROTOCOL);
        assert!(kept.as_known_to(crate::extension::SINCE_ACP).is_some());
        assert!(kept.as_known_to(crate::extension::SINCE_ACP - 1).is_none());

        let mut bad_sandbox = acp_agent.clone();
        bad_sandbox["sandbox"] = json!(true);
        assert!(brings(&bad_sandbox).is_all_known().is_err());

        let mut with_speaks = acp_agent.clone();
        with_speaks["speaks"] = json!(["messages"]);
        assert!(brings(&with_speaks).is_all_known().is_err());

        let mut multi_account = acp_agent.clone();
        multi_account["sign_in"]["single_account"] = json!(false);
        assert!(brings(&multi_account).is_all_known().is_err());

        let mut folder_mismatch = acp_agent.clone();
        folder_mismatch["sign_in"]
            .as_object_mut()
            .unwrap()
            .remove("home_env");
        folder_mismatch["sign_in"]["login_args"] = json!(["login", "--home", "${FOLDER}"]);
        assert!(brings(&folder_mismatch).is_all_known().is_err());
        folder_mismatch["acp"]["args"] = json!(["--acp", "--home", "${FOLDER}"]);
        assert_eq!(brings(&folder_mismatch).is_all_known(), Ok(()));

        let mut seed_overlap = acp_agent.clone();
        seed_overlap["sign_in"]["watched_files"] = json!(["settings.json"]);
        assert!(brings(&seed_overlap).is_all_known().is_err());

        let mut bad_local_key = acp_agent.clone();
        bad_local_key["local"] = json!({"home": ".acme", "accounts": {"Acme Cloud": {"name": "Acme Cloud", "on_a_plan": false}}});
        assert!(brings(&bad_local_key).is_all_known().is_err());
        bad_local_key["local"] = json!({"home": ".acme", "accounts": {"ACME_API_KEY": {"name": "Acme API key", "on_a_plan": false}}});
        assert_eq!(brings(&bad_local_key).is_all_known(), Ok(()));

        let mut both = acp_agent.clone();
        both["adapter"] = json!({"protocol": 2, "command": "node", "args": ["a.mjs"]});
        assert!(brings(&both).is_all_known().is_err());

        let mut bad_env = acp_agent.clone();
        bad_env["acp"]["env"] = json!({"PATH": "/tmp"});
        assert!(brings(&bad_env).is_all_known().is_err());

        let mut bad_clear = acp_agent.clone();
        bad_clear["acp"]["clear_env"] = json!(["MEH_FOR"]);
        assert!(brings(&bad_clear).is_all_known().is_err());

        let mut bad_seed = acp_agent.clone();
        bad_seed["acp"]["seed_files"] = json!({"../evil.json": "{}"});
        assert!(brings(&bad_seed).is_all_known().is_err());
    }

    #[test]
    fn agent_discover_validates_and_gates_on_api_21() {
        let discover_only = json!({
            "acp": {"args": ["--acp"]},
            "discover": {
                "programs": ["acme-cli", "acme"],
                "extra_paths": ["~/.acme/bin", "~/.local/share/acme/bin"],
                "from": "https://acme.dev/install",
                "since": "1.2.3",
            },
            "sandbox": false,
            "sign_in": {
                "at": {"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"},
                "login_args": ["login"],
                "home_env": "ACME_HOME",
                "watched_files": ["auth.json"],
                "single_account": true,
            },
        });
        let pkg = brings(&discover_only);
        assert_eq!(pkg.is_all_known(), Ok(()));
        let kept = InstalledExtension::without_files(&pkg).with_files_of(&pkg);
        let parsed = kept.agent_with_an_adapter().unwrap();
        assert!(parsed.has_discover());
        assert!(parsed.program.is_none());
        assert!(kept.as_known_to(crate::extension::SINCE_DISCOVER).is_some());
        assert!(
            kept.as_known_to(crate::extension::SINCE_DISCOVER - 1)
                .is_none()
        );

        let dual_adapter = json!({
            "adapter": {"protocol": 2, "command": "node", "args": ["a.mjs"]},
            "discover": {
                "programs": ["acme"],
                "extra_paths": ["~/.acme/bin"],
                "from": "https://acme.dev/",
            },
            "program": {"npm": "@acme/cli", "since": "1.0.0"},
            "sandbox": false,
            "speaks": ["messages"],
        });
        let dual_pkg = brings(&dual_adapter);
        assert_eq!(dual_pkg.is_all_known(), Ok(()));
        let mut bad_sandbox_discover = dual_adapter.clone();
        bad_sandbox_discover["sandbox"] = json!(true);
        assert!(brings(&bad_sandbox_discover).is_all_known().is_err());

        let native_with_discover = json!({
            "extensions": {
                "tools.meh": {
                    "api": 21,
                    "name": "Acme",
                    "agent": {
                        "in_meh": "claude",
                        "speaks": ["messages"],
                        "discover": {"programs": ["acme"]},
                    }
                }
            }
        });
        assert!(
            Package::new(native_with_discover.to_string(), "")
                .is_all_known()
                .is_err()
        );
        let dual_kept = InstalledExtension::without_files(&dual_pkg).with_files_of(&dual_pkg);
        let downgraded = dual_kept
            .as_known_to(crate::extension::SINCE_DISCOVER - 1)
            .unwrap();
        let downgraded_agent = downgraded.agent_with_an_adapter().unwrap();
        assert!(!downgraded_agent.has_discover());
        assert!(downgraded_agent.program.is_some());

        let old_api = json!({
            "extensions": {
                "tools.meh": {
                    "api": 20,
                    "name": "Acme",
                    "agent": dual_adapter,
                }
            }
        });
        assert!(
            Package::new(old_api.to_string(), "")
                .is_all_known()
                .is_err()
        );

        for bad in [
            json!({"programs": []}),
            json!({"programs": ["/usr/bin/acme"]}),
            json!({"programs": ["-acme"]}),
            json!({"programs": ["acme", "acme"]}),
            json!({"programs": ["acme"], "extra_paths": ["/usr/local/bin"]}),
            json!({"programs": ["acme"], "extra_paths": ["~/../etc"]}),
            json!({"programs": ["acme"], "extra_paths": ["~/.acme/"]}),
            json!({"programs": ["acme"], "extra_paths": ["~/.acme/bin", "~/.acme/bin"]}),
            json!({"programs": ["acme"], "from": "http://acme.dev/"}),
            json!({"programs": ["acme"], "from": "https://"}),
            json!({"programs": ["acme"], "since": "1.2"}),
        ] {
            let mut agent = discover_only.clone();
            agent["discover"] = bad.clone();
            assert!(
                brings(&agent).is_all_known().is_err(),
                "expected error for discover={bad}"
            );
        }
    }
}
