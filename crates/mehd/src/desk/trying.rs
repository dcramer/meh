use super::Desk;
use crate::{
    connectors::{self, Serving},
    habitat::within,
    log_error,
    problem::{self, Problem},
    words::say,
    worker::WorkerError,
};
use meh_link::pairing::DeviceKind;
use meh_proto::{
    event::EventKind,
    extension::{CODE, InFolder, MANIFEST, Package, Server, TYPES, Tried, is_name, own_id},
    folder::{Look, Watched},
    id::{DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
    sync::Mutex,
    time::Duration,
};
use tokio::sync::Notify;

const AN_APP_ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const LONGEST: usize = 6000;
const LOOKS_AGAIN_AFTER: Duration = Duration::from_secs(1);
pub const AGREED: &str = "tried";
const STARTER: &str = include_str!("../../../meh-extensions/starter/main.ts");
const ALL_TYPES: &str = include_str!("../../../meh-extensions/meh.d.ts");

const HOW: &str = "\
- `tools.meh/meh.d.ts` has everything it can use. Read that first, and leave it as it is.
- `tools.meh/main.ts` is the panel. It's about this thread. For something about the whole project, \
write `page` in place of `panel`, or both, in it and in `plugin.json`.
- `plugin.json` has its name, a Lucide icon, and in `scopes` what it \
needs: `\"read\": [\"coverage/\"]` for files there or `true` for any, `\"changes\": true`, `\"threads\": true` to list threads, and \
`\"say\": true` to message this thread or start another. They see all of it before they agree, so ask for no more than it needs.
- It knows the thread's project, repository, pull request and branch without asking for anything.
- It's drawn again when you save, and when something it read is different.
- It can send, start or keep something only from an action, which somebody has to click. \
There's no network, and no programs, timers, Node or npm.
- `mcp.json` beside plugin.json can bring one MCP server, which gives you tools: `{\"mcpServers\": \
{\"coverage\": {\"command\": \"node\", \"args\": [\"${PLUGIN_ROOT}/server.mjs\"]}}}`. Name each of its files \
like that, and give npx packages an exact version. One at an address is `{\"type\": \"http\", \"url\": \"https://…\"}`, \
needs `\"api\": 2` in `plugin.json`, and works once it's kept. A program runs as them, so nothing of it starts before they agree \
beside this thread, and again each time you change it.
- Once kept it's in every thread, also of other projects, and a page is for every project. Reading a file that isn't there throws: \
catch that, and say what's missing with ui.nothing.
- Call extension_try again after each change, to see what it drew or what's wrong.
- When they like it, they click Keep it beside this thread. Then this \
folder isn't needed. Don't commit it unless they ask you to.";

struct Agreed {
    mark: String,
    package: Package,
    serving: Serving,
}

impl Agreed {
    fn to(package: Package) -> Result<Self, String> {
        if !package.fits() {
            let most = Package::LARGEST / 1024;
            return Err(format!("it can be {most} KB at most"));
        }
        let serving = Serving::extension(&own_id(&package.name()?), &package)?;
        let serving = serving.ok_or("it has no program to run")?;
        Ok(Self {
            mark: package.mark(),
            package,
            serving,
        })
    }
}

pub struct Trials {
    said: Mutex<HashMap<ThreadId, Tried>>,
    news: Notify,
    agreed: Mutex<BTreeMap<ThreadId, Agreed>>,
    has_begun: Notify,
    changing: tokio::sync::Mutex<()>,
}

impl Trials {
    pub fn new(agreed: BTreeMap<ThreadId, Package>) -> Self {
        let agreed = agreed.into_iter().filter_map(|(thread, package)| {
            let agreed = log_error("couldn't read what's being tried", Agreed::to(package));
            Some((thread, agreed?))
        });
        Self {
            said: Mutex::default(),
            news: Notify::new(),
            agreed: Mutex::new(agreed.collect()),
            has_begun: Notify::new(),
            changing: tokio::sync::Mutex::default(),
        }
    }

    pub fn package(&self, thread: ThreadId, mark: &str) -> Option<Package> {
        let agreed = self.agreed.lock().unwrap();
        let agreed = agreed.get(&thread).filter(|it| it.mark == mark)?;
        Some(agreed.package.clone())
    }

    fn threads(&self) -> Vec<ThreadId> {
        self.agreed.lock().unwrap().keys().copied().collect()
    }

    pub fn all_serving(&self) -> Vec<Serving> {
        let agreed = self.agreed.lock().unwrap();
        agreed.values().map(|it| it.serving.clone()).collect()
    }

    pub fn serves_as(&self, thread: ThreadId, name: &str) -> bool {
        let agreed = self.agreed.lock().unwrap();
        agreed
            .get(&thread)
            .is_some_and(|it| it.serving.name == name)
    }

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
        let habitat = self.worker().habitat(thread).map_err(say)?;
        let tree = habitat.opened().map_err(say)?;
        let kept = self.state().extensions.remove(&own_id(name));
        let kept = kept.and_then(|kept| kept.package());
        let made = {
            let (folder, name) = (folder.to_owned(), name.to_owned());
            let make = move || make(&tree, &folder, &name, kept.as_ref());
            meh_telemetry::blocking(make).await.map_err(say)??
        };
        let changing = self.0.trials.changing.lock().await;
        let trying = self.worker().summary(thread).map_err(say)?.trying;
        if trying.is_none_or(|it| it.folder != folder) {
            let begun = EventKind::Trying {
                folder: Some(folder.to_owned()),
                agreed: None,
            };
            self.worker().record(thread, begun).await.map_err(say)?;
            self.0.proxy.end_replaced_extensions(self);
        }
        drop(changing);
        let ran = self.how_it_went(thread, folder).await?;
        let tools = self.what_becomes_of_its_tools(thread, folder).await?;
        let ran = format!("{ran}{tools}");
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
        let _changing = self.0.trials.changing.lock().await;
        self.0.trials.forget(thread);
        if self.worker().summary(thread)?.trying.is_some() {
            let over = EventKind::Trying {
                folder: None,
                agreed: None,
            };
            self.worker().record(thread, over).await?;
        }
        self.forget_trials_that_are_over()?;
        self.0.proxy.end_replaced_extensions(self);
        Ok(())
    }

    async fn is_in_folder(&self, thread: ThreadId, folder: &str) -> Result<InFolder, String> {
        InFolder::look(folder, |look| self.look_in_folder(thread, look)).await
    }

    pub async fn package_in(&self, thread: ThreadId, folder: &str) -> Result<Package, String> {
        self.is_in_folder(thread, folder).await?.package()
    }

    pub async fn let_run(
        &self,
        thread: ThreadId,
        mark: &str,
        device: Option<DeviceId>,
    ) -> Result<(), String> {
        let state = self.state();
        let device = device.and_then(|device| state.devices.get(&device));
        if device.is_none_or(|device| device.kind != DeviceKind::App) {
            return Err("only you can agree to that, in the desktop app".to_owned());
        }
        let _changing = self.0.trials.changing.lock().await;
        let trying = self.worker().summary(thread).map_err(say)?.trying;
        let trying = trying.ok_or("nobody is trying it any more")?;
        let package = self.package_in(thread, &trying.folder).await?;
        if package.mark() != mark {
            return Err("it changed while you looked. Look again".to_owned());
        }
        package.can_be_yours()?;
        let agreed = Agreed::to(package)?;
        let project = self.worker().project(thread).map_err(say)?;
        let serving = agreed.serving.clone();
        if !connectors::serving(
            &state,
            project,
            self.extensions(&state),
            Some(serving.clone()),
        )
        .contains(&serving)
        {
            let name = serving.name;
            return Err(format!("this project has another server called {name}"));
        }
        self.change_agreed(|all| drop(all.insert(thread, agreed)))
            .map_err(say)?;
        let runs = EventKind::Trying {
            folder: Some(trying.folder),
            agreed: Some(mark.to_owned()),
        };
        self.worker().record(thread, runs).await.map_err(say)?;
        self.0.proxy.end_replaced_extensions(self);
        self.worker().renew_agent(thread).await.map_err(say)?;
        self.0.trials.has_begun.notify_one();
        Ok(())
    }

    fn change_agreed(
        &self,
        change: impl FnOnce(&mut BTreeMap<ThreadId, Agreed>),
    ) -> Result<(), WorkerError> {
        let mut agreed = self.0.trials.agreed.lock().unwrap();
        change(&mut agreed);
        let packages = agreed.iter().map(|(thread, it)| (*thread, &it.package));
        let packages: BTreeMap<_, _> = packages.collect();
        self.worker().set_setting(AGREED, &packages)
    }

    pub fn tried(&self, thread: ThreadId) -> Option<Serving> {
        let mark = self.worker().summary(thread).ok()?.trying?.agreed?;
        let agreed = self.0.trials.agreed.lock().unwrap();
        let agreed = agreed.get(&thread).filter(|it| it.mark == mark)?;
        Some(agreed.serving.clone())
    }

    pub async fn look_at_what_is_tried(&self, thread: ThreadId) -> Result<(), WorkerError> {
        if self.tried(thread).is_none() {
            return Ok(());
        }
        let _changing = self.0.trials.changing.lock().await;
        let Some(trying) = self.worker().summary(thread)?.trying else {
            return Ok(());
        };
        let now = self.is_in_folder(thread, &trying.folder).await;
        let is_as_agreed = {
            let agreed = self.0.trials.agreed.lock().unwrap();
            let files = agreed.get(&thread).map(|it| &it.package.files);
            now.is_ok_and(|now| Some(&now.files) == files)
        };
        if is_as_agreed {
            return Ok(());
        }
        let asks_again = EventKind::Trying {
            folder: Some(trying.folder),
            agreed: None,
        };
        self.worker().record(thread, asks_again).await?;
        self.0.proxy.end_replaced_extensions(self);
        Ok(())
    }

    pub async fn follow_trials(self) {
        loop {
            let threads = self.0.trials.threads();
            if threads.is_empty() {
                self.0.trials.has_begun.notified().await;
            }
            for thread in threads {
                let looked = self.look_at_what_is_tried(thread).await;
                log_error("couldn't look at what's being tried", looked);
            }
            tokio::time::sleep(LOOKS_AGAIN_AFTER).await;
        }
    }

    pub(super) async fn tidy_trials(&self) -> Result<(), WorkerError> {
        let _changing = self.0.trials.changing.lock().await;
        self.forget_trials_that_are_over()
    }

    fn forget_trials_that_are_over(&self) -> Result<(), WorkerError> {
        let agreed: BTreeSet<_> = self.0.trials.threads().into_iter().collect();
        if agreed.is_empty() {
            return Ok(());
        }
        let its = self.worker().look_up(|reads| reads.these(&agreed))?;
        let still = its
            .iter()
            .filter(|(_, summary, _)| summary.trying.is_some());
        let still: BTreeSet<_> = still.map(|(thread, ..)| *thread).collect();
        self.change_agreed(|all| {
            all.retain(|thread, _| still.contains(thread) || !agreed.contains(thread));
        })
    }

    async fn what_becomes_of_its_tools(
        &self,
        thread: ThreadId,
        folder: &str,
    ) -> problem::Result<&'static str> {
        let package = self.package_in(thread, folder).await?;
        Ok(match package.server()? {
            None => "",
            Some(Server::Service(_)) => {
                "\n\nIts tools are at an address, so you only have them once it's kept."
            }
            Some(Server::Program(_)) if self.tried(thread).is_some() => {
                "\n\nThey agreed to its tools. If you don't have them yet, you do from their next \
                 message on."
            }
            Some(Server::Program(_)) => {
                "\n\nIts tools aren't on: they have to agree beside this thread first. You have them \
                 from their next message after that."
            }
        })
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

fn make(tree: &Path, folder: &str, name: &str, kept: Option<&Package>) -> Result<Made, String> {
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
            "scopes": {"changes": true, "say": true},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_try_makes_one_and_later_ones_leave_it_alone() {
        let tree = meh_testing::Folder::new();
        let at = |file: &str| fs::read_to_string(tree.join("ui/test-coverage").join(file));
        let make = || make(&tree, "ui/test-coverage", "test-coverage", None);
        assert_eq!(make(), Ok(Made::New));
        let manifest: Value = serde_json::from_str(&at(MANIFEST).unwrap()).unwrap();
        assert_eq!(manifest["name"], "test-coverage");
        let ours = &manifest["extensions"]["tools.meh"];
        assert_eq!(ours["panel"]["name"], "Test coverage");
        assert_eq!(at(TYPES).unwrap(), ALL_TYPES);
        fs::write(tree.join("ui/test-coverage").join(CODE), "mine").unwrap();
        assert_eq!(make(), Ok(Made::Already));
        assert_eq!(at(CODE).unwrap(), "mine");
    }

    #[test]
    fn one_they_kept_is_what_a_new_try_of_it_starts_from() {
        let tree = meh_testing::Folder::new();
        let kept = Package::new("{}", "kept");
        let made = make(&tree, "coverage", "coverage", Some(&kept));
        assert_eq!(made, Ok(Made::FromKept));
        let code = fs::read_to_string(tree.join("coverage").join(CODE));
        assert_eq!(code.unwrap(), "kept");
    }

    #[test]
    fn nothing_is_made_outside_the_thread_s_folder() {
        let tree = meh_testing::Folder::new();
        for folder in ["../coverage", "/tmp/coverage", ".git/coverage"] {
            let why = make(&tree, folder, "coverage", None).unwrap_err();
            assert!(why.starts_with("that's outside"), "{folder}: {why}");
        }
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
        }
    }

    #[test]
    fn an_answer_is_about_one_folder() {
        assert!(is_about(&tried("a"), "a"));
        assert!(!is_about(&tried("a"), "b"));
    }
}
