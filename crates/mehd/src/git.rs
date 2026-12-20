use crate::search_path;
use std::process::Command;

const SAYS_ANOTHER_REPOSITORY: [&str; 8] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

pub fn command() -> Command {
    let mut git = search_path::command("git");
    for name in SAYS_ANOTHER_REPOSITORY {
        git.env_remove(name);
    }
    git
}
