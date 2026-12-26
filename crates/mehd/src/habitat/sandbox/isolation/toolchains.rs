use std::path::{Path, PathBuf};

const USER_TOOLCHAIN_DIRS: [&str; 10] = [
    ".cargo/bin",
    ".rustup",
    ".nvm/versions",
    ".volta",
    ".bun/bin",
    ".deno/bin",
    ".pyenv/versions",
    ".local/share/uv/python",
    ".cache/ms-playwright",
    "Library/Caches/ms-playwright",
];

pub fn rustup_home_env(home: &Path) -> Option<(String, String)> {
    let dir = home.join(".rustup");
    let path = dir.to_str().filter(|_| dir.is_dir())?;
    Some(("RUSTUP_HOME".to_owned(), path.to_owned()))
}

pub fn host_toolchain_dirs(home: &Path) -> Vec<PathBuf> {
    let dirs = USER_TOOLCHAIN_DIRS.iter().map(|path| home.join(path));
    dirs.filter(|path| path.exists()).collect()
}
