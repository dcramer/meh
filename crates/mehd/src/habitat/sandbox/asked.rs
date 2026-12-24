use super::{
    inside::{self, parts},
    objects::Packed,
    older,
};
use crate::{
    git::git,
    habitat::{
        Question,
        worktree::{self, OnUnsaved, Worktree, uncommitted},
    },
    repository,
    worker::WorkerError,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    pub tree: Worktree,
    pub what: Inside,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Inside {
    Question {
        question: Question,
    },
    Look,
    TakeOut {
        file: String,
    },
    List {
        path: String,
        may_be_a_folder: bool,
    },
    Read {
        file: PathBuf,
        mark: parts::Mark,
        from: u64,
    },
    Pack {
        known: Vec<String>,
    },
    BringIn {
        packed: Packed,
        name: String,
    },
    CopyIn {
        from: PathBuf,
        files: Vec<String>,
    },
    Push {
        commit: String,
    },
    Rename {
        from: String,
        to: String,
    },
    Save {
        on_unsaved: OnUnsaved,
    },
    Restore {
        git: PathBuf,
    },
    Forget {
        git: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub is_saved: bool,
    pub leaves_nothing_else: bool,
}

impl Asked {
    pub fn answer(self) -> Result<Value, WorkerError> {
        let Self { tree, what } = self;
        Ok(match what {
            Inside::Question { question } => question.answer(&tree)?,
            Inside::Look => json!(worktree::look(&tree.path, &tree)?),
            Inside::TakeOut { file } => json!(older::read_file_in(&tree.path, &file)),
            Inside::List {
                path,
                may_be_a_folder,
            } => json!(parts::list(&tree.path, &path, may_be_a_folder)),
            Inside::Read { file, mark, from } => json!(parts::read(&file, mark, from)),
            Inside::Pack { known } => {
                json!(inside::pack_branch(&tree.path, &tree.branch, &known)?)
            }
            Inside::BringIn { packed, name } => {
                json!(inside::bring_in(&tree.path, &packed, &name)?)
            }
            Inside::CopyIn { from, files } => {
                let copied = repository::copy(&from, &tree.path, &files);
                json!(copied.map_err(|error| WorkerError::Agent(error.to_string()))?)
            }
            Inside::Push { commit } => json!(inside::push(&tree, &commit)?),
            Inside::Rename { from, to } => {
                git(&tree.path, ["branch", "-m", "--", &from, &to])?;
                Value::Null
            }
            Inside::Save { on_unsaved } => json!(save(&tree, on_unsaved)?),
            Inside::Restore { git } => json!(inside::restore(&git, &tree)?),
            Inside::Forget { git } => {
                inside::forget(&git, &tree)?;
                json!(leaves_nothing_else(&git, &tree))
            }
        })
    }
}

fn save(tree: &Worktree, on_unsaved: OnUnsaved) -> Result<Saved, WorkerError> {
    Ok(Saved {
        is_saved: inside::save(tree, on_unsaved)?,
        leaves_nothing_else: leaves_nothing_else(&tree.path, tree),
    })
}

fn leaves_nothing_else(git_in: &Path, tree: &Worktree) -> bool {
    let (own, unsaved) = (
        worktree::own_branch(&tree.branch),
        uncommitted(&tree.branch),
    );
    let ask = ["for-each-ref", "--format=%(refname)"];
    let has = |refs: &[&str]| git(git_in, ask.iter().chain(refs));
    let more = has(&["refs/heads", &unsaved, "refs/stash"]).and_then(|all| {
        let (known, others): (Vec<_>, Vec<_>) = all.lines().partition(|name| *name == own);
        let of = ["rev-list", "--max-count=1", "HEAD", "--tags"]
            .into_iter()
            .chain(others);
        git(git_in, of.chain(["--not", "--remotes"]).chain(known))
    });
    more.is_ok_and(|more| more.is_empty()) && !has_submodules(git_in)
}

fn has_submodules(git_in: &Path) -> bool {
    let modules = git(git_in, ["rev-parse", "--git-path", "modules"]);
    let is_there = modules.map(|its| git_in.join(its).try_exists().unwrap_or(true));
    is_there.unwrap_or(true)
}
