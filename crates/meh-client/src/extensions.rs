use meh_link::release::Version;
use meh_proto::extension::{Package, may_in};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Newer {
    WantsNothingMore,
    WantsMore,
}

pub fn from_this_app(offered: &Package) -> Package {
    Package {
        release: Some(Version::own().to_string()),
        ..offered.clone()
    }
}

pub fn newer(kept: &Package, offered: &Package, own: Version) -> Option<Newer> {
    let is_same = kept.is_same(offered);
    let from = kept.release.as_ref().and_then(|from| from.parse().ok());
    match from {
        None => is_same.then_some(Newer::WantsNothingMore),
        Some(from) if is_same || own <= from => None,
        Some(_) if wants_the_same(kept, offered) => Some(Newer::WantsNothingMore),
        Some(_) => Some(Newer::WantsMore),
    }
}

fn wants_the_same(kept: &Package, offered: &Package) -> bool {
    let wants = |it: &Package| Ok::<_, String>((may_in(&it.manifest)?, it.program()?));
    wants(kept).is_ok_and(|before| wants(offered) == Ok(before))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(may: serde_json::Value, code: &str, release: Option<&str>) -> Package {
        let manifest = json!({"extensions": {"tools.meh": {"may": may}}});
        Package {
            release: release.map(str::to_owned),
            ..Package::new(manifest.to_string(), code)
        }
    }

    fn running(mut it: Package, command: &str) -> Package {
        let servers = json!({"mcpServers": {"toy": {"command": command}}});
        it.files
            .insert("mcp.json".to_owned(), servers.to_string().into());
        it
    }

    #[test]
    fn one_from_an_older_meh_is_updated_and_asks_only_if_it_wants_more() {
        let own = "0.1.0-dev.8".parse().unwrap();
        let old = package(json!({"say": true}), "1", Some("0.1.0-dev.7"));
        let is = |offered: &Package| newer(&old, offered, own);
        let better = package(json!({"say": true}), "2", None);
        assert_eq!(is(&better), Some(Newer::WantsNothingMore));
        let nosy = package(json!({"say": true, "read": true}), "2", None);
        assert_eq!(is(&nosy), Some(Newer::WantsMore));
        assert_eq!(is(&running(better, "toy")), Some(Newer::WantsMore));
        assert_eq!(is(&package(json!({"say": true}), "1", None)), None);
        let runs = running(old.clone(), "toy");
        let other = running(package(json!({"say": true}), "2", None), "other");
        assert_eq!(newer(&runs, &other, own), Some(Newer::WantsMore));
    }

    #[test]
    fn an_older_meh_never_puts_its_own_back() {
        let kept = package(json!({}), "2", Some("0.1.0-dev.8"));
        let offered = package(json!({}), "1", None);
        for own in ["0.1.0-dev.7", "0.1.0-dev.8"] {
            assert_eq!(newer(&kept, &offered, own.parse().unwrap()), None);
        }
    }

    #[test]
    fn one_that_somebody_changed_is_left_alone() {
        let own = Version::own();
        let offered = package(json!({}), "1", None);
        assert_eq!(
            newer(&package(json!({}), "mine", None), &offered, own),
            None
        );
        let kept_before = newer(&offered, &offered, own);
        assert_eq!(kept_before, Some(Newer::WantsNothingMore));
        assert_eq!(newer(&from_this_app(&offered), &offered, own), None);
    }
}
