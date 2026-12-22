use meh_proto::extension::{Fix, Lack, Works};
use rustix::process::getuid;
use std::{fs, os::unix::fs::MetadataExt as _, path::Path};

const GROUPS: &str = "/etc/group";
const USERS: &str = "/etc/passwd";
const ROOT: u32 = 0;
const READS_AND_WRITES: u32 = 0o060;

#[derive(Debug, PartialEq)]
enum WayIn {
    Join(String),
    Restart,
    Unknown,
}

pub fn with_a_way_in(works: Works) -> Works {
    match works {
        Works::Missing { what, fix } => {
            let Lack { what, fix } = opened(Lack { what, fix }, "a restart");
            Works::Missing { what, fix }
        }
        Works::Ready { but } => Works::Ready {
            but: but.map(|but| opened(but, "Better after a restart")),
        },
        Works::Unknown => Works::Unknown,
    }
}

fn opened(mut lack: Lack, once_joined: &str) -> Lack {
    match lack.fix.locked.take() {
        Some(path) => says(lack, &way_into(&path), &path, once_joined),
        None => lack,
    }
}

fn name_of(uid: u32, users: &str) -> Option<&str> {
    let mut lines = users.lines().map(|line| line.split(':'));
    lines.find_map(|mut parts| {
        let name = parts.next().filter(|name| !name.is_empty())?;
        (parts.nth(1)?.parse() == Ok(uid)).then_some(name)
    })
}

fn way_into(path: &Path) -> WayIn {
    let its = fs::metadata(path);
    let its = its.ok().filter(|_| cfg!(target_os = "linux"));
    let groups = fs::read_to_string(GROUPS).unwrap_or_default();
    let users = fs::read_to_string(USERS).unwrap_or_default();
    let user = name_of(getuid().as_raw(), &users);
    its.map_or(WayIn::Unknown, |its| {
        way_in(its.gid(), its.mode(), &groups, user)
    })
}

fn is_plain(name: &str) -> bool {
    let is_fine = |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_');
    name.starts_with(|it: char| it.is_ascii_alphabetic()) && name.chars().all(is_fine)
}

fn way_in(gid: u32, mode: u32, groups: &str, user: Option<&str>) -> WayIn {
    let lets_its_group_in = mode & READS_AND_WRITES == READS_AND_WRITES;
    let mut lines = groups.lines().filter_map(|line| {
        let mut parts = line.split(':');
        let (name, _, its, members) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        (its.parse() == Ok(gid)).then_some((name, members))
    });
    match lines.next().filter(|_| lets_its_group_in && gid != ROOT) {
        Some((_, members)) if members.split(',').any(|it| Some(it) == user) => WayIn::Restart,
        Some((name, _)) if is_plain(name) => WayIn::Join(name.to_owned()),
        _ => WayIn::Unknown,
    }
}

fn says(lack: Lack, way: &WayIn, path: &Path, once_joined: &str) -> Lack {
    let Lack { what, fix } = lack;
    let path = path.display();
    match way {
        WayIn::Join(group) => Lack {
            what,
            fix: Fix {
                setup: Some(format!(
                    "This user can't open {path}. The command lets it, once the device restarted."
                )),
                command: Some(format!("sudo usermod -aG {group} $USER")),
                locked: None,
            },
        },
        WayIn::Restart => Lack {
            what: once_joined.to_owned(),
            fix: Fix::default(),
        },
        WayIn::Unknown => {
            let setup = format!("This user can't open {path}. Find out what would let it.");
            let setup = Some(fix.setup.unwrap_or(setup));
            Lack {
                what,
                fix: Fix { setup, ..fix },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &str = "root:x:0:\nkvm:x:108:other,sam\nrender:x:992:other\nodd;name:x:7:\n";

    #[test]
    fn whoever_may_not_open_it_joins_the_group_that_may() {
        let way = |gid, mode| way_in(gid, mode, ALL, Some("sam"));
        assert_eq!(way(992, 0o020_660), WayIn::Join("render".to_owned()));
        assert_eq!(way(108, 0o020_660), WayIn::Restart, "joined already");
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
    fn a_command_is_only_given_where_it_helps() {
        let slow = || Lack {
            what: "Slow".to_owned(),
            fix: Fix::default(),
        };
        let path = Path::new("/dev/dri/renderD128");
        let says = |way| says(slow(), &way, path, "Better after a restart");
        let join = says(WayIn::Join("render".to_owned())).fix.for_an_agent();
        assert!(join.unwrap().contains("`sudo usermod -aG render $USER`"));

        let restart = says(WayIn::Restart);
        assert_eq!(restart.what, "Better after a restart");
        assert_eq!(restart.fix.for_an_agent(), None, "an agent can't do it");

        let unknown = says(WayIn::Unknown).fix;
        assert_eq!(unknown.command, None);
        assert!(unknown.setup.unwrap().contains("/dev/dri/renderD128"));
    }
}
