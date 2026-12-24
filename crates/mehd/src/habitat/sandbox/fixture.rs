use super::{
    clone::{New, create},
    commits::{NotTaken, last_home, take_in},
    inside::pack_branch,
    objects::Packed,
    store::{bring_up_to_date, tips},
};
use crate::{
    adapter::Reply,
    git::{commit_at, git},
    habitat::{
        sandbox::{Asked, asked::Inside},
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
use std::{fs, os::unix::fs::PermissionsExt as _, path::PathBuf};

pub type Lies = Box<dyn Fn(&mut Value) + Send + Sync>;

pub struct Inhabited {
    pub is_older: bool,
    pub lies: Lies,
}

impl Runtime for Inhabited {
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
    fn end_room(&self, _: ThreadId) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn ask_room(&self, _: ThreadId, asked: Asked) -> Reply<'_, Value, NoAnswer> {
        Box::pin(async move {
            let is_listing = matches!(asked.what, Inside::List { .. });
            if self.is_older && is_listing {
                return Err(NoAnswer::IsOlder);
            }
            let mut said = asked.answer().map_err(|error| error.to_string())?;
            if is_listing {
                (self.lies)(&mut said);
            }
            Ok(said)
        })
    }
}

pub struct Project {
    pub fixture: Repo,
    pub store: PathBuf,
}

pub struct Room {
    pub tree: Worktree,
    pub git: PathBuf,
}

impl Project {
    pub fn new() -> Self {
        let fixture = Repo::new();
        let store = fixture.dir.join("stores/acme/api.git");
        let project = Self { fixture, store };
        project.updates_the_store();
        project
    }

    pub fn repo(&self) -> PathBuf {
        self.fixture.repo()
    }

    pub fn updates_the_store(&self) {
        bring_up_to_date(&self.store, &self.repo(), None).unwrap();
    }

    pub fn room(&self, title: &str, from: &str) -> Room {
        let git = self.fixture.dir.join(format!("rooms/{title}/git"));
        fs::create_dir_all(git.parent().unwrap()).unwrap();
        let tree = create(&New {
            store: &self.store,
            repo: &self.repo(),
            root: &self.fixture.dir.join("trees"),
            git: &git,
            title,
            from,
        });
        Room {
            tree: tree.unwrap(),
            git,
        }
    }

    pub fn packs(&self, room: &Room) -> Packed {
        pack_branch(
            &room.tree.path,
            &room.tree.branch,
            &tips(&self.store).unwrap(),
        )
        .unwrap()
    }

    pub fn takes(&self, room: &Room, packed: &Packed) -> Result<(), NotTaken> {
        let was = last_home(&self.repo(), &room.tree.branch)?;
        self.takes_after(&was, room, packed)
    }

    pub fn takes_after(&self, was: &str, room: &Room, packed: &Packed) -> Result<(), NotTaken> {
        take_in(&self.store, &self.repo(), &room.tree.branch, was, packed)
    }

    pub fn has(&self, commit: &str) -> bool {
        commit_at(&self.repo(), &format!("{commit}^{{commit}}")).is_some()
    }

    pub fn refs(&self) -> String {
        git(&self.repo(), ["for-each-ref"]).unwrap()
    }
}

impl Room {
    pub fn does(&self, args: &[&str]) -> String {
        git(&self.tree.path, args).unwrap()
    }

    pub fn head(&self) -> String {
        self.does(&["rev-parse", "HEAD"])
    }

    pub fn plants_programs(&self, leaves: &str) -> PathBuf {
        let (program, ran) = (self.git.join("planted"), self.git.join(leaves));
        fs::write(
            &program,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", ran.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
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
            self.does(&["config", name, program]);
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
        self.does(&["status"]);
        assert!(
            ran.exists(),
            "git runs them for whoever uses this repository"
        );
        fs::remove_file(&ran).unwrap();
        ran
    }
}
