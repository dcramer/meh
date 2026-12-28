use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[expect(clippy::disallowed_methods, reason = "soon is its limit")]
pub async fn run_command(command: &mut tokio::process::Command) -> std::process::Output {
    let answers = command.kill_on_drop(true).output();
    crate::soon(answers).await.unwrap()
}

fn is_script(path: &Path) -> bool {
    let mut head = [0u8; 2];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| &head == b"#!")
}

fn node_shebang() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|folder| folder.join("node"))
        .find(|program| program.is_file())
        .and_then(|program| std::fs::canonicalize(program).ok());
    if let Some(node) = found
        && let Some(text) = node.to_str()
        && text.len() <= 120
        && !text.chars().any(char::is_whitespace)
        && !is_script(&node)
    {
        return format!("#!{text}");
    }
    "#!/usr/bin/env node".to_owned()
}

#[track_caller]
pub fn sleep_script(folder: &Path) -> PathBuf {
    let shows_its_environment = folder.join("sleep");
    let script = format!(
        "{}\nconst seconds = Number(process.argv[2]);\nsetTimeout(() => {{}}, (Number.isFinite(seconds) ? seconds : 600) * 1000);\n",
        node_shebang()
    );
    std::fs::write(&shows_its_environment, script).expect("a lasting program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            &shows_its_environment,
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("executable lasting program");
    }
    shows_its_environment
}

#[cfg(unix)]
pub fn write_stub_script(folder: &Path, name: &str, says: &str) {
    std::fs::create_dir_all(folder).unwrap();
    let file = folder.join(name);
    let beside = folder.join(format!("{name}.new"));
    std::fs::write(&beside, format!("#!/bin/sh\n{says}\n")).unwrap();
    std::fs::set_permissions(&beside, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::rename(beside, file).unwrap();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::TestDir;
    use std::process::Command;

    #[test]
    fn runs_and_waits_until_stopped() {
        let folder = TestDir::new();
        let program = sleep_script(&folder);
        assert!(Command::new(&program).arg("0").status().unwrap().success());
        let mut child = Command::new(&program).arg("60").spawn().unwrap();
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        let status = child.wait().unwrap();
        assert!(!status.success());
    }
}
