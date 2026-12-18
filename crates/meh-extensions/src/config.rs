use wasmtime::Config;

pub fn config() -> Config {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.signals_based_traps(false);
    config
}
