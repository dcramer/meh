use meh_daemon_common::group_access::{GroupAccess, check_path};
use meh_proto::extension::{Fix, Lack, Works};
use std::path::Path;

pub fn with_group_access_fix(works: Works) -> Works {
    match works {
        Works::Missing { what, fix } => {
            let Lack { what, fix } = annotate_lack(Lack { what, fix }, "a restart");
            Works::Missing { what, fix }
        }
        Works::Ready { but } => Works::Ready {
            but: but.map(|but| annotate_lack(but, "Better after a restart")),
        },
        Works::Unknown => Works::Unknown,
    }
}

fn annotate_lack(mut lack: Lack, once_joined: &str) -> Lack {
    match lack.fix.locked.take() {
        Some(path) => format_group_access_lack(lack, &check_path(&path), &path, once_joined),
        None => lack,
    }
}

fn format_group_access_lack(
    lack: Lack,
    access: &GroupAccess,
    path: &Path,
    once_joined: &str,
) -> Lack {
    let Lack { what, fix } = lack;
    let path = path.display();
    match access {
        GroupAccess::NeedsGroup(group) => Lack {
            what,
            fix: Fix {
                setup: Some(format!("This user can't open {path}. The command lets it.")),
                command: Some(format!("sudo usermod -aG {group} $USER")),
                locked: None,
            },
        },
        GroupAccess::InGroup(_) => Lack {
            what: once_joined.to_owned(),
            fix: Fix::default(),
        },
        GroupAccess::Unknown => {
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

    #[test]
    fn group_access_fix_adds_command_only_when_group_needed() {
        let slow = || Lack {
            what: "Slow".to_owned(),
            fix: Fix::default(),
        };
        let path = Path::new("/dev/dri/renderD128");
        let says = |way| format_group_access_lack(slow(), &way, path, "Better after a restart");
        let join = says(GroupAccess::NeedsGroup("render".to_owned()))
            .fix
            .for_an_agent();
        assert!(join.unwrap().contains("`sudo usermod -aG render $USER`"));

        let restart = says(GroupAccess::InGroup("render".to_owned()));
        assert_eq!(restart.what, "Better after a restart");
        assert_eq!(restart.fix.for_an_agent(), None, "an agent can't do it");

        let unknown = says(GroupAccess::Unknown).fix;
        assert_eq!(unknown.command, None);
        assert!(unknown.setup.unwrap().contains("/dev/dri/renderD128"));
    }
}
