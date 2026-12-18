use wasmtime::Config;

pub fn config_for(os: &str) -> Config {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.signals_based_traps(false);
    if os == "macos" {
        config.target("pulley64").expect("Wasmtime comes with it");
    }
    config
}
