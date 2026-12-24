use crate::let_in::{WayIn, way_into};
use meh_proto::extension::{Fix, Lack, Works};
use std::path::Path;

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

fn says(lack: Lack, way: &WayIn, path: &Path, once_joined: &str) -> Lack {
    let Lack { what, fix } = lack;
    let path = path.display();
    match way {
        WayIn::Join(group) => Lack {
            what,
            fix: Fix {
                setup: Some(format!("This user can't open {path}. The command lets it.")),
                command: Some(format!("sudo usermod -aG {group} $USER")),
                locked: None,
            },
        },
        WayIn::Joined(_) => Lack {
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

        let restart = says(WayIn::Joined("render".to_owned()));
        assert_eq!(restart.what, "Better after a restart");
        assert_eq!(restart.fix.for_an_agent(), None, "an agent can't do it");

        let unknown = says(WayIn::Unknown).fix;
        assert_eq!(unknown.command, None);
        assert!(unknown.setup.unwrap().contains("/dev/dri/renderD128"));
    }
}
