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

pub fn toolchains(home: &Path) -> Vec<PathBuf> {
    let there = OF_THE_PERSON.iter().map(|path| home.join(path));
    there.filter(|path| path.exists()).collect()
}
