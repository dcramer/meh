use super::{
    clone::{CloneSpec, create},
    commits::{SyncError, last_synced_commit, sync_commits},
    guest_git::pack_branch,
    objects::Packed,
    store::{sync_store, tips},
};
use crate::{
    adapter::Reply,
    git::{commit_at, git},
    habitat::{
        sandbox::{SandboxRequest, requests::SandboxAction},
        worktree::Worktree,
    },
    repository::fixture::Repo,
    runner::{
        NoAnswer, ProgramMatch, RunningScript, Runtime, StartResult, StartScript, StartSession,
        Uses,
    },
};
use meh_proto::id::ThreadId;
use serde_json::Value;
use std::{fs, path::PathBuf};

pub type ListingMutator = Box<dyn Fn(&mut Value) + Send + Sync>;

pub struct MockSandboxRuntime {
    pub is_older: bool,
    pub mutate_listing: ListingMutator,
}

impl Runtime for MockSandboxRuntime {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        unreachable!()
    }
    fn start_script(&self, _: StartScript) -> Reply<'_, RunningScript> {
        unreachable!()
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        unreachable!()
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }
    fn uses(&self) -> Reply<'_, Uses> {
        unreachable!()
    }
    fn stop_sandbox(&self, _: ThreadId) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn sandbox_request(&self, _: ThreadId, request: SandboxRequest) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            let is_listing = matches!(request.action, SandboxAction::List { .. });
            if self.is_older && is_listing {
                return Err(NoAnswer::IsOlder);
            }
            let mut said = request.execute().map_err(|error| error.to_string())?;
            if is_listing {
                (self.mutate_listing)(&mut said);
            }
            Ok(said)
        })
    }
}

pub struct Project {
    pub fixture: Repo,
    pub store: PathBuf,
}

pub struct SandboxCheckout {
    pub tree: Worktree,
    pub git: PathBuf,
}

impl Project {
    pub fn new() -> Self {
        let fixture = Repo::new();
        let store = fixture.dir.join("stores/acme/api.git");
        let project = Self { fixture, store };
        project.sync_store();
        project
    }

    pub fn repo(&self) -> PathBuf {
        self.fixture.repo()
    }

    pub fn sync_store(&self) {
        sync_store(&self.store, &self.repo(), None).unwrap();
    }

    pub fn create_sandbox(&self, title: &str, from: &str) -> SandboxCheckout {
        let git = self.fixture.dir.join(format!("rooms/{title}/git"));
        fs::create_dir_all(git.parent().unwrap()).unwrap();
        let tree = create(&CloneSpec {
            store: &self.store,
            repo: &self.repo(),
            root: &self.fixture.dir.join("trees"),
            git: &git,
            title,
            from,
        });
        SandboxCheckout {
            tree: tree.unwrap(),
            git,
        }
    }

    pub fn pack(&self, sandbox: &SandboxCheckout) -> Packed {
        pack_branch(
            &sandbox.tree.path,
            &sandbox.tree.branch,
            &tips(&self.store).unwrap(),
        )
        .unwrap()
    }

    pub fn sync(&self, sandbox: &SandboxCheckout, packed: &Packed) -> Result<(), SyncError> {
        let baseline = last_synced_commit(&self.repo(), &sandbox.tree.branch)?;
        self.sync_after(&baseline, sandbox, packed)
    }

    pub fn sync_after(
        &self,
        baseline: &str,
        sandbox: &SandboxCheckout,
        packed: &Packed,
    ) -> Result<(), SyncError> {
        sync_commits(
            &self.store,
            &self.repo(),
            &sandbox.tree.branch,
            baseline,
            packed,
        )
    }

    pub fn has(&self, commit: &str) -> bool {
        commit_at(&self.repo(), &format!("{commit}^{{commit}}")).is_some()
    }

    pub fn refs(&self) -> String {
        git(&self.repo(), ["for-each-ref"]).unwrap()
    }
}

impl SandboxCheckout {
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.tree.path, args).unwrap()
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    pub fn plant_malicious_config(&self) -> PathBuf {
        let (program, ran) = (self.git.join("planted"), self.git.join("ran"));
        let script = format!("touch '{}'\ncat", ran.display());
        meh_testing::write_stub_script(&self.git, "planted", &script);
        let program = program.to_str().unwrap();
        for name in [
            "core.fsmonitor",
            "core.sshCommand",
            "core.pager",
            "diff.external",
            "filter.own.clean",
            "filter.own.smudge",
            "gpg.program",
            "uploadpack.packObjectsHook",
        ] {
            self.git(&["config", name, program]);
        }
        let hooks = self.git.join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        for hook in [
            "post-checkout",
            "reference-transaction",
            "post-index-change",
        ] {
            fs::copy(program, hooks.join(hook)).unwrap();
        }
        fs::create_dir_all(self.git.join("info")).unwrap();
        fs::write(self.git.join("info/attributes"), "* filter=own\n").unwrap();
        self.git(&["status"]);
        assert!(
            ran.exists(),
            "git runs them for whoever uses this repository"
        );
        fs::remove_file(&ran).unwrap();
        ran
    }
}
