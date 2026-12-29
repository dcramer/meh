use std::{env, path::Path, process::Command};

const SCRIPT: &str = "../../scripts/version.sh";
const DEV_VERSION: &str = "0.1.1-dev.1442";
const DEV_BUILD: &str = "1442";

fn main() {
    for given in ["MEH_VERSION", "MEH_BUILD", "MEH_BUILT_FOR"] {
        println!("cargo:rerun-if-env-changed={given}");
    }
    println!("cargo:rerun-if-changed=build.rs");
    let given = |name| env::var(name).ok();
    let built_for = given("MEH_BUILT_FOR").unwrap_or_else(|| "dev".to_owned());
    let is_debug = env::var("PROFILE").as_deref() == Ok("debug");
    let (version, build) = match (given("MEH_VERSION"), given("MEH_BUILD")) {
        (None, None) if is_debug && built_for == "dev" => {
            (DEV_VERSION.to_owned(), DEV_BUILD.to_owned())
        }
        (version, build) => {
            println!("cargo:rerun-if-changed={SCRIPT}");
            let version = version.unwrap_or_else(|| from_git(&[]));
            let of_its_name = version.split_once("-dev.").map(|(_, build)| {
                let build = build.split_once('+').map_or(build, |(build, _)| build);
                build.to_owned()
            });
            let build = build
                .or(of_its_name)
                .unwrap_or_else(|| from_git(&["--build"]));
            (version, build)
        }
    };
    assert!(build.parse::<u32>().is_ok(), "{build} isn't a build number");
    println!("cargo:rustc-env=MEH_VERSION={version}");
    println!("cargo:rustc-env=MEH_BUILD={build}");
    println!("cargo:rustc-env=MEH_BUILT_FOR={built_for}");
}

fn from_git(about: &[&str]) -> String {
    for file in ["HEAD", "logs/HEAD"] {
        let at = said_by(Command::new("git").args(["rev-parse", "--git-path", file]));
        if Path::new(&at).exists() {
            println!("cargo:rerun-if-changed={at}");
        }
    }
    said_by(Command::new(SCRIPT).args(about))
}

fn said_by(command: &mut Command) -> String {
    let output = command.output();
    let output = output.unwrap_or_else(|error| panic!("couldn't run {command:?}: {error}"));
    let why = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?} failed: {why}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}
