use std::path::{Path, PathBuf};

#[track_caller]
pub fn lasting_program(folder: &Path) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut all = std::env::split_paths(&path).map(|folder| folder.join("sleep"));
    let from_the_system = all.find(|program| program.is_file()).expect("sleep");
    let shows_its_environment = folder.join("sleep");
    std::fs::copy(from_the_system, &shows_its_environment).expect("a copy of sleep");
    shows_its_environment
}
