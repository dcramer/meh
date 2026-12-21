use std::path::{Path, PathBuf};

const OF_THE_PERSON: [&str; 10] = [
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

pub fn rusts_own(home: &Path) -> Option<(String, String)> {
    let folder = home.join(".rustup");
    let is = folder.to_str().filter(|_| folder.is_dir())?;
    Some(("RUSTUP_HOME".to_owned(), is.to_owned()))
}

pub fn toolchains(home: &Path) -> Vec<PathBuf> {
    let there = OF_THE_PERSON.iter().map(|path| home.join(path));
    there.filter(|path| path.exists()).collect()
}
