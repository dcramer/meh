use crate::{processes::Environment, timed_command::answer_within};
use rustix::{
    fs::{Access, access},
    process::{getgid, getuid},
};
use std::{fs, os::unix::fs::MetadataExt as _, path::Path, process::Command, time::Duration};

const GROUP_FILE: &str = "/etc/group";
const PASSWD_FILE: &str = "/etc/passwd";
const ROOT_GID: u32 = 0;
const GROUP_RW_MODE: u32 = 0o060;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const SG_BIN: &str = "sg";
const DROPPED_BY_SG: [&str; 2] = ["TMPDIR", "LD_LIBRARY_PATH"];

#[derive(Debug, PartialEq)]
pub enum GroupAccess {
    NeedsGroup(String),
    InGroup(String),
    Unknown,
}

pub struct GroupLauncher {
    group: String,
    primary_group: String,
}

impl GroupLauncher {
    pub fn command(&self, program: &str, args: &[String], environment: &Environment) -> Command {
        let preserved = DROPPED_BY_SG.iter().filter_map(|name| {
            let given = environment.get(*name).cloned();
            let value = given.or_else(|| std::env::var(name).ok())?;
            Some(format!("export {name}={}; ", shell_quote(&value)))
        });
        let preserved: String = preserved.collect();
        let argv = std::iter::once(program).chain(args.iter().map(String::as_str));
        let argv: Vec<_> = argv.map(shell_quote).collect();
        let inner = shell_quote(&format!("{preserved}exec {}", argv.join(" ")));
        let mut command = Command::new(SG_BIN);
        let primary_group = &self.primary_group;
        command.args([
            &self.group,
            "-c",
            &format!("exec {SG_BIN} {primary_group} -c {inner}"),
        ]);
        command
    }

    async fn can_access(&self, path: &Path, environment: &Environment) -> bool {
        let Some(path) = path.to_str() else {
            return false;
        };
        let args = ["-r", path, "-a", "-w", path].map(str::to_owned);
        let mut probe = self.command("test", &args, environment);
        probe.envs(environment);
        let output = answer_within(PROBE_TIMEOUT, probe).await;
        matches!(output, Some(Ok(output)) if output.status.success())
    }
}

pub async fn launcher_for(path: &Path, environment: &Environment) -> Option<GroupLauncher> {
    if access(path, Access::READ_OK | Access::WRITE_OK).is_ok() {
        return None;
    }
    let GroupAccess::InGroup(group) = check_path(path) else {
        return None;
    };
    let groups = fs::read_to_string(GROUP_FILE).ok()?;
    let (primary_group, _) =
        group_for_gid(getgid().as_raw(), &groups).filter(|(name, _)| is_valid_group_name(name))?;
    let primary_group = primary_group.to_owned();
    let launcher = GroupLauncher {
        group,
        primary_group,
    };
    launcher
        .can_access(path, environment)
        .await
        .then_some(launcher)
}

pub fn check_path(path: &Path) -> GroupAccess {
    let metadata = fs::metadata(path)
        .ok()
        .filter(|_| cfg!(target_os = "linux"));
    let groups = fs::read_to_string(GROUP_FILE).unwrap_or_default();
    let users = fs::read_to_string(PASSWD_FILE).unwrap_or_default();
    let user = username_for_uid(getuid().as_raw(), &users);
    metadata.map_or(GroupAccess::Unknown, |metadata| {
        resolve_group_access(metadata.gid(), metadata.mode(), &groups, user)
    })
}

fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn username_for_uid(uid: u32, users: &str) -> Option<&str> {
    let mut lines = users.lines().map(|line| line.split(':'));
    lines.find_map(|mut parts| {
        let name = parts.next().filter(|name| !name.is_empty())?;
        (parts.nth(1)?.parse() == Ok(uid)).then_some(name)
    })
}

fn group_for_gid(gid: u32, groups: &str) -> Option<(&str, &str)> {
    groups.lines().find_map(|line| {
        let mut parts = line.split(':');
        let (name, _, raw_gid, members) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        (raw_gid.parse() == Ok(gid)).then_some((name, members))
    })
}

fn is_valid_group_name(name: &str) -> bool {
    let is_allowed = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
    name.starts_with(|ch: char| ch.is_ascii_alphabetic()) && name.chars().all(is_allowed)
}

fn resolve_group_access(gid: u32, mode: u32, groups: &str, user: Option<&str>) -> GroupAccess {
    let group_has_rw = mode & GROUP_RW_MODE == GROUP_RW_MODE;
    let group = group_for_gid(gid, groups).filter(|(name, _)| is_valid_group_name(name));
    match group.filter(|_| group_has_rw && gid != ROOT_GID) {
        Some((name, members)) if members.split(',').any(|member| Some(member) == user) => {
            GroupAccess::InGroup(name.to_owned())
        }
        Some((name, _)) => GroupAccess::NeedsGroup(name.to_owned()),
        None => GroupAccess::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &str = "root:x:0:\nkvm:x:108:other,sam\nrender:x:992:other\nodd;name:x:7:sam\n";

    #[test]
    fn whoever_may_not_open_it_joins_the_group_that_may() {
        let resolve = |gid, mode| resolve_group_access(gid, mode, ALL, Some("sam"));
        assert_eq!(
            resolve(992, 0o020_660),
            GroupAccess::NeedsGroup("render".to_owned())
        );
        assert_eq!(
            resolve(108, 0o020_660),
            GroupAccess::InGroup("kvm".to_owned())
        );
        assert_eq!(
            resolve(992, 0o020_600),
            GroupAccess::Unknown,
            "the group may not"
        );
        assert_eq!(resolve(0, 0o020_660), GroupAccess::Unknown, "never root's");
        assert_eq!(
            resolve(7, 0o020_660),
            GroupAccess::Unknown,
            "not in a command"
        );
        assert_eq!(
            resolve(5, 0o020_660),
            GroupAccess::Unknown,
            "nobody knows it"
        );
        let nobody = resolve_group_access(109, 0o020_660, "video:x:109:\n", None);
        assert_eq!(nobody, GroupAccess::NeedsGroup("video".to_owned()));
    }

    #[test]
    fn a_user_is_known_by_its_number() {
        let users = "root:x:0:0::/root:/bin/sh\nsam:x:1000:1000::/home/sam:/bin/zsh\n";
        assert_eq!(username_for_uid(1000, users), Some("sam"));
        assert_eq!(username_for_uid(7, users), None);
    }

    #[test]
    fn what_starts_through_a_group_gets_its_words_and_what_sg_drops() {
        let folder = meh_testing::TestDir::new();
        let pretends = "unset TMPDIR\necho \"$1\"\nexec /bin/sh -c \"$3\"";
        meh_testing::write_stub_script(&folder, SG_BIN, pretends);
        let launcher = GroupLauncher {
            group: "render".to_owned(),
            primary_group: "sam".to_owned(),
        };
        let path = format!("{}:/usr/bin:/bin", folder.display());
        let given = [("TMPDIR", "/tmp/sam's $HOME"), ("PATH", &path)];
        let given = given.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let given = Environment::from(given);
        let prints = r#"printf '%s\n' "$TMPDIR" "$@""#;
        let args = ["-c", prints, "sh", "it's $HOME", ""].map(str::to_owned);
        let mut command = launcher.command("sh", &args, &given);
        let printed = command.envs(&given).output().unwrap().stdout;
        let printed = String::from_utf8(printed).unwrap();
        assert_eq!(printed, "render\nsam\n/tmp/sam's $HOME\nit's $HOME\n\n");
    }

    #[tokio::test]
    async fn what_opens_anyway_needs_no_group() {
        let folder = meh_testing::TestDir::new();
        let path = folder.join("open");
        fs::write(&path, "").unwrap();
        let given = Environment::new();
        assert!(launcher_for(&path, &given).await.is_none());
        let unplugged = folder.join("unplugged");
        assert!(launcher_for(&unplugged, &given).await.is_none());
    }
}
