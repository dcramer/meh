use std::path::{Path, PathBuf};

pub fn program(folder: &Path) -> Option<PathBuf> {
    let program = folder.join("antigravity");
    program.is_file().then_some(program)
}
