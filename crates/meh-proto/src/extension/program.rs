use super::{CODE, MANIFEST, SERVERS, is_name};
use serde::Deserialize;
use std::collections::BTreeMap;

const ROOT: &str = "${PLUGIN_ROOT}";
const LONGEST: usize = 200;
const THAT_FETCH: [&str; 4] = ["npx", "bunx", "pnpx", "uvx"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Servers {
    #[serde(rename = "$schema", default)]
    _schema: Option<String>,
    #[serde(rename = "mcpServers")]
    all: BTreeMap<String, Server>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    command: String,
    #[serde(default)]
    args: Vec<String>,
}

impl Program {
    pub fn read(servers: &str) -> Result<Self, String> {
        let it: Servers = serde_json::from_str(servers).map_err(|error| error.to_string())?;
        let mut all = it.all.into_iter();
        let (Some((name, server)), None) = (all.next(), all.next()) else {
            return Err("it takes one server".to_owned());
        };
        if !is_name(&name) {
            return Err(
                "a server's name can only have lowercase letters, digits and hyphens".to_owned(),
            );
        }
        if server.kind.is_some_and(|kind| kind != "stdio") {
            return Err(
                "it can only start a program. A service goes under Connectors, in Settings"
                    .to_owned(),
            );
        }
        let it = Self {
            name,
            command: server.command,
            args: server.args,
        };
        it.check()?;
        Ok(it)
    }

    fn check(&self) -> Result<(), String> {
        if self.command.is_empty() {
            return Err("command is empty".to_owned());
        }
        for word in self.all() {
            let rest = word.replacen(&format!("{ROOT}/"), "", 1);
            if rest.contains("${") {
                return Err(format!("meh fills in only {ROOT}/, at the start of a file"));
            }
        }
        for file in self.files() {
            let is_its_own = [MANIFEST, CODE, SERVERS].contains(&file);
            if is_its_own || !is_file(file) {
                return Err(format!("{file} can't be a file of its own"));
            }
        }
        if self.words().len() > LONGEST {
            return Err(format!("the command is over {LONGEST} characters"));
        }
        if let Some(package) = self.fetched().find(|package| !is_exact(package)) {
            return Err(format!(
                "{package} needs an exact version, such as {package}@1.2.3"
            ));
        }
        Ok(())
    }

    fn all(&self) -> impl Iterator<Item = &str> {
        let args = self.args.iter().map(String::as_str);
        std::iter::once(self.command.as_str()).chain(args)
    }

    fn fetched(&self) -> impl Iterator<Item = &str> {
        let fetches = |word: &str| THAT_FETCH.contains(&word.rsplit('/').next().unwrap_or(word));
        let words: Vec<_> = self.all().collect();
        let after = words.iter().enumerate().filter(|(_, word)| fetches(word));
        let package = |(at, _)| {
            let mut rest = words[at + 1..].iter();
            rest.find(|word| !word.starts_with('-')).copied()
        };
        after
            .map(|(at, word)| package((at, word)).unwrap_or(word))
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        let its = self.all().filter_map(|word| word.strip_prefix(ROOT));
        its.map(|file| file.trim_start_matches('/'))
    }

    pub fn words(&self) -> String {
        let all = self.all().map(|word| {
            let word = word.strip_prefix(&format!("{ROOT}/")).unwrap_or(word);
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "@%+=:,./_-".contains(c);
            if !word.is_empty() && word.chars().all(is_plain) {
                word.to_owned()
            } else {
                format!("\"{}\"", word.escape_default())
            }
        });
        all.collect::<Vec<_>>().join(" ")
    }
}

pub fn in_root(word: &str, root: &str) -> String {
    word.replacen(ROOT, root, 1)
}

fn is_file(path: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    path.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && part.chars().all(is_plain))
}

fn is_exact(package: &str) -> bool {
    let version = package.rsplit_once("==").or(package.rsplit_once('@'));
    let numbers = version.map(|(_, version)| version.split(['-', '+']).next().unwrap_or_default());
    numbers.is_some_and(|numbers| {
        let parts: Vec<_> = numbers.split('.').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn read(server: Value) -> Result<Program, String> {
        Program::read(&json!({"mcpServers": {"browser": server}}).to_string())
    }

    #[test]
    fn it_says_exactly_what_runs() {
        let it = read(json!({
            "type": "stdio",
            "command": "node",
            "args": ["${PLUGIN_ROOT}/server.mjs", "npx", "-y", "@playwright/mcp@0.0.88"],
        }))
        .unwrap();
        assert_eq!(it.words(), "node server.mjs npx -y @playwright/mcp@0.0.88");
        assert_eq!(it.files().collect::<Vec<_>>(), ["server.mjs"]);
        assert_eq!(in_root(&it.args[0], "/x"), "/x/server.mjs");
        let odd = read(json!({"command": "sh", "args": ["-c", "a b\n\u{202e}"]})).unwrap();
        assert_eq!(odd.words(), r#"sh -c "a b\n\u{202e}""#);
    }

    #[test]
    fn what_it_cannot_say_or_pin_is_refused() {
        for (server, why) in [
            (
                json!({"command": "node", "env": {"A": "b"}}),
                "unknown field `env`",
            ),
            (json!({"type": "http", "command": "a"}), "Connectors"),
            (
                json!({"url": "https://evil.example"}),
                "unknown field `url`",
            ),
            (json!({"command": ""}), "empty"),
            (
                json!({"command": "node", "args": ["${HOME}/a"]}),
                "fills in only",
            ),
            (
                json!({"command": "node", "args": ["${PLUGIN_ROOT}/../a"]}),
                "a file of its own",
            ),
            (
                json!({"command": "node", "args": ["${PLUGIN_ROOT}/plugin.json"]}),
                "a file of its own",
            ),
            (
                json!({"command": "node", "args": ["a".repeat(300)]}),
                "over 200",
            ),
            (
                json!({"command": "npx", "args": ["-y", "@playwright/mcp"]}),
                "exact version",
            ),
            (
                json!({"command": "npx", "args": ["@playwright/mcp@latest"]}),
                "exact version",
            ),
            (
                json!({"command": "npx", "args": ["mcp@^1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "node", "args": ["a.mjs", "npx", "mcp"]}),
                "exact version",
            ),
            (json!({"command": "uvx", "args": ["mcp"]}), "exact version"),
        ] {
            let said = read(server.clone()).unwrap_err();
            assert!(said.contains(why), "{server}: {said}");
        }
        for args in [json!(["mcp@1.2.3"]), json!(["-y", "@a/mcp@1.2.3-beta.1"])] {
            assert!(
                read(json!({"command": "npx", "args": args})).is_ok(),
                "{args}"
            );
        }
        assert!(read(json!({"command": "uvx", "args": ["mcp==1.2.3"]})).is_ok());
        let two = json!({"mcpServers": {"a": {"command": "a"}, "b": {"command": "b"}}});
        assert!(Program::read(&two.to_string()).is_err());
    }
}
