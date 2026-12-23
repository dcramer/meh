use meh_link::shared::McpServer;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub struct OwnSettings {
    pub file: PathBuf,
    pub read: fn(&str) -> Known,
}

#[derive(Default)]
pub struct Known {
    pub servers: Vec<Server>,
    pub in_folders: BTreeMap<PathBuf, Vec<Server>>,
}

pub struct Server {
    pub name: String,
    pub server: McpServer,
    pub secrets: BTreeMap<String, String>,
}

type Read = (McpServer, BTreeMap<String, String>);

pub fn plugins(all: &Value, is_on: impl Fn(&Value) -> bool) -> Vec<String> {
    let all = all.as_object().into_iter().flatten();
    let on = all.filter(|(_, its)| is_on(its));
    let names = on.map(|(name, _)| name.split('@').next().unwrap_or(name));
    names.map(str::to_owned).collect()
}

pub fn all(servers: &Value, read: fn(&Value) -> Option<Read>) -> Vec<Server> {
    let named: BTreeMap<_, _> = servers.as_object().into_iter().flatten().collect();
    let read = |(name, entry): (&String, &Value)| {
        let (server, secrets) = read(entry).filter(|(server, _)| !is_meh(server))?;
        Some(Server {
            name: name.clone(),
            server,
            secrets,
        })
    };
    named.into_iter().filter_map(read).collect()
}

pub fn all_in_json(settings: &Value) -> Vec<Server> {
    all(&settings["mcpServers"], in_json)
}

pub fn folders(settings: &Value) -> impl Iterator<Item = (PathBuf, &Value)> {
    let projects = settings["projects"].as_object();
    let projects = projects.into_iter().flatten();
    projects.map(|(folder, its)| (PathBuf::from(folder), its))
}

fn is_meh(server: &McpServer) -> bool {
    let McpServer::Command { command, args, .. } = server else {
        return false;
    };
    let program = Path::new(command).file_name();
    program.is_some_and(|name| name == "meh" || name == "mehd")
        && args.first().is_some_and(|first| first == "mcp")
}

pub fn text(entry: &Value, key: &str) -> Option<String> {
    entry[key].as_str().map(str::to_owned)
}

pub fn texts(map: &Value) -> BTreeMap<String, String> {
    let all = map.as_object().into_iter().flat_map(Map::iter);
    all.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .collect()
}

pub fn command(entry: &Value) -> Option<Read> {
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

pub fn address(
    url: String,
    headers: BTreeMap<String, String>,
    unknown: Vec<(String, String)>,
) -> Read {
    let own = headers.keys().map(|name| (name.clone(), name.clone()));
    let server = McpServer::Http {
        url,
        secrets: own.chain(unknown).collect(),
        sign_in: false,
    };
    (server, headers)
}

fn in_json(entry: &Value) -> Option<Read> {
    let (server, mut secrets) = match text(entry, "url") {
        Some(_) if entry["type"] == "sse" => return None,
        Some(url) => address(url, texts(&entry["headers"]), vec![]),
        None => command(entry)?,
    };
    secrets.retain(|_, value| !value.contains("${"));
    Some((server, secrets))
}
