use std::{env, process::Command};

const BUILD: &str = "../../scripts/pages.sh";
const MADE_OF: [&str; 8] = [
    "build.rs",
    BUILD,
    "../meh-proto/src/cards.json",
    "../../web/conversation/src",
    "../../web/conversation/build.mjs",
    "../../web/conversation/package.json",
    "../../web/conversation/package-lock.json",
    "../../web/conversation/tsconfig.json",
];

fn main() {
    for file in MADE_OF {
        println!("cargo:rerun-if-changed={file}");
    }
    let folder = env::var_os("OUT_DIR").unwrap();
    let output = Command::new(BUILD).arg(folder).output();
    let output = output.unwrap_or_else(|error| panic!("couldn't run {BUILD}: {error}"));
    let why = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{BUILD} failed: {why}");
}
