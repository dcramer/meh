mod startup;

pub use startup::puts_it_first_after_startup;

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

pub fn puts_it_first(folder: &Path) -> PathBuf {
    folder.with_extension("sh")
}

pub fn before(folder: &Path, path: &str) -> String {
    let all = std::iter::once(folder.to_owned()).chain(std::env::split_paths(path));
    match std::env::join_paths(all) {
        Ok(all) => all.to_string_lossy().into_owned(),
        Err(_) => path.to_owned(),
    }
}

fn written(mehd: &Path, name: &str) -> io::Result<String> {
    let mehd = mehd.to_string_lossy();
    let mehd = shlex::try_quote(&mehd).map_err(io::Error::other)?;
    Ok(format!("{BEGINS}exec {mehd} command {name} \"$@\"\n"))
}

pub fn lay_out(folder: &Path, mehd: &Path, names: &BTreeSet<String>) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let its = folder.to_string_lossy();
    let its = shlex::try_quote(&its).map_err(io::Error::other)?;
    let first = format!("export PATH={its}:\"$PATH\"\n");
    places(&puts_it_first(folder), &first, 0o644)?;
    startup::lay_out(folder)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !names.contains(&name) {
            fs::remove_file(entry.path())?;
        }
    }
    for name in names {
        places(&folder.join(name), &written(mehd, name)?, 0o755)?;
    }
    Ok(())
}

fn places(file: &Path, wanted: &str, mode: u32) -> io::Result<()> {
    if fs::read_to_string(file).is_ok_and(|now| now == wanted) {
        return Ok(());
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let coming = file.with_file_name(format!(".{name}.coming"));
    fs::write(&coming, wanted)?;
    fs::set_permissions(&coming, fs::Permissions::from_mode(mode))?;
    fs::rename(&coming, file)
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
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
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
    fn a_stand_in_comes_first_also_after_a_startup_file_put_another_there() {
        let all = meh_testing::Folder::new();
        let folder = all.join("a b/bin");
        lay_out(&folder, Path::new("mehd"), &named(&["gh"])).unwrap();
        let path = before(&folder, "/usr/bin:/bin");
        assert_eq!(path, format!("{}:/usr/bin:/bin", folder.display()));
        let its = "PATH=/own:$PATH; . \"$1\"; printf %s \"$PATH\"";
        let said = std::process::Command::new("/bin/sh")
            .args(["-c", its, "sh"])
            .arg(puts_it_first(&folder))
            .env("PATH", "/usr/bin")
            .output();
        let said = String::from_utf8(said.unwrap().stdout).unwrap();
        assert_eq!(said, format!("{}:/own:/usr/bin", folder.display()));
    }

    #[test]
    fn a_stand_in_is_never_taken_for_somebodys_own() {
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
