use super::is_host;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

const GIT_HOSTS: [&str; 8] = [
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
struct SshConfig {
    hosts: Vec<(Scope, String)>,
    users: Vec<(Scope, String)>,
    hostnames: Vec<(Scope, String)>,
}

pub fn configured_hosts() -> Vec<String> {
    std::env::home_dir().map_or_else(Vec::new, |home| read_hosts(&home))
}

fn read_hosts(home: &Path) -> Vec<String> {
    let mut config = SshConfig::default();
    let file = home.join(".ssh").join("config");
    config.read(home, &file, &vec![], &mut vec![]);
    let mut hosts: Vec<String> = vec![];
    for (scope, name) in &config.hosts {
        if scope_matches(scope, name) && config.is_server(name) && !hosts.contains(name) {
            hosts.push(name.clone());
        }
    }
    hosts
}

impl SshConfig {
    fn read(
        &mut self,
        home: &Path,
        file: &Path,
        parent_scope: &Scope,
        open_files: &mut Vec<PathBuf>,
    ) {
        if open_files.iter().any(|it| it == file) || !file.is_file() {
            return;
        }
        let Ok(content) = fs::read(file) else { return };
        let content = String::from_utf8_lossy(&content);
        open_files.push(file.to_owned());
        let mut scope = parent_scope.clone();
        for line in content.trim_start_matches('\u{feff}').lines() {
            let (keyword, values) = parse_line(line);
            match keyword.to_ascii_lowercase().as_str() {
                "host" => {
                    scope = [parent_scope.clone(), vec![values.clone()]].concat();
                    let names = values.into_iter().filter(|name| is_concrete_name(name));
                    self.hosts.extend(names.map(|name| (scope.clone(), name)));
                }
                "match" => {
                    let matches_all =
                        matches!(&values[..], [all] if all.eq_ignore_ascii_case("all"));
                    let patterns = if matches_all {
                        vec!["*".into()]
                    } else {
                        vec![]
                    };
                    scope = [parent_scope.clone(), vec![patterns]].concat();
                }
                "include" => {
                    for file in values.iter().flat_map(|path| resolve_include(home, path)) {
                        self.read(home, &file, &scope, open_files);
                    }
                }
                "user" => {
                    let user = values.into_iter().next();
                    self.users.extend(user.map(|user| (scope.clone(), user)));
                }
                "hostname" => {
                    let hostname = values.into_iter().next();
                    self.hostnames
                        .extend(hostname.map(|hostname| (scope.clone(), hostname)));
                }
                _ => {}
            }
        }
        open_files.pop();
    }

    fn is_server(&self, name: &str) -> bool {
        let hostname = lookup_setting(name, &self.hostnames).unwrap_or("%h");
        let hostname = hostname.replace("%h", name).to_ascii_lowercase();
        let is_git_host = GIT_HOSTS.iter().any(|git| {
            let before = hostname.strip_suffix(git);
            before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
        });
        !is_git_host && !matches!(lookup_setting(name, &self.users), Some("git" | "root"))
    }
}

fn lookup_setting<'a>(name: &str, settings: &'a [(Scope, String)]) -> Option<&'a str> {
    let mut its = settings
        .iter()
        .filter(|(scope, _)| scope_matches(scope, name));
    its.next().map(|(_, value)| value.as_str())
}

fn scope_matches(scope: &Scope, name: &str) -> bool {
    scope.iter().all(|patterns| {
        let excluded = patterns.iter().filter_map(|it| it.strip_prefix('!'));
        let mut included = patterns.iter().filter(|it| !it.starts_with('!'));
        !excluded.into_iter().any(|it| glob_matches(it, name))
            && included.any(|it| glob_matches(it, name))
    })
}

fn is_concrete_name(name: &str) -> bool {
    is_host(name) && !name.contains(['*', '?', '!'])
}

fn glob_matches(pattern: &str, name: &str) -> bool {
    let Some(first) = pattern.chars().next() else {
        return name.is_empty();
    };
    let pattern = &pattern[first.len_utf8()..];
    let mut rest = name.chars();
    match first {
        '*' => {
            let mut starts = name.char_indices().map(|(at, _)| at).chain([name.len()]);
            starts.any(|at| glob_matches(pattern, &name[at..]))
        }
        '?' => rest.next().is_some() && glob_matches(pattern, rest.as_str()),
        _ => rest.next() == Some(first) && glob_matches(pattern, rest.as_str()),
    }
}

fn parse_line(line: &str) -> (&str, Vec<String>) {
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

fn resolve_include(home: &Path, path: &str) -> Vec<PathBuf> {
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
            Some(pattern) => found = found.iter().flat_map(|it| glob_dir(it, pattern)).collect(),
            None => found.iter_mut().for_each(|it| it.push(part)),
        }
    }
    found
}

fn glob_dir(folder: &Path, pattern: &str) -> Vec<PathBuf> {
    let there = fs::read_dir(folder).into_iter().flatten().flatten();
    let is_visible = |name: &str| pattern.starts_with('.') || !name.starts_with('.');
    let mut found: Vec<_> = there
        .filter(|it| {
            let name = it.file_name();
            name.to_str()
                .is_some_and(|name| is_visible(name) && glob_matches(pattern, name))
        })
        .map(|it| it.path())
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::read_hosts;
    use meh_testing::TestDir;

    fn hosts_in(files: &[(&str, &str)]) -> Vec<String> {
        let home = TestDir::new();
        for (file, content) in files {
            home.write(file, content);
        }
        read_hosts(&home)
    }

    fn hosts_in_config(config: &str) -> Vec<String> {
        hosts_in(&[(".ssh/config", config)])
    }

    #[test]
    fn it_offers_the_names_someone_gave_in_their_order() {
        let config = "\
            # Host old\n\
            Host forge atlas\n  HostName 192.0.2.4\n\
            host=\"build-box\" # the fast one\r\n\
            HOST atlas lab-??\n\
            Host *\n  User sam\n";
        assert_eq!(hosts_in_config(config), ["forge", "atlas", "build-box"]);
        assert!(hosts_in(&[]).is_empty());
        assert!(hosts_in_config("Host -oProxyCommand=x\nHost !atlas *\n").is_empty());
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
        assert_eq!(hosts_in_config(config), ["mygithub.com", "forge", "atlas"]);
        assert_eq!(
            hosts_in_config("Host bitbucket\n  HostName %h.org\nHost lab\n"),
            ["lab"]
        );
    }

    #[test]
    fn what_applies_only_sometimes_leaves_nothing_out() {
        let config = "\
            Host atlas\nMatch host atlas exec true\n  User root\n\
            Host forge\nMatch all\n  User root\n";
        assert!(hosts_in_config(config).is_empty());
        let config = "Host atlas\nMatch host atlas\n  User root\n";
        assert_eq!(hosts_in_config(config), ["atlas"]);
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
        assert_eq!(hosts_in(&files), ["a-box", "b-box", "atlas", "forge"]);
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
        assert_eq!(hosts_in(&files), ["build-box"]);
    }
}
