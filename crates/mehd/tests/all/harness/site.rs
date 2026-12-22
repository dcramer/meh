use std::{
    fmt::Display,
    fs,
    path::{Path, PathBuf},
};

const LOOK: &str = "---\nname: look\ndescription: Looks\n---\nLook.";

pub fn with_a_home(test: impl FnOnce(&Path)) {
    let home = meh_testing::Folder::new();
    unsafe {
        std::env::set_var("HOME", &*home);
        for set_elsewhere in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "ZDOTDIR", "BASH_ENV"] {
            std::env::remove_var(set_elsewhere);
        }
    }
    test(&home);
}

pub struct Site(meh_testing::Folder);

impl Site {
    pub fn new() -> Self {
        let at = meh_testing::Folder::new();
        for folder in ["repo", "account", "trees"] {
            fs::create_dir_all(at.join(folder)).unwrap();
        }
        let site = Self(at);
        site.write("repo/calc.py", "def add(a, b):\n    return a - b\n");
        site
    }

    pub fn path(&self, within: &str) -> PathBuf {
        self.0.join(within)
    }

    pub fn write(&self, within: &str, content: impl Display) -> PathBuf {
        write(&self.path(within), content)
    }

    pub fn has_the_skill_look(&self, skills: &str) {
        self.write(&format!("repo/{skills}/look/SKILL.md"), LOOK);
    }

    pub fn is_a_repository(&self) {
        self.0.repository("repo");
    }
}

pub fn write(path: &Path, content: impl Display) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content.to_string()).unwrap();
    path.to_owned()
}
