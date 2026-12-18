use super::guarded::{Chosen, Guard};
use meh_link::{
    api::{FoundServer, Lent},
    shared::McpServer,
};
use meh_proto::id::ProjectId;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const CLAUDE_CODE: &str = FoundServer::CLAUDE_CODE;
const CODEX: &str = FoundServer::CODEX;
const IN_REPOSITORY: &str = FoundServer::IN_REPOSITORY;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub is: FoundServer,
    pub secrets: Lent,
}

#[derive(Default)]
pub struct Places {
    pub claude: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
    pub checkouts: BTreeMap<ProjectId, PathBuf>,
}

impl Places {
    pub fn of_the_agents(
        home: &Path,
        given: Vec<PathBuf>,
        checkouts: &BTreeMap<ProjectId, PathBuf>,
    ) -> Self {
        let own = |usual: PathBuf, file: &str| {
            let given = given.iter().map(|folder| folder.join(file));
            std::iter::once(usual).chain(given).collect()
        };
        Self {
            claude: own(home.join(".claude.json"), ".claude.json"),
            codex: own(home.join(".codex/config.toml"), "config.toml"),
            checkouts: checkouts.clone(),
        }
    }

    pub fn worked_in(&self, guard: &Guard) -> BTreeSet<PathBuf> {
        let open = |file: &PathBuf| guard.opens(file, &Chosen::NOTHING);
        let claude = self.claude.iter().filter_map(open);
        let codex = self.codex.iter().filter_map(open);
        let settings = claude
            .map(|file| read_json(&file))
            .chain(codex.map(|file| read_toml(&file)));
        let folders = settings.flat_map(|settings| {
            let projects = settings["projects"].as_object();
            let named = projects.into_iter().flat_map(Map::keys);
            named.map(PathBuf::from).collect::<Vec<_>>()
        });
        folders.filter(|folder| folder.is_absolute()).collect()
    }

    pub fn look(&self) -> Vec<Found> {
        let mut all = vec![];
        for file in &self.claude {
            let settings = read_json(file);
            add(&mut all, &settings["mcpServers"], CLAUDE_CODE, None, claude);
            for (project, folder) in &self.checkouts {
                let its = &settings["projects"][folder.to_string_lossy().as_ref()];
                add(
                    &mut all,
                    &its["mcpServers"],
                    CLAUDE_CODE,
                    Some(*project),
                    claude,
                );
            }
        }
        for file in &self.codex {
            let settings = read_toml(file);
            add(&mut all, &settings["mcp_servers"], CODEX, None, codex);
        }
        for (project, folder) in &self.checkouts {
            let settings = read_json(&folder.join(IN_REPOSITORY));
            add(
                &mut all,
                &settings["mcpServers"],
                IN_REPOSITORY,
                Some(*project),
                claude,
            );
        }
        let mut seen = BTreeSet::new();
        all.retain(|found| seen.insert(found.is.id.clone()));
        all
    }
}

fn read_json(file: &Path) -> Value {
    let text = std::fs::read(file).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn read_toml(file: &Path) -> Value {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    toml::from_str(&text).unwrap_or_default()
}

type Read = (McpServer, BTreeMap<String, String>);

fn add(
    all: &mut Vec<Found>,
    servers: &Value,
    from: &str,
    project: Option<ProjectId>,
    read: fn(&Value) -> Option<Read>,
) {
    let named: BTreeMap<_, _> = servers.as_object().into_iter().flatten().collect();
    for (name, entry) in named {
        let Some((server, secrets)) = read(entry).filter(|(server, _)| !is_meh(server)) else {
            continue;
        };
        let has_a_value = |name: &String| secrets.get(name).is_some_and(|its| !its.is_empty());
        let mut unset = names(&server);
        unset.retain(|name| !has_a_value(name));
        let is = FoundServer {
            id: id(name, &server, project),
            name: name.clone(),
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

fn is_meh(server: &McpServer) -> bool {
    let McpServer::Command { command, args, .. } = server else {
        return false;
    };
    let program = Path::new(command).file_name();
    program.is_some_and(|name| name == "meh" || name == "mehd")
        && args.first().is_some_and(|first| first == "mcp")
}

fn text(entry: &Value, key: &str) -> Option<String> {
    entry[key].as_str().map(str::to_owned)
}

fn texts(map: &Value) -> BTreeMap<String, String> {
    let all = map.as_object().into_iter().flat_map(Map::iter);
    all.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .collect()
}

fn command(entry: &Value) -> Option<Read> {
    let args = entry["args"].as_array().into_iter().flatten();
    let environment = texts(&entry["env"]);
    let server = McpServer::Command {
        command: text(entry, "command")?,
        args: args
            .filter_map(|arg| arg.as_str().map(str::to_owned))
            .collect(),
        secrets: environment.keys().cloned().collect(),
    };
    Some((server, environment))
}

fn address(url: String, headers: BTreeMap<String, String>, unknown: Vec<(String, String)>) -> Read {
    let own = headers.keys().map(|name| (name.clone(), name.clone()));
    let server = McpServer::Http {
        url,
        secrets: own.chain(unknown).collect(),
        sign_in: false,
    };
    (server, headers)
}

fn without_references((server, mut secrets): Read) -> Read {
    secrets.retain(|_, value| !value.contains("${"));
    (server, secrets)
}

fn claude(entry: &Value) -> Option<Read> {
    let read = match text(entry, "url") {
        Some(_) if entry["type"] == "sse" => return None,
        Some(url) => address(url, texts(&entry["headers"]), vec![]),
        None => command(entry)?,
    };
    Some(without_references(read))
}

fn codex(entry: &Value) -> Option<Read> {
    if entry["enabled"] == false {
        return None;
    }
    let Some(url) = text(entry, "url") else {
        return command(entry);
    };
    let named = texts(&entry["env_http_headers"]);
    let token = text(entry, "bearer_token_env_var");
    let token = token.map(|name| ("Authorization".to_owned(), name));
    let unknown = named.into_iter().chain(token).collect();
    Some(address(url, texts(&entry["http_headers"]), unknown))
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
        let expected = [
            ("docs", CLAUDE_CODE, None),
            ("github", CLAUDE_CODE, None),
            ("logs", CLAUDE_CODE, Some(project)),
            ("search", CODEX, None),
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
