use std::{env, path::Path, process::Command};

const SCRIPT: &str = "../../scripts/version.sh";

fn main() {
    println!("cargo:rerun-if-env-changed=MEH_VERSION");
    for file in ["build.rs", SCRIPT] {
        println!("cargo:rerun-if-changed={file}");
    }
    let given = env::var("MEH_VERSION").ok();
    let version = given.unwrap_or_else(from_git);
    println!("cargo:rustc-env=MEH_VERSION={version}");
}

fn from_git() -> String {
    for file in ["HEAD", "logs/HEAD"] {
        let at = said_by(Command::new("git").args(["rev-parse", "--git-path", file]));
        if Path::new(&at).exists() {
            println!("cargo:rerun-if-changed={at}");
        }
    }
    said_by(&mut Command::new(SCRIPT))
}

fn said_by(command: &mut Command) -> String {
    let output = command.output();
    let output = output.unwrap_or_else(|error| panic!("couldn't run {command:?}: {error}"));
    let why = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?} failed: {why}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}
