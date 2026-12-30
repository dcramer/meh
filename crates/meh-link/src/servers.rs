use crate::{shared::McpServer, text_sanitize::on_one_line};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub const AUTHORIZATION: &str = "Authorization";
const LONGEST_NAME: usize = 40;

pub use meh_mcp_server::{
    McpError,
    built_in::{
        ARTIFACTS, AUTOMATIONS, BUILT_IN_SERVERS, BuiltInServer, BuiltInServerKind, CONNECTORS,
        CONNECTORS_BEFORE, InProcessServer, MEH, SPACES, built_in_server, in_process_server,
        in_process_servers, is_built_in_server, is_eager_mcp_server, is_reserved_plain_name,
        is_reserved_server_name, is_telemetry_built_in_tool, parse_prefixed_tool, reserved_names,
    },
    negotiate_protocol_version,
};

pub fn plain_name(name: &str) -> String {
    let plain = |c: char| match c {
        c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => c,
        _ => '-',
    };
    let name: String = name.chars().map(plain).collect();
    if is_reserved_plain_name(&name) {
        format!("{name}-server")
    } else {
        name
    }
}

pub fn beside_ours(name: &str) -> String {
    let name = plain_name(name);
    if is_reserved_server_name(&name) {
        format!("{name}-server")
    } else {
        name
    }
}

pub fn as_agents_know(name: &str) -> String {
    plain_name(name).to_ascii_lowercase()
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

pub fn host_in_sight(url: &str) -> String {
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

pub fn after_its_host(url: &str) -> &str {
    parts_of(url).map_or("", |it| it.path)
}

static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    let name = r"[a-z0-9][a-z0-9._-]*";
    let version = r"[A-Za-z0-9.^~+-]+";
    Regex::new(&format!(r"^((?:@{name}/)?{name})(?:@{version})?$")).expect("it's written right")
});

pub fn package<'a>(command: &str, args: &'a [String]) -> Option<&'a str> {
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
    pub fn just_as_it_is(server: &McpServer) -> Self {
        match server {
            McpServer::Http { url, .. } => Self::Host(host_in_sight(url)),
            McpServer::Command { command, args, .. } => Self::Command(program(command, args)),
        }
    }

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

pub fn readable(name: &str) -> String {
    let seen = on_one_line(name);
    if seen.is_empty() {
        return "No name".to_owned();
    }
    match seen.char_indices().nth(LONGEST_NAME) {
        Some((end, _)) => format!("{}…", seen[..end].trim_end()),
        None => seen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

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
    fn names_are_ones_agents_take() {
        assert_eq!(plain_name("Acme bench.tools"), "Acme-bench-tools");
        for ours in reserved_names() {
            assert_eq!(beside_ours(ours), format!("{ours}-server"));
        }
        assert_eq!(plain_name("meh_connectors"), "meh_connectors");
        assert_eq!(plain_name("meh_spaces"), "meh_spaces-server");
        assert_eq!(plain_name("meh_artifacts"), "meh_artifacts-server");
        assert_eq!(as_agents_know("Acme bench"), as_agents_know("acme-Bench"));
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
}
