use super::{
    asked::{Asked, Inside, Saved},
    clone, commits,
    objects::Packed,
    room::{LastSaid, Room},
    store,
};
use crate::{
    git::Result as Done,
    habitat::{
        Habitat, Leaving, Look, NewTree, NotTaken, OnUnsaved, Pushed, Question, Reply, Repos,
        Restored, Taken, Wants,
        worktree::{self, Within, Worktree, why_off_its_own},
    },
    log_error,
    passage::Passage,
    private::remove,
    repository::{self, ForAgents, Toward, for_agents, included, included_for_agents},
    runner::{NoAnswer, Runtime},
    way::Way,
    worker::WorkerError,
};
use meh_link::api::Commits;
use meh_proto::{folder::Look as InFolder, id::ThreadId, remote::github_repository};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Lodging {
    pub room: Room,
    pub store: PathBuf,
    pub repository: String,
}

#[derive(Clone)]
pub struct Sandbox {
    pub thread: ThreadId,
    pub repos: Arc<dyn Repos>,
    pub runtime: Arc<dyn Runtime>,
    pub tree: Worktree,
    pub lodging: Lodging,
}

const ANSWERS_WITHIN: Duration = Duration::from_secs(10 * 60);
const MOST_TRIES_TO_COME_HOME: usize = 5;
const ASKED_WHILE_IT_RESTS: [Question; 2] = [Question::LastWorkedIn, Question::IsUntouched];

pub(super) type Outcome<T> = Result<T, WorkerError>;

fn agent(error: impl ToString) -> WorkerError {
    WorkerError::Agent(error.to_string())
}

pub struct NewSandbox {
    pub room: Room,
    pub stores: PathBuf,
    pub passage: Option<Passage>,
}

impl NewSandbox {
    pub fn make(self, new: &NewTree) -> Outcome<(Worktree, Lodging)> {
        let Self {
            room,
            stores,
            passage,
        } = self;
        let repository =
            super::refused::github_repository_of(&new.repo, &new.from).map_err(agent)?;
        let store = store::store_of(&stores, &repository);
        if let Err(error) = store::bring_up_to_date(&store, &new.repo, passage.as_ref()) {
            if !store.exists() {
                return Err(error.into());
            }
            tracing::warn!("exception.message" = %error, "a sandbox starts from what's known");
        }
        room.remove().and_then(|()| room.make()).map_err(agent)?;
        let made = clone::create(&clone::New {
            store: &store,
            repo: &new.repo,
            root: &new.root,
            git: &room.git(),
            title: &new.title,
            from: &new.from,
        });
        let tree = made.inspect_err(|_| {
            let _ = room.remove();
        })?;
        let lodging = Lodging {
            room,
            store,
            repository,
        };
        Ok((tree, lodging))
    }
}

impl Sandbox {
    pub(super) async fn inside<T: DeserializeOwned>(&self, what: Inside) -> Outcome<T> {
        Ok(self.asks(what).await?)
    }

    pub(super) async fn asks<T: DeserializeOwned>(&self, what: Inside) -> Result<T, NoAnswer> {
        let tree = self.tree.clone();
        let asked = self.runtime.ask_room(self.thread, Asked { tree, what });
        let said = timeout(ANSWERS_WITHIN, asked).await;
        let said = said.map_err(|_| "the sandbox doesn't answer".to_owned())?;
        serde_json::from_value(said?).map_err(|error| error.to_string().into())
    }

    fn is_awake(&self) -> bool {
        self.runtime.rooms_awake().contains(&self.thread)
    }

    fn has_last_said(&self) -> Option<LastSaid> {
        match self.is_awake() {
            true => None,
            false => self.lodging.room.has_last_said(),
        }
    }

    async fn says_its_last(&self) -> Outcome<LastSaid> {
        let look = self.inside(Inside::Look).await?;
        let mut answers = vec![];
        for question in ASKED_WHILE_IT_RESTS {
            let asked = Inside::Question {
                question: question.clone(),
            };
            answers.push((question, self.inside(asked).await?));
        }
        Ok(LastSaid { answers, look })
    }

    async fn in_repo<T, E>(
        &self,
        work: impl FnOnce(&Path, &Self) -> Result<T, E> + Send + 'static,
    ) -> Outcome<T>
    where
        T: Send + 'static,
        E: Into<WorkerError> + Send + 'static,
    {
        let its = self.clone();
        meh_telemetry::blocking(move || {
            let repo = its.repos.repo_of(its.thread)?;
            work(&repo, &its).map_err(E::into)
        })
        .await?
    }

    async fn brings_home(&self) -> Outcome<String> {
        for _ in 0..MOST_TRIES_TO_COME_HOME {
            let starts_from = self.in_repo(|repo, its| {
                let was = commits::last_home(repo, &its.tree.branch).map_err(agent)?;
                Ok::<_, WorkerError>((was, store::tips(&its.lodging.store)?))
            });
            let (was, known) = starts_from.await?;
            let packed: Packed = self.inside(Inside::Pack { known }).await?;
            let taken = self.in_repo(move |repo, its| {
                let (store, branch) = (&its.lodging.store, &its.tree.branch);
                match commits::take_in(store, repo, branch, &was, &packed) {
                    Ok(()) => Ok(Some(packed.commit)),
                    Err(commits::NotTaken::Outrun(_)) => Ok(None),
                    Err(error) => Err(agent(error)),
                }
            });
            if let Some(commit) = taken.await? {
                return Ok(commit);
            }
        }
        let branch = &self.tree.branch;
        Err(agent(format!(
            "{branch} keeps changing while its commits are brought over"
        )))
    }

    async fn forgets_unsaved(&self) -> Outcome<bool> {
        self.in_repo(|repo, its| worktree::forget(repo, &its.tree))
            .await?;
        let git = self.lodging.room.git();
        if !git.exists() {
            return Ok(true);
        }
        let has_nothing_else: Option<bool> = self.inside(Inside::Forget { git }).await?;
        let ended = self.runtime.end_room(self.thread).await;
        ended.map_err(WorkerError::Agent)?;
        Ok(has_nothing_else.unwrap_or_default())
    }

    async fn brings_home_whats_left(&self) -> Outcome<()> {
        let git = self.lodging.room.git();
        let mut its = self.clone();
        if !self.is_there() {
            if !git.exists() || self.lodging.room.has_nothing_else().exists() {
                return Ok(());
            }
            its.tree.path = git;
        }
        let Err(error) = its.brings_home().await else {
            return Ok(());
        };
        tracing::warn!("exception.message" = %error, "a sandbox's last commits get a branch of their own");
        let known = self.in_repo(|_, its| store::tips(&its.lodging.store));
        let known = known.await?;
        let packed: Packed = its.inside(Inside::Pack { known }).await?;
        self.in_repo(move |repo, its| {
            let (store, branch) = (&its.lodging.store, &its.tree.branch);
            commits::take_in_beside(store, repo, branch, &packed).map_err(agent)
        })
        .await
    }

    async fn asks_what_was_pushed(&self, way: Option<Way>) -> Outcome<Option<String>> {
        let passage = match way {
            Some(way) => {
                let repo = self
                    .in_repo(|repo, _| Ok::<_, WorkerError>(repo.to_owned()))
                    .await?;
                Passage::toward(way, &repo, Toward::Fetching).await
            }
            None => None,
        };
        self.in_repo(move |repo, its| {
            commits::was_pushed(repo, &its.tree.branch, passage.as_ref()).map_err(agent)
        })
        .await
    }

    async fn name(&self, title: &str) -> Outcome<Option<String>> {
        let question = Question::Folder(InFolder::Branch);
        let now: Option<String> = self.inside(Inside::Question { question }).await?;
        let own = &self.tree.branch;
        let to = match now {
            Some(now) if now == *own => {
                let question = Question::IsUntouched;
                let is_untouched: bool = self.inside(Inside::Question { question }).await?;
                if !is_untouched {
                    return Ok(None);
                }
                let title = title.to_owned();
                let named = self
                    .in_repo(move |repo, its| worktree::free_name(repo, &its.tree.branch, &title));
                let Some(to) = named.await? else {
                    return Ok(None);
                };
                self.renames_inside(own, &to).await?;
                to
            }
            Some(now) if worktree::is_named_after(title, own, &now) => now,
            _ => return Ok(None),
        };
        let renamed = to.clone();
        let done = self.in_repo(move |repo, its| clone::rename(repo, &its.tree.branch, &renamed));
        if let Err(error) = done.await {
            self.renames_inside(&to, own).await?;
            return Err(error);
        }
        Ok(Some(to))
    }

    async fn renames_inside(&self, from: &str, to: &str) -> Outcome<()> {
        let rename = Inside::Rename {
            from: from.to_owned(),
            to: to.to_owned(),
        };
        self.inside(rename).await
    }

    async fn save(&self, on_unsaved: OnUnsaved) -> Outcome<bool> {
        let nothing_else = self.lodging.room.has_nothing_else();
        let saved: Outcome<Saved> = self.inside(Inside::Save { on_unsaved }).await;
        let saved = match saved {
            Err(error) if on_unsaved == OnUnsaved::GoAnyway => {
                tracing::warn!("exception.message" = %error, "a sandbox goes without its last word");
                remove(&nothing_else).map_err(agent)?;
                return Ok(true);
            }
            saved => saved?,
        };
        if !saved.is_saved {
            return Ok(false);
        }
        let is_home = match self.brings_home().await {
            Err(error) if on_unsaved != OnUnsaved::Save => {
                tracing::warn!("exception.message" = %error, "only a sandbox's own repository has its last commits");
                false
            }
            home => home.map(|_| true)?,
        };
        match is_home && saved.leaves_nothing_else {
            true => fs::write(nothing_else, "").map_err(agent)?,
            false => remove(&nothing_else).map_err(agent)?,
        }
        Ok(true)
    }
}

impl Habitat for Sandbox {
    fn is_there(&self) -> bool {
        self.tree.path.join(".git").symlink_metadata().is_ok()
    }

    fn is_away(&self) -> bool {
        !self.is_there()
    }

    fn answers_at_once(&self) -> bool {
        self.is_there() && self.is_awake()
    }

    fn runs_in(&self) -> PathBuf {
        self.tree.path.clone()
    }

    fn opened(&self) -> Result<PathBuf, WorkerError> {
        Err(agent("that doesn't work in a sandbox yet"))
    }

    fn ask(&self, question: Question) -> Reply<'_, Value> {
        Box::pin(async move {
            let said = self.has_last_said().into_iter();
            let mut answers = said.flat_map(|said| said.answers);
            if let Some((_, answer)) = answers.find(|(asked, _)| *asked == question) {
                return Ok(answer);
            }
            self.inside(Inside::Question { question }).await
        })
    }

    fn take_out(&self, path: String, wants: Wants) -> Reply<'_, Result<Taken, NotTaken>> {
        Box::pin(self.carries_out(path, wants))
    }

    fn look(&self) -> Reply<'_, Look> {
        Box::pin(async move {
            if !self.is_there() {
                return Ok(Look::NOTHING_IS_THERE);
            }
            match self.has_last_said() {
                Some(said) => Ok(said.look),
                None => self.inside(Inside::Look).await,
            }
        })
    }

    fn has_nothing_saved(&self) -> Reply<'_, bool> {
        Box::pin(self.in_repo(|repo, its| -> Done<bool> {
            let has_nothing_else = its.lodging.room.has_nothing_else().exists();
            Ok(has_nothing_else && worktree::has_nothing_saved(repo, &its.tree)?)
        }))
    }

    fn comes_back_at(&self) -> Reply<'_, String> {
        Box::pin(async move {
            self.comes_home().await?;
            self.in_repo(|repo, its| worktree::comes_back_at(repo, &its.tree))
                .await
        })
    }

    fn comes_home(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            match self.is_there() {
                true => self.brings_home().await.map(drop),
                false => Ok(()),
            }
        })
    }

    fn was_pushed(&self, way: Option<Way>) -> Reply<'_, ()> {
        Box::pin(async move {
            self.comes_home().await?;
            self.asks_what_was_pushed(way).await.map(drop)
        })
    }

    fn push(&self, way: Option<Way>) -> Reply<'_, Pushed> {
        Box::pin(async move {
            let question = Question::CheckedOut;
            let is: Option<(String, Option<String>)> =
                self.inside(Inside::Question { question }).await?;
            let own = &self.tree.branch;
            let why = is.and_then(|(_, on)| why_off_its_own(own, on.as_deref(), Within::ASandbox));
            if let Some(why) = why {
                return Err(agent(why));
            }
            let commit = self.brings_home().await?;
            let push = Inside::Push {
                commit: commit.clone(),
            };
            let _: Value = self.inside(push).await?;
            let branch = self.tree.branch.clone();
            if self.asks_what_was_pushed(way).await? != Some(commit) {
                return Err(agent(format!("{branch} on GitHub isn't what was pushed")));
            }
            self.in_repo(move |repo, _| {
                let on_github =
                    |remote| github_repository(&repository::remote_called(repo, remote)?);
                Ok::<_, WorkerError>(Pushed {
                    branch,
                    origin: on_github("origin"),
                    upstream: on_github("upstream"),
                })
            })
            .await
        })
    }

    fn pack(&self) -> Reply<'_, Commits> {
        Box::pin(async move {
            self.comes_home().await?;
            self.in_repo(|repo, its| repository::pack(repo, &its.tree.branch))
                .await
        })
    }

    fn hears_of(&self, branch: String) -> Reply<'_, ()> {
        Box::pin(async move {
            let name = branch.clone();
            let packed = self.in_repo(move |repo, its| {
                commits::pack_for_a_room(&its.lodging.store, repo, &branch).map_err(agent)
            });
            let packed = packed.await?;
            self.inside(Inside::BringIn { packed, name }).await
        })
    }

    fn for_agents(&self) -> Reply<'_, ForAgents> {
        Box::pin(async move {
            if self.answers_at_once() {
                self.comes_home().await?;
            }
            self.in_repo(|repo, its| {
                let at = worktree::comes_back_at(repo, &its.tree)?;
                let copied = included_for_agents(repo, &its.tree.base)?;
                for_agents(repo.to_owned(), &at, &copied)
            })
            .await
        })
    }

    fn name_branch(&self, title: String) -> Reply<'_, Option<String>> {
        Box::pin(async move { self.name(&title).await })
    }

    fn copy_in(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            let from = self.lodging.room.given_files();
            let files = self.in_repo(|repo, its| {
                let files = included(repo, &its.tree.base).map_err(WorkerError::from)?;
                let given = its.lodging.room.given_files();
                fs::create_dir_all(&given)
                    .and_then(|()| repository::copy(repo, &given, &files))
                    .map_err(|error| {
                        agent(format!("couldn't copy the project's files: {error}"))
                    })?;
                Ok::<_, WorkerError>(files)
            });
            let files = files.await?;
            self.inside(Inside::CopyIn { from, files }).await
        })
    }

    fn rests(&self) -> Reply<'_, bool> {
        Box::pin(async move {
            if !self.is_awake() {
                return Ok(false);
            }
            if self.is_there() {
                let said = self.says_its_last().await?;
                self.lodging.room.keeps_what_it_said(&said).map_err(agent)?;
            }
            let rests = self.runtime.rest_room(self.thread).await;
            if !matches!(rests, Ok(true)) {
                self.lodging.room.wakes().map_err(agent)?;
            }
            let rests = rests.map_err(WorkerError::Agent)?;
            Ok(rests)
        })
    }

    fn put_away(&self, on_unsaved: OnUnsaved) -> Reply<'_, Option<Leaving>> {
        Box::pin(async move {
            if self.is_there() && !self.save(on_unsaved).await? {
                return Ok(None);
            }
            let ended = self.runtime.end_room(self.thread).await;
            ended.map_err(WorkerError::Agent)?;
            self.in_repo(move |repo, its| {
                let leaving = clone::put_away(repo, &its.tree)?;
                its.lodging.room.rests();
                Ok::<_, WorkerError>(Some(leaving))
            })
            .await
        })
    }

    fn restore(&self) -> Reply<'_, Restored> {
        Box::pin(async move {
            self.lodging.room.make().map_err(agent)?;
            remove(&self.lodging.room.has_nothing_else()).map_err(agent)?;
            let git = self.lodging.room.git();
            let () = self.inside(Inside::Restore { git }).await?;
            Ok(Restored::AsItWas)
        })
    }

    fn forget(&self) -> Reply<'_, ()> {
        Box::pin(async move { self.forgets_unsaved().await.map(drop) })
    }

    fn expire(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            let has_nothing_else = self.forgets_unsaved().await?;
            let comes_home = log_error(
                "only a sandbox's own repository has its last commits",
                self.brings_home_whats_left().await,
            );
            let ended = self.runtime.end_room(self.thread).await;
            ended.map_err(WorkerError::Agent)?;
            let goes_whole = has_nothing_else && comes_home.is_some();
            self.in_repo(move |_, its| {
                let room = &its.lodging.room;
                let gone = match goes_whole {
                    true => room.remove(),
                    false => room.keeps_only_its_repository(),
                };
                gone.map_err(agent)
            })
            .await
        })
    }

    fn discard(&self) -> Reply<'_, ()> {
        Box::pin(async move {
            if let Err(error) = self.brings_home_whats_left().await {
                tracing::warn!("exception.message" = %error, "a sandbox goes with commits that didn't come home");
            }
            let ended = self.runtime.end_room(self.thread).await;
            ended.map_err(WorkerError::Agent)?;
            self.in_repo(|repo, its| {
                clone::discard(repo, &its.tree)?;
                its.lodging.room.remove().map_err(agent)
            })
            .await
        })
    }
}

#[cfg(test)]
mod tests;
