use crate::{patience::answer_within, processes::Environment};
use rustix::{
    fs::{Access, access},
    process::{getgid, getuid},
};
use std::{fs, os::unix::fs::MetadataExt as _, path::Path, process::Command, time::Duration};

const GROUPS: &str = "/etc/group";
const USERS: &str = "/etc/passwd";
const ROOT: u32 = 0;
const READS_AND_WRITES: u32 = 0o060;
const LETS_IN_WITHIN: Duration = Duration::from_secs(5);
const SG: &str = "sg";
const DROPPED_BY_SG: [&str; 2] = ["TMPDIR", "LD_LIBRARY_PATH"];

#[derive(Debug, PartialEq)]
pub enum WayIn {
    Join(String),
    Joined(String),
    Unknown,
}

pub struct Through {
    group: String,
    own: String,
}

impl Through {
    pub fn starts(&self, command: &str, args: &[String], environment: &Environment) -> Command {
        let given_again = DROPPED_BY_SG.iter().filter_map(|name| {
            let given = environment.get(*name).cloned();
            let value = given.or_else(|| std::env::var(name).ok())?;
            Some(format!("export {name}={}; ", quoted(&value)))
        });
        let given_again: String = given_again.collect();
        let words = std::iter::once(command).chain(args.iter().map(String::as_str));
        let words: Vec<_> = words.map(quoted).collect();
        let inside = quoted(&format!("{given_again}exec {}", words.join(" ")));
        let mut starts = Command::new(SG);
        let own = &self.own;
        starts.args([&self.group, "-c", &format!("exec {SG} {own} -c {inside}")]);
        starts
    }

    async fn opens(&self, path: &Path, environment: &Environment) -> bool {
        let Some(path) = path.to_str() else {
            return false;
        };
        let asks = ["-r", path, "-a", "-w", path].map(str::to_owned);
        let mut tries = self.starts("test", &asks, environment);
        tries.envs(environment);
        let tried = answer_within(LETS_IN_WITHIN, tries).await;
        matches!(tried, Some(Ok(output)) if output.status.success())
    }
}

pub async fn through(path: &Path, environment: &Environment) -> Option<Through> {
    if access(path, Access::READ_OK | Access::WRITE_OK).is_ok() {
        return None;
    }
    let WayIn::Joined(group) = way_into(path) else {
        return None;
    };
    let groups = fs::read_to_string(GROUPS).ok()?;
    let (own, _) = group_of(getgid().as_raw(), &groups).filter(|(own, _)| is_plain(own))?;
    let own = own.to_owned();
    let through = Through { group, own };
    through.opens(path, environment).await.then_some(through)
}

pub fn way_into(path: &Path) -> WayIn {
    let its = fs::metadata(path);
    let its = its.ok().filter(|_| cfg!(target_os = "linux"));
    let groups = fs::read_to_string(GROUPS).unwrap_or_default();
    let users = fs::read_to_string(USERS).unwrap_or_default();
    let user = name_of(getuid().as_raw(), &users);
    its.map_or(WayIn::Unknown, |its| {
        way_in(its.gid(), its.mode(), &groups, user)
    })
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn name_of(uid: u32, users: &str) -> Option<&str> {
    let mut lines = users.lines().map(|line| line.split(':'));
    lines.find_map(|mut parts| {
        let name = parts.next().filter(|name| !name.is_empty())?;
        (parts.nth(1)?.parse() == Ok(uid)).then_some(name)
    })
}

fn group_of(gid: u32, groups: &str) -> Option<(&str, &str)> {
    groups.lines().find_map(|line| {
        let mut parts = line.split(':');
        let (name, _, its, members) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        (its.parse() == Ok(gid)).then_some((name, members))
    })
}

fn is_plain(name: &str) -> bool {
    let is_fine = |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_');
    name.starts_with(|it: char| it.is_ascii_alphabetic()) && name.chars().all(is_fine)
}

fn way_in(gid: u32, mode: u32, groups: &str, user: Option<&str>) -> WayIn {
    let lets_its_group_in = mode & READS_AND_WRITES == READS_AND_WRITES;
    let its = group_of(gid, groups).filter(|(name, _)| is_plain(name));
    match its.filter(|_| lets_its_group_in && gid != ROOT) {
        Some((name, members)) if members.split(',').any(|it| Some(it) == user) => {
            WayIn::Joined(name.to_owned())
        }
        Some((name, _)) => WayIn::Join(name.to_owned()),
        None => WayIn::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    const ALL: &str = "root:x:0:\nkvm:x:108:other,sam\nrender:x:992:other\nodd;name:x:7:sam\n";

    #[test]
    fn whoever_may_not_open_it_joins_the_group_that_may() {
        let way = |gid, mode| way_in(gid, mode, ALL, Some("sam"));
        assert_eq!(way(992, 0o020_660), WayIn::Join("render".to_owned()));
        assert_eq!(way(108, 0o020_660), WayIn::Joined("kvm".to_owned()));
        assert_eq!(way(992, 0o020_600), WayIn::Unknown, "the group may not");
        assert_eq!(way(0, 0o020_660), WayIn::Unknown, "never root's");
        assert_eq!(way(7, 0o020_660), WayIn::Unknown, "not in a command");
        assert_eq!(way(5, 0o020_660), WayIn::Unknown, "nobody knows it");
        let nobody = way_in(109, 0o020_660, "video:x:109:\n", None);
        assert_eq!(nobody, WayIn::Join("video".to_owned()));
    }

    #[test]
    fn a_user_is_known_by_its_number() {
        let users = "root:x:0:0::/root:/bin/sh\nsam:x:1000:1000::/home/sam:/bin/zsh\n";
        assert_eq!(name_of(1000, users), Some("sam"));
        assert_eq!(name_of(7, users), None);
    }

    #[test]
    fn what_starts_through_a_group_gets_its_words_and_what_sg_drops() {
        let folder = meh_testing::Folder::new();
        let sg = folder.join(SG);
        let pretends = "#!/bin/sh\nunset TMPDIR\necho \"$1\"\nexec /bin/sh -c \"$3\"\n";
        fs::write(&sg, pretends).unwrap();
        fs::set_permissions(&sg, fs::Permissions::from_mode(0o755)).unwrap();
        let through = Through {
            group: "render".to_owned(),
            own: "sam".to_owned(),
        };
        let path = format!("{}:/usr/bin:/bin", folder.display());
        let given = [("TMPDIR", "/tmp/sam's $HOME"), ("PATH", &path)];
        let given = given.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let given = Environment::from(given);
        let prints = r#"printf '%s\n' "$TMPDIR" "$@""#;
        let args = ["-c", prints, "sh", "it's $HOME", ""].map(str::to_owned);
        let mut starts = through.starts("sh", &args, &given);
        let printed = starts.envs(&given).output().unwrap().stdout;
        let printed = String::from_utf8(printed).unwrap();
        assert_eq!(printed, "render\nsam\n/tmp/sam's $HOME\nit's $HOME\n\n");
    }

    #[tokio::test]
    async fn what_opens_anyway_needs_no_group() {
        let folder = meh_testing::Folder::new();
        let path = folder.join("open");
        fs::write(&path, "").unwrap();
        let given = Environment::new();
        assert!(through(&path, &given).await.is_none());
        let unplugged = folder.join("unplugged");
        assert!(through(&unplugged, &given).await.is_none());
    }
}
