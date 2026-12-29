use crate::{search_path::found_in, timed_command::answer_within};
use meh_daemon_common::home::home_folder;
use meh_proto::extension::{FoundPrograms, RequiredProgram};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const VERSION_CHECK_TIMEOUT: Duration = Duration::from_secs(20);

fn find_macos_app(app: &str) -> Option<PathBuf> {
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

fn find_program(needed: &RequiredProgram, path: &str) -> Option<PathBuf> {
    let mut programs = needed.programs().iter();
    let in_path = programs.find_map(|name| found_in(path, name));
    let is_mac = cfg!(target_os = "macos");
    in_path.or_else(|| {
        let mut apps = needed.apps().iter().filter(|_| is_mac);
        apps.find_map(|app| find_macos_app(app))
    })
}

pub fn find_programs(needed: &[RequiredProgram], path: &str) -> FoundPrograms {
    let found = needed
        .iter()
        .filter_map(|it| Some((it.key().to_owned(), find_program(it, path)?)));
    found.collect()
}

async fn meets_version(needed: &RequiredProgram, program: &Path, path: &str) -> bool {
    if !needed.has_a_version() {
        return true;
    }
    let mut command = Command::new(program);
    command.arg("--version").env("PATH", path);
    let output = answer_within(VERSION_CHECK_TIMEOUT, command).await;
    let output = output.and_then(Result::ok);
    output.is_some_and(|output| needed.is_new_enough(&String::from_utf8_lossy(&output.stdout)))
}

pub async fn unmet_requirements<'a>(
    needed: &'a [RequiredProgram],
    found: &FoundPrograms,
    path: &str,
) -> Vec<&'a RequiredProgram> {
    let mut missing = vec![];
    for it in needed {
        let ok = match found.get(it.key()) {
            Some(program) => meets_version(it, program, path).await,
            None => false,
        };
        if !ok {
            missing.push(it);
        }
    }
    missing
}

pub fn sandbox_read_paths(found: &FoundPrograms) -> Vec<PathBuf> {
    let mut paths = vec![];
    for program in found.values() {
        paths.push(program.clone());
        let real = program.canonicalize().ok();
        let parent = real.as_deref().and_then(Path::parent);
        let is_shared = |folder: &Path| folder.file_name().is_none_or(|name| name == "bin");
        paths.extend(
            parent
                .filter(|folder| !is_shared(folder))
                .map(Path::to_owned),
        );
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    fn needs(version: &str) -> Vec<RequiredProgram> {
        let from = "https://acme.dev";
        let toy = json!({"program": ["toy-stable", "toy"], "version": version, "from": from});
        let uv = json!({"program": "wheel-of-a-toy", "from": from});
        serde_json::from_value(json!([toy, uv])).unwrap()
    }

    #[tokio::test]
    async fn whats_there_has_to_be_new_enough_and_brings_its_own_folder() {
        let all = meh_testing::TestDir::new();
        let [bin, own] = ["bin", "toy-5.2.6"].map(|name| all.join(name));
        meh_testing::write_stub_script(&own, "toy", "echo 'Toy 5.2.6 LTS'");
        meh_testing::write_stub_script(&bin, "wheel-of-a-toy", "echo");
        symlink(own.join("toy"), bin.join("toy")).unwrap();
        let path = bin.display().to_string();
        let lacking = async |version: &str| {
            let needed = needs(version);
            let found = find_programs(&needed, &path);
            let missing = unmet_requirements(&needed, &found, "/usr/bin:/bin").await;
            missing
                .into_iter()
                .map(|it| it.key().to_owned())
                .collect::<Vec<_>>()
        };
        assert!(lacking("5.2").await.is_empty());
        assert_eq!(lacking("5.3").await, ["toy-stable"]);
        let found = find_programs(&needs("5.2"), &path);
        let mut reads = sandbox_read_paths(&found);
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
