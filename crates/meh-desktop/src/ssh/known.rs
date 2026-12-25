use super::is_host;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

const FOR_GIT: [&str; 8] = [
    "github.com",
    "gitlab.com",
    "bitbucket.org",
    "codeberg.org",
    "git.sr.ht",
    "dev.azure.com",
    "visualstudio.com",
    "aur.archlinux.org",
];

type Scope = Vec<Vec<String>>;

#[derive(Default)]
struct Config {
    named: Vec<(Scope, String)>,
    users: Vec<(Scope, String)>,
    addresses: Vec<(Scope, String)>,
}

pub fn known_hosts() -> Vec<String> {
    std::env::home_dir().map_or_else(Vec::new, |home| known_from(&home))
}

fn known_from(home: &Path) -> Vec<String> {
    let mut config = Config::default();
    let file = home.join(".ssh").join("config");
    config.read(home, &file, &vec![], &mut vec![]);
    let mut known: Vec<String> = vec![];
    for (scope, name) in &config.named {
        if covers(scope, name) && config.is_a_server(name) && !known.contains(name) {
            known.push(name.clone());
        }
    }
    known
}

impl Config {
    fn read(&mut self, home: &Path, file: &Path, within: &Scope, open: &mut Vec<PathBuf>) {
        if open.iter().any(|it| it == file) || !file.is_file() {
            return;
        }
        let Ok(content) = fs::read(file) else { return };
        let content = String::from_utf8_lossy(&content);
        open.push(file.to_owned());
        let mut scope = within.clone();
        for line in content.trim_start_matches('\u{feff}').lines() {
            let (keyword, values) = split(line);
            match keyword.to_ascii_lowercase().as_str() {
                "host" => {
                    scope = [within.clone(), vec![values.clone()]].concat();
                    let names = values.into_iter().filter(|name| is_a_name(name));
                    self.named.extend(names.map(|name| (scope.clone(), name)));
                }
                "match" => {
                    let is_for_all =
                        matches!(&values[..], [all] if all.eq_ignore_ascii_case("all"));
                    let whom = if is_for_all { vec!["*".into()] } else { vec![] };
                    scope = [within.clone(), vec![whom]].concat();
                }
                "include" => {
                    for file in values.iter().flat_map(|path| included(home, path)) {
                        self.read(home, &file, &scope, open);
                    }
                }
                "user" => {
                    let user = values.into_iter().next();
                    self.users.extend(user.map(|user| (scope.clone(), user)));
                }
                "hostname" => {
                    let address = values.into_iter().next();
                    self.addresses
                        .extend(address.map(|address| (scope.clone(), address)));
                }
                _ => {}
            }
        }
        open.pop();
    }

    fn is_a_server(&self, name: &str) -> bool {
        let address = first_for(name, &self.addresses).unwrap_or("%h");
        let address = address.replace("%h", name).to_ascii_lowercase();
        let is_for_git = FOR_GIT.iter().any(|git| {
            let before = address.strip_suffix(git);
            before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
        });
        !is_for_git && !matches!(first_for(name, &self.users), Some("git" | "root"))
    }
}

fn first_for<'a>(name: &str, settings: &'a [(Scope, String)]) -> Option<&'a str> {
    let mut its = settings.iter().filter(|(scope, _)| covers(scope, name));
    its.next().map(|(_, value)| value.as_str())
}

fn covers(scope: &Scope, name: &str) -> bool {
    scope.iter().all(|patterns| {
        let but = patterns.iter().filter_map(|it| it.strip_prefix('!'));
        let mut only = patterns.iter().filter(|it| !it.starts_with('!'));
        !but.into_iter().any(|it| fits(it, name)) && only.any(|it| fits(it, name))
    })
}

fn is_a_name(name: &str) -> bool {
    is_host(name) && !name.contains(['*', '?', '!'])
}

fn fits(pattern: &str, name: &str) -> bool {
    let Some(first) = pattern.chars().next() else {
        return name.is_empty();
    };
    let pattern = &pattern[first.len_utf8()..];
    let mut rest = name.chars();
    match first {
        '*' => {
            let mut starts = name.char_indices().map(|(at, _)| at).chain([name.len()]);
            starts.any(|at| fits(pattern, &name[at..]))
        }
        '?' => rest.next().is_some() && fits(pattern, rest.as_str()),
        _ => rest.next() == Some(first) && fits(pattern, rest.as_str()),
    }
}

fn split(line: &str) -> (&str, Vec<String>) {
    let line = line.trim();
    let ends = line.find(|c: char| c.is_whitespace() || c == '=');
    let (keyword, rest) = line.split_at(ends.unwrap_or(line.len()));
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let (mut values, mut value, mut quote) = (vec![], None::<String>, None);
    for c in rest.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => value.get_or_insert_default().push(c),
            None if c == '#' && value.is_none() => break,
            None if c.is_whitespace() => values.extend(value.take()),
            None if matches!(c, '"' | '\'') => {
                value.get_or_insert_default();
                quote = Some(c);
            }
            None => value.get_or_insert_default().push(c),
        }
    }
    values.extend(value);
    (keyword, values)
}

fn included(home: &Path, path: &str) -> Vec<PathBuf> {
    let path = match path.strip_prefix("~/") {
        Some(path) => home.join(path),
        None => home.join(".ssh").join(path),
    };
    let mut found = vec![PathBuf::new()];
    for part in path.components() {
        let pattern = match part {
            Component::Normal(name) => name.to_str().filter(|name| name.contains(['*', '?'])),
            _ => None,
        };
        match pattern {
            Some(pattern) => found = found.iter().flat_map(|it| inside(it, pattern)).collect(),
            None => found.iter_mut().for_each(|it| it.push(part)),
        }
    }
    found
}

fn inside(folder: &Path, pattern: &str) -> Vec<PathBuf> {
    let there = fs::read_dir(folder).into_iter().flatten().flatten();
    let shows = |name: &str| pattern.starts_with('.') || !name.starts_with('.');
    let mut found: Vec<_> = there
        .filter(|it| {
            let name = it.file_name();
            name.to_str()
                .is_some_and(|name| shows(name) && fits(pattern, name))
        })
        .map(|it| it.path())
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::known_from;
    use meh_testing::Folder;

    fn known(files: &[(&str, &str)]) -> Vec<String> {
        let home = Folder::new();
        for (file, content) in files {
            home.write(file, content);
        }
        known_from(&home)
    }

    fn in_config(config: &str) -> Vec<String> {
        known(&[(".ssh/config", config)])
    }

    #[test]
    fn it_offers_the_names_someone_gave_in_their_order() {
        let config = "\
            # Host old\n\
            Host forge atlas\n  HostName 192.0.2.4\n\
            host=\"build-box\" # the fast one\r\n\
            HOST atlas lab-??\n\
            Host *\n  User sam\n";
        assert_eq!(in_config(config), ["forge", "atlas", "build-box"]);
        assert!(known(&[]).is_empty());
        assert!(in_config("Host -oProxyCommand=x\nHost !atlas *\n").is_empty());
    }

    #[test]
    fn it_leaves_out_git_hosts_and_whats_signed_in_to_as_root() {
        let config = "\
            Host github.com work\n  HostName ssh.github.com\n\
            Host ours\n  User git\n\
            Host gitlab.com\n\
            Host mygithub.com\n\
            Host bare old\n  User root\n\
            Host forge\n  User sam\n  User root\n\
            Host * !atlas !mygithub.com\n  User root\n\
            Host atlas build-box\n";
        assert_eq!(in_config(config), ["mygithub.com", "forge", "atlas"]);
        assert_eq!(
            in_config("Host bitbucket\n  HostName %h.org\nHost lab\n"),
            ["lab"]
        );
    }

    #[test]
    fn what_applies_only_sometimes_leaves_nothing_out() {
        let config = "\
            Host atlas\nMatch host atlas exec true\n  User root\n\
            Host forge\nMatch all\n  User root\n";
        assert!(in_config(config).is_empty());
        let config = "Host atlas\nMatch host atlas\n  User root\n";
        assert_eq!(in_config(config), ["atlas"]);
    }

    #[test]
    fn it_reads_what_the_config_includes() {
        let files = [
            (
                ".ssh/config",
                "Include work/*.conf ~/more/hosts nothing\nInclude config\nHost forge\n",
            ),
            (".ssh/work/b.conf", "Host b-box\n"),
            (".ssh/work/a.conf", "Host a-box\nInclude ../config\n"),
            (".ssh/work/.c.conf", "Host hidden\n"),
            (".ssh/work/d.old", "Host old\n"),
            ("more/hosts", "Host atlas\n  User sam\n"),
        ];
        assert_eq!(known(&files), ["a-box", "b-box", "atlas", "forge"]);
    }

    #[test]
    fn what_a_block_includes_counts_only_for_that_block() {
        let files = [
            (
                ".ssh/config",
                "Host atlas\n  Include servers\nHost *\n  Include all\n",
            ),
            (".ssh/servers", "User root\nHost atlas forge\n"),
            (".ssh/all", "Host build-box\n"),
        ];
        assert_eq!(known(&files), ["build-box"]);
    }
}
