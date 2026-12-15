//! Gives the Windows program its icon and name. Does nothing for the others.

fn main() {
    for file in ["build.rs", "windows/meh.rc", "icons/meh.ico"] {
        println!("cargo:rerun-if-changed={file}");
    }
    let version = env!("CARGO_PKG_VERSION");
    let numbers = format!("NUMBERS={},0", version.replace('.', ","));
    let version = format!("VERSION={version}");
    embed_resource::compile("windows/meh.rc", [numbers, version])
        .manifest_optional()
        .unwrap();
}
