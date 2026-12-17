use crate::home::Home;
use meh_link::shared::Diagnostics;
use std::{io, path::PathBuf};

fn file(home: &Home) -> PathBuf {
    home.0.join("diagnostics.json")
}

pub fn resume(home: &Home) {
    let saved = std::fs::read(file(home)).ok();
    let saved = saved.and_then(|text| serde_json::from_slice::<Diagnostics>(&text).ok());
    saved.unwrap_or_default().apply();
}

pub fn save(home: &Home, setting: &Diagnostics) -> io::Result<()> {
    std::fs::write(file(home), serde_json::to_vec(setting)?)
}
