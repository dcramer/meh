use super::{
    guest_git::{self, parts},
    legacy_read,
    objects::Packed,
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
pub struct SandboxRequest {
    pub tree: Worktree,
    pub what: SandboxAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum SandboxAction {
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveResult {
    pub is_saved: bool,
    pub leaves_nothing_else: bool,
}

impl SandboxRequest {
    pub fn execute(self) -> Result<Value, WorkerError> {
        let Self { tree, what } = self;
        Ok(match what {
            SandboxAction::Question { question } => question.answer(&tree)?,
            SandboxAction::Look => json!(worktree::inspect(&tree.path, &tree)?),
            SandboxAction::TakeOut { file } => json!(legacy_read::read_file_in(&tree.path, &file)),
            SandboxAction::List {
                path,
                may_be_a_folder,
            } => json!(parts::list(&tree.path, &path, may_be_a_folder)),
            SandboxAction::Read { file, mark, from } => json!(parts::read(&file, mark, from)),
            SandboxAction::Pack { known } => {
                json!(guest_git::pack_branch(&tree.path, &tree.branch, &known)?)
            }
            SandboxAction::BringIn { packed, name } => {
                json!(guest_git::bring_in(&tree.path, &packed, &name)?)
            }
            SandboxAction::CopyIn { from, files } => {
                let copied = repository::copy(&from, &tree.path, &files);
                json!(copied.map_err(|error| WorkerError::Agent(error.to_string()))?)
            }
            SandboxAction::Push { commit } => json!(guest_git::push(&tree, &commit)?),
            SandboxAction::Rename { from, to } => {
                git(&tree.path, ["branch", "-m", "--", &from, &to])?;
                Value::Null
            }
            SandboxAction::Save { on_unsaved } => json!(apply_save_request(&tree, on_unsaved)?),
            SandboxAction::Restore { git } => json!(guest_git::restore(&git, &tree)?),
        })
    }
}

fn apply_save_request(tree: &Worktree, on_unsaved: OnUnsaved) -> Result<SaveResult, WorkerError> {
    Ok(SaveResult {
        is_saved: guest_git::save(tree, on_unsaved)?,
        leaves_nothing_else: has_no_extra_git_state(&tree.path, tree),
    })
}

fn has_no_extra_git_state(git_dir: &Path, tree: &Worktree) -> bool {
    let (own, unsaved) = (
        worktree::own_branch(&tree.branch),
        uncommitted(&tree.branch),
    );
    let args = ["for-each-ref", "--format=%(refname)"];
    let list_refs = |refs: &[&str]| git(git_dir, args.iter().chain(refs));
    let extra = list_refs(&["refs/heads", &unsaved, "refs/stash"]).and_then(|all| {
        let (known, others): (Vec<_>, Vec<_>) = all.lines().partition(|name| *name == own);
        let rev_args = ["rev-list", "--max-count=1", "HEAD", "--tags"]
            .into_iter()
            .chain(others);
        git(git_dir, rev_args.chain(["--not", "--remotes"]).chain(known))
    });
    extra.is_ok_and(|extra| extra.is_empty()) && !has_submodules(git_dir)
}

fn has_submodules(git_dir: &Path) -> bool {
    let modules = git(git_dir, ["rev-parse", "--git-path", "modules"]);
    let exists = modules.map(|path| git_dir.join(path).try_exists().unwrap_or(true));
    exists.unwrap_or(true)
}
