use super::{
    Agent, MANIFEST, MIGRATIONS, Migration, Ours, Program, SERVERS, SINCE_ACCOUNTS, SINCE_DATABASE,
    SINCE_WHOLE_FOLDERS, Server, Service, VIEW, VIEW_CODE, command, is_migration_path, is_name,
    needs_api, ours_in, program::is_file, validate_migrations,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub migrations: Vec<Migration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_fetch: Option<ToFetch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToFetch {
    pub mark: String,
    pub named: BTreeSet<String>,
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
    pub const LARGEST: usize = 8 * 1024 * 1024;
    pub const LARGEST_FILE: usize = 256 * 1024;
    pub const LARGEST_SENT_WHOLE: usize = 64 * 1024;

    pub fn new(manifest: impl Into<Arc<str>>, code: impl Into<Arc<str>>) -> Self {
        Self {
            manifest: manifest.into(),
            code: code.into(),
            files: BTreeMap::new(),
            view: None,
            migrations: Vec::new(),
            release: None,
            to_fetch: None,
        }
    }

    #[must_use]
    pub fn to_be_fetched(self) -> Self {
        let mark = self.mark();
        let program = self.program().ok().flatten();
        let named = program.iter().flat_map(Program::files);
        let named = named.map(str::to_owned).collect();
        let mut files = self.files;
        files.retain(|path, _| path == SERVERS);
        Self {
            files,
            migrations: Vec::new(),
            to_fetch: Some(ToFetch { mark, named }),
            ..self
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
        if ours.api >= SINCE_DATABASE
            && let Some(file) = self.files.keys().find(|path| is_migration_path(path))
        {
            return Err(format!("{SERVERS} can't have {file}: it's a migration"));
        }
        let has_service = self.service()?.is_some();
        if has_service && ours.api < SINCE_ACCOUNTS {
            return Err(needs_api("servers at an address", SINCE_ACCOUNTS));
        }
        if !ours.widgets.is_empty() && self.server()?.is_none() {
            return Err(format!("{MANIFEST}: widgets needs a server in {SERVERS}"));
        }
        if self.view.is_some() {
            ours.check_html_scope(VIEW)?;
        }
        if !self.migrations.is_empty() {
            if ours.api < SINCE_DATABASE {
                return Err(needs_api(MIGRATIONS, SINCE_DATABASE));
            }
            if !ours.scopes.database {
                return Err(format!("{MIGRATIONS} needs \"database\": true in scopes"));
            }
            validate_migrations(&self.migrations)?;
        } else if ours.scopes.database && self.to_fetch.is_none() {
            return Err(format!(
                "{MANIFEST}: scopes.database needs SQL files in {MIGRATIONS}/"
            ));
        }
        if !ours.brings_its_folder() && self.needs_its_folder(&ours) {
            let what = "files that mcp.json doesn't name, or over 64 KB,";
            return Err(needs_api(what, SINCE_WHOLE_FOLDERS));
        }
        Ok(ours)
    }

    pub(super) fn needs_its_folder(&self, ours: &Ours) -> bool {
        if ours.agent.as_ref().is_some_and(Agent::uses_adapter) {
            return false;
        }
        let program = self.program().ok().flatten();
        let named: Vec<_> = program.iter().flat_map(Program::files).collect();
        let is_named = |path: &str| path == SERVERS || named.iter().any(|its| is_in(path, its));
        self.to_fetch.is_some() || !self.is_small() || !self.files.keys().all(|path| is_named(path))
    }

    pub(super) fn uses_its_account(&self) -> Result<bool, String> {
        let ours = ours_in(&self.manifest)?;
        let has_a_use = ours.reads_its_account() || !ours.commands.is_empty();
        Ok(ours.account.is_none() || has_a_use || self.service()?.is_some())
    }

    pub fn can_be_yours(&self) -> Result<(), String> {
        if self.to_fetch.is_some() {
            return Err("its files are missing".to_owned());
        }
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
        command::arent_reserved(&ours.commands)?;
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
        (
            &self.manifest,
            &self.code,
            &self.files,
            &self.view,
            &self.migrations,
        ) == (
            &other.manifest,
            &other.code,
            &other.files,
            &other.view,
            &other.migrations,
        )
    }

    pub fn fits(&self) -> bool {
        self.size() <= Self::LARGEST
    }

    fn is_small(&self) -> bool {
        self.size() <= Self::LARGEST_SENT_WHOLE
    }

    pub fn can_be_sent_whole(&self) -> bool {
        let brings_its_folder = |ours: Ours| ours.brings_its_folder();
        let has_no_files = self.files.keys().all(|path| path == SERVERS);
        self.is_small() || has_no_files || !ours_in(&self.manifest).is_ok_and(brings_its_folder)
    }

    fn size(&self) -> usize {
        let files = self.files.iter();
        let files: usize = files.map(|(path, text)| path.len() + text.len()).sum();
        let view = self.view.as_ref();
        let view = view.map_or(0, |its| its.html.len() + its.code.len());
        let migrations: usize = self
            .migrations
            .iter()
            .map(|its| MIGRATIONS.len() + 1 + its.name.len() + its.sql.len())
            .sum();
        self.manifest.len() + self.code.len() + files + view + migrations
    }

    fn has(&self, file_or_folder: &str) -> bool {
        let to_fetch = self.to_fetch.iter().flat_map(|its| &its.named);
        let mut all = self.files.keys().chain(to_fetch);
        all.any(|path| is_in(path, file_or_folder))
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
        self.program()?;
        let all = self.files.keys().map(String::as_str);
        all.map(|path| match is_file(path) {
            true => Ok(path),
            false => Err(format!("{path} can't be a file of its own")),
        })
        .collect()
    }

    pub fn mark(&self) -> String {
        if let Some(ToFetch { mark, .. }) = &self.to_fetch {
            return mark.clone();
        }
        let mut all = Sha256::new();
        let mut part = |text: &str| {
            all.update((text.len() as u64).to_le_bytes());
            all.update(text);
        };
        if self.files.is_empty() && self.view.is_none() && self.migrations.is_empty() {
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
                [VIEW, html, code].into_iter().for_each(&mut part);
            }
            if !self.migrations.is_empty() {
                part(MIGRATIONS);
                for Migration { name, sql } in &self.migrations {
                    part(name);
                    part(sql);
                }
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
    use crate::extension::InstalledExtension;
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
    fn one_thats_fetched_later_has_the_same_mark_and_program_and_cant_be_added() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/a.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let with = |api: u32| {
            let ours = json!({"tools.meh": {"api": api, "name": "Toy"}});
            let manifest = json!({"name": "toy", "description": "", "extensions": ours});
            let large = "x".repeat(Package::LARGEST_SENT_WHOLE);
            Package {
                files: [
                    (SERVERS.to_owned(), servers.clone().into()),
                    ("a.mjs".to_owned(), "1".into()),
                    ("lib/b.mjs".to_owned(), large.into()),
                ]
                .into(),
                ..Package::new(manifest.to_string(), "")
            }
        };
        let whole = with(SINCE_WHOLE_FOLDERS);
        assert!(!whole.can_be_sent_whole());
        assert_eq!(whole.can_be_yours(), Ok(()));
        let later = whole.clone().to_be_fetched();
        assert_eq!(later.files.keys().collect::<Vec<_>>(), [SERVERS]);
        assert_eq!(later.mark(), whole.mark());
        assert_eq!(later.program(), whole.program());
        assert!(later.can_be_yours().is_err());
        let kept = InstalledExtension::without_files(&whole).with_files_of(&later);
        assert_eq!((kept.package(), kept.as_known_to(17)), (Some(later), None));
        let mut without_files = whole.clone();
        without_files.files.retain(|path, _| path == SERVERS);
        without_files.code = "x".repeat(Package::LARGEST_SENT_WHOLE).into();
        assert!(without_files.can_be_sent_whole());
        let older = with(SINCE_WHOLE_FOLDERS - 1);
        assert!(older.can_be_sent_whole(), "a device can't fetch it yet");
        assert!(older.can_be_yours().is_err());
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

    #[test]
    fn migrations_require_api_19_and_database_scope_and_affect_marks() {
        let m1 = Migration {
            name: "001_init.sql".to_owned(),
            sql: "CREATE TABLE items (id INTEGER PRIMARY KEY);".into(),
        };
        let manifest = |api: u32, database: bool| {
            json!({
                "name": "toy",
                "description": "",
                "extensions": {"tools.meh": {
                    "api": api,
                    "name": "Toy",
                    "page": {"of": "account"},
                    "account": {
                        "authorize": "https://acme.dev/a",
                        "token": "https://acme.dev/t",
                        "client": "1",
                        "hosts": {"acme.dev": "Bearer"},
                    },
                    "scopes": {"database": database},
                }}
            })
            .to_string()
        };
        let valid = Package {
            migrations: vec![m1.clone()],
            ..Package::new(manifest(19, true), "")
        };
        assert_eq!(valid.is_all_known(), Ok(()));
        assert!(valid.can_be_sent_whole());
        let fetched = valid.clone().to_be_fetched();
        assert!(fetched.migrations.is_empty());
        assert_eq!(fetched.mark(), valid.mark());
        assert_eq!(fetched.is_all_known(), Ok(()));

        let mut large = valid.clone();
        large.files.insert(
            SERVERS.to_owned(),
            json!({"mcpServers": {"toy": {"command": "node", "args": ["${PLUGIN_ROOT}/s.mjs"]}}})
                .to_string()
                .into(),
        );
        large.files.insert(
            "s.mjs".to_owned(),
            "x".repeat(Package::LARGEST_SENT_WHOLE).into(),
        );
        assert!(!large.can_be_sent_whole());

        let no_migrations = Package::new(manifest(19, true), "");
        assert!(
            no_migrations
                .is_all_known()
                .unwrap_err()
                .contains("tools.meh/migrations")
        );

        let no_scope = Package {
            migrations: vec![m1.clone()],
            ..Package::new(manifest(19, false), "")
        };
        assert!(
            no_scope
                .is_all_known()
                .unwrap_err()
                .contains("\"database\": true")
        );

        let older_api = Package {
            migrations: vec![m1.clone()],
            ..Package::new(manifest(18, false), "")
        };
        assert!(
            older_api
                .is_all_known()
                .unwrap_err()
                .contains("\"api\": 19")
        );

        let mut in_files = Package::new(manifest(19, false), "");
        in_files.files.insert(
            "tools.meh/migrations/001_init.sql".to_owned(),
            m1.sql.clone(),
        );
        assert!(in_files.is_all_known().unwrap_err().contains("migration"));

        let mut changed = valid.clone();
        changed.migrations[0].sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, x INT);".into();
        assert!(!valid.is_same(&changed));
        assert_ne!(valid.mark(), changed.mark());
    }
}
