use super::SKILL;
use crate::{adapter::skills::BY_ITSELF, harness::on_device, local_device::last_used};
use meh_daemon_common::{home::Home, packs::sum_of};
use meh_proto::profile::Harness;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::{Path, PathBuf},
};

const SHARED: &str = "shared";

fn lacked(folder: &Path, place: &str) -> io::Result<BTreeMap<OsString, PathBuf>> {
    let shared = folder.join(BY_ITSELF);
    let all = match fs::read_dir(&shared) {
        Err(error) if is_not_there(&error) => return Ok(BTreeMap::new()),
        all => all?,
    };
    let mut lacks = BTreeMap::new();
    for entry in all {
        let name = entry?.file_name();
        let skill = shared.join(&name);
        let has_it = folder.join(place).join(&name).join(SKILL).is_file();
        if skill.join(SKILL).is_file() && !has_it {
            lacks.insert(name, skill);
        }
    }
    Ok(lacks)
}

pub fn is_not_there(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn link_shared(home: &Home, folder: &Path, place: &str) -> io::Result<Option<PathBuf>> {
    if lacked(folder, place)?.is_empty() {
        return Ok(None);
    }
    let sum = sum_of(folder.as_os_str().as_bytes());
    let pack = home
        .skills_laid_out()
        .join(format!("{SHARED}-{}", &sum[..16]));
    let _held = last_used::hold(&pack)?;
    let mut lacks = lacked(folder, place)?;
    if lacks.is_empty() {
        return Ok(None);
    }
    let links = pack.join(place);
    fs::create_dir_all(&links)?;
    last_used::is_now(&pack)?;
    for entry in fs::read_dir(&links)? {
        let entry = entry?;
        let leads_to = fs::read_link(entry.path()).ok();
        match lacks.get(&entry.file_name()) {
            Some(skill) if leads_to.as_ref() == Some(skill) => {
                drop(lacks.remove(&entry.file_name()))
            }
            _ => fs::remove_file(entry.path())?,
        }
    }
    for (name, skill) in lacks {
        symlink(skill, links.join(name))?;
    }
    Ok(Some(pack))
}

pub async fn shared_skills(home: &Home, of: Harness, folder: &Path) -> Option<PathBuf> {
    let place = on_device(of).skills_in_a_project();
    if place == BY_ITSELF {
        return None;
    }
    let (home, folder) = (home.clone(), folder.to_owned());
    let link = meh_telemetry::blocking(move || link_shared(&home, &folder, place));
    let linked = link.await.map_err(io::Error::other).flatten();
    linked.unwrap_or_else(|error| {
        tracing::warn!(
            "exception.message" = %error, "an agent starts without the project's shared skills"
        );
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const ITS_OWN: &str = ".claude/skills";

    fn has(folder: &Path, name: &str) {
        fs::create_dir_all(folder.join(name)).unwrap();
        fs::write(folder.join(name).join(SKILL), name).unwrap();
    }

    fn linked(pack: &Path) -> BTreeSet<String> {
        let all = fs::read_dir(pack.join(ITS_OWN)).unwrap().flatten();
        all.map(|its| its.file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn an_agent_gets_the_shared_skills_it_lacks_always_at_the_same_place() {
        let dir = meh_testing::TestDir::new();
        let (home, tree) = (Home(dir.join("meh")), dir.join("tree"));
        let shared = tree.join(BY_ITSELF);
        let link = || link_shared(&home, &tree, ITS_OWN).unwrap();
        fs::create_dir_all(&tree).unwrap();
        assert_eq!(link(), None);

        has(&shared, "ship");
        has(&shared, "test");
        has(&tree.join(ITS_OWN), "test");
        fs::create_dir_all(shared.join("not-one")).unwrap();
        let first = link().unwrap();
        assert_eq!(linked(&first), BTreeSet::from(["ship".to_owned()]));
        let read = fs::read_to_string(first.join(ITS_OWN).join("ship").join(SKILL));
        assert_eq!(read.unwrap(), "ship");

        has(&shared, "look");
        fs::remove_dir_all(shared.join("ship")).unwrap();
        assert_eq!(link().as_ref(), Some(&first));
        assert_eq!(linked(&first), BTreeSet::from(["look".to_owned()]));

        fs::remove_dir_all(tree.join(ITS_OWN)).unwrap();
        symlink("../.agents/skills", tree.join(ITS_OWN)).unwrap();
        assert_eq!(link(), None, "a project that links them has them all");
    }

    #[test]
    fn threads_that_start_in_one_folder_at_once_all_get_whats_there() {
        let dir = meh_testing::TestDir::new();
        let (home, tree) = (Home(dir.join("meh")), dir.join("tree"));
        let skills: Vec<_> = (0..20).map(|n| format!("skill-{n}")).collect();
        std::thread::scope(|all| {
            for skill in &skills {
                all.spawn(|| {
                    has(&tree.join(BY_ITSELF), skill);
                    let pack = link_shared(&home, &tree, ITS_OWN).unwrap().unwrap();
                    assert!(linked(&pack).contains(skill));
                });
            }
        });
        let pack = link_shared(&home, &tree, ITS_OWN).unwrap().unwrap();
        assert_eq!(linked(&pack), BTreeSet::from_iter(skills));
    }
}
