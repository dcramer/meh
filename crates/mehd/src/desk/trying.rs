use super::{Desk, folder::within};
use crate::{
    problem::{self, Problem},
    words::say,
    worker::WorkerError,
    worktree::Worktree,
};
use meh_proto::{
    event::EventKind,
    extension::{CODE, MANIFEST, Package, TYPES, Tried, is_name, own_id},
    folder::{Look, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, sync::Mutex, time::Duration};
use tokio::sync::Notify;

const AN_APP_ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const LONGEST: usize = 6000;
const STARTER: &str = include_str!("../../../meh-extensions/starter/main.ts");
const ALL_TYPES: &str = include_str!("../../../meh-extensions/meh.d.ts");

const HOW: &str = "\
- `tools.meh/meh.d.ts` has everything it can use. Read that first, and leave it as it is.
- `tools.meh/main.ts` is the panel. `plugin.json` has its name, a Lucide icon, and in `may` what it \
needs: `\"read\": [\"coverage/\"]` for files there or `true` for any, `\"changes\": true`, `\"ask\": \
[\"api.github.com\"]` to read GitHub as them, `\"ask\": [\"mcp.sentry.dev\"]` or the host of another \
connector for its tools, and `\"say\": true` to message this thread or start \
another. They see all of it before they agree, so ask for no more than it needs.
- It knows the thread's project, repository, pull request and branch without asking for anything.
- It's drawn again when you save, and when something it read is different.
- It can send, start or keep something only from an action, which somebody has to click. thread.ask \
and thread.call only read. If they aren't signed in, meh asks them to. If you have that connector's tools \
too, they're the same ones, so look there at what each takes and returns. There's no other network, and no programs, timers, Node \
or npm.
- What others wrote, such as an issue, goes to an agent only after a click, and only as it was shown: \
draw it with ui.markdown, and send that text from the button's `about`.
- Once kept it's in every thread, also of other projects. Reading a file that isn't there throws: \
catch that, and say what's missing with ui.nothing.
- Call extension_try again after each change, to see what it drew or what's wrong.
- When they like it, they click Keep it beside this thread. Then it's in every thread, and this \
folder isn't needed. Don't commit it unless they ask you to.";

#[derive(Default)]
pub struct Trials {
    said: Mutex<HashMap<ThreadId, Tried>>,
    news: Notify,
}

impl Trials {
    pub fn hear(&self, thread: ThreadId, tried: Tried) {
        let short = |words: Option<String>| words.map(|it| shortened(&it));
        let tried = Tried {
            problem: short(tried.problem),
            drew: short(tried.drew),
            ..tried
        };
        self.said.lock().unwrap().insert(thread, tried);
        self.news.notify_waiters();
    }

    fn forget(&self, thread: ThreadId) {
        self.said.lock().unwrap().remove(&thread);
    }

    fn of(&self, thread: ThreadId) -> Option<Tried> {
        self.said.lock().unwrap().get(&thread).cloned()
    }
}

fn shortened(words: &str) -> String {
    match words.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &words[..end]),
        None => words.to_owned(),
    }
}

impl Desk {
    pub async fn try_extension(&self, thread: ThreadId, folder: &str) -> problem::Result<String> {
        let folder = folder.trim().trim_start_matches("./").trim_end_matches('/');
        let name = folder.rsplit('/').next().unwrap_or_default();
        if !is_name(name) {
            let words = "the folder's name can only have lowercase letters, digits and hyphens";
            return Err(Problem::usage(words).hint("coverage"));
        }
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        let kept = self.state().extensions.remove(&own_id(name));
        let made = {
            let (folder, name) = (folder.to_owned(), name.to_owned());
            let make = move || make(&tree, &folder, &name, kept.as_ref());
            meh_telemetry::blocking(make).await.map_err(say)??
        };
        let trying = self.worker().summary(thread).map_err(say)?.trying;
        if trying.is_none_or(|it| it.folder != folder) {
            let folder = Some(folder.to_owned());
            let begun = self.worker().record(thread, EventKind::Trying { folder });
            begun.await.map_err(say)?;
        }
        let ran = self.how_it_went(thread, folder).await?;
        Ok(match made {
            Made::Already => ran,
            Made::New => {
                format!("Made {folder}, which works already. Now change it:\n{HOW}\n\n{ran}")
            }
            Made::FromKept => format!(
                "They have an extension called {name} already, so {folder} now has a copy of it. \
                 If they keep this one, it takes the other's place.\n{HOW}\n\n{ran}"
            ),
        })
    }

    async fn how_it_went(&self, thread: ThreadId, folder: &str) -> problem::Result<String> {
        let answer = self.current_answer(thread, folder);
        let Ok(tried) = tokio::time::timeout(AN_APP_ANSWERS_WITHIN, answer).await else {
            return Ok(
                "It hasn't run: nobody has this thread open in an app. It shows up once \
                       somebody does, so carry on."
                    .to_owned(),
            );
        };
        if let Some(service) = tried.waits_for {
            return Ok(format!(
                "It hasn't run yet: it wants to use {service}, and they have to agree or sign in \
                 beside this thread first. Carry on, and call this again once they have."
            ));
        }
        if let Some(problem) = tried.problem {
            return Err(Problem::from(problem));
        }
        Ok(format!(
            "It works. It drew: {}",
            tried.drew.unwrap_or_default()
        ))
    }

    async fn current_answer(&self, thread: ThreadId, folder: &str) -> Tried {
        let trials = &self.0.trials;
        loop {
            let news = trials.news.notified();
            tokio::pin!(news);
            news.as_mut().enable();
            if let Some(tried) = trials.of(thread)
                && is_about(&tried, folder)
                && self.is_as_it_was(thread, &tried.read).await
            {
                return tried;
            }
            news.await;
        }
    }

    async fn is_as_it_was(&self, thread: ThreadId, read: &[Watched]) -> bool {
        for it in read {
            let now = self.look_in_folder(thread, it.look.clone()).await;
            if !now.is_ok_and(|now| now.stamp == it.stamp) {
                return false;
            }
        }
        true
    }

    pub async fn stop_trying(&self, thread: ThreadId) -> Result<(), WorkerError> {
        self.0.trials.forget(thread);
        if self.worker().summary(thread)?.trying.is_some() {
            let over = EventKind::Trying { folder: None };
            self.worker().record(thread, over).await?;
        }
        Ok(())
    }
}

fn is_about(tried: &Tried, folder: &str) -> bool {
    [MANIFEST, CODE].iter().all(|file| {
        let path = format!("{folder}/{file}");
        let look = Look::Read { path };
        tried.read.iter().any(|it| it.look == look)
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Made {
    Already,
    New,
    FromKept,
}

fn make(tree: &Worktree, folder: &str, name: &str, kept: Option<&Package>) -> Result<Made, String> {
    let root = within(tree, folder)?;
    let (manifest, code) = (root.join(MANIFEST), root.join(CODE));
    if manifest.exists() || code.exists() {
        return Ok(Made::Already);
    }
    let write = |file, text: &str| fs::write(file, text).map_err(say);
    fs::create_dir_all(root.join(CODE).parent().unwrap_or(&root)).map_err(say)?;
    write(root.join(TYPES), ALL_TYPES)?;
    if let Some(kept) = kept {
        write(code, &kept.code)?;
        for (path, text) in &kept.files {
            let file = within(tree, &format!("{folder}/{path}"))?;
            fs::create_dir_all(file.parent().unwrap_or(&root)).map_err(say)?;
            write(file, text)?;
        }
        write(manifest, &kept.manifest)?;
        return Ok(Made::FromKept);
    }
    write(code, STARTER)?;
    write(manifest, &format!("{:#}\n", starting_with(name)))?;
    Ok(Made::New)
}

fn starting_with(name: &str) -> Value {
    let words = name.replace('-', " ");
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    let title: String = first.into_iter().chain(letters).collect();
    json!({
        "$schema": "https://agent-plugins.org/schemas/1.1.0/plugin.schema.json",
        "name": name,
        "description": "What this panel is for",
        "extensions": {"tools.meh": {
            "api": 1,
            "panel": {"name": title, "icon": "puzzle"},
            "may": {"changes": true, "say": true},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Worktree {
        let name = format!("meh-trying-{}", rand::random::<u64>());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Worktree {
            path,
            ..Worktree::default()
        }
    }

    #[test]
    fn the_first_try_makes_one_and_later_ones_leave_it_alone() {
        let tree = tree();
        let at = |file: &str| fs::read_to_string(tree.path.join("ui/test-coverage").join(file));
        let make = || make(&tree, "ui/test-coverage", "test-coverage", None);
        assert_eq!(make(), Ok(Made::New));
        let manifest: Value = serde_json::from_str(&at(MANIFEST).unwrap()).unwrap();
        assert_eq!(manifest["name"], "test-coverage");
        let ours = &manifest["extensions"]["tools.meh"];
        assert_eq!(ours["panel"]["name"], "Test coverage");
        assert_eq!(at(TYPES).unwrap(), ALL_TYPES);
        fs::write(tree.path.join("ui/test-coverage").join(CODE), "mine").unwrap();
        assert_eq!(make(), Ok(Made::Already));
        assert_eq!(at(CODE).unwrap(), "mine");
        fs::remove_dir_all(&tree.path).unwrap();
    }

    #[test]
    fn one_they_kept_is_what_a_new_try_of_it_starts_from() {
        let tree = tree();
        let kept = Package::new("{}", "kept");
        let made = make(&tree, "coverage", "coverage", Some(&kept));
        assert_eq!(made, Ok(Made::FromKept));
        let code = fs::read_to_string(tree.path.join("coverage").join(CODE));
        assert_eq!(code.unwrap(), "kept");
        fs::remove_dir_all(&tree.path).unwrap();
    }

    #[test]
    fn nothing_is_made_outside_the_thread_s_folder() {
        let tree = tree();
        for folder in ["../coverage", "/tmp/coverage", ".git/coverage"] {
            let why = make(&tree, folder, "coverage", None).unwrap_err();
            assert!(why.starts_with("that's outside"), "{folder}: {why}");
        }
        fs::remove_dir_all(&tree.path).unwrap();
    }

    fn tried(folder: &str) -> Tried {
        let read = [MANIFEST, CODE].map(|file| Watched {
            look: Look::Read {
                path: format!("{folder}/{file}"),
            },
            stamp: String::new(),
        });
        Tried {
            read: read.into(),
            problem: None,
            drew: None,
            waits_for: None,
        }
    }

    #[test]
    fn an_answer_is_about_one_folder() {
        assert!(is_about(&tried("a"), "a"));
        assert!(!is_about(&tried("a"), "b"));
    }
}
