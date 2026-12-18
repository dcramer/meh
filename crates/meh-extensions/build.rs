use std::{env, fs, path::Path};
use wasmtime::{Config, Engine};

#[path = "src/config.rs"]
mod config;

fn main() {
    for file in ["build.rs", "engine.wasm", "src/config.rs"] {
        println!("cargo:rerun-if-changed={file}");
    }
    let target = env::var("TARGET").unwrap();
    let is_mac = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    let target = if is_mac { "pulley64" } else { target.as_str() };
    let mut config: Config = config::config();
    config.target(target).unwrap();
    let engine = Engine::new(&config).unwrap();
    let ready = engine
        .precompile_module(&fs::read("engine.wasm").unwrap())
        .unwrap();
    let to = Path::new(&env::var_os("OUT_DIR").unwrap()).join("engine.cwasm");
    fs::write(to, ready).unwrap();
}
