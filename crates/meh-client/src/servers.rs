use meh_link::shared::McpServer;
use std::collections::BTreeMap;

pub fn read(typed: &str) -> Option<(String, McpServer)> {
    let typed = typed.trim();
    if typed.starts_with("https://") || typed.starts_with("http://") {
        let host = typed
            .split("//")
            .nth(1)?
            .split(['/', ':', '?'])
            .next()
            .filter(|host| !host.is_empty())?;
        let parts: Vec<_> = host
            .split('.')
            .filter(|part| !["mcp", "www", "api"].contains(part))
            .collect();
        let bare = host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[');
        let name = if bare {
            "server"
        } else {
            parts.first().unwrap_or(&host)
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
    let program = command.rsplit(['/', '\\']).next()?.trim_end_matches(".exe");
    let runner = [
        "npx", "uvx", "node", "python", "python3", "bun", "bunx", "deno", "docker",
    ]
    .contains(&program);
    let named = args
        .iter()
        .rfind(|arg| !arg.starts_with('-'))
        .filter(|_| runner)
        .map_or(program, String::as_str);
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
            url.trim_end_matches('/') == its.trim_end_matches('/')
        }
        _ => false,
    }
}

pub fn free_name(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|n| format!("{name}-{n}"));
    let mut names = std::iter::once(name.to_owned()).chain(numbered);
    names.find(|name| !is_taken(name)).unwrap_or_default()
}

pub fn secrets(server: &McpServer) -> Vec<String> {
    match server {
        McpServer::Command { secrets, .. } => secrets.clone(),
        McpServer::Http { secrets, .. } => secrets.values().cloned().collect(),
    }
}

pub fn runs(server: &McpServer) -> String {
    match server {
        McpServer::Command { command, args, .. } => {
            [std::slice::from_ref(command), args].concat().join(" ")
        }
        McpServer::Http { url, .. } => url.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_are_named_for_what_they_are() {
        let name = |typed: &str| read(typed).map(|(name, _)| name);
        assert_eq!(
            name("https://mcp.linear.app/mcp").as_deref(),
            Some("linear")
        );
        assert_eq!(
            name("http://127.0.0.1:47831/mcp").as_deref(),
            Some("server")
        );
        assert_eq!(
            name("http://localhost:3000/mcp").as_deref(),
            Some("localhost")
        );
        assert_eq!(
            name("npx -y @sentry/mcp-server@latest").as_deref(),
            Some("sentry")
        );
        assert_eq!(name("npx -y @acme/tickets").as_deref(), Some("tickets"));
        assert_eq!(
            name("/usr/bin/node /srv/board.mjs").as_deref(),
            Some("board")
        );
        assert_eq!(name("bench-tools --port 1").as_deref(), Some("bench-tools"));
        assert_eq!(name("node tools/bench.js").as_deref(), Some("bench"));
        assert_eq!(name("   "), None);
        assert_eq!(name("sh -c 'left open"), None);
        let (_, server) = read(r#"sh -c "a b" """#).unwrap();
        assert!(matches!(server, McpServer::Command { args, .. } if args == ["-c", "a b", ""]));
    }

    #[test]
    fn a_name_in_use_gets_a_number() {
        let taken = ["linear", "linear-2"];
        let free = |name| free_name(name, |name| taken.contains(&name));
        assert_eq!(free("linear"), "linear-3");
        assert_eq!(free("sentry"), "sentry");
    }
}
