fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    let is_debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    if let (true, Ok(built)) = (is_debug, std::env::var("DEP_TRANSCRIBE_CPP_LIB_DIR")) {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{built}");
    }
}
