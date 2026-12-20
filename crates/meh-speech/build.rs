fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => find_libraries_beside_it(),
        Ok("macos") => start_without_the_newest_core_audio(),
        _ => {}
    }
}

fn start_without_the_newest_core_audio() {
    println!("cargo:rustc-link-arg-bins=-Wl,-weak_framework,CoreAudio");
}

fn find_libraries_beside_it() {
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    let is_debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    if let (true, Ok(built)) = (is_debug, std::env::var("DEP_TRANSCRIBE_CPP_LIB_DIR")) {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{built}");
    }
}
