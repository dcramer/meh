use std::time::Duration;
use wasmtime::Config;

pub fn config_for(os: &str) -> (Config, Duration) {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.epoch_interruption(true);
    config.signals_based_traps(false);
    let mut longest = 10;
    if os == "macos" {
        config.target("pulley64").expect("Wasmtime comes with it");
        longest = 30;
    }
    (config, Duration::from_secs(longest))
}
