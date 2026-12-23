use meh_version::{VERSION, Version};
use std::env;

fn main() {
    for file in ["build.rs", "windows/meh.rc", "icons/meh.ico"] {
        println!("cargo:rerun-if-changed={file}");
    }
    let [major, minor, patch, build] = Version::own().four_numbers();
    let numbers = format!("NUMBERS={major},{minor},{patch},{build}");
    let version = format!("VERSION={VERSION}");
    embed_resource::compile("windows/meh.rc", [numbers, version])
        .manifest_optional()
        .unwrap();
    identify_windows_build();
}

fn identify_windows_build() {
    if env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-gnu")) {
        println!("cargo:rustc-link-arg-bins=-Wl,--build-id");
    }
}
