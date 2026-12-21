use crate::search_path::all_in;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const BEGINS: &str = "#!/bin/sh\n: meh\n";

pub fn is_one(program: &Path) -> bool {
    let mut begins = vec![0; BEGINS.len()];
    let read = File::open(program).and_then(|mut file| file.read_exact(&mut begins));
    read.is_ok() && begins == BEGINS.as_bytes()
}

pub fn somebodys_own(path: &str, name: &str) -> Option<PathBuf> {
    all_in(path, name).find(|program| !is_one(program))
}

fn written(mehd: &Path, name: &str) -> io::Result<String> {
    let mehd = mehd.to_string_lossy();
    let mehd = shlex::try_quote(&mehd).map_err(io::Error::other)?;
    Ok(format!("{BEGINS}exec {mehd} command {name} \"$@\"\n"))
}

pub fn lay_out(folder: &Path, mehd: &Path, names: &BTreeSet<String>) -> io::Result<()> {
    if names.is_empty() && !folder.exists() {
        return Ok(());
    }
    fs::create_dir_all(folder)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !names.contains(&name) {
            fs::remove_file(entry.path())?;
        }
    }
    for name in names {
        let (program, wanted) = (folder.join(name), written(mehd, name)?);
        if fs::read_to_string(&program).is_ok_and(|now| now == wanted) {
            continue;
        }
        let coming = folder.join(format!(".{name}.coming"));
        fs::write(&coming, wanted)?;
        fs::set_permissions(&coming, fs::Permissions::from_mode(0o755))?;
        fs::rename(&coming, &program)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn there_is_one_for_each_command_and_none_for_what_is_gone() {
        let all = meh_testing::Folder::new();
        let folder = all.join("bin");
        lay_out(&folder, Path::new("mehd"), &named(&[])).unwrap();
        assert!(!folder.exists());
        lay_out(&folder, Path::new("/a b/mehd"), &named(&["gh", "sentry"])).unwrap();
        let said = fs::read_to_string(folder.join("sentry")).unwrap();
        assert!(said.ends_with("exec '/a b/mehd' command sentry \"$@\"\n"));
        assert!(is_one(&folder.join("gh")));
        lay_out(&folder, Path::new("/new/mehd"), &named(&["sentry"])).unwrap();
        let said = fs::read_to_string(folder.join("sentry")).unwrap();
        assert!(said.contains("/new/mehd"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn one_that_is_there_already_wins_and_a_stand_in_never_does() {
        let all = meh_testing::Folder::new();
        let folders = ["bin", "another/bin", "own"].map(|name| all.join(name));
        let [ours, another, own] = &folders;
        for folder in [ours, another] {
            lay_out(folder, Path::new("mehd"), &named(&["sentry"])).unwrap();
        }
        let path = std::env::join_paths(&folders).unwrap();
        let path = path.to_str().unwrap();
        assert_eq!(somebodys_own(path, "sentry"), None);
        fs::create_dir(own).unwrap();
        let its = own.join("sentry");
        fs::write(&its, "").unwrap();
        assert_eq!(somebodys_own(path, "sentry"), None, "it can't run");
        fs::set_permissions(&its, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(somebodys_own(path, "sentry"), Some(its));
    }
}
