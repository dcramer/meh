use super::Outpost;
use crate::{
    connectors::{self, Serving},
    habitat::within,
    log_error,
    panels::extension::not_from_the_gateway,
    problem::{self, Problem},
    words::say,
    worker::WorkerError,
};
use meh_link::{api::ask, pairing::DeviceKind};
use meh_proto::{
    event::EventKind,
    extension::{
        API, CODE, InFolder, MANIFEST, Package, Reported, Server, TYPES, Tried, is_name, own_id,
        shortened,
    },
    id::{DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Mutex,
    time::Duration,
};
use tokio::sync::Notify;

const LONGEST: usize = 6000;
const LONGEST_REPORT: usize = 40_000;
const LOOKS_AGAIN_AFTER: Duration = Duration::from_secs(1);
pub const AGREED: &str = "tried";
const STARTER: &str = include_str!("../../../meh-extensions/starter/main.ts");
const ALL_TYPES: &str = include_str!("../../../meh-extensions/meh.d.ts");

const HOW: &str = "\
- `tools.meh/meh.d.ts` has everything it can use. Read that first, and leave it as it is.
- `tools.meh/main.ts` is the panel. It's about this thread. For something about the whole project, \
write a `page` with a `render` in place of `panel`, or both, in it and in `plugin.json`.
- `plugin.json` has its name, a Lucide icon, and in `scopes` what it \
needs: `\"read\": [\"coverage/\"]` for files there or `true` for any, `\"changes\": true`, `\"threads\": true` to list threads, and \
`\"say\": true` to message this thread or start another. They see all of it before they agree, so ask for no more than it needs.
- It knows the thread's project, repository, pull request and branch without asking for anything.
- It's drawn again when you save, and when something it read is different.
- It can send, start or save something only from an action, which somebody has to click. \
There's no network, and no programs, timers, Node or npm.
- `mcp.json` beside plugin.json can bring one MCP server, which gives you tools: `{\"mcpServers\": \
{\"coverage\": {\"command\": \"node\", \"args\": [\"${PLUGIN_ROOT}/server.mjs\"]}}}`. Name each of its files \
like that, and give npx packages an exact version. One at an address is `{\"type\": \"http\", \"url\": \"https://…\"}`, \
and works once it's kept. A program runs as them, so nothing of it starts before they agree \
beside this thread, and again each time you change it.
- Once kept it's in every thread, also of other projects, and a page is for every project. Reading a file that isn't there throws: \
catch that, and say what's missing with ui.nothing.
- Leave out text that repeats a name, or says what the panel is for or that things will show up in it.
- Call extension_try again after each change, to see what it drew or what's wrong.
- When they like it, they click Keep it beside this thread. Then this \
folder isn't needed. Don't commit it unless they ask you to.";
const NOT_CHECKED: &str =
    "Its tests, samples and odd situations didn't run: they need the gateway's meh updated.";
const HAS_THE_OLD_SHAPE: &str = "\
It has the shape from before `\"api\": 11`, which goes on working, but `meh.d.ts` has the new one: either keep to \
the names it uses now, or move all of plugin.json and main.ts to the new shape at once.\n";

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
}

fn in_words(report: &[Reported]) -> String {
    let wrong = report.iter().filter(|its| !its.is_fine);
    let wrong: Vec<_> = wrong.map(|its| &*its.what).collect();
    let first = match &wrong[..] {
        [] => "It works.".to_owned(),
        wrong => format!("Not all of it works. Look at: {}.", wrong.join("; ")),
    };
    let each = report
        .iter()
        .map(|its| format!("## {}\n{}", its.what, its.says));
    let all: Vec<_> = [first].into_iter().chain(each).collect();
    shortened(&all.join("\n\n"), LONGEST_REPORT)
}

fn what_it_hears(tried: Tried) -> problem::Result<String> {
    let report = (!tried.report.is_empty()).then(|| in_words(&tried.report));
    if let Some(problem) = tried.problem {
        let why = report.unwrap_or_else(|| shortened(&problem, LONGEST));
        return Err(Problem::from(why));
    }
    if let Some(report) = report {
        return Ok(report);
    }
    let drew = shortened(&tried.drew.unwrap_or_default(), LONGEST);
    let not_checked = (!tried.has_checks).then(|| format!("\n{NOT_CHECKED}"));
    let not_checked = not_checked.unwrap_or_default();
    Ok(format!("It works. It drew: {drew}{not_checked}"))
}

impl Outpost {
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
        let shape = match kept.as_ref().is_some_and(Package::is_in_the_old_shape) {
            true => HAS_THE_OLD_SHAPE,
            false => "",
        };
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
                 If they keep this one, it takes the other's place.\n{shape}{HOW}\n\n{ran}"
            ),
        })
    }

    async fn how_it_went(&self, thread: ThreadId, folder: &str) -> problem::Result<String> {
        let folder = folder.to_owned();
        let tried = self.ask(ask::TryExtension { thread, folder }).await;
        let tried = tried.map_err(|why| {
            let why = not_from_the_gateway(why).words;
            Problem::from(format!("it hasn't run: {why}"))
        })?;
        what_it_hears(tried)
    }

    pub async fn stop_trying(&self, thread: ThreadId) -> Result<(), WorkerError> {
        let _changing = self.0.trials.changing.lock().await;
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
            "api": API,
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

    #[test]
    fn a_report_says_first_what_to_look_at() {
        let found = |what: &str, says| Reported::found(what, says);
        let drew = found("Its panel, in this thread", Ok("{}".to_owned()));
        let passed = found("Its tests", Ok("All 2 passed.".to_owned()));
        let all = in_words(&[drew.clone(), passed]);
        assert_eq!(
            all,
            "It works.\n\n## Its panel, in this thread\n{}\n\n## Its tests\nAll 2 passed."
        );
        let failed = found("Its tests", Err("1 of 2 failed".to_owned()));
        let all = in_words(&[drew, failed]);
        assert!(all.starts_with("Not all of it works. Look at: Its tests.\n\n## Its panel"));
    }

    #[test]
    fn an_older_gateway_says_what_it_drew_and_what_it_left_out() {
        let hears = |tried: Value| what_it_hears(serde_json::from_value(tried).unwrap());
        let drew = r#"{"panel":{"text":"Kept"}}"#;
        let older = hears(json!({"read": [], "drew": drew})).unwrap();
        assert_eq!(older, format!("It works. It drew: {drew}\n{NOT_CHECKED}"));
        let nothing_to_draw = hears(json!({"read": [], "drew": "{}", "has_checks": true}));
        assert_eq!(nothing_to_draw.unwrap(), "It works. It drew: {}");
        let failed = hears(json!({"read": [], "problem": "main.ts:3 No luck"}));
        assert_eq!(failed.unwrap_err().text, "main.ts:3 No luck");
        let report = json!([{"what": "Its tests", "is_fine": false, "says": "1 of 2 failed"}]);
        let newer = json!({"read": [], "drew": drew, "report": report, "has_checks": true});
        let newer = hears(newer).unwrap();
        assert!(newer.contains("Look at: Its tests") && newer.contains("1 of 2 failed"));
        assert!(!newer.contains(NOT_CHECKED), "{newer}");
    }
}
