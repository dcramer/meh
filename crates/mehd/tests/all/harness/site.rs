use meh_testing::{Requirement, require};
use std::{
    fmt::Display,
    fs,
    path::{Path, PathBuf},
};

pub const WHAT_LOOK_SAYS: &str = "Look at it with both eyes";

pub fn with_a_home(test: impl FnOnce(&Path)) {
    require(Requirement::LimitsOnPorts);
    let home = meh_testing::TestDir::new();
    unsafe { std::env::set_var("HOME", &*home) };
    test(&home);
}

pub struct Site(meh_testing::TestDir);

impl Site {
    pub fn new() -> Self {
        let at = meh_testing::TestDir::new();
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
        let look = format!("---\nname: look\ndescription: Looks\n---\n{WHAT_LOOK_SAYS}.");
        self.write(&format!("repo/{skills}/look/SKILL.md"), look);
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
