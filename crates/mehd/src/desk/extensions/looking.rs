use crate::{home::home_folder, search_path::found_in};
use meh_proto::extension::{FoundPrograms, Needed};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, time::timeout};

const SAYS_ITS_VERSION_WITHIN: Duration = Duration::from_secs(20);

fn in_apps(app: &str) -> Option<PathBuf> {
    let program = Path::new(&format!("{app}.app"))
        .join("Contents/MacOS")
        .join(app);
    let folders = [
        PathBuf::from("/Applications"),
        home_folder().join("Applications"),
    ];
    let mut all = folders.into_iter().map(|folder| folder.join(&program));
    all.find(|program| program.is_file())
}

fn place_of(needed: &Needed, path: &str) -> Option<PathBuf> {
    let mut programs = needed.programs().iter();
    let in_path = programs.find_map(|name| found_in(path, name));
    let is_mac = cfg!(target_os = "macos");
    in_path.or_else(|| {
        let mut apps = needed.apps().iter().filter(|_| is_mac);
        apps.find_map(|app| in_apps(app))
    })
}

pub fn places(needed: &[Needed], path: &str) -> FoundPrograms {
    let found = needed
        .iter()
        .filter_map(|it| Some((it.key().to_owned(), place_of(it, path)?)));
    found.collect()
}

async fn is_new_enough(needed: &Needed, program: &Path, path: &str) -> bool {
    if !needed.has_a_version() {
        return true;
    }
    let asked = Command::new(program)
        .arg("--version")
        .env("PATH", path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let said = timeout(SAYS_ITS_VERSION_WITHIN, asked).await;
    let said = said.ok().and_then(Result::ok);
    said.is_some_and(|said| needed.is_new_enough(&String::from_utf8_lossy(&said.stdout)))
}

pub async fn lacks<'a>(needed: &'a [Needed], found: &FoundPrograms, path: &str) -> Vec<&'a Needed> {
    let mut lacks = vec![];
    for it in needed {
        let is_fine = match found.get(it.key()) {
            Some(program) => is_new_enough(it, program, path).await,
            None => false,
        };
        if !is_fine {
            lacks.push(it);
        }
    }
    lacks
}

pub fn read_by(found: &FoundPrograms) -> Vec<PathBuf> {
    let mut all = vec![];
    for program in found.values() {
        all.push(program.clone());
        let real = program.canonicalize().ok();
        let its_own = real.as_deref().and_then(Path::parent);
        let is_shared = |folder: &Path| folder.file_name().is_none_or(|name| name == "bin");
        all.extend(
            its_own
                .filter(|folder| !is_shared(folder))
                .map(Path::to_owned),
        );
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt as _, symlink},
    };

    fn needs(version: &str) -> Vec<Needed> {
        let from = "https://acme.dev";
        let toy = json!({"program": ["toy-stable", "toy"], "version": version, "from": from});
        let uv = json!({"program": "wheel-of-a-toy", "from": from});
        serde_json::from_value(json!([toy, uv])).unwrap()
    }

    #[tokio::test]
    async fn whats_there_has_to_be_new_enough_and_brings_its_own_folder() {
        let all = meh_testing::Folder::new();
        let [bin, own] = ["bin", "toy-5.2.6"].map(|name| all.join(name));
        for folder in [&bin, &own] {
            fs::create_dir(folder).unwrap();
        }
        for (program, says) in [
            (own.join("toy"), "Toy 5.2.6 LTS"),
            (bin.join("wheel-of-a-toy"), ""),
        ] {
            fs::write(&program, format!("#!/bin/sh\necho '{says}'\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        symlink(own.join("toy"), bin.join("toy")).unwrap();
        let path = bin.display().to_string();
        let lacking = async |version: &str| {
            let needed = needs(version);
            let found = places(&needed, &path);
            let lacks = lacks(&needed, &found, "/usr/bin:/bin").await;
            lacks
                .into_iter()
                .map(|it| it.key().to_owned())
                .collect::<Vec<_>>()
        };
        assert!(lacking("5.2").await.is_empty());
        assert_eq!(lacking("5.3").await, ["toy-stable"]);
        let found = places(&needs("5.2"), &path);
        let mut reads = read_by(&found);
        reads.sort();
        let mut expected = [
            bin.join("toy"),
            bin.join("wheel-of-a-toy"),
            own.canonicalize().unwrap(),
        ];
        expected.sort();
        assert_eq!(reads, expected);

        fs::remove_file(bin.join("toy")).unwrap();
        assert_eq!(lacking("5.2").await, ["toy-stable"]);
    }
}
