use meh_proto::id::ThreadId;
use std::{
    fmt::Display,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const LOOK: &str = "---\nname: look\ndescription: Looks\n---\nLook.";

pub struct Site(PathBuf);

impl Site {
    pub fn new() -> Self {
        let at = std::env::temp_dir().join(format!("meh-bench-{}", ThreadId::made_at(1)));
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
        let git = "git init -q -b main && git add -f . && git -c user.name=T -c user.email=t@example.com \
                   -c commit.gpgsign=false commit -q -m first";
        let made = Command::new("sh")
            .args(["-c", git])
            .current_dir(self.path("repo"))
            .status();
        assert!(made.unwrap().success());
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn write(path: &Path, content: impl Display) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content.to_string()).unwrap();
    path.to_owned()
}
