mod claude;
mod cli;
mod codex;
mod gateway;
mod gone;
mod host;
mod moving;
mod network;
mod real;

use std::path::Path;

fn free_port() -> (std::net::TcpListener, u16) {
    const NEVER_GIVEN_OUT_BY_THE_SYSTEM: std::ops::Range<u16> = 20_000..30_000;
    std::iter::repeat_with(|| rand::random_range(NEVER_GIVEN_OUT_BY_THE_SYSTEM))
        .find_map(|port| Some((std::net::TcpListener::bind(("127.0.0.1", port)).ok()?, port)))
        .unwrap()
}

fn say_what_happened(home: &Path, log: &Path) {
    let log = std::fs::read_to_string(log).unwrap_or_default();
    let home = home.display();
    eprintln!("--- what mehd in {home} said:\n{log}--- its traces: ./dev trace --home {home}");
}
