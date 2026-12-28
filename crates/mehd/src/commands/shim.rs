use crate::search_path::all_in;
use meh_harness::shell::puts_it_first;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const SHIM_HEADER: &str = "#!/bin/sh\n: meh\n";

pub fn is_shim(program: &Path) -> bool {
    let mut header = vec![0; SHIM_HEADER.len()];
    let read = File::open(program).and_then(|mut file| file.read_exact(&mut header));
    read.is_ok() && header == SHIM_HEADER.as_bytes()
}

pub fn find_non_shim(path: &str, name: &str) -> Option<PathBuf> {
    all_in(path, name).find(|program| !is_shim(program))
}

pub fn prepend_to_path(folder: &Path, path: &str) -> String {
    let entries = std::iter::once(folder.to_owned()).chain(std::env::split_paths(path));
    match std::env::join_paths(entries) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        Err(_) => path.to_owned(),
    }
}

fn shim_script(mehd: &Path, name: &str) -> io::Result<String> {
    let mehd = mehd.to_string_lossy();
    let mehd = shlex::try_quote(&mehd).map_err(io::Error::other)?;
    Ok(format!("{SHIM_HEADER}exec {mehd} command {name} \"$@\"\n"))
}

pub fn sync_shims(folder: &Path, mehd: &Path, names: &BTreeSet<String>) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let quoted = folder.to_string_lossy();
    let quoted = shlex::try_quote(&quoted).map_err(io::Error::other)?;
    let path_script = format!("export PATH={quoted}:\"$PATH\"\n");
    write_if_changed(&puts_it_first(folder), &path_script, 0o644)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !names.contains(&name) {
            fs::remove_file(entry.path())?;
        }
    }
    for name in names {
        write_if_changed(&folder.join(name), &shim_script(mehd, name)?, 0o755)?;
    }
    Ok(())
}

pub(super) fn write_if_changed(file: &Path, wanted: &str, mode: u32) -> io::Result<()> {
    if fs::read_to_string(file).is_ok_and(|now| now == wanted) {
        return Ok(());
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let temp = file.with_file_name(format!(".{name}.coming"));
    fs::write(&temp, wanted)?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(mode))?;
    fs::rename(&temp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn there_is_one_for_each_command_and_none_for_what_is_gone() {
        let root = meh_testing::TestDir::new();
        let folder = root.join("bin");
        sync_shims(&folder, Path::new("mehd"), &name_set(&[])).unwrap();
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        sync_shims(
            &folder,
            Path::new("/a b/mehd"),
            &name_set(&["gh", "sentry"]),
        )
        .unwrap();
        let content = fs::read_to_string(folder.join("sentry")).unwrap();
        assert!(content.ends_with("exec '/a b/mehd' command sentry \"$@\"\n"));
        assert!(is_shim(&folder.join("gh")));
        sync_shims(&folder, Path::new("/new/mehd"), &name_set(&["sentry"])).unwrap();
        let content = fs::read_to_string(folder.join("sentry")).unwrap();
        assert!(content.contains("/new/mehd"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_shim_comes_first_also_after_a_startup_file_put_another_there() {
        let root = meh_testing::TestDir::new();
        let folder = root.join("a b/bin");
        sync_shims(&folder, Path::new("mehd"), &name_set(&["gh"])).unwrap();
        let path = prepend_to_path(&folder, "/usr/bin:/bin");
        assert_eq!(path, format!("{}:/usr/bin:/bin", folder.display()));
        let script = "PATH=/own:$PATH; . \"$1\"; printf %s \"$PATH\"";
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", script, "sh"])
            .arg(puts_it_first(&folder))
            .env("PATH", "/usr/bin")
            .output();
        let output = String::from_utf8(output.unwrap().stdout).unwrap();
        assert_eq!(output, format!("{}:/own:/usr/bin", folder.display()));
    }

    #[test]
    fn a_shim_is_never_taken_for_somebodys_own() {
        let root = meh_testing::TestDir::new();
        let folders = ["bin", "another/bin", "own"].map(|name| root.join(name));
        let [ours, another, own] = &folders;
        for folder in [ours, another] {
            sync_shims(folder, Path::new("mehd"), &name_set(&["sentry"])).unwrap();
        }
        let path = std::env::join_paths(&folders).unwrap();
        let path = path.to_str().unwrap();
        assert_eq!(find_non_shim(path, "sentry"), None);
        fs::create_dir(own).unwrap();
        let binary = own.join("sentry");
        fs::write(&binary, "").unwrap();
        assert_eq!(find_non_shim(path, "sentry"), None, "it can't run");
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_non_shim(path, "sentry"), Some(binary));
    }
}
