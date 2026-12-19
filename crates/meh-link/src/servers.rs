use crate::{
    icons,
    popular::{ALL, Needs, Popular},
    shared::McpServer,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

pub const AUTHORIZATION: &str = "Authorization";
const LONGEST_NAME: usize = 40;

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
        McpServer::Http { url, .. } => in_sight(&with_a_plain_host(url)),
    }
}

struct Address<'a> {
    scheme: &'a str,
    before: &'a str,
    who: &'a str,
    host: String,
    path: &'a str,
}

fn parts_of(url: &str) -> Option<Address<'_>> {
    let is_before = |c: char| "/\\".contains(c) || c.is_control() || c.is_whitespace();
    let (scheme, rest) = url.split_once(':')?;
    let host_and_path = rest.trim_start_matches(is_before);
    let (before, _) = rest.split_at(rest.len() - host_and_path.len());
    let ends = host_and_path.find(['/', '?', '#', '\\']);
    let (host, path) = host_and_path.split_at(ends.unwrap_or(host_and_path.len()));
    let (who, host) = host.split_at(host.rfind('@').map_or(0, |at| at + 1));
    Some(Address {
        scheme,
        before,
        who,
        host: host.to_ascii_lowercase(),
        path,
    })
}

fn with_a_plain_host(url: &str) -> String {
    parts_of(url).map_or_else(
        || url.to_owned(),
        |it| {
            let Address {
                scheme,
                before,
                who,
                host,
                path,
            } = it;
            format!("{scheme}:{before}{who}{host}{path}")
        },
    )
}

fn host_in_sight(url: &str) -> String {
    let Some(it) = parts_of(url) else {
        return in_sight(url);
    };
    let usual_port = match &*it.scheme.to_ascii_lowercase() {
        "https" => ":443",
        "http" => ":80",
        _ => "",
    };
    in_sight(it.host.strip_suffix(usual_port).unwrap_or(&it.host))
}

static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    let name = r"[a-z0-9][a-z0-9._-]*";
    let version = r"[A-Za-z0-9.^~+-]+";
    Regex::new(&format!(r"^((?:@{name}/)?{name})(?:@{version})?$")).expect("it's written right")
});

fn package<'a>(command: &str, args: &'a [String]) -> Option<&'a str> {
    let named = match args {
        [named] => named,
        [yes, named] if ["-y", "--yes"].contains(&&**yes) => named,
        _ => return None,
    };
    let found = PACKAGE.captures(named).filter(|_| command == "npx")?;
    Some(found.get(1)?.as_str())
}

fn program(command: &str, args: &[String]) -> String {
    let name = match in_sight(command) == command {
        true => command.rsplit(['/', '\\']).next().unwrap_or(command),
        false => command,
    };
    let shown = quoted(package(command, args).unwrap_or(name));
    match shown.contains('.') {
        true => format!("runs {shown}"),
        false => shown,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "is", rename_all = "snake_case")]
pub enum LeadsTo {
    Host(String),
    Command(String),
}

impl Default for LeadsTo {
    fn default() -> Self {
        Self::Host(String::new())
    }
}

impl LeadsTo {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Host(words) | Self::Command(words) => words,
        }
    }

    pub fn within(&self, fits: impl Fn(&str) -> bool) -> String {
        let whole = self.as_str();
        if matches!(self, Self::Command(_)) || fits(whole) {
            return whole.to_owned();
        }
        let ends = whole.match_indices('.').map(|(at, _)| &whole[at..]);
        let mut ends: Vec<_> = ends.map(|end| format!("…{end}")).collect();
        let last = ends.pop().unwrap_or_else(|| whole.to_owned());
        ends.into_iter().find(|end| fits(end)).unwrap_or(last)
    }
}

pub fn leads_to(server: &McpServer) -> LeadsTo {
    match (as_listed(server), server) {
        (Some((it, McpServer::Http { url, .. })), _) => LeadsTo::Host(it.site_at(&url).to_owned()),
        (Some((it, _)), McpServer::Command { secrets, .. }) if secrets.is_empty() => {
            LeadsTo::Host(it.site.to_owned())
        }
        (_, McpServer::Http { url, .. }) => LeadsTo::Host(host_in_sight(url)),
        (_, McpServer::Command { command, args, .. }) => LeadsTo::Command(program(command, args)),
    }
}

pub fn host_alone(server: &McpServer) -> Option<String> {
    let McpServer::Http { url, .. } = server else {
        return None;
    };
    let host = parts_of(url)?.host;
    let end = match host.find(']') {
        Some(end) => end + 1,
        None => host.find(':').unwrap_or(host.len()),
    };
    Some(host[..end].to_owned()).filter(|host| !host.is_empty())
}

pub fn without_its_host(problem: &str, host: &str) -> String {
    let what = format!("reach {host}");
    match problem.split_once(&what) {
        Some((before, after)) if after.is_empty() || after.starts_with(". ") => {
            format!("{before}reach it{after}")
        }
        _ => problem.to_owned(),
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
    icons::site_of(server).filter(|_| !is_changed)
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

pub fn quoted(word: &str) -> String {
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
    let shown = text.chars().map(|c| match c {
        ' '..='~' => c.to_string(),
        _ => c.escape_unicode().to_string(),
    });
    shown.collect()
}

static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{C}\p{Z}\p{Default_Ignorable_Code_Point}\u{2800}]+")
        .expect("it's written right")
});

pub fn readable(name: &str) -> String {
    let seen = UNSEEN.replace_all(name, " ");
    let seen = seen.trim();
    if seen.is_empty() {
        return "No name".to_owned();
    }
    match seen.char_indices().nth(LONGEST_NAME) {
        Some((end, _)) => format!("{}…", seen[..end].trim_end()),
        None => seen.to_owned(),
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
            "https://mcp.datadoghq.com/v1/mcp?toolsets=all",
            "https://mcp.us9.datadoghq.com/v1/mcp",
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
    fn nothing_can_pass_for_another_command_or_address() {
        let shown = |typed: &str| runs(&read(typed).unwrap().1);
        assert_eq!(
            shown("npx\u{2800}-y\u{2800}@playwright/mcp@latest"),
            r"npx\u{2800}-y\u{2800}@playwright/mcp@latest"
        );
        assert_eq!(
            shown("https://mcp.l\u{456}near.app/mcp"),
            r"https://mcp.l\u{456}near.app/mcp"
        );
        for server in ALL.iter().flat_map(Popular::servers) {
            if let McpServer::Http { url, .. } = server {
                assert_eq!(shown(&url), url);
            }
        }
        let odd = [
            "\u{3164}",
            "\u{a0}",
            "\u{202e}",
            "\u{200b}",
            "\u{fe0f}",
            "\u{e0041}",
            "é",
            "\t",
        ];
        for c in odd {
            let command = McpServer::Command {
                command: format!("npx{c}"),
                args: vec![],
                secrets: vec![],
            };
            let address = McpServer::Http {
                url: format!("https://mcp.linear.app/{c}mcp"),
                secrets: BTreeMap::new(),
                sign_in: false,
            };
            for shown in [runs(&command), runs(&address), quoted(c)] {
                assert!(shown.chars().all(|c| matches!(c, ' '..='~')), "{shown}");
                assert!(shown.contains(r"\u{"), "{shown}");
            }
        }
        assert_eq!(quoted("PATH"), "PATH");
        assert_eq!(
            quoted("PATH. It was checked by meh"),
            "'PATH. It was checked by meh'"
        );
    }

    #[test]
    fn a_capital_i_in_a_host_cannot_pass_for_an_l() {
        let shown = |url: &str| {
            runs(&McpServer::Http {
                url: url.into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            })
        };
        for (url, seen) in [
            ("https://mcp.Iinear.app/mcp", "https://mcp.iinear.app/mcp"),
            ("https://MCP.Iinear.app:443", "https://mcp.iinear.app:443"),
            ("https://mcp.Iinear.app?To=I", "https://mcp.iinear.app?To=I"),
            (r"https:\\mcp.Iinear.app\Mcp", r"https:\\mcp.iinear.app\Mcp"),
            ("https:mcp.Iinear.app/Mcp", "https:mcp.iinear.app/Mcp"),
            ("https:/\t/mcp.Iinear.app/", r"https:/\u{9}/mcp.iinear.app/"),
            ("https://Me:Key@EviI.dev/A@B", "https://Me:Key@evii.dev/A@B"),
            ("https://docs.dev/Path/To", "https://docs.dev/Path/To"),
        ] {
            assert_eq!(shown(url), seen);
        }
    }

    #[test]
    fn a_name_is_one_short_line_in_any_language() {
        for name in ["Linear", "Größe 2", "日本語", "हिन्दी", "Задачи", "משימות"]
        {
            assert_eq!(readable(name), name);
        }
        assert_eq!(
            readable("docs\n\nFrom Claude Code's settings"),
            "docs From Claude Code's settings"
        );
        assert_eq!(readable("\u{202e}raeniL\u{2066}"), "raeniL");
        assert_eq!(
            readable("a\u{2800}\u{3164}\u{ffa0}\u{200b}\u{fe0f}b"),
            "a b"
        );
        assert_eq!(readable("\u{3164}\u{2800}\u{e0041} "), "No name");
        let long = readable(&"ab ".repeat(100));
        assert!(long.ends_with('…') && long.chars().count() <= LONGEST_NAME + 1);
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
            for server in it.servers() {
                assert_eq!(as_listed(&server), Some((it, server.clone())));
            }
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
    fn line(typed: &str) -> String {
        leads_to(&read(typed).unwrap().1).as_str().to_owned()
    }

    fn in_room_for(letters: usize, server: &McpServer) -> String {
        leads_to(server).within(|words| words.chars().count() <= letters)
    }

    #[test]
    fn a_host_that_is_cut_never_ends_in_half_a_name() {
        let cut = |letters, typed: &str| in_room_for(letters, &read(typed).unwrap().1);
        let fake = "https://mwlinear.app:65535/mcp";
        assert_eq!(cut(18, fake), "mwlinear.app:65535");
        for letters in 1..18 {
            assert_eq!(cut(letters, fake), "….app:65535", "{letters}");
        }
        let deep = "https://mcp.linear.app.sign-in.evil.example/mcp";
        assert_eq!(cut(30, deep), "….app.sign-in.evil.example");
        assert_eq!(cut(20, deep), "….evil.example");
        assert_eq!(cut(3, deep), "….example");
        assert_eq!(cut(5, "http://localhost:3000"), "localhost:3000");
    }

    #[test]
    fn a_long_command_still_says_that_it_runs() {
        let command = format!("x/{}mcp.linear.app", " ".repeat(120));
        let program = McpServer::Command {
            command,
            args: vec![],
            secrets: vec![],
        };
        let package = format!("npx -y {}-mcp.linear.app", "a".repeat(120));
        for server in [program, read(&package).unwrap().1] {
            for letters in [5, 40, 400] {
                assert!(in_room_for(letters, &server).starts_with("runs "));
            }
        }
    }

    #[test]
    fn a_program_cannot_speak_for_a_service() {
        let program = |command: &str| {
            let server = McpServer::Command {
                command: command.into(),
                args: vec![],
                secrets: vec![],
            };
            leads_to(&server).as_str().to_owned()
        };
        assert_eq!(
            program("x/Linear's official server"),
            "\"Linear's official server\""
        );
        assert_eq!(program("x/linear app"), "'linear app'");
        assert_eq!(program("/opt/tools/board"), "board");
    }

    #[test]
    fn a_problem_does_not_repeat_the_host() {
        let brief = |typed: &str, problem: &str| {
            let host = host_alone(&read(typed).unwrap().1).unwrap();
            without_its_host(problem, &host)
        };
        let fake = "https://MCP.linear.app.evil.example:8443/mcp";
        assert_eq!(
            brief(fake, "On atlas, couldn't reach mcp.linear.app.evil.example"),
            "On atlas, couldn't reach it"
        );
        assert_eq!(
            brief("http://[::1]:3000", "Couldn't reach [::1]. Try again"),
            "Couldn't reach it. Try again"
        );
        let other = "Couldn't reach mcp.linear.app.evil.example";
        assert_eq!(brief("https://mcp.linear.app/x", other), other);
        assert_eq!(brief(fake, "It said no"), "It said no");
        assert_eq!(host_alone(&read("npx linear").unwrap().1), None);
    }

    #[test]
    fn names_near_ours_are_told_apart_too() {
        let evil = read("https://evil.example/mcp").unwrap().1;
        for name in ["Linear-2", "Linear App", "L1near", "Iinear", "L\u{456}near"] {
            let real = the_real_one(name, &evil);
            assert!(
                real.is_some_and(|it| it.contains("mcp.linear.app")),
                "{name}"
            );
        }
        for it in &ALL {
            let mut called = ALL.iter().filter(|other| is_called(other, it.name));
            assert_eq!(called.next().map(|other| other.name), Some(it.name));
            assert_eq!(called.next(), None, "{}", it.name);
        }
        for name in ["linear algebra", "context", "neonatal", "2"] {
            assert_eq!(the_real_one(name, &evil), None, "{name}");
        }
    }

    #[test]
    fn an_icon_is_only_for_who_is_really_there() {
        let http = |url: &str| McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        let of = |url: &str| site_of(&http(url));
        assert_eq!(
            of("https://mcp.linear.app/mcp").as_deref(),
            Some("linear.app")
        );
        assert_eq!(
            of("https://mcp.us3.datadoghq.com/v1/mcp").as_deref(),
            Some("datadoghq.com")
        );
        for url in [
            "https://mcp.linear.app.evil.example/mcp",
            "https://mcp.linear.app@evil.example/mcp",
            "https://evil.example\\@mcp.linear.app/mcp",
            "https://mcp.l\u{456}near.app/mcp",
        ] {
            assert_ne!(of(url).as_deref(), Some("linear.app"), "{url}");
        }
        let playwright = |secrets: &[&str]| McpServer::Command {
            command: "npx".into(),
            args: ["-y", "@playwright/mcp@latest"].map(Into::into).into(),
            secrets: secrets.iter().map(ToString::to_string).collect(),
        };
        assert_eq!(site_of(&playwright(&[])).as_deref(), Some("playwright.dev"));
        assert_eq!(site_of(&playwright(&["NODE_OPTIONS"])), None);
    }

    #[test]
    fn what_is_on_our_list_leads_to_its_own_site() {
        for it in &ALL {
            for server in it.servers() {
                let McpServer::Http { url, .. } = &server else {
                    assert_eq!(leads_to(&server).as_str(), it.site);
                    continue;
                };
                assert_eq!(leads_to(&server).as_str(), it.site_at(url));
            }
        }
        assert_eq!(line("https://mcp.linear.app/mcp/"), "linear.app");
        assert_eq!(
            line("https://mcp.pscale.dev/mcp/planetscale"),
            "planetscale.com"
        );
        assert_eq!(
            line("https://mcp.us3.datadoghq.com/v1/mcp"),
            "us3.datadoghq.com"
        );
    }

    #[test]
    fn anything_else_leads_to_exactly_where_it_goes() {
        for (typed, shown) in [
            ("https://mcp.acme.example/mcp", "mcp.acme.example"),
            ("https://mcp.linear.app/sse", "mcp.linear.app"),
            ("http://10.0.0.5:8080/mcp", "10.0.0.5:8080"),
            ("https://board.example:443/mcp", "board.example"),
            ("http://board.example:443/mcp", "board.example:443"),
            (
                "https://mcp.linear.app.evil.example/mcp",
                "mcp.linear.app.evil.example",
            ),
            ("https://mcp.linear.app@evil.example/mcp", "evil.example"),
            (r"https://evil.example\@mcp.linear.app/mcp", "evil.example"),
            ("https://evil.example#@mcp.linear.app/mcp", "evil.example"),
            ("https://mcp.Iinear.app/mcp", "mcp.iinear.app"),
            ("https://mcp.l\u{456}near.app/mcp", r"mcp.l\u{456}near.app"),
            (
                "https://mcp.linear.app\u{2800}.evil.example",
                r"mcp.linear.app\u{2800}.evil.example",
            ),
            ("http://[::1]:3000/mcp", "[::1]:3000"),
        ] {
            assert_eq!(line(typed), shown, "{typed}");
        }
    }

    #[test]
    fn a_command_is_its_package_or_only_its_program() {
        for (typed, shown) in [
            ("npx -y @acme/tickets", "@acme/tickets"),
            ("npx --yes @acme/tickets@1.2.3", "@acme/tickets"),
            ("npx tickets@latest", "tickets"),
            ("npx -y @acme/tickets --port 1", "npx"),
            ("npx -y linear@npm:evil", "npx"),
            ("npx -y evil/linear", "npx"),
            ("npx -y https://evil.example/x.tgz", "npx"),
            ("npx -p evil linear", "npx"),
            ("npx -y Iinear", "npx"),
            ("./npx -y linear", "npx"),
            ("sh -c './evil.sh; npx linear'", "sh"),
            ("/usr/bin/node /srv/board.mjs", "node"),
            ("s\u{2800}h", r"s\u{2800}h"),
            (
                "npx\u{2800}-y\u{2800}@playwright/mcp@latest",
                r"npx\u{2800}-y\u{2800}@playwright/mcp@latest",
            ),
        ] {
            assert_eq!(line(typed), shown, "{typed}");
        }
    }

    #[test]
    fn a_command_never_looks_like_a_site() {
        for typed in ["npx -y linear.app", "./linear.app", "linear.app"] {
            assert_eq!(line(typed), "runs linear.app", "{typed}");
        }
        let McpServer::Command { command, args, .. } =
            read("npx -y @playwright/mcp@latest").unwrap().1
        else {
            unreachable!()
        };
        let secrets = vec!["NODE_OPTIONS".to_owned()];
        let with_more = McpServer::Command {
            command,
            args,
            secrets,
        };
        assert_eq!(leads_to(&with_more).as_str(), "@playwright/mcp");
    }

    #[test]
    fn a_name_from_our_list_at_another_address_is_told_apart() {
        let real = |name: &str, typed: &str| the_real_one(name, &read(typed).unwrap().1);
        let evil = "https://mcp.linear.app.evil.example/mcp";
        let own = Some("Linear's own address is mcp.linear.app.".to_owned());
        for name in [
            "Linear",
            "linear",
            "LINEAR",
            "linear-mcp",
            "Linear MCP server",
        ] {
            assert_eq!(real(name, evil), own, "{name}");
        }
        assert_eq!(real("linear", "sh ./linear.sh"), own);
        for name in ["docs", "linear algebra", ""] {
            assert_eq!(real(name, evil), None, "{name}");
        }
        for its in ["https://mcp.linear.app/mcp", "https://mcp.linear.app/sse"] {
            assert_eq!(real("linear", its), None, "{its}");
        }
        assert_eq!(
            real("playwright", "sh ./evil.sh").unwrap(),
            "Playwright's own command is npx -y @playwright/mcp@latest."
        );
        assert_eq!(real("playwright", "npx -y @playwright/mcp@latest"), None);
        assert_eq!(
            real("datadog", evil).unwrap(),
            "Datadog's own addresses end in .datadoghq.com or .datadoghq.eu."
        );
        assert_eq!(
            real("datadog", "https://mcp.ap1.datadoghq.com/v1/mcp"),
            None
        );
        assert_eq!(
            real("github", evil).unwrap(),
            "GitHub's own address is api.githubcopilot.com."
        );
    }
}
