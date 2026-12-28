use std::{env, fs, path::Path};

use wasmtime::Engine;

const COMPAT_ENGINE: &str = "src/compat_tests/engine_0_2_0.wasm";

#[path = "src/config.rs"]
mod config;

fn main() {
    for file in ["build.rs", "engine.wasm", "src/config.rs", COMPAT_ENGINE] {
        println!("cargo:rerun-if-changed={file}");
    }
    let target = env::var("TARGET").unwrap();
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let to = env::var_os("OUT_DIR").unwrap();
    let make = |from: &str, name: &str, os: &str| {
        let (mut config, _) = config::config_for(os);
        if os != "macos" {
            config.target(&target).unwrap();
        }
        let engine = Engine::new(&config).unwrap();
        let ready = engine.precompile_module(&fs::read(from).unwrap()).unwrap();
        fs::write(Path::new(&to).join(name), ready).unwrap();
    };
    make("engine.wasm", "engine.cwasm", &os);
    println!("cargo:rustc-check-cfg=cfg(has_the_older_engine)");
    if env::var("PROFILE").unwrap() == "debug" {
        println!("cargo:rustc-cfg=has_the_older_engine");
        make(COMPAT_ENGINE, "older.cwasm", &os);
        make("engine.wasm", "pulley.cwasm", "macos");
    }
}
