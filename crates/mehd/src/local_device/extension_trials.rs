use super::LocalDevice;
use crate::{
    cli_error::{self, CliError},
    habitat::resolve_within_root,
    log_error,
    mcp_proxy::names::extension_server_name,
    panels::extension::not_from_the_gateway,
    tools::html::{self, PageShots},
    worker::WorkerError,
};
use meh_daemon_common::{
    formatting::error_string,
    mcp_servers::{self, ServerConfig},
};
use meh_link::api::worker_rpc;
use meh_proto::{
    event::EventKind,
    extension::{
        ACTIVITY_TYPES, API, CODE, InFolder, MANIFEST, Package, PageSource, Reported, SCHEMA,
        Server, TEST, TYPES, Tried, is_name, ours_in, own_id, shortened, too_big,
    },
    folder::Look,
    formatting::capital,
    id::{DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write as _,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::Notify;

const LONGEST: usize = 6000;
const LONGEST_REPORT: usize = 40_000;
const LOOKS_AGAIN_AFTER: Duration = Duration::from_secs(1);
const RESTS_FOR_EACH_LOOK: u32 = 20;
pub const AGREED: &str = "tried";
const STARTER: &str = include_str!("../../../meh-extensions/starter/tools.meh/main.ts");
const ITS_TESTS: &str = include_str!("../../../meh-extensions/starter/test/main.ts");
const ALL_TYPES: &str = include_str!("../../../meh-extensions/meh.d.ts");
const TO_CHECK_WITH: [(&str, &str); 4] = [
    (TYPES, ALL_TYPES),
    (
        ACTIVITY_TYPES,
        include_str!("../../../meh-extensions/thread_activity.d.ts"),
    ),
    (
        SCHEMA,
        include_str!("../../../meh-extensions/plugin.schema.json"),
    ),
    (
        "tsconfig.json",
        include_str!("../../../meh-extensions/starter/tsconfig.json"),
    ),
];

const HOW: &str = r##"- `tools.meh/meh.d.ts` has everything it can use: read it first. `tools.meh/plugin.schema.json` checks `plugin.json`. Leave both as they are.
- `tools.meh/main.ts` is the panel. It's about this thread, whose project, repository, pull request and branch it knows without asking. For something about the whole project, write a `page` with a `render` in place of `panel`, or both, in it and in `plugin.json`. An extension can also declare multiple named pages in `pages` (in `plugin.json` and `main.ts`), each with its own `name` and optional `"of": "account"`.
- `plugin.json` has its name, a Lucide icon, and in `scopes` what it needs: `"read": ["coverage/"]` to read and list files there or `true` for any, which `search` needs, `"changes": true`, `"threads": true` to list threads, `"say": true` to message this thread or start another, and `"html": true` for an HTML view. They see all of it before they agree, so ask for no more than it needs.
- It's drawn again when you save, and when something it read is different. There's no `fetch`, and no timers, Node or npm in `main.ts`.
- Only a panel and settings have `actions`. A panel's can send or start something once somebody clicks, or save something. A page only shows things: what they open or pick draws it again with that as `at`.
- `ui.pick` without `does` draws it again with the choice's `value` as `at`. With `does`, the action gets the whole choice, or nothing for `none`. `ui.button(label, does, { ask })` asks for text first, and the action gets `{ text, about }` with 1 to 80 characters. After a click it's drawn again, and an `Error` that an action throws is shown as you wrote it.
- `ui.rows(rows, { find: "Find files" })` has a search box in which meh finds rows that are there. `ui.search` is only for a panel, to look for more: it draws it again with its `open` and what they typed in `at.typed`. `ui.under(at, view)` draws the view with a way back to that `at`, not in settings.
- What rows, tables and charts can't show, it draws itself, with `"html": true` in `scopes`: `render` returns `ui.html({ data, threads, text })`. You read `text` in place of the page, so say there what matters. `tools.meh/view.html` is what goes in the body, with its `<style>`, meh's `--meh-*` color/font/radius/size/motion variables, default `@layer meh` styling for `button` (`.meh-primary`, `.meh-quiet`, `aria-pressed`), `input`, `textarea`, `select`, and `progress`, plus `<meh-icon name="…">` and `<meh-mark state="…" | pr="…">`. `tools.meh/view.ts` has the code: it starts with `declare const meh: Meh<Data>;`, imports only types, and loads nothing from an address.
- In `view.ts`, `meh.on_render` is called whenever something is different, with `at`, `data`, `theme`, `platform` (`"desktop"` or `"mobile"`), and `threads`. `meh.open({ at })` draws `main.ts` again (`at: null` goes back to the start), `meh.open({ prompt })` (string or `{ text, source }`) drafts a new thread, `meh.copy(text)` copies text, and `meh.refresh()` reloads `main.ts`. Opening a thread, link, or prompt, copying text, and an action that sends or starts something need a click or a key first. An action without one runs in each app that's open, so it should save the same thing twice without harm.
- `threads` needs `"threads": true` to list them, and `"thread_activity": true` for what each did, which only the page gets. In a sample, `activity` is what they did, and `clicks` has the names to click before the pictures you get.
- To read from a service they sign in to, give `plugin.json` an `account` as its schema has it, with the hosts that get the sign-in. They sign in with OAuth and PKCE. `client` is the ID of an app at the service that has no secret and allows http://127.0.0.1/auth/callback with any port. Only they can make one: ask for its ID, and never for a key.
- Only two views can use the account. A page of all they have there has `"of": "account"` in `page` or `pages`, and its `render({ account, get, cache }: AccountPage, at)` can use its isolated per-extension cache (`cache.get`/`set`/`delete`/`clear`). What they set up there is `settings`, with `"settings": {"writes": true}` so that a click can change something with `its.post`. meh keeps no choice from either. When the service refuses, `get(url)` throws an `Error` with its `status`. Both have to say something while `account.signed_in` is false: meh has the button for that, in Settings > Extensions.
- `test/main.ts` has its tests, and in `samples` what each part is drawn with here: mock threads, projects, accounts and what a service answers. Use `await cache.open()` from `"meh/test"` to open an in-memory cache for account-page tests (`render.page({ account, cache, page })`). Write a test for each thing somebody can click, pick or look for. Tests see only their mocks, and aren't kept with it. In `responses`, an address answers every method, and `"POST https://…"` wins over it for that one. Each `render` returns what it drew: its `requests` has what the last drawing read, and what was sent is in `effects.posted`.
- With Node, `npx -y -p typescript tsc -p <its folder>` finds mistakes in code that no test runs. Use it before you're done.
- `mcp.json` beside plugin.json can bring one MCP server, which gives you tools: `{"mcpServers": {"coverage": {"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]}}}`. Name the file it starts like that: the rest of the folder comes along, except `test` and names with a dot first. Give npx packages an exact version. One at an address is `{"type": "http", "url": "https://…"}`, and works once it's kept.
- Once kept it's in every thread, also of other projects, and a page is for every project. Leave out text that repeats a name, or says what the panel is for or that things will show up in it.
- Call extension_try again after each change. It says what each part drew, which tests fail, and what goes wrong in odd situations, such as a chat without changes or a service that refuses. Reading a file or listing a folder that isn't there throws. They'd see those words, so catch it and say what's missing with ui.nothing.
- https://meh.tools/docs/extensions/building/ has more about each part, if you can open it.
- When they like it, they click Keep it beside this thread. Then this folder isn't needed. Don't commit it unless they ask you to."##;
const NOT_CHECKED: &str =
    "Its tests, samples and odd situations didn't run: they need the gateway's meh updated.";
const HAS_THE_OLD_SHAPE: &str = "\
It has the shape from before `\"api\": 11`, which goes on working, but `meh.d.ts` has the new one: either keep to \
the names it uses now, or move all of plugin.json and main.ts to the new shape at once.\n";

struct Agreed {
    mark: String,
    package: Package,
    serving: ServerConfig,
}

impl Agreed {
    fn to(package: Package) -> Result<Self, String> {
        if !package.fits() {
            return Err(too_big());
        }
        let serving = ServerConfig::from_extension(&own_id(&package.name()?), &package)?;
        let serving = serving.ok_or("it has no program to run")?;
        Ok(Self {
            mark: package.mark(),
            package,
            serving,
        })
    }
}

pub struct ExtensionTrials {
    agreed: Mutex<BTreeMap<ThreadId, Agreed>>,
    has_begun: Notify,
    changing: tokio::sync::Mutex<()>,
}

impl ExtensionTrials {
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

    pub fn all_serving(&self) -> Vec<ServerConfig> {
        let agreed = self.agreed.lock().unwrap();
        agreed.values().map(|it| it.serving.clone()).collect()
    }

    pub fn serves_as(&self, thread: ThreadId, name: &str) -> bool {
        let agreed = self.agreed.lock().unwrap();
        agreed.get(&thread).is_some_and(|it| {
            it.serving.name == name || extension_server_name(&it.serving.name) == name
        })
    }
}

struct TriedReport {
    status: &'static str,
    failed_checks: Vec<String>,
    report: String,
    not_checked: Option<&'static str>,
}

fn in_words(report: &[Reported]) -> (bool, Vec<String>, String) {
    let wrong: Vec<String> = report
        .iter()
        .filter(|its| !its.is_fine)
        .map(|its| its.what.clone())
        .collect();
    let each: Vec<String> = report
        .iter()
        .map(|its| format!("## {}\n{}", its.what, its.says))
        .collect();
    (
        wrong.is_empty(),
        wrong,
        shortened(&each.join("\n\n"), LONGEST_REPORT),
    )
}

pub struct TrialResult {
    pub text: String,
    pub pictures: Vec<String>,
}

fn what_it_hears(tried: Tried) -> cli_error::Result<TriedReport> {
    if !tried.report.is_empty() {
        let (ok, failed_checks, report) = in_words(&tried.report);
        if tried.problem.is_some() {
            return Err(CliError::from(report));
        }
        return Ok(TriedReport {
            status: if ok { "ok" } else { "failed" },
            failed_checks,
            report,
            not_checked: None,
        });
    }
    if let Some(problem) = tried.problem {
        return Err(CliError::from(shortened(&problem, LONGEST)));
    }
    Ok(TriedReport {
        status: "ok",
        failed_checks: vec![],
        report: shortened(&tried.drew.unwrap_or_default(), LONGEST),
        not_checked: (!tried.has_checks).then_some(NOT_CHECKED),
    })
}

impl LocalDevice {
    pub async fn try_extension(
        &self,
        thread: ThreadId,
        folder: &str,
    ) -> cli_error::Result<TrialResult> {
        let folder = folder.trim().trim_start_matches("./").trim_end_matches('/');
        let name = folder.rsplit('/').next().unwrap_or_default();
        if !is_name(name) {
            let words = "the folder's name can only have lowercase letters, digits and hyphens";
            return Err(CliError::usage(words).hint("coverage"));
        }
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        let tree = habitat.host_path().map_err(error_string)?;
        let kept = self.state().extensions.remove(&own_id(name));
        let kept = match kept {
            Some(kept) => match kept.package() {
                Some(package) => Some(self.whole_extension(package).await?),
                None => None,
            },
            None => None,
        };
        let shape = match kept.as_ref().is_some_and(Package::is_in_the_old_shape) {
            true => HAS_THE_OLD_SHAPE,
            false => "",
        };
        let made = {
            let (folder, name) = (folder.to_owned(), name.to_owned());
            let make = move || make(&tree, &folder, &name, kept.as_ref());
            meh_telemetry::blocking(make)
                .await
                .map_err(error_string)??
        };
        let changing = self.0.trials.changing.lock().await;
        let trying = self.worker().summary(thread).map_err(error_string)?.trying;
        if trying.is_none_or(|it| it.folder != folder) {
            let begun = EventKind::Trying {
                folder: Some(folder.to_owned()),
                agreed: None,
            };
            self.worker()
                .record(thread, begun)
                .await
                .map_err(error_string)?;
            self.0.mcp_proxy.end_replaced_servers(self);
        }
        drop(changing);
        let (ran, pictures) = self.how_it_went(thread, folder).await?;
        let tools = self.what_becomes_of_its_tools(thread, folder).await?;
        let mut out = json!({
            "folder": folder,
            "status": ran.status,
            "report": ran.report,
        });
        if !ran.failed_checks.is_empty() {
            out["failed_checks"] = json!(ran.failed_checks);
        }
        if let Some(note) = ran.not_checked {
            out["note"] = json!(note);
        }
        if let Some(tools) = tools {
            out["tools_note"] = json!(tools);
        }
        match made {
            Made::Already => {}
            Made::New => {
                out["created"] = json!("new");
                out["note"] = json!(
                    "Created a new sample extension, not one that exists elsewhere (use \
                     settings_read to install an existing extension)."
                );
                out["guide"] = json!(HOW);
            }
            Made::FromKept => {
                out["created"] = json!("copied_from_installed");
                out["note"] = json!(
                    "Copied existing installed extension; keeping it replaces the installed one."
                );
                if !shape.is_empty() {
                    out["shape_note"] = json!(shape.trim());
                }
                out["guide"] = json!(HOW);
            }
        }
        Ok(TrialResult {
            text: out.to_string(),
            pictures,
        })
    }

    async fn how_it_went(
        &self,
        thread: ThreadId,
        folder: &str,
    ) -> cli_error::Result<(TriedReport, Vec<String>)> {
        let asked = worker_rpc::TryExtension {
            thread,
            folder: folder.to_owned(),
        };
        let tried = self.ask(asked).await;
        let mut tried = tried.map_err(|why| {
            let why = not_from_the_gateway(why).words;
            CliError::from(format!("it hasn't run: {why}"))
        })?;
        let pages = std::mem::take(&mut tried.pages);
        let mut all = vec![];
        if !pages.is_empty() {
            let package = self.package_in(thread, folder).await?;
            let path = format!("{folder}/{TEST}");
            let test = self
                .look_in_folder(thread, Look::Read { path })
                .await?
                .found;
            let test = test.answer()?["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            for page in pages {
                let PageShots { report, pictures } =
                    html::page_shots(&page, package.clone(), test.clone()).await;
                tried.report.push(report);
                all.extend(pictures);
            }
        }
        Ok((what_it_hears(tried)?, all))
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
        self.0.mcp_proxy.end_replaced_servers(self);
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
        if device.is_none_or(|device| {
            device.suspended.is_some()
                || !device.concerns.is_empty()
                || (!device.may(meh_link::api::Scope::Admin) && device.gateway.is_none())
        }) {
            return Err("this device can't agree to that".to_owned());
        }
        let _changing = self.0.trials.changing.lock().await;
        let trying = self.worker().summary(thread).map_err(error_string)?.trying;
        let trying = trying.ok_or("nobody is trying it any more")?;
        let package = self.package_in(thread, &trying.folder).await?;
        if package.mark() != mark {
            return Err("it changed while you looked. Look again".to_owned());
        }
        package.can_be_yours()?;
        let agreed = Agreed::to(package)?;
        let target = self.worker().target(thread).map_err(error_string)?;
        let serving = agreed.serving.clone();
        if !mcp_servers::servers_for(
            &state,
            target,
            self.extensions(&state),
            Some(serving.clone()),
        )
        .contains(&serving)
        {
            let name = serving.name;
            return Err(format!("this project has another server called {name}"));
        }
        self.change_agreed(|all| drop(all.insert(thread, agreed)))
            .map_err(error_string)?;
        let runs = EventKind::Trying {
            folder: Some(trying.folder),
            agreed: Some(mark.to_owned()),
        };
        self.worker()
            .record(thread, runs)
            .await
            .map_err(error_string)?;
        self.0.mcp_proxy.end_replaced_servers(self);
        self.worker()
            .renew_agent(thread)
            .await
            .map_err(error_string)?;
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

    pub fn tried(&self, thread: ThreadId) -> Option<ServerConfig> {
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
            let prev = agreed.get(&thread).map(|it| &it.package);
            now.is_ok_and(|now| {
                let Some(prev) = prev else {
                    return false;
                };
                if now.files != prev.files {
                    return false;
                }
                if let Ok(now_pkg) = now.package()
                    && let (Ok(now_ours), Ok(prev_ours)) =
                        (ours_in(&now_pkg.manifest), ours_in(&prev.manifest))
                    && now_ours.server != prev_ours.server
                {
                    return false;
                }
                true
            })
        };
        if is_as_agreed {
            return Ok(());
        }
        let asks_again = EventKind::Trying {
            folder: Some(trying.folder),
            agreed: None,
        };
        self.worker().record(thread, asks_again).await?;
        self.0.mcp_proxy.end_replaced_servers(self);
        Ok(())
    }

    pub async fn follow_trials(self) {
        loop {
            let threads = self.0.trials.threads();
            if threads.is_empty() {
                self.0.trials.has_begun.notified().await;
            }
            let began = Instant::now();
            for thread in threads {
                let looked = self.look_at_what_is_tried(thread).await;
                log_error("couldn't look at what's being tried", looked);
            }
            let rests = began.elapsed() * RESTS_FOR_EACH_LOOK;
            tokio::time::sleep(rests.max(LOOKS_AGAIN_AFTER)).await;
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
        let still = its.iter().filter(|(_, summary, _)| {
            summary
                .trying
                .as_ref()
                .is_some_and(|trying| trying.agreed.is_some())
        });
        let still: BTreeSet<_> = still.map(|(thread, ..)| *thread).collect();
        self.change_agreed(|all| {
            all.retain(|thread, _| still.contains(thread) || !agreed.contains(thread));
        })
    }

    async fn what_becomes_of_its_tools(
        &self,
        thread: ThreadId,
        folder: &str,
    ) -> cli_error::Result<Option<&'static str>> {
        let package = self.package_in(thread, folder).await?;
        Ok(match package.server()? {
            None => None,
            Some(Server::Service(_)) => {
                Some("Its tools are at an address, so you only have them once it's kept.")
            }
            Some(Server::Program(_)) if self.tried(thread).is_some() => Some(
                "They agreed to its tools. If you don't have them yet, you do from their next \
                 message on.",
            ),
            Some(Server::Program(_)) => Some(
                "Its tools aren't on: they have to agree beside this thread first. You have them \
                 from their next message after that.",
            ),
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
    let root = resolve_within_root(tree, folder)?;
    let (manifest, code) = (root.join(MANIFEST), root.join(CODE));
    if manifest.exists() || code.exists() {
        return Ok(Made::Already);
    }
    let mut files: BTreeMap<String, String> = TO_CHECK_WITH
        .map(|(file, text)| (file.to_owned(), text.to_owned()))
        .into();
    let made = match kept {
        Some(kept) => {
            files.insert(CODE.to_owned(), kept.code.to_string());
            let more = kept.files.iter();
            files.extend(more.map(|(path, text)| (path.clone(), text.to_string())));
            let view = kept.view.iter().flat_map(PageSource::files);
            files.extend(view.map(|(path, text)| (path.to_owned(), text.to_string())));
            files.insert(MANIFEST.to_owned(), kept.manifest.to_string());
            Made::FromKept
        }
        None => {
            files.insert(CODE.to_owned(), STARTER.to_owned());
            files.insert(TEST.to_owned(), ITS_TESTS.to_owned());
            files.insert(MANIFEST.to_owned(), format!("{:#}\n", starting_with(name)));
            Made::New
        }
    };
    let places = files.into_iter().map(|(file, text)| {
        let place = resolve_within_root(tree, &format!("{folder}/{file}"))?;
        match fs::symlink_metadata(&place) {
            Ok(_) => Err(format!(
                "{folder}/{file} is there already, and it would be overwritten. Give another folder"
            )),
            Err(_) => Ok((place, text)),
        }
    });
    let places: Vec<_> = places.collect::<Result<_, String>>()?;
    for (place, text) in places {
        fs::create_dir_all(place.parent().unwrap_or(&root)).map_err(error_string)?;
        let mut file = fs::File::create_new(place).map_err(error_string)?;
        file.write_all(text.as_bytes()).map_err(error_string)?;
    }
    Ok(made)
}

fn starting_with(name: &str) -> Value {
    let title = capital(&name.replace('-', " "));
    json!({
        "$schema": format!("./{SCHEMA}"),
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
        let tree = meh_testing::TestDir::new();
        let at = |file: &str| fs::read_to_string(tree.join("ui/test-coverage").join(file));
        let make = || make(&tree, "ui/test-coverage", "test-coverage", None);
        assert_eq!(make(), Ok(Made::New));
        let manifest: Value = serde_json::from_str(&at(MANIFEST).unwrap()).unwrap();
        assert_eq!(manifest["name"], "test-coverage");
        let ours = &manifest["extensions"]["tools.meh"];
        assert_eq!(ours["panel"]["name"], "Test coverage");
        for (file, text) in TO_CHECK_WITH.into_iter().chain([(TEST, ITS_TESTS)]) {
            assert_eq!(at(file).unwrap(), text, "{file}");
        }
        let named = manifest["$schema"].as_str().unwrap();
        assert_eq!(at(named).unwrap(), TO_CHECK_WITH[2].1);
        fs::write(tree.join("ui/test-coverage").join(CODE), "mine").unwrap();
        assert_eq!(make(), Ok(Made::Already));
        assert_eq!(at(CODE).unwrap(), "mine");
    }

    #[test]
    fn a_file_that_is_there_already_is_never_overwritten() {
        let kept = Package::new("{}", "kept");
        for file in ["tsconfig.json", TEST, SCHEMA] {
            for kept in [None, Some(&kept)] {
                let tree = meh_testing::TestDir::new();
                let its = tree.join("web").join(file);
                fs::create_dir_all(its.parent().unwrap()).unwrap();
                fs::write(&its, "theirs").unwrap();
                let made = make(&tree, "web", "web", kept);
                if file == TEST && kept.is_some() {
                    assert_eq!(made, Ok(Made::FromKept));
                } else {
                    let why = made.unwrap_err();
                    assert!(why.starts_with(&format!("web/{file} is there")), "{why}");
                    let left = fs::read_dir(tree.join("web")).unwrap().count();
                    assert_eq!(left, 1, "nothing else is made");
                }
                assert_eq!(fs::read_to_string(&its).unwrap(), "theirs");
            }
        }
    }

    #[test]
    fn one_they_kept_is_what_a_new_try_of_it_starts_from() {
        let tree = meh_testing::TestDir::new();
        let kept = Package {
            files: [("tsconfig.json".to_owned(), "its own".into())].into(),
            ..Package::new("{}", "kept")
        };
        let made = make(&tree, "coverage", "coverage", Some(&kept));
        assert_eq!(made, Ok(Made::FromKept));
        let read = |file: &str| fs::read_to_string(tree.join("coverage").join(file)).unwrap();
        assert_eq!(
            (read(CODE), read("tsconfig.json")),
            ("kept".into(), "its own".into())
        );
    }

    #[test]
    fn a_report_says_first_what_to_look_at() {
        let found = |what: &str, says| Reported::found(what, says);
        let drew = found("Its panel, in this thread", Ok("{}".to_owned()));
        let passed = found("Its tests", Ok("All 2 passed.".to_owned()));
        let (ok, wrong, all) = in_words(&[drew.clone(), passed]);
        assert!(ok);
        assert!(wrong.is_empty());
        assert_eq!(
            all,
            "## Its panel, in this thread\n{}\n\n## Its tests\nAll 2 passed."
        );
        let failed = found("Its tests", Err("1 of 2 failed".to_owned()));
        let (ok, wrong, all) = in_words(&[drew, failed]);
        assert!(!ok);
        assert_eq!(wrong, ["Its tests"]);
        assert!(all.contains("1 of 2 failed"));
    }

    #[test]
    fn nothing_is_made_outside_the_thread_s_folder() {
        let tree = meh_testing::TestDir::new();
        for folder in ["../coverage", "/tmp/coverage", ".git/coverage"] {
            let why = make(&tree, folder, "coverage", None).unwrap_err();
            assert!(why.starts_with("that's outside"), "{folder}: {why}");
        }
    }

    #[test]
    fn an_older_gateway_says_what_it_drew_and_what_it_left_out() {
        let hears = |tried: Value| what_it_hears(serde_json::from_value(tried).unwrap());
        let drew = r#"{"panel":{"text":"Kept"}}"#;
        let older = hears(json!({"read": [], "drew": drew})).unwrap();
        assert_eq!(older.status, "ok");
        assert_eq!(older.report, drew);
        assert_eq!(older.not_checked, Some(NOT_CHECKED));
        let nothing_to_draw = hears(json!({"read": [], "drew": "{}", "has_checks": true})).unwrap();
        assert_eq!(nothing_to_draw.report, "{}");
        assert_eq!(nothing_to_draw.not_checked, None);
        let failed = hears(json!({"read": [], "problem": "main.ts:3 No luck"}));
        assert_eq!(failed.err().unwrap().text, "main.ts:3 No luck");
        let report = json!([{"what": "Its tests", "is_fine": false, "says": "1 of 2 failed"}]);
        let newer = json!({"read": [], "drew": drew, "report": report, "has_checks": true});
        let newer = hears(newer).unwrap();
        assert_eq!(newer.status, "failed");
        assert_eq!(newer.failed_checks, ["Its tests"]);
        assert!(newer.report.contains("1 of 2 failed"));
        assert_eq!(newer.not_checked, None);
    }
}
