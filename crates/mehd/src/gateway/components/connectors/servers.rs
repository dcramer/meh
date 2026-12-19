use super::known::{self, ALL, Needs, Popular};
use meh_link::{
    servers::{AUTHORIZATION, LeadsTo, host_in_sight, runs},
    shared::McpServer,
};
use std::collections::BTreeMap;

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
        true => what_it_runs(args).unwrap_or(program),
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
const TAKE_NOTHING: [&str; 13] = [
    "-y",
    "--yes",
    "-i",
    "--interactive",
    "-t",
    "--tty",
    "-it",
    "--rm",
    "--init",
    "-m",
    "-u",
    "-A",
    "--allow-all",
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

fn what_it_runs(args: &[String]) -> Option<&str> {
    let mut is_a_value = false;
    for arg in args {
        if arg.starts_with('-') {
            is_a_value = !arg.contains('=') && !TAKE_NOTHING.contains(&&**arg);
        } else if std::mem::take(&mut is_a_value) || SUBCOMMANDS.contains(&&**arg) {
            continue;
        } else {
            return Some(arg);
        }
    }
    None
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
        (Some((it, _)), McpServer::Command { secrets, .. }) if secrets.is_empty() => {
            LeadsTo::Host(it.site.to_owned())
        }
        _ => LeadsTo::just_as_it_is(server),
    }
}

fn how_it_looks(c: char) -> char {
    match c {
        'i' | '1' | 'ı' | 'í' | 'ì' | 'ï' | 'і' | 'ї' | 'ӏ' | 'ι' => 'l',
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

fn is_called(it: &Popular, name: &str) -> bool {
    let looks = |words: &str| words.chars().map(how_it_looks).collect::<String>();
    let name = name.to_lowercase();
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !["mcp", "server", "app"].contains(word));
    let words: Vec<_> = words.collect();
    let is_a_number = |word: &str| word.chars().all(|c| c.is_ascii_digit());
    let unnumbered = words.iter().filter(|word| !is_a_number(word));
    let its = looks(&it.name.to_lowercase());
    its == looks(&words.concat()) || its == looks(&unnumbered.copied().collect::<String>())
}

pub fn site_of(server: &McpServer) -> Option<String> {
    let is_changed = matches!(server, McpServer::Command { secrets, .. } if !secrets.is_empty());
    known::site_of(server).filter(|_| !is_changed)
}

pub fn the_real_one(name: &str, server: &McpServer) -> Option<String> {
    let it = ALL.iter().find(|it| is_called(it, name))?;
    if it.servers().iter().any(|its| is_same(its, server)) {
        return None;
    }
    let is_there = match server {
        McpServer::Http { url, .. } => it.hosts().contains(&&*host_in_sight(url)),
        McpServer::Command { .. } => false,
    };
    let (name, hosts, sites) = (it.name, it.hosts(), it.sites());
    match (hosts.as_slice(), sites) {
        _ if is_there => None,
        ([], _) => Some(format!(
            "{name}'s own command is {}.",
            runs(&it.servers()[0])
        )),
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

pub fn known(server: &McpServer) -> Option<&'static Popular> {
    as_listed(server).map(|(it, _)| it)
}

pub fn as_listed(server: &McpServer) -> Option<(&'static Popular, McpServer)> {
    ALL.iter().find_map(|it| {
        let mut servers = it.servers().into_iter();
        Some((it, servers.find(|its| is_same(its, server))?))
    })
}

pub fn takes_a_token(server: &McpServer) -> bool {
    known(server).is_some_and(|it| it.needs == Needs::Token)
}

pub fn as_sent(server: &McpServer, secret: &str, value: String) -> String {
    let McpServer::Http { secrets, .. } = server else {
        return value;
    };
    let mut headers = secrets.iter().filter(|(_, held)| *held == secret);
    let says_who = headers.any(|(header, _)| header.eq_ignore_ascii_case(AUTHORIZATION));
    if takes_a_token(server) && says_who && !value.contains(' ') {
        format!("Bearer {value}")
    } else {
        value
    }
}

#[cfg(test)]
mod tests;
