use super::{
    Kept, MANIFEST, Ours, Program, SERVERS, SINCE_ACCOUNTS, Server, Service, VIEW, VIEW_CODE,
    is_name, needs_api, ours_in, program::is_file,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub manifest: Arc<str>,
    pub code: Arc<str>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Arc<str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<PageSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSource {
    pub html: Arc<str>,
    pub code: Arc<str>,
}

impl PageSource {
    pub fn of(html: Option<Arc<str>>, code: Option<Arc<str>>) -> Result<Option<Self>, String> {
        let lacks = |file: &str, other: &str| Err(format!("{other} needs {file} beside it"));
        match (html, code) {
            (Some(html), Some(code)) => Ok(Some(Self { html, code })),
            (None, None) => Ok(None),
            (Some(_), None) => lacks(VIEW_CODE, VIEW),
            (None, Some(_)) => lacks(VIEW, VIEW_CODE),
        }
    }

    pub fn files(&self) -> [(&'static str, &Arc<str>); 2] {
        [(VIEW, &self.html), (VIEW_CODE, &self.code)]
    }
}

fn is_in(path: &str, file_or_folder: &str) -> bool {
    let rest = path.strip_prefix(file_or_folder);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Package {
    pub const LARGEST: usize = 64 * 1024;

    pub fn new(manifest: impl Into<Arc<str>>, code: impl Into<Arc<str>>) -> Self {
        Self {
            manifest: manifest.into(),
            code: code.into(),
            files: BTreeMap::new(),
            view: None,
            release: None,
        }
    }

    pub fn name(&self) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Manifest {
            name: String,
        }
        let it: Manifest = serde_json::from_str(&self.manifest)
            .map_err(|error| format!("{MANIFEST} can't be read: {error}"))?;
        if !is_name(&it.name) {
            let why = "name can only have lowercase letters, digits and hyphens";
            return Err(format!("{MANIFEST}: {why}"));
        }
        Ok(it.name)
    }

    pub fn is_all_known(&self) -> Result<(), String> {
        let ours = self.fits_its_api()?;
        self.unpacked()?;
        match ours.account {
            Some(account) if !account.can_sign_in() => {
                Err(format!("{MANIFEST}: account: client is empty"))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn fits_its_api(&self) -> Result<Ours, String> {
        let ours = ours_in(&self.manifest)?;
        ours.is_all_known()?;
        if let Some(file) = [VIEW, VIEW_CODE]
            .into_iter()
            .find(|its| self.files.contains_key(*its))
        {
            return Err(format!("{SERVERS} can't have {file}: it's for the page"));
        }
        let has_service = self.service()?.is_some();
        if has_service && ours.api < SINCE_ACCOUNTS {
            return Err(needs_api("servers at an address", SINCE_ACCOUNTS));
        }
        if self.view.is_some() {
            ours.check_html_scope(VIEW)?;
        }
        Ok(ours)
    }

    pub(super) fn uses_its_account(&self) -> Result<bool, String> {
        let ours = ours_in(&self.manifest)?;
        let has_a_use = ours.reads_its_account() || !ours.commands.is_empty();
        Ok(ours.account.is_none() || has_a_use || self.service()?.is_some())
    }

    pub fn can_be_yours(&self) -> Result<(), String> {
        self.is_all_known()?;
        let ours = ours_in(&self.manifest)?;
        let runs_on = match ours.is_in_the_old_shape() {
            true => "on_device",
            false => "server.runs_on",
        };
        let only_mehs = [
            (ours.server.runs_on.is_some(), runs_on),
            (ours.agent.is_some(), "agent"),
            (ours.provider.is_some(), "provider"),
        ];
        if let Some((_, field)) = only_mehs.into_iter().find(|(has_it, _)| *has_it) {
            return Err(format!(
                "{MANIFEST}: {field} is only for extensions that come with meh"
            ));
        }
        if !self.uses_its_account()? {
            let why =
                "nothing uses it, neither settings, a page, a command nor a server at an address";
            return Err(format!("{MANIFEST}: account: {why}"));
        }
        Ok(())
    }

    pub fn is_in_the_old_shape(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.is_in_the_old_shape())
    }

    pub fn runs_on_the_device(&self) -> bool {
        ours_in(&self.manifest).is_ok_and(|ours| ours.server.runs_on.is_some())
    }

    pub fn is_same(&self, other: &Self) -> bool {
        (&self.manifest, &self.code, &self.files, &self.view)
            == (&other.manifest, &other.code, &other.files, &other.view)
    }

    pub fn fits(&self) -> bool {
        let files = self.files.iter();
        let files: usize = files.map(|(path, text)| path.len() + text.len()).sum();
        let view = self.view.as_ref();
        let view = view.map_or(0, |its| its.html.len() + its.code.len());
        self.manifest.len() + self.code.len() + files + view <= Self::LARGEST
    }

    fn has(&self, file_or_folder: &str) -> bool {
        self.files.keys().any(|path| is_in(path, file_or_folder))
    }

    pub fn server(&self) -> Result<Option<Server>, String> {
        let Some(servers) = self.files.get(SERVERS) else {
            return Ok(None);
        };
        let it = Server::read(servers).map_err(|why| format!("{SERVERS}: {why}"))?;
        if let Server::Program(program) = &it
            && let Some(file) = program.files().find(|file| !self.has(file))
        {
            return Err(format!("{SERVERS}: there's no {file}"));
        }
        Ok(Some(it))
    }

    pub fn program(&self) -> Result<Option<Program>, String> {
        Ok(self.server()?.and_then(Server::program))
    }

    pub fn service(&self) -> Result<Option<Service>, String> {
        Ok(self.server()?.and_then(Server::service))
    }

    pub fn unpacked(&self) -> Result<Vec<&str>, String> {
        let program = self.program()?;
        let named = program.iter().flat_map(Program::files);
        let named: BTreeSet<_> = named.chain([SERVERS]).collect();
        let kept = Kept::without_files(self);
        let is_an_agents = kept.agent_with_an_adapter().is_some();
        let all = self.files.keys().map(String::as_str);
        let all = all.filter(|path| is_an_agents || named.iter().any(|its| is_in(path, its)));
        all.map(|path| match is_file(path) {
            true => Ok(path),
            false => Err(format!("{path} can't be a file of its own")),
        })
        .collect()
    }

    pub fn mark(&self) -> String {
        let mut all = Sha256::new();
        let mut part = |text: &str| {
            all.update((text.len() as u64).to_le_bytes());
            all.update(text);
        };
        if self.files.is_empty() && self.view.is_none() {
            part(&self.manifest);
            all.update(&*self.code);
        } else {
            let files = self.files.iter();
            part("");
            part(&self.manifest);
            part(&self.code);
            files.for_each(|(path, text)| {
                part(path);
                part(text);
            });
            if let Some(PageSource { html, code }) = &self.view {
                [VIEW, html, code].into_iter().for_each(part);
            }
        }
        all.finalize().iter().fold(String::new(), |mut mark, byte| {
            let _ = write!(mark, "{byte:02x}");
            mark
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_mark_tells_any_two_apart() {
        let mark = |manifest: &str, code: &str, files: &[(&str, &str)]| {
            let files = files.iter();
            let files = files.map(|(path, text)| ((*path).to_owned(), Arc::from(*text)));
            let it = Package {
                files: files.collect(),
                ..Package::new(manifest, code)
            };
            it.mark()
        };
        assert_eq!(mark("a", "b", &[]), mark("a", "b", &[]));
        assert_eq!(
            mark("a", "b", &[]),
            "daf8c173dba8deeb7e7971127b494fa3d83e2b356d1a6f0f72624d20b2bd4198"
        );
        let all = [
            mark("a", "bc", &[]),
            mark("ab", "c", &[]),
            mark("a", "b", &[]),
            mark("a", "b", &[("c", "d")]),
            mark("a", "b", &[("c", "e")]),
            mark("a", "b", &[("cd", "")]),
            mark("a", "bc", &[("d", "")]),
        ];
        let different: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(different.len(), all.len());
    }

    #[test]
    fn a_view_counts_like_any_other_file_and_isnt_one_that_a_program_has() {
        let view = |html: &str, code: &str| {
            let view = PageSource::of(Some(html.into()), Some(code.into())).unwrap();
            let manifest = json!({"extensions": {"tools.meh": {"api": 17, "name": "Toy", "scopes": {"html": true}}}});
            Package {
                view,
                ..Package::new(manifest.to_string(), "")
            }
        };
        let its = view("<p>", "1");
        assert_eq!((its.is_all_known(), its.unpacked()), (Ok(()), Ok(vec![])));
        let mut as_files = its.clone();
        let files = its.view.as_ref().unwrap().files();
        let files = files.map(|(path, text)| (path.to_owned(), text.clone()));
        (as_files.view, as_files.files) = (None, files.into());
        let without = view("", "");
        let all = [
            &its,
            &view("<p>", "2"),
            &view("<p", ">1"),
            &as_files,
            &without,
        ];
        let why = as_files.is_all_known().unwrap_err();
        assert!(why.contains(VIEW), "{why}");
        let marks: BTreeSet<_> = all.iter().map(|its| its.mark()).collect();
        assert_eq!(marks.len(), all.len());
        assert!(!its.is_same(&without));
        assert!(!view(&"x".repeat(Package::LARGEST), "").fits());

        let mut older = its;
        let ours = json!({"extensions": {"tools.meh": {"api": 17, "name": "Toy"}}});
        older.manifest = ours.to_string().into();
        let why = older.is_all_known().unwrap_err();
        assert!(why.contains("\"html\": true in scopes"), "{why}");
        let ours = json!({"extensions": {"tools.meh": {"api": 16, "name": "Toy"}}});
        older.manifest = ours.to_string().into();
        let why = older.is_all_known().unwrap_err();
        assert!(why.contains("\"api\": 17"), "{why}");
        for (html, code, lacks) in [
            (Some("".into()), None, VIEW_CODE),
            (None, Some("".into()), VIEW),
        ] {
            assert!(PageSource::of(html, code).unwrap_err().contains(lacks));
        }
    }

    #[test]
    fn a_program_comes_with_the_files_it_names() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {"browser": server}}).to_string();
        let mut it = Package::new("{}", "");
        assert_eq!(it.program(), Ok(None));
        it.files.insert(SERVERS.to_owned(), servers.into());
        assert_eq!(
            it.program(),
            Err("mcp.json: there's no server.mjs".to_owned())
        );
        it.files.insert("server.mjs".to_owned(), "1".into());
        assert_eq!(it.program().unwrap().unwrap().words(), "node server.mjs");
        assert!(it.fits());
        let within = json!({"command": "uv", "args": ["--in=${PLUGIN_ROOT}/lib", "${PLUGIN_ROOT}/lib/a.py"]});
        let servers = json!({"mcpServers": {"browser": within}}).to_string();
        let mut other = Package::new("{}", "");
        other.files.insert(SERVERS.to_owned(), servers.into());
        assert!(other.program().is_err());
        other.files.insert("lib/a.py".to_owned(), "1".into());
        assert_eq!(other.unpacked().unwrap(), ["lib/a.py", SERVERS]);
        let big = "x".repeat(Package::LARGEST);
        it.files.insert("server.mjs".to_owned(), big.into());
        assert!(!it.fits());
    }

    #[test]
    fn an_agents_files_stay_in_its_folder() {
        let with = |file: &str| {
            let adapter =
                json!({"protocol": 1, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]});
            let agent = json!({"speaks": ["messages"], "adapter": adapter,
                "program": {"npm": "@acme/agent", "since": "1.2.0"}});
            let ours = json!({"api": crate::extension::API, "name": "Acme", "agent": agent});
            let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
            let mut its = Package::new(manifest.to_string(), "");
            its.files.insert("adapter.mjs".to_owned(), "1".into());
            its.files.insert(file.to_owned(), "2".into());
            let unpacked = its.unpacked().map(|all| all.len());
            assert_eq!(its.is_all_known().is_ok(), unpacked.is_ok(), "{file}");
            unpacked
        };
        assert_eq!(with("lib/steps.mjs"), Ok(2));
        for odd in ["../../.bashrc", "/etc/passwd", "a//b", ".hidden", ""] {
            assert!(with(odd).is_err(), "{odd}");
        }
    }
}
