use crate::processes::Environment;
use std::path::{Path, PathBuf};

pub const LEADS_TO_OURS: &str = "ZDOTDIR";

pub fn is_left_out_in(environment: &Environment) -> bool {
    environment.contains_key(LEADS_TO_OURS)
}

pub fn puts_it_first(folder: &Path) -> PathBuf {
    folder.with_extension("sh")
}
