mod cli;
mod codex;
mod gateway;
mod host;
mod moving;
mod real;

use std::path::Path;

fn say_what_happened(home: &Path, log: &Path) {
    let log = std::fs::read_to_string(log).unwrap_or_default();
    let home = home.display();
    eprintln!("--- what mehd in {home} said:\n{log}--- its traces: ./dev trace --home {home}");
}
