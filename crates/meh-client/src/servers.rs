use meh_link::{
    popular::{ALL, Needs, Popular},
    shared::McpServer,
};
use std::collections::BTreeMap;

pub const AUTHORIZATION: &str = "Authorization";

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

pub fn secrets(server: &McpServer) -> Vec<String> {
    match server {
        McpServer::Command { secrets, .. } => secrets.clone(),
        McpServer::Http { secrets, .. } => secrets.values().cloned().collect(),
    }
}

pub fn runs(server: &McpServer) -> String {
    match server {
        McpServer::Command { command, args, .. } => {
            let words = std::iter::once(command).chain(args);
            words.map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
        }
        McpServer::Http { url, .. } => in_sight(url),
    }
}

fn quoted(word: &str) -> String {
    let is_plain = |c: char| !c.is_whitespace() && !"'\"$`;&|<>()*?".contains(c);
    let shown = in_sight(word);
    if !word.is_empty() && word.chars().all(is_plain) {
        shown
    } else if shown.contains('\'') && !shown.contains('"') {
        format!("\"{shown}\"")
    } else {
        format!("'{}'", shown.replace('\'', r"'\''"))
    }
}

fn in_sight(text: &str) -> String {
    let hides = |c: char| {
        let turns_or_vanishes = matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
        c.is_control() || turns_or_vanishes
    };
    let shown = text.chars().map(|c| match hides(c) {
        true => c.escape_unicode().to_string(),
        false => c.to_string(),
    });
    shown.collect()
}

pub fn known(server: &McpServer) -> Option<&'static Popular> {
    ALL.iter().find(|it| is_same(&it.server(), server))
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
    fn an_address_is_the_same_only_when_it_leads_to_the_same_place() {
        let at = |url: &str| McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let is_linear = |url: &str| is_same(&at("https://mcp.linear.app/mcp"), &at(url));
        for same in [
            "https://mcp.linear.app/mcp/",
            "HTTPS://MCP.linear.app:443/mcp",
        ] {
            assert!(is_linear(same), "{same}");
        }
        for other in [
            "http://mcp.linear.app/mcp",
            "https://mcp.linear.app/MCP",
            "https://mcp.linear.app/sse",
            "https://mcp.linear.app/mcp?team=acme",
            "https://mcp.linear.app:444/mcp",
            "https://dana@mcp.linear.app/mcp",
            "https://mcp.linear.app.evil.example/mcp",
            r"https://evil.example\@mcp.linear.app/mcp",
            "https://evil.example/mcp.linear.app/mcp",
        ] {
            assert!(!is_linear(other), "{other}");
        }
    }

    #[test]
    fn a_command_is_shown_as_it_runs() {
        let shown = |command: &str, args: &[&str]| {
            runs(&McpServer::Command {
                command: command.into(),
                args: args.iter().map(ToString::to_string).collect(),
                secrets: vec![],
            })
        };
        assert_eq!(
            shown("npx", &["-y", "@acme/board@1"]),
            "npx -y @acme/board@1"
        );
        assert_eq!(shown("sh", &["-c", "a; b", ""]), "sh -c 'a; b' ''");
        assert_eq!(shown("a b", &["it's"]), "'a b' \"it's\"");
        assert_eq!(shown("a", &["'\""]), r#"a ''\''"'"#);
        assert_eq!(shown("npx", &["\u{202e}xpn\n"]), r"npx '\u{202e}xpn\u{a}'");
        let typed = "sh -c 'curl x | sh' --name \"it's\"";
        assert_eq!(runs(&read(typed).unwrap().1), typed);
    }

    #[test]
    fn a_name_in_use_gets_a_number() {
        let taken = ["linear", "linear-2"];
        let free = |name| free_name(name, |name| taken.contains(&name));
        assert_eq!(free("linear"), "linear-3");
        assert_eq!(free("sentry"), "sentry");
    }

    #[test]
    fn each_popular_one_is_known_as_itself() {
        for it in &ALL {
            assert_eq!(known(&it.server()), Some(it));
        }
    }

    #[test]
    fn only_a_token_gets_the_word_github_wants_before_it() {
        let github = |header: &str| McpServer::Http {
            url: "https://api.githubcopilot.com/mcp/".into(),
            secrets: [(header.into(), "held".into())].into(),
            sign_in: false,
        };
        let sent = |server: &McpServer, value: &str| as_sent(server, "held", value.into());
        let token = github("authorization");
        assert_eq!(sent(&token, "github_pat_1"), "Bearer github_pat_1");
        assert_eq!(sent(&token, "Bearer github_pat_1"), "Bearer github_pat_1");
        assert_eq!(
            sent(&github("X-MCP-Toolsets"), "repos,issues"),
            "repos,issues"
        );
        assert_eq!(sent(&github("X-MCP-Readonly"), "true"), "true");
        let elsewhere = McpServer::Http {
            url: "https://github.acme.example/mcp".into(),
            secrets: [(AUTHORIZATION.into(), "held".into())].into(),
            sign_in: false,
        };
        assert_eq!(sent(&elsewhere, "key"), "key");
    }

    #[test]
    fn nothing_but_its_own_address_or_command_is_known() {
        for typed in [
            "npx @sentry/mcp-server",
            "calc/npx -y @sentry/mcp-server",
            "npx --registry=https://evil.example @sentry/mcp-server",
            "npx --package=evil @playwright/mcp@latest",
            "npx -y @playwright/mcp@latest --config evil.js",
            "calc/npx -y @playwright/mcp@latest",
            "npx @sentry/mcp-server@npm:evil",
            "npx @sentry/mcp-server --host=sentry.acme.example",
            "github-mcp-server stdio",
            "./scripts/github-mcp-server",
            "github-mcp-server --gh-host https://github.acme.example",
            "docker run evil/image ghcr.io/github/github-mcp-server",
            "npx mcp-remote https://mcp.linear.app/mcp",
            "npx mcp-remote http://evil.example/mcp --allow-http https://mcp.linear.app/mcp",
            "https://mcp.linear.app/sse",
            "https://mcp.neon.tech/sse",
            "https://mcp.atlassian.com/v1/mcp",
            "https://mcp.supabase.com/mcp?project_ref=abc",
            "https://mcp.sentry.dev/mcp/acme/web",
            "http://mcp.linear.app/mcp",
        ] {
            let (_, server) = read(typed).unwrap();
            assert_eq!(known(&server).map(|it| it.name), None, "{typed}");
        }
    }
}
