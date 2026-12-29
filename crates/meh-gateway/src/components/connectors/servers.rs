use super::presets::{ALL, Popular, whose};
use meh_link::{
    servers::{AUTHORIZATION, LeadsTo, after_its_host, host_in_sight, package},
    shared::McpServer,
};
use std::collections::{BTreeMap, BTreeSet};

const GITHUBS_HOST: &str = "api.githubcopilot.com";

pub fn read(typed: &str) -> Option<(String, McpServer)> {
    let typed = typed.trim();
    if typed.starts_with("https://") || typed.starts_with("http://") {
        let host = typed.split_once("//")?.1;
        let host = host.split(['/', '?', '#', '\\']).next()?;
        let host = host.rsplit('@').next()?;
        let host = match host.starts_with('[') {
            true => host,
            false => host.split(':').next()?,
        };
        if host.is_empty() {
            return None;
        }
        let parts: Vec<_> = host
            .split('.')
            .filter(|part| !["mcp", "www", "api"].contains(part))
            .collect();
        let bare = host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[');
        let name = if bare {
            "server"
        } else {
            parts.first().copied().unwrap_or(host)
        }
        .to_owned();
        return Some((
            name,
            McpServer::Http {
                url: typed.into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
        ));
    }
    let words = split_words(typed)?;
    let (command, args) = words.split_first()?;
    if sets_a_variable(command) {
        return None;
    }
    let program = command.rsplit(['/', '\\']).next()?.trim_end_matches(".exe");
    let named = match RUNNERS.contains(&program) {
        true => what_it_runs(program, args).unwrap_or(program),
        false => program,
    };
    let mut parts = named.rsplit('/');
    let last = parts.next()?.split('@').next()?;
    let last = [".js", ".mjs", ".cjs", ".ts", ".py"]
        .iter()
        .find_map(|end| last.strip_suffix(end))
        .unwrap_or(last);
    let scope = parts.next().and_then(|scope| scope.strip_prefix('@'));
    let plain = ["mcp", "mcp-server", "server-mcp", "server"].contains(&last);
    let name = scope.filter(|_| plain).unwrap_or(last);
    let name = if name.is_empty() { program } else { name };
    Some((
        name.to_owned(),
        McpServer::Command {
            command: command.clone(),
            args: args.to_vec(),
            secrets: vec![],
        },
    ))
}

const RUNNERS: [&str; 9] = [
    "npx", "uvx", "node", "python", "python3", "bun", "bunx", "deno", "docker",
];
const TAKE_NOTHING: [&str; 21] = [
    "--",
    "-y",
    "--yes",
    "-q",
    "--quiet",
    "-s",
    "--silent",
    "-i",
    "--interactive",
    "-t",
    "--tty",
    "-it",
    "--rm",
    "--init",
    "--privileged",
    "-m",
    "-u",
    "-A",
    "--allow-all",
    "--inspect",
    "--isolated",
];
const TAKE_A_VALUE: [&str; 25] = [
    "-e",
    "--env",
    "--env-file",
    "-v",
    "--volume",
    "--mount",
    "-p",
    "--publish",
    "--package",
    "--name",
    "--network",
    "-w",
    "--workdir",
    "--user",
    "--entrypoint",
    "--platform",
    "--registry",
    "--from",
    "--with",
    "--python",
    "--index-url",
    "-r",
    "--require",
    "--import",
    "--config",
];
const SUBCOMMANDS: [&str; 3] = ["run", "x", "exec"];

pub fn starts_with_a_variable(typed: &str) -> bool {
    typed.split_whitespace().next().is_some_and(sets_a_variable)
}

fn sets_a_variable(word: &str) -> bool {
    let name = word.split_once('=').map(|(name, _)| name);
    let is_fine = |c: char| c.is_ascii_alphanumeric() || c == '_';
    name.is_some_and(|name| !name.is_empty() && name.chars().all(is_fine))
}

fn what_it_runs<'a>(runner: &str, args: &'a [String]) -> Option<&'a str> {
    let is_dockers = |flag: &str| runner == "docker" && ["-u", "-m"].contains(&flag);
    let takes_a_value = |flag: &str| TAKE_A_VALUE.contains(&flag) || is_dockers(flag);
    let takes_nothing = |flag: &str| {
        let is_said = flag.contains('=') || TAKE_NOTHING.contains(&flag);
        is_said || flag.starts_with("--allow-") || flag.starts_with("--no-")
    };
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            flag if takes_a_value(flag) => drop(args.next()),
            flag if flag.starts_with('-') && !takes_nothing(flag) => return None,
            flag if flag.starts_with('-') => {}
            word if SUBCOMMANDS.contains(&word) => {}
            word => return Some(without_what_opens_it(word)),
        }
    }
    None
}

fn without_what_opens_it(word: &str) -> &str {
    let word = word.split(['?', '#']).next().unwrap_or_default();
    let Some((_, rest)) = word.split_once("://") else {
        return word;
    };
    let (site, path) = rest.split_once('/').unwrap_or((rest, ""));
    match path.trim_end_matches('/') {
        "" => site.rsplit('@').next().unwrap_or_default(),
        path => path,
    }
}

fn split_words(text: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quote, mut any) = (vec![], String::new(), None, false);
    for c in text.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, any) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    quote.is_none().then_some(words)
}

pub fn is_same(one: &McpServer, other: &McpServer) -> bool {
    match (one, other) {
        (
            McpServer::Command { command, args, .. },
            McpServer::Command {
                command: its,
                args: its_args,
                ..
            },
        ) => (command, args) == (its, its_args),
        (McpServer::Http { url, .. }, McpServer::Http { url: its, .. }) => {
            normal(url) == normal(its)
        }
        _ => false,
    }
}

pub fn already_serves(yours: &McpServer, found: &McpServer) -> bool {
    match (yours, found) {
        (McpServer::Http { url, .. }, McpServer::Http { url: its, .. }) => {
            let is_on_its_host = origin(url).is_some_and(|here| origin(its) == Some(here));
            let is_the_whole_service = || as_listed(yours).is_some();
            is_on_its_host && (is_the_whole_service() || which_there(url) == which_there(its))
        }
        (
            McpServer::Command {
                command,
                args,
                secrets,
            },
            McpServer::Command {
                command: its,
                args: its_args,
                secrets: its_secrets,
            },
        ) => {
            let its_package = package(its, its_args);
            let sets = |secrets: &[String]| secrets.iter().cloned().collect::<BTreeSet<_>>();
            its_package.is_some()
                && package(command, args) == its_package
                && sets(secrets) == sets(its_secrets)
        }
        _ => false,
    }
}

pub fn is_inside(service: &McpServer, other: &McpServer) -> bool {
    let (McpServer::Http { url: all, .. }, McpServer::Http { url: one, .. }) = (service, other)
    else {
        return false;
    };
    let is_there = origin(all).is_some_and(|here| origin(one) == Some(here));
    let rest = after_its_host(one).strip_prefix(after_its_host(all));
    is_there && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

fn origin(url: &str) -> Option<(String, String)> {
    let (scheme, _) = url.split_once(':')?;
    let host = Some(host_in_sight(url)).filter(|host| !host.is_empty())?;
    Some((scheme.to_ascii_lowercase(), host))
}

fn which_there(url: &str) -> (&str, &str) {
    let rest = after_its_host(url);
    let (path, asks) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
    let path = path.trim_end_matches('/');
    let ends = ["/mcp", "/sse"];
    let without = ends.iter().find_map(|end| path.strip_suffix(end));
    (without.unwrap_or(path), asks)
}

fn normal(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let scheme = scheme.to_lowercase();
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let usual_port = match &*scheme {
        "https" => ":443",
        "http" => ":80",
        _ => "",
    };
    let host = host.strip_suffix(usual_port).unwrap_or(host);
    let host = match host.contains('@') {
        true => host.to_owned(),
        false => host.to_lowercase(),
    };
    format!("{scheme}://{host}{}", path.trim_end_matches('/'))
}

pub fn free_name(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|n| format!("{name}-{n}"));
    let mut names = std::iter::once(name.to_owned()).chain(numbered);
    names.find(|name| !is_taken(name)).unwrap_or_default()
}

pub fn leads_to(server: &McpServer) -> LeadsTo {
    match (as_listed(server), server) {
        (Some((it, McpServer::Http { url, .. })), _) => LeadsTo::Host(it.site_at(&url).to_owned()),
        _ => LeadsTo::just_as_it_is(server),
    }
}

const SHORTEST_INSIDE: usize = 5;
const ADDED_TO_NAMES: [&str; 12] = [
    "mcp", "app", "api", "hq", "get", "my", "ai", "io", "cloud", "server", "tools", "use",
];

fn how_it_looks(c: char) -> char {
    match c {
        'i' | '1' | 'ı' | 'í' | 'ì' | 'ï' | 'і' | 'ї' | 'ӏ' | 'ι' => 'l',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        '0' | 'о' | 'ο' | 'ö' | 'ó' => 'o',
        'а' | 'α' | 'á' | 'à' | 'ä' => 'a',
        'е' | 'ё' | 'é' | 'è' | 'ë' => 'e',
        'с' | 'ϲ' => 'c',
        'ԁ' => 'd',
        'һ' => 'h',
        'к' | 'κ' => 'k',
        'м' => 'm',
        'ո' | 'п' | 'ñ' => 'n',
        'р' | 'ρ' => 'p',
        'г' => 'r',
        'ѕ' => 's',
        'т' | 'τ' => 't',
        'υ' | 'ս' | 'ü' => 'u',
        'ν' => 'v',
        'ԝ' => 'w',
        'х' | 'χ' => 'x',
        'у' => 'y',
        _ => c,
    }
}

fn looks(words: &str) -> String {
    words.chars().map(how_it_looks).collect()
}

pub fn looks_like(name: &str, other: &str) -> bool {
    let name = name.to_lowercase();
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !["mcp", "server", "app"].contains(word));
    let words: Vec<_> = words.collect();
    let is_a_number = |word: &str| word.chars().all(|c| c.is_ascii_digit());
    let unnumbered = words.iter().filter(|word| !is_a_number(word));
    let its = other.to_lowercase();
    let its: String = its.chars().filter(|c| c.is_alphanumeric()).collect();
    let its = looks(&its);
    !its.is_empty()
        && (its == looks(&words.concat()) || its == looks(&unnumbered.copied().collect::<String>()))
}

pub fn imitated_by(host: &str) -> Option<&'static Popular> {
    if whose(host).is_some() {
        return None;
    }
    ALL.iter().find(|it| has_name_in_it(host, it.name))
}

pub fn has_name_in_it(host: &str, name: &str) -> bool {
    let its = name.to_lowercase();
    let its: String = its.chars().filter(|c| c.is_alphanumeric()).collect();
    let its = looks(&its);
    let is_long = its.chars().count() >= SHORTEST_INSIDE;
    let is_around = |label: &str| {
        let label = looks(&label.replace('-', ""));
        let mut added = ADDED_TO_NAMES.iter().map(|more| looks(more));
        is_long && label.contains(&its)
            || added.any(|more| label == more.clone() + &its || label == its.clone() + &more)
    };
    let mut labels = host.split('.');
    !its.is_empty()
        && labels.any(|label| {
            looks_like(label, name)
                || label.split('-').any(|part| looks_like(part, name))
                || is_around(label)
        })
}

pub fn the_real_one(name: &str, server: &McpServer) -> Option<String> {
    let it = ALL.iter().find(|it| looks_like(name, it.name))?;
    let is_there = match server {
        McpServer::Http { url, .. } => it.hosts().contains(&&*host_in_sight(url)),
        McpServer::Command { .. } => false,
    };
    let (name, hosts, sites) = (it.name, it.hosts(), it.sites());
    match (hosts.as_slice(), sites) {
        _ if is_there => None,
        ([host], _) => Some(format!("{name}'s own address is {host}.")),
        (_, sites) => {
            let is_inside = |of: &str| {
                let mut all = sites.iter();
                all.any(|site| of.ends_with(&format!(".{}", site.of)))
            };
            let own = sites.iter().map(|site| site.of).filter(|of| !is_inside(of));
            let own: Vec<_> = own.map(|of| format!(".{of}")).collect();
            let own = own.join(" or ");
            Some(format!("{name}'s own addresses end in {own}."))
        }
    }
}

pub fn as_listed(server: &McpServer) -> Option<(&'static Popular, McpServer)> {
    ALL.iter().find_map(|it| {
        let mut servers = it.servers().into_iter();
        Some((it, servers.find(|its| is_same(its, server))?))
    })
}

pub fn is_githubs(server: &McpServer) -> bool {
    matches!(server, McpServer::Http { url, .. } if host_in_sight(url) == GITHUBS_HOST)
}

pub fn as_sent(server: &McpServer, secret: &str, value: String) -> String {
    let McpServer::Http { secrets, .. } = server else {
        return value;
    };
    let mut headers = secrets.iter().filter(|(_, held)| *held == secret);
    let says_who = headers.any(|(header, _)| header.eq_ignore_ascii_case(AUTHORIZATION));
    if is_githubs(server) && says_who && !value.contains(' ') {
        format!("Bearer {value}")
    } else {
        value
    }
}

#[cfg(test)]
mod tests;
