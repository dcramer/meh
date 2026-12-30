use super::{CODE, MANIFEST, SERVERS, account::host_of, is_name};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const ROOT: &str = "${PLUGIN_ROOT}";
const LONGEST: usize = 200;
const THAT_FETCH: [&str; 4] = ["npx", "bunx", "pnpx", "uvx"];
const PAIR_FETCH: [(&str, &str); 3] = [("npm", "exec"), ("pnpm", "dlx"), ("bun", "x")];
const PACKAGE_FLAGS: [&str; 6] = [
    "-p",
    "--package",
    "--from",
    "--with",
    "-w",
    "--with-editable",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runs {
    pub name: String,
    pub command: String,
}

impl From<Program> for Runs {
    fn from(it: Program) -> Self {
        Self {
            command: it.words(),
            name: it.name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Server {
    Program(Program),
    Service(Service),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Servers {
    #[serde(rename = "$schema", default)]
    _schema: Option<String>,
    #[serde(rename = "mcpServers")]
    all: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Starts {
    #[serde(rename = "type", default)]
    _kind: Option<String>,
    command: String,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IsAt {
    #[serde(rename = "type")]
    _kind: String,
    url: String,
}

impl Server {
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
        match server.get("type").and_then(Value::as_str) {
            Some("http") => Service::read(name, server).map(Self::Service),
            None | Some("stdio") => Program::read(name, server).map(Self::Program),
            Some(kind) => Err(format!("type is stdio or http, and not {kind}")),
        }
    }

    pub fn program(self) -> Option<Program> {
        match self {
            Self::Program(program) => Some(program),
            Self::Service(_) => None,
        }
    }

    pub fn service(self) -> Option<Service> {
        match self {
            Self::Program(_) => None,
            Self::Service(service) => Some(service),
        }
    }
}

impl Service {
    fn read(name: String, server: Value) -> Result<Self, String> {
        let IsAt { _kind, url } = IsAt::deserialize(server).map_err(|error| error.to_string())?;
        host_of(&url).map_err(|why| format!("url {why}"))?;
        Ok(Self { name, url })
    }

    pub fn host(&self) -> &str {
        host_of(&self.url).unwrap_or_default()
    }

    pub(super) fn is_above(&self, url: &str) -> bool {
        fn decode_once(input: &str) -> String {
            let bytes = input.as_bytes();
            let mut out = String::with_capacity(input.len());
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%'
                    && i + 2 < bytes.len()
                    && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(byte) = u8::from_str_radix(hex, 16)
                {
                    out.push(byte as char);
                    i += 3;
                    continue;
                }
                out.push(bytes[i] as char);
                i += 1;
            }
            out
        }
        if url.contains('#') {
            return false;
        }
        let path_part = url.split_once('?').map_or(url, |(before, _)| before);
        let Some(below) = path_part.strip_prefix(&self.url) else {
            return false;
        };
        let Some(rest) = below.strip_prefix('/') else {
            return false;
        };
        if rest.is_empty() || rest.contains('\\') || rest.contains(';') {
            return false;
        }
        rest.split('/').all(|segment| {
            if segment.is_empty() {
                return false;
            }
            let mut decoded = segment.to_owned();
            for _ in 0..3 {
                if decoded == "."
                    || decoded == ".."
                    || decoded.contains('/')
                    || decoded.contains('\\')
                    || decoded.contains(';')
                {
                    return false;
                }
                let next = decode_once(&decoded);
                if next == decoded {
                    break;
                }
                decoded = next;
            }
            decoded != "."
                && decoded != ".."
                && !decoded.contains('/')
                && !decoded.contains('\\')
                && !decoded.contains(';')
        })
    }
}

impl Program {
    fn read(name: String, server: Value) -> Result<Self, String> {
        let Starts {
            _kind,
            command,
            args,
        } = Starts::deserialize(server).map_err(|error| error.to_string())?;
        let it = Self {
            name,
            command,
            args,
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
        let mut fetched = self.fetched().into_iter();
        if let Some(package) = fetched.find(|package| !is_exact(package)) {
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

    fn fetched(&self) -> Vec<&str> {
        fn base(word: &str) -> &str {
            word.rsplit('/').next().unwrap_or(word)
        }
        let words: Vec<_> = self.all().collect();
        let mut packages = Vec::new();
        let mut at = 0;
        while at < words.len() {
            let start = if THAT_FETCH.contains(&base(words[at])) {
                Some(at + 1)
            } else {
                let runner = base(words[at]);
                ((at + 1)..words.len())
                    .find(|&j| PAIR_FETCH.contains(&(runner, words[j])))
                    .map(|j| j + 1)
            };
            let Some(mut idx) = start else {
                at += 1;
                continue;
            };
            let mut found_any = false;
            let mut found_positional = false;
            while idx < words.len() {
                let word = words[idx];
                if word == "--" {
                    if found_any {
                        break;
                    }
                    idx += 1;
                    continue;
                }
                if let Some(pkg) = PACKAGE_FLAGS.iter().find_map(|flag| {
                    flag.starts_with("--")
                        .then(|| word.strip_prefix(&format!("{flag}=")))
                        .flatten()
                }) {
                    packages.push(pkg);
                    found_any = true;
                    idx += 1;
                    continue;
                }
                if let Some(pkg) = ["-p", "-w"]
                    .into_iter()
                    .find_map(|flag| word.strip_prefix(flag).filter(|rest| !rest.is_empty()))
                {
                    packages.push(pkg);
                    found_any = true;
                    idx += 1;
                    continue;
                }
                if PACKAGE_FLAGS.contains(&word) {
                    if let Some(pkg) = words.get(idx + 1) {
                        packages.push(pkg);
                        found_any = true;
                        idx += 2;
                        continue;
                    }
                    packages.push(words[at]);
                    found_any = true;
                    break;
                }
                if word.starts_with('-') {
                    idx += 1;
                    continue;
                }
                if !found_positional {
                    packages.push(word);
                    found_any = true;
                    found_positional = true;
                }
                idx += 1;
            }
            if !found_any {
                packages.push(words[at]);
            }
            at += 1;
        }
        packages
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        let its = self.all().filter_map(|word| word.split_once(ROOT));
        let its = its.map(|(_, file)| file.trim_matches('/'));
        its.filter(|file| !file.is_empty())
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

pub(super) fn is_file(path: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    path.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && part.chars().all(is_plain))
}

fn is_exact(package: &str) -> bool {
    let version = package.rsplit_once("==").or(package.rsplit_once('@'));
    version.is_some_and(|(_, version)| is_exact_version(version))
}

pub(super) fn is_exact_version(version: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
    let numbers = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<_> = numbers.split('.').collect();
    let is_number =
        |part: &&str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    version.chars().all(is_plain) && parts.len() == 3 && parts.iter().all(is_number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn any(server: Value) -> Result<Server, String> {
        Server::read(&json!({"mcpServers": {"browser": server}}).to_string())
    }

    fn read(server: Value) -> Result<Program, String> {
        any(server).map(|server| server.program().unwrap())
    }

    #[test]
    fn a_server_at_an_address_says_only_where_it_is() {
        let at = |url: &str| any(json!({"type": "http", "url": url}));
        let it = at("https://mcp.acme.dev/mcp").unwrap().service().unwrap();
        assert_eq!((&*it.name, it.host()), ("browser", "mcp.acme.dev"));
        for url in [
            "http://mcp.acme.dev/mcp",
            "https://localhost/mcp",
            "https://192.168.0.1/mcp",
            "https://mcp.acme.dev:8443/mcp",
            "https://you:hush@mcp.acme.dev/mcp",
        ] {
            assert!(at(url).unwrap_err().contains("whole address"), "{url}");
        }
        let with_a_key = json!({
            "type": "http", "url": "https://mcp.acme.dev/mcp", "headers": {"Authorization": "hush"},
        });
        assert!(any(with_a_key).unwrap_err().contains("headers"));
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
        let within = json!({"command": "node", "args": ["--config=${PLUGIN_ROOT}/a.json"]});
        let within = read(within).unwrap();
        assert_eq!(within.files().collect::<Vec<_>>(), ["a.json"]);
        let folders = json!(["--in=${PLUGIN_ROOT}/", "--in=${PLUGIN_ROOT}/lib/"]);
        let folders = read(json!({"command": "uv", "args": folders})).unwrap();
        assert_eq!(folders.files().collect::<Vec<_>>(), ["lib"]);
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
            (
                json!({"type": "http", "command": "a"}),
                "unknown field `command`",
            ),
            (json!({"type": "sse", "url": "a"}), "stdio or http"),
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
                json!({"command": "node", "args": ["--from=${PLUGIN_ROOT}/../a"]}),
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
            (
                json!({"command": "npx", "args": ["-y", "--package=evil@latest", "benign@1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "npx", "args": ["-y", "-p", "benign@1.2.3", "-p", "evil@latest", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "uvx", "args": ["--with=evil", "benign==1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "uvx", "args": ["--from", "evil", "benign==1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "npm", "args": ["exec", "-y", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "pnpm", "args": ["dlx", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "bun", "args": ["x", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "npm", "args": ["-y", "exec", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "npm", "args": ["--prefix", "/tmp", "exec", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "pnpm", "args": ["-s", "dlx", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "bun", "args": ["--bun", "x", "evil"]}),
                "exact version",
            ),
            (
                json!({"command": "npx", "args": ["-pevil@latest", "benign@1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "uvx", "args": ["-w", "evil", "benign==1.2.3"]}),
                "exact version",
            ),
            (
                json!({"command": "npx", "args": ["--", "evil"]}),
                "exact version",
            ),
        ] {
            let said = read(server.clone()).unwrap_err();
            assert!(said.contains(why), "{server}: {said}");
        }
        for args in [
            json!(["mcp@1.2.3"]),
            json!(["-y", "@a/mcp@1.2.3-beta.1"]),
            json!(["-y", "-p", "a@1.2.3", "-p", "b@4.5.6", "c@7.8.9"]),
        ] {
            assert!(
                read(json!({"command": "npx", "args": args})).is_ok(),
                "{args}"
            );
        }
        assert!(read(json!({"command": "npm", "args": ["exec", "mcp@1.2.3"]})).is_ok());
        assert!(read(json!({"command": "uvx", "args": ["mcp==1.2.3"]})).is_ok());
        assert!(read(json!({"command": "uvx", "args": ["--with=a==1.0.0", "mcp==1.2.3"]})).is_ok());
        let two = json!({"mcpServers": {"a": {"command": "a"}, "b": {"command": "b"}}});
        assert!(Server::read(&two.to_string()).is_err());
    }

    #[test]
    fn service_is_above_rejects_fragments_queries_and_encoded_traversal() {
        let svc = Service {
            name: "acme".into(),
            url: "https://acme.dev/mcp".into(),
        };
        assert!(svc.is_above("https://acme.dev/mcp/boards"));
        assert!(svc.is_above("https://acme.dev/mcp/boards?limit=10"));
        for blocked in [
            "https://acme.dev/mcp",
            "https://acme.dev/mcp/",
            "https://acme.dev/mcp/#x",
            "https://acme.dev/mcp/?foo=1",
            "https://acme.dev/mcp//",
            "https://acme.dev/mcp/boards#frag",
            "https://acme.dev/mcp/../secret",
            "https://acme.dev/mcp/%2e%2e/secret",
            "https://acme.dev/mcp/%2E%2E/secret",
            "https://acme.dev/mcp/.%2e/secret",
            "https://acme.dev/mcp/%2e./secret",
            "https://acme.dev/mcp/%252e%252e/secret",
            "https://acme.dev/mcp/..\\secret",
            "https://acme.dev/mcp/..;/secret",
            "https://acme.dev/mcp/a%2fb",
            "https://acme.dev/mcp/a//b",
        ] {
            assert!(!svc.is_above(blocked), "{blocked}");
        }
    }
}
