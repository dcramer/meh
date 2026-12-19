use super::guarded::{Chosen, Guard};
use crate::harness::{
    on_device,
    servers::{self, Known, OwnSettings, Server},
};
use meh_link::{
    api::{FoundServer, Lent},
    shared::McpServer,
};
use meh_proto::{id::ProjectId, profile::Harness};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const IN_REPOSITORY: &str = FoundServer::IN_REPOSITORY;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub is: FoundServer,
    pub secrets: Lent,
}

#[derive(Default)]
pub struct Places {
    settings: Vec<(Harness, OwnSettings)>,
    checkouts: BTreeMap<ProjectId, PathBuf>,
}

impl Places {
    pub fn of_the_agents(
        user: &Path,
        own: impl IntoIterator<Item = (Harness, PathBuf)>,
        checkouts: &BTreeMap<ProjectId, PathBuf>,
    ) -> Self {
        let usual = Harness::ALL.map(|of| (of, None));
        let own = own.into_iter().map(|(of, folder)| (of, Some(folder)));
        let settings = usual.into_iter().chain(own).filter_map(|(of, folder)| {
            Some((of, on_device(of).own_settings(user, folder.as_deref())?))
        });
        Self {
            settings: settings.collect(),
            checkouts: checkouts.clone(),
        }
    }

    pub fn worked_in(&self, guard: &Guard) -> BTreeSet<PathBuf> {
        let read = |(_, its): &(Harness, OwnSettings)| {
            let file = guard.opens(&its.file, &Chosen::NOTHING)?;
            Some((its.read)(&text_of(&file)).in_folders.into_keys())
        };
        let folders = self.settings.iter().filter_map(read).flatten();
        folders.filter(|folder| folder.is_absolute()).collect()
    }

    pub fn look(&self) -> Vec<Found> {
        let mut all = vec![];
        for (of, its) in &self.settings {
            let Known {
                servers,
                mut in_folders,
            } = (its.read)(&text_of(&its.file));
            let from = FoundServer::settings_of(*of);
            add(&mut all, servers, &from, None);
            for (project, folder) in &self.checkouts {
                let its = in_folders.remove(folder).unwrap_or_default();
                add(&mut all, its, &from, Some(*project));
            }
        }
        for (project, folder) in &self.checkouts {
            let settings = serde_json::from_str(&text_of(&folder.join(IN_REPOSITORY)));
            let its = servers::all_in_json(&settings.unwrap_or_default());
            add(&mut all, its, IN_REPOSITORY, Some(*project));
        }
        let mut seen = BTreeSet::new();
        all.retain(|found| seen.insert(found.is.id.clone()));
        all
    }
}

fn text_of(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

fn add(all: &mut Vec<Found>, servers: Vec<Server>, from: &str, project: Option<ProjectId>) {
    for Server {
        name,
        server,
        secrets,
    } in servers
    {
        let has_a_value = |name: &String| secrets.get(name).is_some_and(|its| !its.is_empty());
        let mut unset = names(&server);
        unset.retain(|name| !has_a_value(name));
        let is = FoundServer {
            id: id(&name, &server, project),
            name,
            server,
            from: from.to_owned(),
            project,
            unset,
        };
        let secrets = Lent(secrets);
        all.push(Found { is, secrets });
    }
}

fn names(server: &McpServer) -> BTreeSet<String> {
    match server {
        McpServer::Command { secrets, .. } => secrets.iter().cloned().collect(),
        McpServer::Http { secrets, .. } => secrets.values().cloned().collect(),
    }
}

fn id(name: &str, server: &McpServer, project: Option<ProjectId>) -> String {
    let what = serde_json::to_vec(&(name, server, project)).unwrap_or_default();
    let hash = Sha256::digest(what);
    hash[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let name = format!("meh-found-{:x}", rand::random::<u64>());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(folder.join(".codex")).unwrap();
        std::fs::create_dir_all(folder.join("api")).unwrap();
        folder
    }

    #[test]
    fn servers_set_up_for_the_agents_are_found_with_their_secrets_apart() {
        let home = folder();
        let api = home.join("api");
        let project = ProjectId::made_at(1);
        let mut settings = serde_json::json!({
            "mcpServers": {
                "github": {"command": "npx", "args": ["-y", "github-mcp"], "env": {"TOKEN": "hush"}},
                "docs": {"type": "http", "url": "https://docs.dev/mcp", "headers": {"X-Key": "hush"}},
                "old": {"type": "sse", "url": "https://old.dev/sse"},
                "meh": {"command": "/home/dana/.local/bin/meh", "args": ["mcp"]},
            },
        });
        settings["projects"][api.to_str().unwrap()] =
            serde_json::json!({"mcpServers": {"logs": {"command": "logs"}}});
        std::fs::write(home.join(".claude.json"), settings.to_string()).unwrap();
        let codex = "[mcp_servers.search]\nurl = \"https://search.dev/mcp\"\n\
                     bearer_token_env_var = \"SEARCH_KEY\"\n\
                     [mcp_servers.off]\ncommand = \"off\"\nenabled = false\n";
        std::fs::write(home.join(".codex/config.toml"), codex).unwrap();
        let shared = r#"{"mcpServers": {"postgres": {"command": "pg", "env": {"URL": "${PG}"}}}}"#;
        std::fs::write(api.join(".mcp.json"), shared).unwrap();

        let places = Places::of_the_agents(&home, vec![], &BTreeMap::from([(project, api)]));
        let found = places.look();
        let summary: Vec<_> = found
            .iter()
            .map(|it| (&*it.is.name, &*it.is.from, it.is.project))
            .collect();
        let [claude, codex] = [Harness::ClaudeCode, Harness::Codex].map(FoundServer::settings_of);
        let expected = [
            ("docs", &*claude, None),
            ("github", &claude, None),
            ("logs", &claude, Some(project)),
            ("search", &codex, None),
            ("postgres", IN_REPOSITORY, Some(project)),
        ];
        assert_eq!(summary, expected);
        assert!(
            !serde_json::to_string(&found[0].is)
                .unwrap()
                .contains("hush")
        );
        assert!(
            !serde_json::to_string(&found[1].is)
                .unwrap()
                .contains("hush")
        );
        assert_eq!(found[0].secrets.0["X-Key"], "hush");
        assert_eq!(found[1].secrets.0["TOKEN"], "hush");
        assert!(found[4].secrets.0.is_empty(), "it only names a variable");
        let unset = found
            .iter()
            .map(|it| it.is.unset.iter().collect::<Vec<_>>());
        let unset: Vec<_> = unset.collect();
        assert_eq!(
            unset,
            [vec![], vec![], vec![], vec!["SEARCH_KEY"], vec!["URL"]]
        );
        let McpServer::Http { secrets, .. } = &found[3].is.server else {
            panic!("an address");
        };
        assert_eq!(secrets["Authorization"], "SEARCH_KEY");
        assert_eq!(places.look(), found, "the same ones have the same IDs");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn nothing_there_or_nothing_readable_is_nothing_found() {
        let home = folder();
        std::fs::write(home.join(".claude.json"), "{").unwrap();
        std::fs::write(home.join(".codex/config.toml"), "= no").unwrap();
        let places = Places::of_the_agents(&home, vec![], &BTreeMap::new());
        assert_eq!(places.look(), []);
        let _ = std::fs::remove_dir_all(home);
    }
}
